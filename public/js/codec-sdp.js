export const DEFAULT_ICE_SERVERS = [
  { urls: 'stun:stun.l.google.com:19302' },
  { urls: 'stun:stun1.l.google.com:19302' },
  { urls: 'stun:stun.cloudflare.com:3478' },
];

const BASE62_ALPHABET = '0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz';
const BASE62_MAP = new Map(
  Array.from(BASE62_ALPHABET, (ch, idx) => [ch, BigInt(idx)])
);

export function buildIceServers(baseServers, settings) {
  const list = Array.isArray(baseServers) && baseServers.length > 0
    ? [...baseServers]
    : [...DEFAULT_ICE_SERVERS];

  if (settings && settings.turnUrl && settings.turnUrl.trim()) {
    const turn = { urls: settings.turnUrl.trim() };
    if (settings.turnUser) turn.username = settings.turnUser.trim();
    if (settings.turnPass) turn.credential = settings.turnPass;
    list.push(turn);
  }
  return list;
}

export function getSupportedVideoCodecs() {
  if (typeof RTCRtpSender === 'undefined' || typeof RTCRtpSender.getCapabilities !== 'function') {
    return ['H264', 'VP9', 'VP8'];
  }
  const caps = RTCRtpSender.getCapabilities('video');
  if (!caps || !Array.isArray(caps.codecs)) return ['H264', 'VP9', 'VP8'];
  const mimes = new Set(caps.codecs.map((c) => (c.mimeType || '').toLowerCase()));
  const supported = [];
  if (mimes.has('video/h264')) supported.push('H264');
  if (mimes.has('video/av1')) supported.push('AV1');
  if (mimes.has('video/vp9')) supported.push('VP9');
  if (mimes.has('video/vp8')) supported.push('VP8');
  return supported;
}

export function preferVideoCodec(transceiver, preferredName, { strictManual = false } = {}) {
  if (!transceiver || typeof transceiver.setCodecPreferences !== 'function') return;
  if (typeof RTCRtpSender === 'undefined' || typeof RTCRtpSender.getCapabilities !== 'function') return;

  const caps = RTCRtpSender.getCapabilities('video');
  if (!caps || !Array.isArray(caps.codecs)) return;

  const targetMime = preferredName && preferredName !== 'AUTO'
    ? `video/${preferredName.toLowerCase()}`
    : null;

  if (strictManual) {
    const keepMimes = new Set(['video/rtx']);
    if (targetMime) {
      keepMimes.add(targetMime);
      if (targetMime !== 'video/vp8') {
        keepMimes.add('video/vp8');
      }
    } else {
      keepMimes.add('video/h264');
      keepMimes.add('video/vp8');
    }

    // Keep at most 2 H.264 profiles + fallback VP8 + RTX to slash SDP size drastically.
    let h264Count = 0;
    const compactCodecs = [];
    for (const codec of caps.codecs) {
      const mime = (codec.mimeType || '').toLowerCase();
      if (!keepMimes.has(mime)) continue;
      if (mime === 'video/h264') {
        if (h264Count >= 2) continue;
        h264Count += 1;
      }
      compactCodecs.push(codec);
    }

    if (targetMime) {
      compactCodecs.sort((a, b) => {
        const am = (a.mimeType || '').toLowerCase() === targetMime ? 0 : 1;
        const bm = (b.mimeType || '').toLowerCase() === targetMime ? 0 : 1;
        return am - bm;
      });
    }

    if (compactCodecs.length > 0) {
      try {
        transceiver.setCodecPreferences(compactCodecs);
        return;
      } catch {
        // Fall through to non-strict ordering if browser rejects subset.
      }
    }
  }

  const autoOrder = new Map([
    ['video/h264', 0],
    ['video/av1', 1],
    ['video/vp9', 2],
    ['video/vp8', 3],
  ]);

  const prioritized = [];
  const rest = [];
  for (const codec of caps.codecs) {
    const mime = (codec.mimeType || '').toLowerCase();
    if (targetMime ? mime === targetMime : autoOrder.has(mime)) {
      prioritized.push(codec);
    } else {
      rest.push(codec);
    }
  }
  if (prioritized.length === 0) return;

  if (!targetMime) {
    prioritized.sort((a, b) => {
      const ra = autoOrder.get((a.mimeType || '').toLowerCase()) ?? 99;
      const rb = autoOrder.get((b.mimeType || '').toLowerCase()) ?? 99;
      return ra - rb;
    });
  }

  try {
    transceiver.setCodecPreferences([...prioritized, ...rest]);
  } catch {
    // Ignore if browser rejects reordered list on this track.
  }
}

