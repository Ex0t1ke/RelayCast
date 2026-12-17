export const CODE_ALPHABET = 'ABCDEFGHJKLMNPQRSTUVWXYZ23456789';
export const DEFAULT_DIRECT_PORT = 38420;

const ALPHABET_MAP = new Map(Array.from(CODE_ALPHABET, (ch, i) => [ch, i]));

export function normalizeRoomCode(raw) {
  return String(raw || '')
    .replace(/[^a-zA-Z0-9]/g, '')
    .toUpperCase();
}

export function formatRoomCode(norm) {
  const clean = normalizeRoomCode(norm);
  if (clean.length === 8) {
    return `${clean.slice(0, 4)}-${clean.slice(4)}`;
  }
  return clean;
}

function crc8(bytes) {
  let crc = 0x5a;
  for (const b of bytes) {
    crc ^= b;
    for (let i = 0; i < 8; i += 1) {
      crc = (crc & 0x80) !== 0 ? ((crc << 1) ^ 0x07) & 0xff : (crc << 1) & 0xff;
    }
  }
  return crc;
}

function base32Decode(encoded) {
  const out = [];
  let acc = 0;
  let bits = 0;
  for (const rawCh of String(encoded || '')) {
    if (rawCh === '-' || /\s/.test(rawCh)) continue;
    let upper = rawCh.toUpperCase();
    if (upper === '0') upper = 'O';
    if (upper === '1') upper = 'I';
    const val = ALPHABET_MAP.get(upper);
    if (val === undefined) {
      throw new Error('Недопустимый символ в IP-коде.');
    }
    acc = (acc << 5) | val;
    bits += 5;
    if (bits >= 8) {
      bits -= 8;
      out.push((acc >> bits) & 0xff);
    }
  }
  return new Uint8Array(out);
}

export function decodeDirectIpCode(input) {
  const trimmed = String(input || '').trim();
  const upper = trimmed.toUpperCase();
  if (!upper.startsWith('IP-')) {
    throw new Error('IP-код должен начинаться с IP-');
  }
  const body = trimmed.slice(3);
  const bytes = base32Decode(body);
  if (bytes.length !== 9) {
    throw new Error('Неверная длина IP-кода.');
  }
  if (crc8(bytes.subarray(0, 8)) !== bytes[8]) {
    throw new Error('IP-код повреждён или введён с опечаткой.');
  }
  const ip = `${bytes[0]}.${bytes[1]}.${bytes[2]}.${bytes[3]}`;
  const port = (bytes[4] << 8) | bytes[5];
  const pin = (bytes[6] << 8) | bytes[7];
  if (port <= 0) {
    throw new Error('Некорректный порт в IP-коде.');
  }
  return {
    ip,
    port,
    pin: String(pin).padStart(4, '0'),
  };
}

export function isValidIpv4(host) {
  const parts = String(host || '').split('.');
  if (parts.length !== 4) return false;
  return parts.every((p) => {
    if (!/^\d{1,3}$/.test(p)) return false;
    const n = Number(p);
    return n >= 0 && n <= 255;
  });
}

export function isValidIpv6(host) {
  const clean = String(host || '').replace(/^\[|\]$/g, '');
  if (!clean.includes(':')) return false;
  try {
    const u = new URL(`http://[${clean}]/`);
    return Boolean(u.hostname);
  } catch {
    return false;
  }
}

function parsePort(str) {
  if (!/^\d{1,5}$/.test(str)) return 0;
  const n = Number(str);
  return n >= 1 && n <= 65535 ? n : 0;
}

/**
 * Mirrors Rust `classify_connect_target` in `crates/relaycast-core/src/code.rs`.
 */
