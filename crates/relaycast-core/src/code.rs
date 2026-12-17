use aes_gcm::aead::{Aead, KeyInit};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use hmac::{Hmac, Mac};
use rand::Rng;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, Ipv4Addr};

type HmacSha256 = Hmac<Sha256>;

/// Unambiguous 32-character alphabet (no 0/O, 1/I).
pub const CODE_ALPHABET: &[u8; 32] = b"ABCDEFGHJKLMNPQRSTUVWXYZ23456789";

pub const DEFAULT_DIRECT_PORT: u16 = 38420;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectTarget {
    /// Short Parsec-like room code (serverless E2E encrypted rendezvous).
    RoomCode { raw: String, normalized: String },
    /// Direct IPv4/IPv6 + port (connects directly to friend's app WS).
    DirectIp { host: String, port: u16, pin: Option<String> },
    /// Compact encoded direct IP+Port+PIN code (`IP-XXXXX-XXXXX-XXXXX`).
    DirectIpCode { ip: Ipv4Addr, port: u16, pin: u16 },
    /// Explicit WebSocket signaling URL (`ws://...` or `wss://...`).
    CustomWsUrl { url: String },
    /// Legacy offline copy-paste token (`RC2...` / `RC1:...`).
    LegacyToken { token: String },
}

pub fn generate_room_code() -> String {
    let mut rng = rand::rng();
    let mut out = String::with_capacity(9);
    for i in 0..8 {
        if i == 4 {
            out.push('-');
        }
        let idx = rng.random_range(0..32);
        out.push(CODE_ALPHABET[idx] as char);
    }
    out
}

pub fn normalize_code(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .map(|c| c.to_ascii_uppercase())
        .collect()
}

pub fn format_room_code(norm: &str) -> String {
    if norm.len() == 8 {
        format!("{}-{}", &norm[..4], &norm[4..])
    } else {
        norm.to_string()
    }
}

fn crc8(data: &[u8]) -> u8 {
    let mut crc = 0x5Au8;
    for &b in data {
        crc ^= b;
        for _ in 0..8 {
            crc = if (crc & 0x80) != 0 {
                (crc << 1) ^ 0x07
            } else {
                crc << 1
            };
        }
    }
    crc
}

fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::with_capacity((bytes.len() * 8).div_ceil(5));
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for &b in bytes {
        acc = (acc << 8) | (b as u32);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            let idx = ((acc >> bits) & 0x1F) as usize;
            out.push(CODE_ALPHABET[idx] as char);
        }
    }
    if bits > 0 {
        let idx = ((acc << (5 - bits)) & 0x1F) as usize;
        out.push(CODE_ALPHABET[idx] as char);
    }
    out
}

fn decode_base32_char(ch: char) -> Option<u8> {
    let upper = match ch.to_ascii_uppercase() {
        '0' => 'O',
        '1' => 'I',
        other => other,
    };
    CODE_ALPHABET
        .iter()
        .position(|&c| c as char == upper)
        .map(|p| p as u8)
}

fn base32_decode(encoded: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut acc: u32 = 0;
    let mut bits: u8 = 0;
    for ch in encoded.chars() {
        if ch == '-' || ch.is_whitespace() {
            continue;
        }
        let val = decode_base32_char(ch)
            .ok_or_else(|| "Недопустимый символ в IP-коде.".to_string())?;
        acc = (acc << 5) | (val as u32);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((acc >> bits) & 0xFF) as u8);
        }
    }
    Ok(out)
}

/// Encodes IPv4 + Port + 16-bit PIN + CRC-8 into compact `IP-XXXXX-XXXXX-XXXXX`.
pub fn encode_direct_ip_code(ip: Ipv4Addr, port: u16, pin: u16) -> String {
    let oct = ip.octets();
    let mut payload = [
        oct[0],
        oct[1],
        oct[2],
        oct[3],
        (port >> 8) as u8,
        (port & 0xFF) as u8,
        (pin >> 8) as u8,
        (pin & 0xFF) as u8,
        0u8,
    ];
    payload[8] = crc8(&payload[..8]);
    let raw = base32_encode(&payload);
    // 9 bytes = 72 bits -> 15 Base32 chars
    format!("IP-{}-{}-{}", &raw[0..5], &raw[5..10], &raw[10..15])
}

pub fn decode_direct_ip_code(input: &str) -> Result<(Ipv4Addr, u16, u16), String> {
    let trimmed = input.trim();
    let stripped = trimmed
        .strip_prefix("IP-")
        .or_else(|| trimmed.strip_prefix("ip-"))
        .ok_or_else(|| "IP-код должен начинаться с IP-".to_string())?;
    let bytes = base32_decode(stripped)?;
    if bytes.len() != 9 {
        return Err("Неверная длина IP-кода (проверьте, что скопировали целиком).".to_string());
    }
    if crc8(&bytes[..8]) != bytes[8] {
        return Err("IP-код повреждён или введён с опечаткой.".to_string());
    }
    let ip = Ipv4Addr::new(bytes[0], bytes[1], bytes[2], bytes[3]);
    let port = u16::from_be_bytes([bytes[4], bytes[5]]);
    let pin = u16::from_be_bytes([bytes[6], bytes[7]]);
    if port == 0 {
        return Err("Некорректный порт в IP-коде.".to_string());
    }
    Ok((ip, port, pin))
}