export function trimAudioCodecsForManual(transceiver) {
  if (!transceiver || typeof transceiver.setCodecPreferences !== 'function') return;
  if (typeof RTCRtpSender === 'undefined' || typeof RTCRtpSender.getCapabilities !== 'function') return;

  const caps = RTCRtpSender.getCapabilities('audio');
  if (!caps || !Array.isArray(caps.codecs)) return;

  const opusOnly = caps.codecs.filter(
    (c) => (c.mimeType || '').toLowerCase() === 'audio/opus'
  );
  if (opusOnly.length > 0) {
    try {
      transceiver.setCodecPreferences(opusOnly);
    } catch {
      // Ignore if browser rejects subset.
    }
  }
}

export async function tuneSenderParameters(sender, { maxBitrateMbps, maxFps }) {
  if (!sender || typeof sender.getParameters !== 'function') return;
  try {
    const params = sender.getParameters();
    if (!params.encodings || params.encodings.length === 0) {
      params.encodings = [{}];
    }
    params.degradationPreference = 'maintain-framerate';
    params.encodings[0].maxBitrate = Math.round(maxBitrateMbps * 1_000_000);
    params.encodings[0].maxFramerate = maxFps;
    if ('priority' in params.encodings[0]) {
      params.encodings[0].priority = 'high';
      params.encodings[0].networkPriority = 'high';
    }
    await sender.setParameters(params);
  } catch {
    // Non-fatal if browser restricts certain encoding fields.
  }
}

export function tuneLowLatencyReceiver(receiver) {
  if (!receiver) return;
  try {
    if ('playoutDelayHint' in receiver) {
      receiver.playoutDelayHint = 0;
    }
    if ('jitterBufferTarget' in receiver) {
      receiver.jitterBufferTarget = 0;
    }
  } catch {
    // Ignore unsupported properties.
  }
}

function cleanCandidateLine(line) {
  const tokens = line.split(/\s+/);
  if (tokens.length < 8) return null;

  const component = tokens[1];
  if (component !== '1') return null;

  const proto = (tokens[2] || '').toLowerCase();
  const ip = tokens[4] || '';
  const typIdx = tokens.indexOf('typ');
  const candType = typIdx >= 0 ? (tokens[typIdx + 1] || '').toLowerCase() : '';

  // Skip APIPA link-local addresses that never route.
  if (ip.startsWith('169.254.')) return null;

  const kept = [];
  for (let i = 0; i < tokens.length; i += 1) {
    const t = tokens[i];
    if (
      t === 'generation' ||
      t === 'ufrag' ||
      t === 'network-id' ||
      t === 'network-cost'
    ) {
      i += 1;
      continue;
    }
    kept.push(t);
  }

  return {
    line: kept.join(' '),
    proto,
    candType,
    ip,
  };
}

