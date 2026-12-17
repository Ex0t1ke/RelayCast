import test from 'node:test';
import assert from 'node:assert/strict';

import {
  minifySdp,
  encodeSignalToken,
  decodeSignalToken,
  preferVideoCodec,
  getSupportedVideoCodecs,
} from '../public/js/codec-sdp.js';
import {
  CODE_ALPHABET,
  DEFAULT_DIRECT_PORT,
  decodeDirectIpCode,
  detectConnectTarget,
} from '../public/js/target-detect.js';

function encodeTestDirectIpCode(ipOctets, port, pin) {
  let crc = 0x5a;
  const payload = [
    ipOctets[0],
    ipOctets[1],
    ipOctets[2],
    ipOctets[3],
    (port >> 8) & 0xff,
    port & 0xff,
    (pin >> 8) & 0xff,
    pin & 0xff,
  ];
  for (const b of payload) {
    crc ^= b;
    for (let i = 0; i < 8; i += 1) {
      crc = (crc & 0x80) !== 0 ? ((crc << 1) ^ 0x07) & 0xff : (crc << 1) & 0xff;
    }
  }
  payload.push(crc);

  let raw = '';
  let acc = 0;
  let bits = 0;
  for (const b of payload) {
    acc = (acc << 8) | b;
    bits += 8;
    while (bits >= 5) {
      bits -= 5;
      raw += CODE_ALPHABET[(acc >> bits) & 0x1f];
    }
  }
  if (bits > 0) {
    raw += CODE_ALPHABET[(acc << (5 - bits)) & 0x1f];
  }
  return `IP-${raw.slice(0, 5)}-${raw.slice(5, 10)}-${raw.slice(10, 15)}`;
}

test('detectConnectTarget classifies short room codes, IPv4, IPv6, IP-codes, WS URLs, and RC2', () => {
  const room = detectConnectTarget('k7m9xp42');
  assert.equal(room.kind, 'room');
  assert.equal(room.valid, true);
  assert.equal(room.normalized, 'K7M9-XP42');

  const bareIp = detectConnectTarget('192.168.1.42');
  assert.equal(bareIp.kind, 'ip');
  assert.equal(bareIp.valid, true);
  assert.equal(bareIp.host, '192.168.1.42');
  assert.equal(bareIp.port, DEFAULT_DIRECT_PORT);

  const ipWithPort = detectConnectTarget('95.24.10.5:41234');
  assert.equal(ipWithPort.kind, 'ip');
  assert.equal(ipWithPort.valid, true);
  assert.equal(ipWithPort.port, 41234);

  const ipv6WithPort = detectConnectTarget('[::1]:38420');
  assert.equal(ipv6WithPort.kind, 'ip');
  assert.equal(ipv6WithPort.valid, true);
  assert.equal(ipv6WithPort.host, '::1');
  assert.equal(ipv6WithPort.port, 38420);

  const wsTarget = detectConnectTarget('wss://relay.example.com/ws');
  assert.equal(wsTarget.kind, 'ws');
  assert.equal(wsTarget.valid, true);

  const legacy = detectConnectTarget('RC2abcdef123');
  assert.equal(legacy.kind, 'legacy');
  assert.equal(legacy.valid, true);

  const tooShort = detectConnectTarget('AB');
  assert.equal(tooShort.valid, false);
});

test('decodeDirectIpCode round-trips IPv4 + Port + PIN and rejects corrupted CRC', () => {
  const validCode = encodeTestDirectIpCode([95, 24, 10, 5], 38420, 4912);
  const decoded = decodeDirectIpCode(validCode);
  assert.equal(decoded.ip, '95.24.10.5');
  assert.equal(decoded.port, 38420);
  assert.equal(decoded.pin, '4912');

  const detected = detectConnectTarget(validCode.toLowerCase());
  assert.equal(detected.kind, 'ip-code');
  assert.equal(detected.valid, true);
  assert.equal(detected.host, '95.24.10.5');

  const badChar = validCode.slice(0, -1) + (validCode.endsWith('A') ? 'B' : 'A');
  const badDetected = detectConnectTarget(badChar);
  assert.equal(badDetected.kind, 'ip-code');
  assert.equal(badDetected.valid, false);
});

test('codec-sdp encodeSignalToken/decodeSignalToken round-trips offer SDP', async () => {
  const sampleSdp = [
    'v=0',
    'o=- 12345 2 IN IP4 127.0.0.1',
    's=-',
    't=0 0',
    'm=video 9 UDP/TLS/RTP/SAVPF 96',
    'c=IN IP4 0.0.0.0',
    'a=ice-ufrag:testfrag',
    'a=ice-pwd:testpasswordlongenough',
    'a=fingerprint:sha-256 00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF:00:11:22:33:44:55:66:77:88:99:AA:BB:CC:DD:EE:FF',
    'a=setup:actpass',
    'a=ice-options:trickle',
    'a=candidate:1 1 udp 2122260223 192.168.1.10 50000 typ host generation 0',
    'a=candidate:2 1 udp 2122260223 169.254.1.10 50001 typ host',
    'a=end-of-candidates',
  ].join('\r\n');

  const min = minifySdp(sampleSdp);
  assert.equal(min.includes('ice-options:trickle'), false);
  assert.equal(min.includes('169.254.1.10'), false);

  const token = await encodeSignalToken({
    name: 'Host',
    sdp: { type: 'offer', sdp: sampleSdp },
  });
  assert.equal(token.startsWith('RC2'), true);
  const decoded = await decodeSignalToken(token);
  assert.equal(decoded.name, 'Host');
  assert.equal(decoded.sdp.type, 'offer');
  assert.equal(decoded.sdp.sdp.includes('192.168.1.10 50000'), true);
});

test('preferVideoCodec orders AV1 and AUTO codecs properly', () => {
  const prevSender = globalThis.RTCRtpSender;
  try {
    globalThis.RTCRtpSender = {
      getCapabilities(kind) {
        if (kind !== 'video') return { codecs: [] };
        return {
          codecs: [
            { mimeType: 'video/VP8' },
            { mimeType: 'video/VP9' },
            { mimeType: 'video/AV1' },
            { mimeType: 'video/H264' },
            { mimeType: 'video/rtx' },
          ],
        };
      },
    };

    assert.deepEqual(getSupportedVideoCodecs(), ['H264', 'AV1', 'VP9', 'VP8']);

    let chosen = [];
    const mockTransceiver = {
      setCodecPreferences(list) {
        chosen = list.map((c) => c.mimeType);
      },
    };

    preferVideoCodec(mockTransceiver, 'AV1');
    assert.equal(chosen[0], 'video/AV1');

    preferVideoCodec(mockTransceiver, 'AUTO');
    assert.deepEqual(chosen.slice(0, 4), ['video/H264', 'video/AV1', 'video/VP9', 'video/VP8']);
  } finally {
    globalThis.RTCRtpSender = prevSender;
  }
});
