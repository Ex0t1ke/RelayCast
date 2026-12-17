/// Minimal, pure-Rust MQTT 3.1.1 wire packet encoder/decoder for WebSocket binary frames.

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MqttPacket {
    ConnAck { return_code: u8 },
    SubAck { packet_id: u16 },
    Publish { topic: String, payload: Vec<u8> },
    PingResp,
    Other(u8),
}

fn encode_var_len(mut len: usize, out: &mut Vec<u8>) {
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
}

fn decode_var_len(buf: &[u8]) -> Option<(usize, usize)> {
    let mut multiplier: usize = 1;
    let mut value: usize = 0;
    for (i, &byte) in buf.iter().take(4).enumerate() {
        value += ((byte & 0x7F) as usize) * multiplier;
        if (byte & 0x80) == 0 {
            return Some((value, i + 1));
        }
        multiplier *= 128;
    }
    None
}

fn push_utf8_str(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    let len = bytes.len().min(u16::MAX as usize) as u16;
    out.extend_from_slice(&len.to_be_bytes());
    out.extend_from_slice(&bytes[..len as usize]);
}

fn wrap_packet(header_byte: u8, body: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(5 + body.len());
    out.push(header_byte);
    encode_var_len(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

pub fn encode_connect(client_id: &str, keep_alive_sec: u16) -> Vec<u8> {
    let mut body = Vec::with_capacity(24 + client_id.len());
    push_utf8_str(&mut body, "MQTT");
    body.push(4); // Protocol level 4 (MQTT 3.1.1)
    body.push(0x02); // Clean session
    body.extend_from_slice(&keep_alive_sec.to_be_bytes());
    push_utf8_str(&mut body, client_id);
    wrap_packet(0x10, &body)
}

pub fn encode_subscribe(packet_id: u16, topic: &str) -> Vec<u8> {
    let mut body = Vec::with_capacity(6 + topic.len());
    body.extend_from_slice(&packet_id.to_be_bytes());
    push_utf8_str(&mut body, topic);
    body.push(0x00); // QoS 0
    wrap_packet(0x82, &body)
}

pub fn encode_publish(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::with_capacity(4 + topic.len() + payload.len());
    push_utf8_str(&mut body, topic);
    body.extend_from_slice(payload);
    wrap_packet(0x30, &body) // QoS 0, non-retained
}

pub fn encode_pingreq() -> Vec<u8> {
    vec![0xC0, 0x00]
}

/// Parses one or more MQTT packets contained inside a WebSocket binary frame.
pub fn decode_packets(mut data: &[u8]) -> Vec<MqttPacket> {
    let mut out = Vec::new();
    while data.len() >= 2 {
        let header = data[0];
        let pkt_type = header >> 4;
        let Some((rem_len, len_bytes)) = decode_var_len(&data[1..]) else {
            break;
        };
        let total = 1 + len_bytes + rem_len;
        if data.len() < total {
            break;
        }
        let body = &data[1 + len_bytes..total];
        data = &data[total..];

        match pkt_type {
            2 if body.len() >= 2 => {
                out.push(MqttPacket::ConnAck {
                    return_code: body[1],
                });
            }
            9 if body.len() >= 2 => {
                out.push(MqttPacket::SubAck {
                    packet_id: u16::from_be_bytes([body[0], body[1]]),
                });
            }
            3 if body.len() >= 2 => {
                let topic_len = u16::from_be_bytes([body[0], body[1]]) as usize;
                if 2 + topic_len <= body.len() {
                    let topic = String::from_utf8_lossy(&body[2..2 + topic_len]).to_string();
                    let qos = (header >> 1) & 0x03;
                    let mut payload_start = 2 + topic_len;
                    if qos > 0 && payload_start + 2 <= body.len() {
                        payload_start += 2; // Skip packet identifier for QoS 1/2
                    }
                    let payload = body[payload_start..].to_vec();
                    out.push(MqttPacket::Publish { topic, payload });
                }
            }
            13 => out.push(MqttPacket::PingResp),
            other => out.push(MqttPacket::Other(other)),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mqtt_connect_subscribe_publish_roundtrip() {
        let conn = encode_connect("rc_1234", 25);
        assert_eq!(conn[0], 0x10);

        let sub = encode_subscribe(7, "rc2/abc/to-host");
        assert_eq!(sub[0], 0x82);

        let big_payload = vec![0xABu8; 300];
        let pub_pkt = encode_publish("rc2/abc/to-host", &big_payload);
        let decoded = decode_packets(&pub_pkt);
        assert_eq!(
            decoded,
            vec![MqttPacket::Publish {
                topic: "rc2/abc/to-host".into(),
                payload: big_payload
            }]
        );
    }

    #[test]
    fn mqtt_concatenated_packets_decode_cleanly() {
        let mut combined = encode_publish("t1", b"one");
        combined.extend_from_slice(&encode_pingreq());
        let ping_header_idx = combined.len() - 2;
        combined[ping_header_idx] = 0xD0; // Turn into PINGRESP for test
        combined.extend_from_slice(&encode_publish("t2", b"two"));

        let decoded = decode_packets(&combined);
        assert_eq!(
            decoded,
            vec![
                MqttPacket::Publish {
                    topic: "t1".into(),
                    payload: b"one".to_vec()
                },
                MqttPacket::PingResp,
                MqttPacket::Publish {
                    topic: "t2".into(),
                    payload: b"two".to_vec()
                },
            ]
        );
    }
}