export function minifySdp(rawSdp) {
  const lines = String(rawSdp || '').split(/\r?\n/);
  const output = [];
  let pendingCandidates = [];

  const flushCandidates = () => {
    if (pendingCandidates.length === 0) return;

    const udpCandidates = pendingCandidates.filter((c) => c.proto === 'udp');
    const source = udpCandidates.length > 0 ? udpCandidates : pendingCandidates;

    let hostCount = 0;
    const seen = new Set();
    for (const cand of source) {
      if (cand.candType === 'host') {
        if (hostCount >= 2) continue;
        hostCount += 1;
      }
      const dedupKey = `${cand.candType}:${cand.ip}:${cand.proto}`;
      if (cand.candType === 'host' && seen.has(dedupKey)) continue;
      seen.add(dedupKey);
      output.push(cand.line);
    }
    pendingCandidates = [];
  };

  for (const rawLine of lines) {
    const line = rawLine.trim();
    if (!line) continue;

    if (line.startsWith('m=')) {
      flushCandidates();
      output.push(line);
      continue;
    }

    if (
      line === 'a=ice-options:trickle' ||
      line === 'a=end-of-candidates'
    ) {
      continue;
    }

    if (line.startsWith('a=candidate:')) {
      const cleaned = cleanCandidateLine(line);
      if (cleaned) {
        pendingCandidates.push(cleaned);
      }
      continue;
    }

    output.push(line);
  }

  flushCandidates();
  return `${output.join('\r\n')}\r\n`;
}

export function bytesToBase62(bytes) {
  const prefixed = new Uint8Array(bytes.length + 1);
  prefixed[0] = 1;
  prefixed.set(bytes, 1);

  let hex = '';
  for (let i = 0; i < prefixed.length; i += 1) {
    hex += prefixed[i].toString(16).padStart(2, '0');
  }

  let value = BigInt(`0x${hex}`);
  const chars = [];
  while (value > 0n) {
    chars.push(BASE62_ALPHABET[Number(value % 62n)]);
    value /= 62n;
  }
  chars.reverse();
  return chars.join('');
}

export function base62ToBytes(encoded) {
  if (!encoded || typeof encoded !== 'string') {
    throw new Error('Пустой токен.');
  }

  let value = 0n;
  for (let i = 0; i < encoded.length; i += 1) {
    const digit = BASE62_MAP.get(encoded[i]);
    if (digit === undefined) {
      throw new Error('Токен содержит недопустимые символы или был обрезан.');
    }
    value = value * 62n + digit;
  }

  let hex = value.toString(16);
  if (hex.length % 2 === 1) {
    hex = `0${hex}`;
  }

  const out = new Uint8Array(hex.length / 2);
  for (let i = 0; i < out.length; i += 1) {
    out[i] = Number.parseInt(hex.slice(i * 2, i * 2 + 2), 16);
  }

  if (out.length < 1 || out[0] !== 1) {
    throw new Error('Токен повреждён или скопирован не полностью.');
  }
  return out.subarray(1);
}