export function detectConnectTarget(raw) {
  const trimmed = String(raw || '').trim();
  if (!trimmed) {
    return {
      kind: 'empty',
      badge: 'Auto',
      label: 'Вставьте код комнаты (XXXX-XXXX) или IP:Порт друга',
      normalized: '',
      valid: false,
    };
  }

  const upper = trimmed.toUpperCase();

  if (upper.startsWith('RC2') || upper.startsWith('RC1:') || upper.startsWith('RC0:')) {
    return {
      kind: 'legacy',
      badge: 'Офлайн-код',
      label: 'Распознан офлайн-токен WebRTC — откройте блок «Ручной токен» ниже',
      normalized: trimmed,
      valid: true,
    };
  }

  if (trimmed.startsWith('ws://') || trimmed.startsWith('wss://')) {
    return {
      kind: 'ws',
      badge: 'WS-сервер',
      label: 'Прямой WebSocket-адрес сигналинга',
      normalized: trimmed,
      valid: true,
    };
  }

  if (upper.startsWith('IP-')) {
    try {
      const decoded = decodeDirectIpCode(trimmed);
      return {
        kind: 'ip-code',
        badge: 'IP-код · Direct',
        label: `Прямой IP ${decoded.ip}:${decoded.port} (PIN ${decoded.pin})`,
        normalized: trimmed.toUpperCase(),
        host: decoded.ip,
        port: decoded.port,
        pin: decoded.pin,
        valid: true,
      };
    } catch (err) {
      return {
        kind: 'ip-code',
        badge: 'IP-код',
        label: err.message,
        normalized: trimmed.toUpperCase(),
        valid: false,
        error: err.message,
      };
    }
  }

  // [IPv6]:port
  if (trimmed.startsWith('[')) {
    const lastColon = trimmed.lastIndexOf(':');
    const closeBracket = trimmed.indexOf(']');
    if (closeBracket > 0 && lastColon > closeBracket) {
      const hostClean = trimmed.slice(1, closeBracket);
      const port = parsePort(trimmed.slice(lastColon + 1));
      if (isValidIpv6(hostClean) && port > 0) {
        return {
          kind: 'ip',
          badge: 'Direct IPv6',
          label: `Прямое P2P подключение к [${hostClean}]:${port}`,
          normalized: `[${hostClean}]:${port}`,
          host: hostClean,
          port,
          valid: true,
        };
      }
    }
  }

  // IPv4:port or domain.tld:port
  const colonIdx = trimmed.lastIndexOf(':');
  if (colonIdx > 0 && trimmed.indexOf(':') === colonIdx) {
    const hostPart = trimmed.slice(0, colonIdx);
    const port = parsePort(trimmed.slice(colonIdx + 1));
    if (port > 0 && (isValidIpv4(hostPart) || hostPart.includes('.'))) {
      return {
        kind: 'ip',
        badge: 'Прямой IP',
        label: `Прямое подключение ${hostPart}:${port}`,
        normalized: `${hostPart}:${port}`,
        host: hostPart,
        port,
        valid: true,
      };
    }
  }

  if (isValidIpv4(trimmed)) {
    return {
      kind: 'ip',
      badge: 'Прямой IP',
      label: `Прямое подключение ${trimmed}:${DEFAULT_DIRECT_PORT}`,
      normalized: `${trimmed}:${DEFAULT_DIRECT_PORT}`,
      host: trimmed,
      port: DEFAULT_DIRECT_PORT,
      valid: true,
    };
  }

  if (isValidIpv6(trimmed)) {
    return {
      kind: 'ip',
      badge: 'Direct IPv6',
      label: `Прямое подключение [${trimmed}]:${DEFAULT_DIRECT_PORT}`,
      normalized: `${trimmed}`,
      host: trimmed,
      port: DEFAULT_DIRECT_PORT,
      valid: true,
    };
  }

  if (trimmed.includes('.') && !trimmed.includes(' ')) {
    return {
      kind: 'ip',
      badge: 'Прямой хост',
      label: `Прямое подключение ${trimmed}:${DEFAULT_DIRECT_PORT}`,
      normalized: `${trimmed}:${DEFAULT_DIRECT_PORT}`,
      host: trimmed,
      port: DEFAULT_DIRECT_PORT,
      valid: true,
    };
  }

  const norm = normalizeRoomCode(trimmed);
  if (norm.length >= 4 && norm.length <= 16) {
    const formatted = formatRoomCode(norm);
    return {
      kind: 'room',
      badge: 'Код комнаты · E2E',
      label: `Безсерверная комната ${formatted} (AES-256 + WebRTC P2P)`,
      normalized: formatted,
      rawNormalized: norm,
      valid: true,
    };
  }

  return {
    kind: 'room',
    badge: 'Код',
    label: 'Введите минимум 4 символа кода (напр. K7M9-XP42) или IP:Порт',
    normalized: norm,
    valid: false,
    error: 'Код комнаты должен содержать 4–16 символов.',
  };
}