/// Automatically classifies user input into Room Code, Direct IP, IP-Code, WS URL, or Legacy Token.
pub fn classify_connect_target(input: &str) -> Result<ConnectTarget, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Введите код комнаты или IP-адрес друга.".to_string());
    }

    let upper = trimmed.to_ascii_uppercase();
    if upper.starts_with("RC2") || upper.starts_with("RC1:") || upper.starts_with("RC0:") {
        return Ok(ConnectTarget::LegacyToken {
            token: trimmed.to_string(),
        });
    }

    if trimmed.starts_with("ws://") || trimmed.starts_with("wss://") {
        return Ok(ConnectTarget::CustomWsUrl {
            url: trimmed.to_string(),
        });
    }

    if upper.starts_with("IP-") {
        let (ip, port, pin) = decode_direct_ip_code(trimmed)?;
        return Ok(ConnectTarget::DirectIpCode { ip, port, pin });
    }

    // Check IPv6 `[addr]:port` or bare IPv6
    if trimmed.starts_with('[') {
        if let Some((host_part, port_part)) = trimmed.rsplit_once(':') {
            let host_clean = host_part.trim_start_matches('[').trim_end_matches(']');
            if host_clean.parse::<IpAddr>().is_ok() {
                if let Ok(port) = port_part.parse::<u16>() {
                    if port > 0 {
                        return Ok(ConnectTarget::DirectIp {
                            host: host_clean.to_string(),
                            port,
                            pin: None,
                        });
                    }
                }
            }
        }
    }

    // Check IPv4[:Port] or hostname.domain[:Port]
    if let Some((host_part, port_part)) = trimmed.rsplit_once(':') {
        if !host_part.contains(':') {
            if let Ok(port) = port_part.parse::<u16>() {
                if port > 0 && (host_part.parse::<Ipv4Addr>().is_ok() || host_part.contains('.')) {
                    return Ok(ConnectTarget::DirectIp {
                        host: host_part.to_string(),
                        port,
                        pin: None,
                    });
                }
            }
        }
    }

    if trimmed.parse::<IpAddr>().is_ok() {
        return Ok(ConnectTarget::DirectIp {
            host: trimmed.to_string(),
            port: DEFAULT_DIRECT_PORT,
            pin: None,
        });
    }

    if trimmed.contains('.') && !trimmed.contains(' ') {
        return Ok(ConnectTarget::DirectIp {
            host: trimmed.to_string(),
            port: DEFAULT_DIRECT_PORT,
            pin: None,
        });
    }

    // Otherwise treat as Room Code (e.g. K7M9-XP42 or K7M9XP)
    let normalized = normalize_code(trimmed);
    if normalized.len() < 4 || normalized.len() > 16 {
        return Err(
            "Код комнаты должен содержать 6–12 символов (или введите IP:Порт, напр. 95.24.10.5:38420)."
                .to_string(),
        );
    }

    Ok(ConnectTarget::RoomCode {
        raw: trimmed.to_string(),
        normalized,
    })
}

/// Derives opaque rendezvous topic ID + 256-bit AES-GCM transport key from normalized room code.
pub fn derive_room_keys(normalized_code: &str) -> (String, [u8; 32]) {
    let mut hasher_topic = Sha256::new();
    hasher_topic.update(b"relaycast-v2-topic:");
    hasher_topic.update(normalized_code.as_bytes());
    let topic_bytes = hasher_topic.finalize();
    let topic_hex: String = topic_bytes[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();

    let mut hasher_key = Sha256::new();
    hasher_key.update(b"relaycast-v2-aes256:");
    hasher_key.update(normalized_code.as_bytes());
    let key_bytes: [u8; 32] = hasher_key.finalize().into();

    (topic_hex, key_bytes)
}

pub fn compute_passcode_proof(normalized_code: &str, passcode: &str, peer_id: &str) -> String {
    let mut mac = <HmacSha256 as Mac>::new_from_slice(passcode.as_bytes())
        .expect("HMAC accepts any key length");
    mac.update(b"relaycast-v2-auth:");
    mac.update(normalized_code.as_bytes());
    mac.update(b":");
    mac.update(peer_id.as_bytes());
    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
}

pub fn verify_passcode_proof(
    normalized_code: &str,
    expected_passcode: &str,
    peer_id: &str,
    provided_proof: &str,
) -> bool {
    let expected = compute_passcode_proof(normalized_code, expected_passcode, peer_id);
    if expected.len() != provided_proof.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in expected.bytes().zip(provided_proof.bytes()) {
        diff |= a ^ b;
    }
    diff == 0
}

pub fn seal_envelope(key: &[u8; 32], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "Key init error".to_string())?;
    let mut nonce_bytes = [0u8; 12];
    rand::rng().fill(&mut nonce_bytes);
    let nonce = Nonce::from_slice(&nonce_bytes);
    let ciphertext = cipher
        .encrypt(nonce, plaintext)
        .map_err(|_| "Encryption failed".to_string())?;
    let mut out = Vec::with_capacity(12 + ciphertext.len());
    out.extend_from_slice(&nonce_bytes);
    out.extend_from_slice(&ciphertext);
    Ok(out)
}