function base64UrlToBytes(str) {
  const cleaned = str.replace(/\s+/g, '').replace(/-/g, '+').replace(/_/g, '/');
  if (cleaned.length % 4 === 1) {
    throw new Error(
      'Токен обрезан или испорчен при пересылке (часто мессенджеры ломают символы "_"). Сгенерируйте новый токен.'
    );
  }
  const padded = cleaned + '==='.slice((cleaned.length + 3) % 4);
  let binary;
  try {
    binary = atob(padded);
  } catch {
    throw new Error(
      'Токен повреждён или скопирован не целиком. Проверьте, что переслали всю строку без изменений.'
    );
  }
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

async function transformBytes(bytes, streamCtor) {
  const stream = new Blob([bytes]).stream().pipeThrough(streamCtor);
  const ab = await new Response(stream).arrayBuffer();
  return new Uint8Array(ab);
}

export async function encodeSignalToken(payload) {
  const sdpObj = payload?.sdp || {};
  const compactPayload = {
    v: 2,
    n: String(payload?.name || 'Игрок').slice(0, 28),
    t: sdpObj.type === 'answer' ? 'a' : 'o',
    s: minifySdp(sdpObj.sdp || ''),
  };
  const jsonBytes = new TextEncoder().encode(JSON.stringify(compactPayload));
  if (typeof CompressionStream === 'function') {
    const compressed = await transformBytes(jsonBytes, new CompressionStream('deflate-raw'));
    return `RC2${bytesToBase62(compressed)}`;
  }
  return `RC2R${bytesToBase62(jsonBytes)}`;
}

export async function decodeSignalToken(rawInput) {
  const trimmed = String(rawInput || '').trim();
  const startsAsTokenOrUrl = /^(?:RC2R|RC2|RC1:|RC0:|https?:|#p2p=)/i.test(trimmed);
  const source = startsAsTokenOrUrl
    ? trimmed.replace(/\s+/g, '')
    : trimmed.replace(/([0-9A-Za-z+/_=:-])[\r\n]+([0-9A-Za-z+/_=-])/g, '$1$2');

  const rc2RawMatch = source.match(/RC2R([0-9A-Za-z]+)/);
  if (rc2RawMatch) {
    const bytes = base62ToBytes(rc2RawMatch[1]);
    return normalizeDecodedPayload(JSON.parse(new TextDecoder().decode(bytes)));
  }

  const rc2Match = source.match(/RC2([0-9A-Za-z]+)/);
  if (rc2Match) {
    if (typeof DecompressionStream !== 'function') {
      throw new Error('Браузер не поддерживает DecompressionStream для токена RC2.');
    }
    const bytes = base62ToBytes(rc2Match[1]);
    let plain;
    try {
      plain = await transformBytes(bytes, new DecompressionStream('deflate-raw'));
    } catch {
      throw new Error(
        'Токен повреждён или был обрезан при пересылке. Попросите друга создать новый токен.'
      );
    }
    return normalizeDecodedPayload(JSON.parse(new TextDecoder().decode(plain)));
  }

  const rc1Match = source.match(/RC1:([A-Za-z0-9+/_=-]+)/);
  if (rc1Match) {
    if (typeof DecompressionStream !== 'function') {
      throw new Error('Браузер не поддерживает DecompressionStream для токена RC1.');
    }
    const bytes = base64UrlToBytes(rc1Match[1]);
    let plain;
    try {
      plain = await transformBytes(bytes, new DecompressionStream('deflate-raw'));
    } catch {
      throw new Error('Токен RC1 повреждён или обрезан при пересылке.');
    }
    return normalizeDecodedPayload(JSON.parse(new TextDecoder().decode(plain)));
  }

  const rc0Match = source.match(/RC0:([A-Za-z0-9+/_=-]+)/);
  if (rc0Match) {
    const bytes = base64UrlToBytes(rc0Match[1]);
    return normalizeDecodedPayload(JSON.parse(new TextDecoder().decode(bytes)));
  }

  throw new Error(
    'Не найден корректный P2P-токен (ожидается строка вида RC2…). Если вы вводите 6-значный код комнаты — переключитесь на режим «Комната по коду».'
  );
}

function normalizeDecodedPayload(parsed) {
  if (parsed && parsed.v === 2 && typeof parsed.s === 'string') {
    const normalizedSdp = parsed.s.replace(/\r?\n/g, '\r\n');
    return {
      v: 2,
      name: parsed.n || 'Друг',
      sdp: {
        type: parsed.t === 'a' ? 'answer' : 'offer',
        sdp: normalizedSdp.endsWith('\r\n') ? normalizedSdp : `${normalizedSdp}\r\n`,
      },
    };
  }
  return parsed;
}

export function waitForIceGatheringComplete(pc, timeoutMs = 1800) {
  if (pc.iceGatheringState === 'complete') {
    return Promise.resolve();
  }
  return new Promise((resolve) => {
    let settled = false;
    const finish = () => {
      if (settled) return;
      settled = true;
      pc.removeEventListener('icegatheringstatechange', onState);
      clearTimeout(timer);
      resolve();
    };
    const onState = () => {
      if (pc.iceGatheringState === 'complete') {
        finish();
      }
    };
    const timer = setTimeout(finish, timeoutMs);
    pc.addEventListener('icegatheringstatechange', onState);
  });
}