pub fn open_envelope(key: &[u8; 32], blob: &[u8]) -> Result<Vec<u8>, String> {
    if blob.len() < 12 + 16 {
        return Err("Ciphertext too short".to_string());
    }
    let cipher = Aes256Gcm::new_from_slice(key).map_err(|_| "Key init error".to_string())?;
    let nonce = Nonce::from_slice(&blob[..12]);
    cipher
        .decrypt(nonce, &blob[12..])
        .map_err(|_| "AEAD decryption failed".to_string())
}

pub fn random_hex_id(byte_len: usize) -> String {
    let mut bytes = vec![0u8; byte_len];
    rand::rng().fill(&mut bytes[..]);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn generate_numeric_pin(digits: usize) -> String {
    let mut rng = rand::rng();
    (0..digits)
        .map(|_| (b'0' + rng.random_range(0..10)) as char)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn room_code_format_and_alphabet() {
        let code = generate_room_code();
        assert_eq!(code.len(), 9);
        assert_eq!(&code[4..5], "-");
        let norm = normalize_code(&code);
        assert_eq!(norm.len(), 8);
        assert!(!norm.contains('0'));
        assert!(!norm.contains('O'));
        assert!(!norm.contains('1'));
        assert!(!norm.contains('I'));
    }

    #[test]
    fn direct_ip_code_roundtrip_and_tamper_detection() {
        let ip = Ipv4Addr::new(95, 24, 189, 42);
        let code = encode_direct_ip_code(ip, 38420, 4912);
        assert!(code.starts_with("IP-"));
        assert_eq!(code.len(), 20); // IP-XXXXX-XXXXX-XXXXX
        let (d_ip, d_port, d_pin) = decode_direct_ip_code(&code).unwrap();
        assert_eq!(d_ip, ip);
        assert_eq!(d_port, 38420);
        assert_eq!(d_pin, 4912);

        // Corrupt last char -> CRC8 must fail
        let mut tampered = code.clone();
        let last = tampered.pop().unwrap();
        tampered.push(if last == 'A' { 'B' } else { 'A' });
        assert!(decode_direct_ip_code(&tampered).is_err());
    }

    #[test]
    fn classify_connect_target_detects_all_modes() {
        assert_eq!(
            classify_connect_target("K7M9-XP42").unwrap(),
            ConnectTarget::RoomCode {
                raw: "K7M9-XP42".into(),
                normalized: "K7M9XP42".into()
            }
        );
        assert_eq!(
            classify_connect_target("192.168.1.50").unwrap(),
            ConnectTarget::DirectIp {
                host: "192.168.1.50".into(),
                port: DEFAULT_DIRECT_PORT,
                pin: None
            }
        );
        assert_eq!(
            classify_connect_target("95.24.10.5:41000").unwrap(),
            ConnectTarget::DirectIp {
                host: "95.24.10.5".into(),
                port: 41000,
                pin: None
            }
        );
        let ip_code = encode_direct_ip_code(Ipv4Addr::new(10, 0, 0, 7), 38420, 1234);
        assert_eq!(
            classify_connect_target(&ip_code).unwrap(),
            ConnectTarget::DirectIpCode {
                ip: Ipv4Addr::new(10, 0, 0, 7),
                port: 38420,
                pin: 1234
            }
        );
        assert!(matches!(
            classify_connect_target("wss://relay.example.com/ws").unwrap(),
            ConnectTarget::CustomWsUrl { .. }
        ));
    }

    #[test]
    fn aes_gcm_envelope_and_passcode_proof() {
        let (_topic, key) = derive_room_keys("K7M9XP42");
        let (_, wrong_key) = derive_room_keys("AAAAAAAA");

        let sealed = seal_envelope(&key, br#"{"type":"offer","sdp":"v=0"}"#).unwrap();
        let opened = open_envelope(&key, &sealed).unwrap();
        assert_eq!(opened, br#"{"type":"offer","sdp":"v=0"}"#);
        assert!(open_envelope(&wrong_key, &sealed).is_err());

        let proof = compute_passcode_proof("K7M9XP42", "mysecret", "peer1");
        assert!(verify_passcode_proof("K7M9XP42", "mysecret", "peer1", &proof));
        assert!(!verify_passcode_proof("K7M9XP42", "wrong", "peer1", &proof));
    }
}
