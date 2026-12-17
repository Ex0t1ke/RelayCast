import {
  DEFAULT_ICE_SERVERS,
  buildIceServers,
  preferVideoCodec,
  trimAudioCodecsForManual,
  tuneSenderParameters,
  tuneLowLatencyReceiver,
  decodeSignalToken,
  encodeSignalToken,
  waitForIceGatheringComplete,
} from './codec-sdp.js';
import { RemoteInputCapture } from './input-capture.js';
import { detectConnectTarget } from './target-detect.js';

const SETTINGS_KEY = 'relaycast_settings_v2';
const RECENT_KEY = 'relaycast_recent_v2';

const PRESETS = {
  gaming: { fps: 60, bitrateMbps: 25 },
  ultra: { fps: 120, bitrateMbps: 45 },
  text: { fps: 30, bitrateMbps: 12 },
};

const MACRO_SEQUENCES = {
  alttab: { modifiers: ['AltLeft'], key: 'Tab' },
  taskmgr: { modifiers: ['ControlLeft', 'ShiftLeft'], key: 'Escape' },
  win: { modifiers: [], key: 'MetaLeft' },
  winr: { modifiers: ['MetaLeft'], key: 'KeyR' },
  wind: { modifiers: ['MetaLeft'], key: 'KeyD' },
};

const DEFAULT_SETTINGS = {
  name: 'Игрок',
  codec: 'AUTO',
  bitrateMbps: 25,
  fps: 60,
  mouseMode: 'absolute',
  sensitivity: 1.0,
  virtualdesk: true,
  theme: 'dark',
  turnUrl: '',
  turnUser: '',
  turnPass: '',
  customWs: '',
};

function loadSettings() {
  try {
    const raw = localStorage.getItem(SETTINGS_KEY);
    if (!raw) return { ...DEFAULT_SETTINGS };
    return { ...DEFAULT_SETTINGS, ...JSON.parse(raw) };
  } catch {
    return { ...DEFAULT_SETTINGS };
  }
}

function saveSettings(next) {
  try {
    localStorage.setItem(SETTINGS_KEY, JSON.stringify(next));
  } catch {}
}

function loadRecentPeers() {
  try {
    const raw = localStorage.getItem(RECENT_KEY);
    const list = raw ? JSON.parse(raw) : [];
    return Array.isArray(list) ? list.slice(0, 8) : [];
  } catch {
    return [];
  }
}

function saveRecentPeer(entry) {
  if (!entry || !entry.target) return;
  const list = loadRecentPeers().filter((x) => x.target !== entry.target);
  list.unshift({
    target: entry.target,
    hostName: entry.hostName || 'Друг',
    badge: entry.badge || 'P2P',
    ts: Date.now(),
  });
  try {
    localStorage.setItem(RECENT_KEY, JSON.stringify(list.slice(0, 8)));
  } catch {}
  renderRecentPeers();
}

function applyTheme(theme) {
  const clean = ['dark', 'light', 'system'].includes(theme) ? theme : 'dark';
  document.documentElement.dataset.theme = clean;
}

const settings = loadSettings();
applyTheme(settings.theme);

const els = {
  shell: document.getElementById('app-shell'),
  adminBadge: document.getElementById('admin-badge'),
  adminBadgeText: document.getElementById('admin-badge-text'),
  netPill: document.getElementById('net-status-pill'),
  netText: document.getElementById('net-status-text'),
  connPill: document.getElementById('conn-pill'),
  connText: document.getElementById('conn-pill-text'),

  tabConnect: document.getElementById('tab-connect'),
  tabHost: document.getElementById('tab-host'),
  panelConnect: document.getElementById('panel-connect'),
  panelHost: document.getElementById('panel-host'),

  btnToggleSidebar: document.getElementById('btn-toggle-sidebar'),
  btnOpenHelp: document.getElementById('btn-open-help'),
  btnOpenSettings: document.getElementById('btn-open-settings'),
  displayName: document.getElementById('display-name'),

  // Guest / Connect
  connectTarget: document.getElementById('connect-target'),
  btnPasteTarget: document.getElementById('btn-paste-target'),
  targetBadge: document.getElementById('target-badge'),
  targetHint: document.getElementById('target-hint'),
  guestPasscode: document.getElementById('guest-passcode'),
  btnConnectTarget: document.getElementById('btn-connect-target'),
  btnGuestDisconnect: document.getElementById('btn-guest-disconnect'),
  guestBrowserNote: document.getElementById('guest-browser-note'),
  recentPeersList: document.getElementById('recent-peers-list'),
  btnClearRecent: document.getElementById('btn-clear-recent'),

  // Legacy Guest RC2
  manualOfferIn: document.getElementById('manual-offer-in'),
  btnManualAcceptOffer: document.getElementById('btn-manual-accept-offer'),
  manualAnswerOut: document.getElementById('manual-answer-out'),
  btnCopyManualAnswer: document.getElementById('btn-copy-manual-answer'),

  // Host
  presetButtons: Array.from(document.querySelectorAll('.preset-pill[data-preset]')),
  hostPasscode: document.getElementById('host-passcode'),
  hostCustomCode: document.getElementById('host-custom-code'),
  optAudio: document.getElementById('opt-audio'),
  btnHostToggle: document.getElementById('btn-host-toggle'),
  btnHostToggleLabel: document.getElementById('btn-host-toggle-label'),
  hostShareCard: document.getElementById('host-share-card'),
  hostRelayBadge: document.getElementById('host-relay-badge'),
  hostRoomCode: document.getElementById('host-room-code'),
  btnCopyRoomCode: document.getElementById('btn-copy-room-code'),
  hostUpnpBadge: document.getElementById('host-upnp-badge'),
  hostIpCode: document.getElementById('host-ip-code'),
  btnCopyIpCode: document.getElementById('btn-copy-ip-code'),
  hostWanAddr: document.getElementById('host-wan-addr'),
  btnCopyWanAddr: document.getElementById('btn-copy-wan-addr'),
  hostLanAddr: document.getElementById('host-lan-addr'),
  btnCopyLanAddr: document.getElementById('btn-copy-lan-addr'),
  hostDirectPin: document.getElementById('host-direct-pin'),
  btnReprobeNet: document.getElementById('btn-reprobe-net'),
  hostPeerCount: document.getElementById('host-peer-count'),
  optAllowInput: document.getElementById('opt-allow-input'),
  hostPeersList: document.getElementById('host-peers-list'),

  // Legacy Host RC2
  btnManualCreateOffer: document.getElementById('btn-manual-create-offer'),
  manualOfferOut: document.getElementById('manual-offer-out'),
  btnCopyManualOffer: document.getElementById('btn-copy-manual-offer'),
  manualAnswerIn: document.getElementById('manual-answer-in'),
  btnManualFinish: document.getElementById('btn-manual-finish'),

  // Chat
  chatLog: document.getElementById('chat-log'),
  chatHint: document.getElementById('chat-hint'),
  chatInput: document.getElementById('chat-input'),
  btnChatSend: document.getElementById('btn-chat-send'),

  // Stage & HUD
  videoStage: document.getElementById('video-stage'),
  remoteVideo: document.getElementById('remote-video'),
  laserDot: document.getElementById('laser-dot'),
  stageEmpty: document.getElementById('stage-empty'),
  btnHeroConnect: document.getElementById('btn-hero-connect'),
  btnHeroHost: document.getElementById('btn-hero-host'),
  hostStageOverlay: document.getElementById('host-stage-overlay'),
  stageHostCodeHeading: document.getElementById('stage-host-code-heading'),
  stageHostSub: document.getElementById('stage-host-sub'),
  hostStageStats: document.getElementById('host-stage-stats'),
  btnStageCopyCode: document.getElementById('btn-stage-copy-code'),
  btnToggleHostPreview: document.getElementById('btn-toggle-host-preview'),
  btnStageStopHost: document.getElementById('btn-stage-stop-host'),

  stageHud: document.getElementById('stage-hud'),
  hudPeerName: document.getElementById('hud-peer-name'),
  hudStats: document.getElementById('hud-stats'),
  btnToggleControl: document.getElementById('btn-toggle-control'),
  btnMacroMenu: document.getElementById('btn-macro-menu'),
  macroMenu: document.getElementById('macro-menu'),
  btnFullscreen: document.getElementById('btn-fullscreen'),
  btnHudHangup: document.getElementById('btn-hud-hangup'),

  toastStack: document.getElementById('toast-stack'),

  // Settings Dialog
  settingsDialog: document.getElementById('settings-dialog'),
  helpDialog: document.getElementById('help-dialog'),
  setCodec: document.getElementById('set-codec'),
  setTheme: document.getElementById('set-theme'),
  setBitrate: document.getElementById('set-bitrate'),
  setBitrateVal: document.getElementById('set-bitrate-val'),
  setFps: document.getElementById('set-fps'),
  setMouseMode: document.getElementById('set-mouse-mode'),
  setSens: document.getElementById('set-sens'),
  setSensVal: document.getElementById('set-sens-val'),
  setVirtualdesk: document.getElementById('set-virtualdesk'),
  setTurnUrl: document.getElementById('set-turn-url'),
  setTurnUser: document.getElementById('set-turn-user'),
  setTurnPass: document.getElementById('set-turn-pass'),
  setCustomWs: document.getElementById('set-custom-ws'),
  btnSaveSettings: document.getElementById('btn-save-settings'),
};

const state = {
  nativeApp: false,
  isAdmin: false,
  directPort: 38420,
  localToken: new URLSearchParams(window.location.search).get('localToken') || '',
  baseIceServers: [...DEFAULT_ICE_SERVERS],
  netInfo: null,

  localWs: null,
  localWsPromise: null,
  browserWs: null,

  mode: 'connect', // 'connect' | 'host'
  hostingActive: false,
  hostRoomCode: '',
  hostDirectPin: '',
  hostDirectIpCode: '',
  hostPreviewVisible: false,
  localStream: null,
  hostPeers: new Map(),
  manualHostPeerId: null,

  guestActive: false,
  guestConnectedTarget: '',
  guestPc: null,
  guestFastCh: null,
  guestControlCh: null,
  remoteHostId: 'host',
  remoteHostName: 'Друг',
  lastDcRttMs: null,

  statsTimer: 0,
  prevBytes: 0,
  prevStatsTs: 0,
  hudIdleTimer: 0,
  laserHideTimer: 0,
  lastUipiWarnAt: 0,
};

const inputCapture = new RemoteInputCapture({
  stageEl: els.videoStage,
  videoEl: els.remoteVideo,
  onFastCommand: (line) => {
    if (state.guestFastCh && state.guestFastCh.readyState === 'open') {
      state.guestFastCh.send(line);
    } else if (state.guestControlCh && state.guestControlCh.readyState === 'open') {
      state.guestControlCh.send(line);
    }
  },
  onReliableCommand: (line) => {
    if (state.guestControlCh && state.guestControlCh.readyState === 'open') {
      state.guestControlCh.send(line);
    }
  },
  onPointerLockChange: (locked) => {
    updateControlButtonLabel(locked);
  },
});
inputCapture.setSensitivity(settings.sensitivity);

// Utility UI helpers
function showToast(message, tone = 'info', durationMs = 3600) {
  const el = document.createElement('div');
  el.className = `toast toast--${tone}`;
  el.textContent = message;
  els.toastStack.appendChild(el);
  setTimeout(() => el.remove(), durationMs);
}

function setConnPill(text, variant = 'idle') {
  els.connText.textContent = text;
  els.connPill.className = `status-chip status-chip--${variant}`;
}

function appendChat(author, text, isSystem = false) {
  const row = document.createElement('div');
  row.className = 'chat-msg';
  if (isSystem) {
    const span = document.createElement('span');
    span.className = 'muted';
    span.textContent = text;
    row.appendChild(span);
  } else {
    const strong = document.createElement('span');
    strong.className = 'chat-msg-author';
    strong.textContent = `${author}:`;
    const body = document.createElement('span');
    body.textContent = text;
    row.append(strong, body);
  }
  els.chatLog.appendChild(row);
  els.chatLog.scrollTop = els.chatLog.scrollHeight;
}

async function copyText(text, btn) {
  if (!text || text === '—' || text === '----') return;
  try {
    await navigator.clipboard.writeText(text);
    if (btn) {
      const prev = btn.textContent;
      btn.textContent = 'Скопировано';
      setTimeout(() => {
        btn.textContent = prev;
      }, 1300);
    }
  } catch {
    showToast('Не удалось скопировать в буфер обмена', 'warn');
  }
}

function getDisplayName() {
  const v = (els.displayName.value || settings.name || 'Игрок').trim();
  return v.slice(0, 24) || 'Игрок';
}

function getActiveIceServers() {
  return buildIceServers(state.baseIceServers, settings);
}

function updateControlButtonLabel(locked = inputCapture.isLocked) {
  if (locked) {
    els.btnToggleControl.textContent = 'Отпустить мышь (Esc)';
    els.btnToggleControl.classList.remove('btn-primary');
    els.btnToggleControl.classList.add('btn-secondary');
  } else {
    els.btnToggleControl.textContent = 'Управление ПК';
    els.btnToggleControl.classList.add('btn-primary');
    els.btnToggleControl.classList.remove('btn-secondary');
  }
}

function switchTab(mode) {
  state.mode = mode === 'host' ? 'host' : 'connect';
  const isHost = state.mode === 'host';
  els.tabConnect.classList.toggle('is-active', !isHost);
  els.tabConnect.setAttribute('aria-selected', String(!isHost));
  els.tabHost.classList.toggle('is-active', isHost);
  els.tabHost.setAttribute('aria-selected', String(isHost));
  els.panelConnect.classList.toggle('hidden', isHost);
  els.panelHost.classList.toggle('hidden', !isHost);
}

function toggleSidebar(force) {
  const next = typeof force === 'boolean' ? force : !els.shell.classList.contains('is-sidebar-collapsed');
  els.shell.classList.toggle('is-sidebar-collapsed', next);
  els.btnToggleSidebar.setAttribute('aria-expanded', String(!next));
}

function updateStageView() {
  const hasGuestVideo = state.guestActive && Boolean(els.remoteVideo.srcObject);
  const showHostPreview = state.hostingActive && state.hostPreviewVisible && Boolean(els.remoteVideo.srcObject);

  els.videoStage.classList.toggle('has-video', hasGuestVideo || showHostPreview);
  els.stageEmpty.classList.toggle('hidden', state.guestActive || state.hostingActive);
  els.hostStageOverlay.classList.toggle('hidden', !state.hostingActive || showHostPreview);
  els.stageHud.classList.toggle('hidden', !state.guestActive);

  if (state.hostingActive && showHostPreview && state.localStream) {
    els.remoteVideo.srcObject = state.localStream;
    els.remoteVideo.muted = true;
  }
}

function refreshTargetDetection() {
  const parsed = detectConnectTarget(els.connectTarget.value);
  els.targetBadge.textContent = parsed.badge;
  els.targetHint.textContent = parsed.label;
  els.targetBadge.className = 'detect-badge';
  if (parsed.kind === 'empty') return;
  if (!parsed.valid) {
    els.targetBadge.classList.add('detect-badge--warn');
  } else if (parsed.kind === 'ip' || parsed.kind === 'ip-code') {
    els.targetBadge.classList.add('detect-badge--ok');
  } else {
    els.targetBadge.classList.add('detect-badge--accent');
  }
}

function renderRecentPeers() {
  const list = loadRecentPeers();
  els.btnClearRecent.classList.toggle('hidden', list.length === 0);
  els.recentPeersList.textContent = '';

  if (list.length === 0) {
    const p = document.createElement('p');
    p.className = 'empty-inline';
    p.textContent = 'Здесь появятся ваши недавние подключения для входа в 1 клик.';
    els.recentPeersList.appendChild(p);
    return;
  }

  for (const item of list) {
    const row = document.createElement('div');
    row.className = 'peer-item';

    const info = document.createElement('div');
    info.className = 'peer-item-info';
    const title = document.createElement('span');
    title.className = 'peer-item-title';
    title.textContent = item.hostName;
    const sub = document.createElement('span');
    sub.className = 'peer-item-sub';
    sub.textContent = `${item.target} · ${item.badge}`;
    info.append(title, sub);

    const btn = document.createElement('button');
    btn.className = 'btn btn-secondary btn-sm';
    btn.type = 'button';
    btn.textContent = 'Войти';
    btn.addEventListener('click', () => {
      switchTab('connect');
      els.connectTarget.value = item.target;
      refreshTargetDetection();
      startGuestConnect();
    });

    row.append(info, btn);
    els.recentPeersList.appendChild(row);
  }
}

function renderNetInfo(net) {
  if (!net) return;
  state.netInfo = net;

  const port = net.upnpMappedPort || state.directPort;
  if (net.upnpMappedPort && net.publicIp) {
    els.netText.textContent = `UPnP :${port}`;
    els.netPill.className = 'status-chip status-chip--ok';
  } else if (net.localIp) {
    els.netText.textContent = `LAN ${net.localIp}`;
    els.netPill.className = 'status-chip status-chip--live';
  } else {
    els.netText.textContent = 'E2E Relay';
    els.netPill.className = 'status-chip status-chip--muted';
  }

  els.hostUpnpBadge.textContent = net.upnpStatus || 'Проверено';
  els.hostUpnpBadge.className = 'detect-badge';
  if (net.upnpMappedPort) {
    els.hostUpnpBadge.classList.add('detect-badge--ok');
  }

  els.hostWanAddr.textContent = net.publicIp ? `${net.publicIp}:${port}` : 'Не определён';
  els.hostLanAddr.textContent = net.localIp ? `${net.localIp}:${state.directPort}` : '—';
}

function renderHostPeers() {
  els.hostPeerCount.textContent = String(state.hostPeers.size);
  els.hostStageStats.textContent =
    state.hostPeers.size > 0
      ? `Подключено друзей: ${state.hostPeers.size} · WebRTC P2P`
      : 'Ожидание подключения друзей…';

  els.hostPeersList.textContent = '';
  if (state.hostPeers.size === 0) {
    const p = document.createElement('p');
    p.className = 'empty-inline';
    p.textContent = 'Отправьте код или IP другу — он появится здесь.';
    els.hostPeersList.appendChild(p);
    return;
  }

  for (const peer of state.hostPeers.values()) {
    const row = document.createElement('div');
    row.className = 'peer-item';

    const info = document.createElement('div');
    info.className = 'peer-item-info';
    const title = document.createElement('span');
    title.className = 'peer-item-title';
    title.textContent = peer.name;
    const sub = document.createElement('span');
    sub.className = 'peer-item-sub';
    sub.textContent = `${peer.pc.iceConnectionState} · ${peer.transportLabel || 'P2P'}`;
    info.append(title, sub);

    const actions = document.createElement('div');
    actions.className = 'peer-item-actions';

    const toggle = document.createElement('button');
    toggle.className = 'btn-ghost-sm';
    toggle.type = 'button';
    toggle.textContent = peer.allowControl ? 'Ввод: ВКЛ' : 'Ввод: ВЫКЛ';
    toggle.addEventListener('click', () => {
      peer.allowControl = !peer.allowControl;
      sendControlStatusToPeer(peer);
      renderHostPeers();
    });

    const kick = document.createElement('button');
    kick.className = 'btn btn-danger btn-sm';
    kick.type = 'button';
    kick.textContent = 'Кик';
    kick.addEventListener('click', () => {
      sendAppCommand({ type: 'kick-peer', peerId: peer.id });
      closeHostPeer(peer.id);
    });

    actions.append(toggle, kick);
    row.append(info, actions);
    els.hostPeersList.appendChild(row);
  }
}

// Signaling Bridge (/local-ws in desktop app, or /ws in standalone browser)
function connectLocalWs() {
  if (!state.nativeApp || !state.localToken) return Promise.resolve();
  if (state.localWs && state.localWs.readyState === WebSocket.OPEN) {
    return Promise.resolve();
  }
  if (state.localWsPromise) return state.localWsPromise;

  state.localWsPromise = new Promise((resolve, reject) => {
    const proto = window.location.protocol === 'https:' ? 'wss:' : 'ws:';
    const url = `${proto}//${window.location.host}/local-ws?token=${encodeURIComponent(state.localToken)}`;
    const ws = new WebSocket(url);

    ws.addEventListener('open', () => {
      state.localWs = ws;
      state.localWsPromise = null;
      ws.send(`cfg|virtualdesk|${settings.virtualdesk ? '1' : '0'}`);
      resolve();
    });

    ws.addEventListener('message', (e) => {
      try {
        handleBackendEvent(JSON.parse(String(e.data || '')));
      } catch {}
    });

    ws.addEventListener('close', () => {
      state.localWs = null;
      state.localWsPromise = null;
      setTimeout(() => connectLocalWs().catch(() => {}), 1500);
    });

    ws.addEventListener('error', () => {
      state.localWsPromise = null;
      reject(new Error('Не удалось связаться с локальным движком RelayCast'));
    });
  });

  return state.localWsPromise;
}

function sendAppCommand(payload) {
  const json = JSON.stringify(payload);
  if (state.nativeApp) {
    if (state.localWs && state.localWs.readyState === WebSocket.OPEN) {
      state.localWs.send(json);
    }
  } else if (state.browserWs && state.browserWs.readyState === WebSocket.OPEN) {
    state.browserWs.send(json);
  }
}

function sendRawInputToNative(line) {
  if (state.nativeApp && state.localWs && state.localWs.readyState === WebSocket.OPEN) {
    state.localWs.send(line);
  }
}

async function handleBackendEvent(msg) {
  switch (msg.type) {
    case 'app-hello': {
      state.isAdmin = Boolean(msg.isAdmin);
      state.directPort = msg.directPort || state.directPort;
      els.adminBadgeText.textContent = state.isAdmin ? 'UAC Admin' : 'Без Admin';
      els.adminBadge.className = `status-chip ${state.isAdmin ? 'status-chip--ok' : 'status-chip--warn'}`;
      if (msg.net) renderNetInfo(msg.net);
      break;
    }
    case 'net-info': {
      if (msg.net) renderNetInfo(msg.net);
      break;
    }
    case 'relay-status': {
      const count = msg.relaysConnected || 0;
      els.hostRelayBadge.textContent = count > 0 ? `${msg.label || 'E2E Relay'} (${count})` : 'Подключение к релеям…';
      els.hostRelayBadge.className = `detect-badge ${count > 0 ? 'detect-badge--ok' : 'detect-badge--warn'}`;
      break;
    }
    case 'host-ready': {
      state.hostingActive = true;
      state.hostRoomCode = msg.roomCode || '';
      state.hostDirectPin = msg.directPin || '';
      state.hostDirectIpCode = msg.directIpCode || '';
      els.btnHostToggleLabel.textContent = 'Остановить трансляцию';
      els.btnHostToggle.classList.remove('btn-primary');
      els.btnHostToggle.classList.add('btn-danger');
      els.hostShareCard.classList.remove('hidden');

      els.hostRoomCode.textContent = state.hostRoomCode || '----';
      els.stageHostCodeHeading.textContent = state.hostRoomCode || '----';
      els.hostIpCode.textContent = state.hostDirectIpCode || 'IP будет готов после определения WAN/LAN';
      els.hostDirectPin.textContent = msg.hasPasscode ? 'Задан ваш пароль' : `${state.hostDirectPin} (PIN не требуется)`;
      if (msg.net) renderNetInfo(msg.net);

      setConnPill(`Раздача · ${state.hostRoomCode}`, 'ok');
      updateStageView();
      appendChat(null, `Трансляция запущена. Код комнаты: ${state.hostRoomCode}`, true);
      break;
    }
    case 'room-joined': {
      state.guestActive = true;
      state.remoteHostId = msg.hostId || 'host';
      state.remoteHostName = msg.hostName || 'Друг';
      els.btnConnectTarget.classList.add('hidden');
      els.btnGuestDisconnect.classList.remove('hidden');
      els.hudPeerName.textContent = state.remoteHostName;
      setConnPill(`Подключено к ${state.remoteHostName}`, 'live');

      const parsed = detectConnectTarget(state.guestConnectedTarget || els.connectTarget.value);
      saveRecentPeer({
        target: state.guestConnectedTarget || els.connectTarget.value.trim(),
        hostName: state.remoteHostName,
        badge: parsed.badge,
      });

      createGuestPeerConnection(false, state.remoteHostId);
      updateStageView();
      appendChat(null, `Вы вошли в сессию к ${state.remoteHostName} (${msg.transport || 'P2P'}).`, true);
      break;
    }
    case 'peer-joined': {
      if (!state.hostingActive) return;
      await startHostConnectionToPeer(msg.peerId, msg.name, msg.transport);
      break;
    }
    case 'peer-left': {
      closeHostPeer(msg.peerId);
      break;
    }
    case 'host-left': {
      showToast('Хост завершил трансляцию', 'info');
      stopGuestSession(false);
      break;
    }
    case 'signal': {
      await onWebRtcSignal(msg.from, msg.data);
      break;
    }
    case 'warn': {
      if (msg.code === 'uipi') {
        const now = Date.now();
        if (now - state.lastUipiWarnAt > 8000) {
          state.lastUipiWarnAt = now;
          showToast('Windows заблокировала ввод в окне с повышенными правами (запустите с UAC Admin)', 'warn', 5000);
        }
      }
      break;
    }
    case 'error': {
      showToast(msg.message || 'Ошибка подключения', 'error', 5000);
      setConnPill('Ошибка', 'warn');
      if (!state.hostingActive && !state.guestPc) {
        els.btnConnectTarget.classList.remove('hidden');
        els.btnGuestDisconnect.classList.add('hidden');
      }
      break;
    }
    default:
      break;
  }
}

// Host Media & WebRTC Peers
async function acquireHostScreenStream() {
  if (state.localStream) {
    for (const t of state.localStream.getTracks()) t.stop();
    state.localStream = null;
  }

  const fps = Number.parseInt(settings.fps, 10) || 60;
  const includeAudio = Boolean(els.optAudio.checked);

  const stream = await navigator.mediaDevices.getDisplayMedia({
    video: {
      frameRate: { ideal: fps, max: fps },
      cursor: 'always',
    },
    audio: includeAudio
      ? {
          echoCancellation: false,
          noiseSuppression: false,
          autoGainControl: false,
        }
      : false,
    selfBrowserSurface: 'exclude',
  });

  state.localStream = stream;
  const [videoTrack] = stream.getVideoTracks();
  if (videoTrack) {
    if ('contentHint' in videoTrack) {
      videoTrack.contentHint = fps >= 60 ? 'motion' : 'detail';
    }
    videoTrack.addEventListener('ended', () => {
      if (state.hostingActive) stopHostSession();
    });
  }
  return stream;
}

function sendControlStatusToPeer(peer) {
  if (!peer.controlCh || peer.controlCh.readyState !== 'open') return;
  peer.controlCh.send(
    JSON.stringify({
      type: 'agent-status',
      connected: state.nativeApp,
      isAdmin: state.isAdmin,
      allowControl: peer.allowControl && els.optAllowInput.checked,
    })
  );
}

function handleIncomingHostInput(peer, line) {
  if (!line) return;
  if (line.startsWith('m|')) {
    const [, sx, sy] = line.split('|');
    const nx = Number.parseFloat(sx);
    const ny = Number.parseFloat(sy);
    if (Number.isFinite(nx) && Number.isFinite(ny)) {
      showHostLaser(nx, ny);
    }
  }
  const allowed = peer.allowControl && els.optAllowInput.checked;
  if (!allowed) return;
  sendRawInputToNative(line);
}

function showHostLaser(nx, ny) {
  if (!state.hostPreviewVisible) return;
  const rect = els.remoteVideo.getBoundingClientRect();
  const stageRect = els.videoStage.getBoundingClientRect();
  if (rect.width <= 0 || rect.height <= 0) return;

  const vw = els.remoteVideo.videoWidth || rect.width;
  const vh = els.remoteVideo.videoHeight || rect.height;
  const videoRatio = vw / vh;
  const boxRatio = rect.width / rect.height;

  let renderW = rect.width;
  let renderH = rect.height;
  let offsetX = 0;
  let offsetY = 0;
  if (boxRatio > videoRatio) {
    renderW = rect.height * videoRatio;
    offsetX = (rect.width - renderW) / 2;
  } else {
    renderH = rect.width / videoRatio;
    offsetY = (rect.height - renderH) / 2;
  }

  const x = rect.left - stageRect.left + offsetX + nx * renderW;
  const y = rect.top - stageRect.top + offsetY + ny * renderH;
  els.laserDot.style.left = `${x}px`;
  els.laserDot.style.top = `${y}px`;
  els.laserDot.classList.remove('hidden');

  clearTimeout(state.laserHideTimer);
  state.laserHideTimer = setTimeout(() => {
    els.laserDot.classList.add('hidden');
  }, 1500);
}

function handleHostControlMsg(peer, text) {
  if (!text.startsWith('{')) {
    handleIncomingHostInput(peer, text);
    return;
  }
  let msg;
  try {
    msg = JSON.parse(text);
  } catch {
    return;
  }

  if (msg.type === 'ping') {
    if (peer.controlCh && peer.controlCh.readyState === 'open') {
      peer.controlCh.send(JSON.stringify({ type: 'pong', ts: msg.ts }));
    }
    return;
  }

  if (msg.type === 'chat' && typeof msg.text === 'string') {
    const clean = msg.text.slice(0, 600);
    appendChat(peer.name, clean, false);
    for (const [id, other] of state.hostPeers.entries()) {
      if (id !== peer.id && other.controlCh && other.controlCh.readyState === 'open') {
        other.controlCh.send(JSON.stringify({ type: 'chat', author: peer.name, text: clean }));
      }
    }
    return;
  }

  if (msg.type === 'clipboard' && typeof msg.text === 'string') {
    navigator.clipboard.writeText(msg.text.slice(0, 4000)).catch(() => {});
    appendChat(null, `${peer.name} передал текст в ваш буфер обмена.`, true);
  }
}

function createHostPeerRecord(peerId, name, transportLabel = 'P2P', isManual = false) {
  const pc = new RTCPeerConnection({
    iceServers: getActiveIceServers(),
    iceCandidatePoolSize: 2,
  });

  const peer = {
    id: peerId,
    name: name || 'Друг',
    transportLabel,
    pc,
    allowControl: els.optAllowInput.checked,
    fastCh: null,
    controlCh: null,
    isManual,
  };

  if (state.localStream) {
    for (const track of state.localStream.getTracks()) {
      const sender = pc.addTrack(track, state.localStream);
      const transceiver = pc.getTransceivers().find((t) => t.sender === sender);
      if (track.kind === 'video') {
        preferVideoCodec(transceiver, settings.codec, { strictManual: isManual });
        tuneSenderParameters(sender, {
          maxBitrateMbps: Number.parseFloat(settings.bitrateMbps) || 25,
          maxFps: Number.parseInt(settings.fps, 10) || 60,
        });
      } else if (track.kind === 'audio' && isManual) {
        trimAudioCodecsForManual(transceiver);
      }
    }
  }

  const fastCh = pc.createDataChannel('input-fast', { ordered: false, maxRetransmits: 0 });
  const controlCh = pc.createDataChannel('control', { ordered: true });
  peer.fastCh = fastCh;
  peer.controlCh = controlCh;

  fastCh.addEventListener('message', (e) => handleIncomingHostInput(peer, String(e.data || '')));
  controlCh.addEventListener('message', (e) => handleHostControlMsg(peer, String(e.data || '')));
  controlCh.addEventListener('open', () => {
    sendControlStatusToPeer(peer);
    renderHostPeers();
    startStatsLoop(pc);
  });

  if (!isManual) {
    pc.addEventListener('icecandidate', (e) => {
      if (e.candidate) {
        sendAppCommand({
          type: 'signal',
          to: peerId,
          data: { kind: 'candidate', candidate: e.candidate },
        });
      }
    });
  }

  pc.addEventListener('iceconnectionstatechange', () => {
    renderHostPeers();
    if (pc.iceConnectionState === 'connected' || pc.iceConnectionState === 'completed') {
      showToast(`${peer.name} подключился по P2P!`, 'ok');
    } else if (pc.iceConnectionState === 'disconnected' || pc.iceConnectionState === 'failed') {
      sendRawInputToNative('x');
    }
  });

  state.hostPeers.set(peerId, peer);
  renderHostPeers();
  return peer;
}

async function startHostConnectionToPeer(peerId, peerName, transportLabel) {
  closeHostPeer(peerId);
  const peer = createHostPeerRecord(peerId, peerName, transportLabel || 'P2P', false);
  const offer = await peer.pc.createOffer();
  await peer.pc.setLocalDescription(offer);
  sendAppCommand({
    type: 'signal',
    to: peerId,
    data: { kind: 'sdp', sdp: peer.pc.localDescription },
  });
}

function closeHostPeer(peerId) {
  const peer = state.hostPeers.get(peerId);
  if (!peer) return;
  try {
    peer.pc.close();
  } catch {}
  state.hostPeers.delete(peerId);
  sendRawInputToNative('x');
  renderHostPeers();
}

function stopHostSession() {
  state.hostingActive = false;
  state.hostPreviewVisible = false;
  state.hostRoomCode = '';
  sendAppCommand({ type: 'host-stop' });

  for (const id of Array.from(state.hostPeers.keys())) {
    closeHostPeer(id);
  }
  if (state.localStream) {
    for (const t of state.localStream.getTracks()) t.stop();
    state.localStream = null;
  }
  els.remoteVideo.srcObject = null;
  els.btnHostToggleLabel.textContent = 'Выбрать экран и начать';
  els.btnHostToggle.classList.add('btn-primary');
  els.btnHostToggle.classList.remove('btn-danger');
  els.hostShareCard.classList.add('hidden');
  stopStatsLoop();
  updateStageView();
  if (!state.guestActive) setConnPill('Готов', 'idle');
}

// Guest WebRTC Peer
function createGuestPeerConnection(isManual = false, remoteHostId = 'host') {
  if (state.guestPc) {
    try {
      state.guestPc.close();
    } catch {}
  }

  state.remoteHostId = remoteHostId;
  const pc = new RTCPeerConnection({
    iceServers: getActiveIceServers(),
    iceCandidatePoolSize: 2,
  });
  state.guestPc = pc;

  pc.addEventListener('track', (e) => {
    tuneLowLatencyReceiver(e.receiver);
    if (e.streams && e.streams[0]) {
      els.remoteVideo.srcObject = e.streams[0];
    } else {
      if (!els.remoteVideo.srcObject) {
        els.remoteVideo.srcObject = new MediaStream();
      }
      els.remoteVideo.srcObject.addTrack(e.track);
    }
    els.remoteVideo.muted = false;
    els.remoteVideo.play().catch(() => {});
    inputCapture.setSessionActive(true);
    updateStageView();
    resetHudIdleTimer();
  });

  pc.addEventListener('datachannel', (e) => {
    const ch = e.channel;
    if (ch.label === 'input-fast') {
      state.guestFastCh = ch;
    } else if (ch.label === 'control') {
      state.guestControlCh = ch;
      ch.addEventListener('open', () => {
        startStatsLoop(pc);
      });
      ch.addEventListener('message', (ev) => {
        const text = String(ev.data || '');
        if (!text.startsWith('{')) return;
        try {
          const msg = JSON.parse(text);
          if (msg.type === 'pong' && typeof msg.ts === 'number') {
            state.lastDcRttMs = Math.max(1, Math.round(performance.now() - msg.ts));
          } else if (msg.type === 'chat' && typeof msg.text === 'string') {
            appendChat(msg.author || state.remoteHostName, msg.text, false);
          } else if (msg.type === 'agent-status') {
            inputCapture.setEnabled(Boolean(msg.allowControl));
          }
        } catch {}
      });
    }
  });

  if (!isManual) {
    pc.addEventListener('icecandidate', (e) => {
      if (e.candidate) {
        sendAppCommand({
          type: 'signal',
          to: state.remoteHostId,
          data: { kind: 'candidate', candidate: e.candidate },
        });
      }
    });
  }

  pc.addEventListener('iceconnectionstatechange', () => {
    if (pc.iceConnectionState === 'connected' || pc.iceConnectionState === 'completed') {
      setConnPill(`P2P · ${state.remoteHostName}`, 'ok');
    } else if (pc.iceConnectionState === 'disconnected' || pc.iceConnectionState === 'failed') {
      setConnPill('Переподключение ICE…', 'warn');
    }
  });

  return pc;
}

function stopGuestSession(notifyServer = true) {
  state.guestActive = false;
  inputCapture.setSessionActive(false);

  if (notifyServer) {
    sendAppCommand({ type: 'guest-disconnect' });
  }
  if (state.browserWs) {
    try {
      state.browserWs.close();
    } catch {}
    state.browserWs = null;
  }
  if (state.guestPc) {
    try {
      state.guestPc.close();
    } catch {}
    state.guestPc = null;
  }
  state.guestFastCh = null;
  state.guestControlCh = null;

  if (!state.hostingActive) {
    els.remoteVideo.srcObject = null;
  }
  els.btnConnectTarget.classList.remove('hidden');
  els.btnGuestDisconnect.classList.add('hidden');
  stopStatsLoop();
  updateStageView();
  if (!state.hostingActive) setConnPill('Готов', 'idle');
}

async function onWebRtcSignal(fromId, data) {
  if (!data) return;
  if (state.hostingActive) {
    const peer = state.hostPeers.get(fromId);
    if (!peer) return;
    if (data.kind === 'sdp') {
      await peer.pc.setRemoteDescription(data.sdp);
    } else if (data.kind === 'candidate' && data.candidate) {
      await peer.pc.addIceCandidate(data.candidate).catch(() => {});
    }
    return;
  }

  if (state.guestPc) {
    if (data.kind === 'sdp') {
      await state.guestPc.setRemoteDescription(data.sdp);
      if (data.sdp.type === 'offer') {
        const answer = await state.guestPc.createAnswer();
        await state.guestPc.setLocalDescription(answer);
        sendAppCommand({
          type: 'signal',
          to: fromId || state.remoteHostId,
          data: { kind: 'sdp', sdp: state.guestPc.localDescription },
        });
      }
    } else if (data.kind === 'candidate' && data.candidate) {
      await state.guestPc.addIceCandidate(data.candidate).catch(() => {});
    }
  }
}

// Stats Loop (RTT, FPS, Mbps, P2P vs TURN)
function stopStatsLoop() {
  if (state.statsTimer) {
    clearInterval(state.statsTimer);
    state.statsTimer = 0;
  }
  state.prevBytes = 0;
  state.prevStatsTs = 0;
  state.lastDcRttMs = null;
  els.hudStats.textContent = '0 мс · 0 FPS · P2P';
}

function startStatsLoop(pc) {
  stopStatsLoop();
  state.statsTimer = setInterval(async () => {
    if (!pc || pc.connectionState === 'closed') {
      stopStatsLoop();
      return;
    }

    if (state.guestControlCh && state.guestControlCh.readyState === 'open') {
      state.guestControlCh.send(JSON.stringify({ type: 'ping', ts: performance.now() }));
    }

    try {
      const stats = await pc.getStats();
      let fps = null;
      let bytes = 0;
      let ts = 0;
      let rttMs = state.lastDcRttMs;
      let routeLabel = 'P2P';

      stats.forEach((r) => {
        if (r.type === 'inbound-rtp' && r.kind === 'video') {
          if (typeof r.framesPerSecond === 'number') fps = Math.round(r.framesPerSecond);
          bytes = r.bytesReceived || 0;
          ts = r.timestamp || 0;
        } else if (r.type === 'outbound-rtp' && r.kind === 'video') {
          if (typeof r.framesPerSecond === 'number') fps = Math.round(r.framesPerSecond);
          bytes = r.bytesSent || 0;
          ts = r.timestamp || 0;
        } else if (r.type === 'candidate-pair' && r.state === 'succeeded' && r.nominated) {
          if (typeof r.currentRoundTripTime === 'number') {
            rttMs = Math.round(r.currentRoundTripTime * 1000);
          }
          const cand = stats.get(r.localCandidateId);
          if (cand && cand.candidateType === 'relay') {
            routeLabel = 'TURN';
          }
        }
      });

      let mbpsText = '';
      if (ts > state.prevStatsTs && state.prevStatsTs > 0 && bytes >= state.prevBytes) {
        const dtSec = (ts - state.prevStatsTs) / 1000;
        const mbps = ((bytes - state.prevBytes) * 8) / (dtSec * 1_000_000);
        mbpsText = ` · ${mbps.toFixed(1)} Мбит/с`;
      }
      state.prevBytes = bytes;
      state.prevStatsTs = ts;

      const summary = `${rttMs !== null ? rttMs : '—'} мс · ${fps !== null ? fps : '—'} FPS${mbpsText} · ${routeLabel}`;
      els.hudStats.textContent = summary;
      if (state.hostingActive) {
        els.hostStageStats.textContent = `Друзей: ${state.hostPeers.size} · ${summary}`;
      }
    } catch {}
  }, 1000);
}

// Actions: Connect / Host
async function startGuestConnect() {
  const rawTarget = els.connectTarget.value.trim();
  const parsed = detectConnectTarget(rawTarget);
  if (!parsed.valid) {
    showToast(parsed.error || parsed.label, 'warn');
    els.connectTarget.focus();
    return;
  }

  if (parsed.kind === 'legacy') {
    document.getElementById('legacy-guest-details').open = true;
    els.manualOfferIn.value = parsed.normalized;
    showToast('Это офлайн-токен RC2 — нажмите «Создать ответный RC2» внизу', 'info');
    return;
  }

  state.guestConnectedTarget = parsed.normalized || rawTarget;
  setConnPill('Подключаемся…', 'live');

  if (state.nativeApp) {
    await connectLocalWs();
    sendAppCommand({
      type: 'guest-connect',
      target: rawTarget,
      name: getDisplayName(),
      passcode: els.guestPasscode.value,
      customSignalUrl: settings.customWs || '',
    });
    return;
  }

  // Fallback for someone opening http://host:38420 in a normal browser
  const wsUrl =
    parsed.kind === 'ws'
      ? rawTarget
      : parsed.kind === 'ip' || parsed.kind === 'ip-code'
        ? `ws://${parsed.host}:${parsed.port || state.directPort}/ws`
        : `${window.location.protocol === 'https:' ? 'wss:' : 'ws:'}//${window.location.host}/ws`;

  if (state.browserWs) {
    try {
      state.browserWs.close();
    } catch {}
  }

  const ws = new WebSocket(wsUrl);
  state.browserWs = ws;
  ws.addEventListener('open', () => {
    ws.send(
      JSON.stringify({
        type: 'join-room',
        name: getDisplayName(),
        passcode: els.guestPasscode.value || parsed.pin || '',
      })
    );
  });
  ws.addEventListener('message', (e) => {
    try {
      handleBackendEvent(JSON.parse(String(e.data || '')));
    } catch {}
  });
  ws.addEventListener('error', () => {
    showToast(`Не удалось подключиться по WebSocket: ${wsUrl}`, 'error');
    setConnPill('Ошибка', 'warn');
  });
}

async function handleHostToggleClick() {
  if (state.hostingActive) {
    stopHostSession();
    return;
  }

  if (!state.nativeApp) {
    showToast('Раздача экрана доступна в настольном приложении RelayCast.exe', 'warn');
    return;
  }

  try {
    // Capture screen FIRST synchronously within user click activation window
    await acquireHostScreenStream();
    await connectLocalWs();
    sendAppCommand({
      type: 'host-start',
      name: getDisplayName(),
      passcode: els.hostPasscode.value,
      customCode: els.hostCustomCode.value.trim(),
    });
    setConnPill('Подключаем комнату…', 'live');
  } catch (err) {
    stopHostSession();
    const msg = err && err.name === 'NotAllowedError'
      ? 'Выбор экрана отменён пользователем'
      : err?.message || 'Не удалось захватить экран';
    showToast(msg, 'warn');
  }
}

// Legacy Offline RC2 Token Flows (hidden inside <details>)
async function createManualOffer() {
  await acquireHostScreenStream();
  const id = `manual_${Date.now()}`;
  state.manualHostPeerId = id;
  state.hostingActive = true;
  const peer = createHostPeerRecord(id, 'Офлайн-друг', 'RC2 Offline', true);
  const offer = await peer.pc.createOffer();
  await peer.pc.setLocalDescription(offer);
  await waitForIceGatheringComplete(peer.pc, 3500);
  els.manualOfferOut.value = await encodeSignalToken({
    name: getDisplayName(),
    sdp: peer.pc.localDescription,
  });
  updateStageView();
  showToast('Оффер RC2 готов — отправьте его другу', 'ok');
}

async function acceptManualAnswer() {
  const token = els.manualAnswerIn.value.trim();
  const peer = state.hostPeers.get(state.manualHostPeerId);
  if (!token || !peer) return;
  const decoded = await decodeSignalToken(token);
  await peer.pc.setRemoteDescription(decoded.sdp);
  setConnPill('Офлайн P2P активен', 'ok');
}

async function acceptManualOffer() {
  const token = els.manualOfferIn.value.trim();
  if (!token) return;
  const decoded = await decodeSignalToken(token);
  const pc = createGuestPeerConnection(true, 'manual');
  await pc.setRemoteDescription(decoded.sdp);
  const answer = await pc.createAnswer();
  await pc.setLocalDescription(answer);
  await waitForIceGatheringComplete(pc, 3500);
  els.manualAnswerOut.value = await encodeSignalToken({
    name: getDisplayName(),
    sdp: pc.localDescription,
  });
  state.guestActive = true;
  updateStageView();
}

// HUD Idle Hide & Macros
function resetHudIdleTimer() {
  els.videoStage.classList.remove('is-hud-idle');
  clearTimeout(state.hudIdleTimer);
  if (state.guestActive) {
    state.hudIdleTimer = setTimeout(() => {
      if (!els.macroMenu.matches(':popover-open')) {
        els.videoStage.classList.add('is-hud-idle');
      }
    }, 2800);
  }
}

async function triggerMacro(macroId) {
  const ch = state.guestControlCh;
  if (macroId === 'release') {
    inputCapture.releaseAll();
    return;
  }
  if (macroId === 'clipboard') {
    if (!ch || ch.readyState !== 'open') return;
    try {
      const text = await navigator.clipboard.readText();
      if (text) {
        ch.send(JSON.stringify({ type: 'clipboard', text: text.slice(0, 4000) }));
        showToast('Буфер обмена отправлен другу', 'ok');
      }
    } catch {
      showToast('Браузер не разрешил чтение буфера обмена', 'warn');
    }
    return;
  }

  const spec = MACRO_SEQUENCES[macroId];
  if (!spec || !ch || ch.readyState !== 'open') return;
  for (const mod of spec.modifiers) ch.send(`k|${mod}|1`);
  ch.send(`k|${spec.key}|1`);
  setTimeout(() => {
    if (ch.readyState !== 'open') return;
    ch.send(`k|${spec.key}|0`);
    for (let i = spec.modifiers.length - 1; i >= 0; i -= 1) {
      ch.send(`k|${spec.modifiers[i]}|0`);
    }
  }, 25);
}

// Native Dialogs & Settings
function setupDialogs() {
  const dialogs = [els.settingsDialog, els.helpDialog];
  for (const dlg of dialogs) {
    dlg.addEventListener('close', () => {
      dlg.returnValue = '';
    });

    // Backdrop click fallback when closedby="any" isn't natively handled
    let downOutside = false;
    dlg.addEventListener('pointerdown', (e) => {
      downOutside = e.target === dlg;
    });
    dlg.addEventListener('pointerup', (e) => {
      if (downOutside && e.target === dlg) {
        dlg.close();
      }
      downOutside = false;
    });
  }

  document.querySelectorAll('[data-close-dialog]').forEach((btn) => {
    btn.addEventListener('click', () => {
      document.getElementById(btn.dataset.closeDialog)?.close();
    });
  });
}

function populateSettingsForm() {
  els.setCodec.value = settings.codec;
  els.setTheme.value = settings.theme;
  els.setBitrate.value = String(settings.bitrateMbps);
  els.setBitrateVal.textContent = `${settings.bitrateMbps} Мбит/с`;
  els.setFps.value = String(settings.fps);
  els.setMouseMode.value = settings.mouseMode;
  els.setSens.value = String(settings.sensitivity);
  els.setSensVal.textContent = `${Number(settings.sensitivity).toFixed(1)}x`;
  els.setVirtualdesk.checked = Boolean(settings.virtualdesk);
  els.setTurnUrl.value = settings.turnUrl || '';
  els.setTurnUser.value = settings.turnUser || '';
  els.setTurnPass.value = settings.turnPass || '';
  els.setCustomWs.value = settings.customWs || '';
}

function syncPresetHighlights() {
  for (const btn of els.presetButtons) {
    const p = PRESETS[btn.dataset.preset];
    const match =
      p &&
      Number(settings.fps) === p.fps &&
      Number(settings.bitrateMbps) === p.bitrateMbps;
    btn.classList.toggle('is-selected', Boolean(match));
  }
}

function sendChatMessage() {
  const text = els.chatInput.value.trim();
  if (!text) return;
  els.chatInput.value = '';
  const author = getDisplayName();
  appendChat(author, text, false);

  if (state.hostingActive) {
    for (const peer of state.hostPeers.values()) {
      if (peer.controlCh && peer.controlCh.readyState === 'open') {
        peer.controlCh.send(JSON.stringify({ type: 'chat', author, text }));
      }
    }
  } else if (state.guestControlCh && state.guestControlCh.readyState === 'open') {
    state.guestControlCh.send(JSON.stringify({ type: 'chat', text }));
  }
}

function bindEvents() {
  els.tabConnect.addEventListener('click', () => switchTab('connect'));
  els.tabHost.addEventListener('click', () => switchTab('host'));
  els.btnHeroConnect.addEventListener('click', () => {
    switchTab('connect');
    els.connectTarget.focus();
  });
  els.btnHeroHost.addEventListener('click', () => switchTab('host'));

  els.btnToggleSidebar.addEventListener('click', () => toggleSidebar());
  els.btnOpenHelp.addEventListener('click', () => els.helpDialog.showModal());
  els.btnOpenSettings.addEventListener('click', () => {
    populateSettingsForm();
    els.settingsDialog.showModal();
  });

  window.addEventListener('keydown', (e) => {
    if (e.altKey && e.shiftKey && e.code === 'KeyC') {
      e.preventDefault();
      toggleSidebar();
    }
  });

  els.displayName.value = settings.name;
  els.displayName.addEventListener('change', () => {
    settings.name = getDisplayName();
    saveSettings(settings);
  });

  // Connect Input
  els.connectTarget.addEventListener('input', refreshTargetDetection);
  els.connectTarget.addEventListener('keydown', (e) => {
    if (e.key === 'Enter') {
      e.preventDefault();
      startGuestConnect();
    }
  });
  els.btnPasteTarget.addEventListener('click', async () => {
    try {
      const txt = await navigator.clipboard.readText();
      if (txt) {
        els.connectTarget.value = txt.trim();
        refreshTargetDetection();
      }
    } catch {
      els.connectTarget.focus();
    }
  });
  els.btnConnectTarget.addEventListener('click', startGuestConnect);
  els.btnGuestDisconnect.addEventListener('click', () => stopGuestSession(true));
  els.btnClearRecent.addEventListener('click', () => {
    localStorage.removeItem(RECENT_KEY);
    renderRecentPeers();
  });

  // Presets & Host
  for (const btn of els.presetButtons) {
    btn.addEventListener('click', () => {
      const p = PRESETS[btn.dataset.preset];
      if (!p) return;
      settings.fps = p.fps;
      settings.bitrateMbps = p.bitrateMbps;
      saveSettings(settings);
      syncPresetHighlights();
      showToast(`Профиль: ${p.fps} FPS · ${p.bitrateMbps} Мбит/с`, 'info', 2000);
    });
  }
  els.btnHostToggle.addEventListener('click', handleHostToggleClick);
  els.btnStageStopHost.addEventListener('click', stopHostSession);
  els.btnToggleHostPreview.addEventListener('click', () => {
    state.hostPreviewVisible = !state.hostPreviewVisible;
    els.btnToggleHostPreview.textContent = state.hostPreviewVisible ? 'Скрыть превью' : 'Показать превью';
    updateStageView();
  });
  els.btnCopyRoomCode.addEventListener('click', () => copyText(state.hostRoomCode, els.btnCopyRoomCode));
  els.btnStageCopyCode.addEventListener('click', () => copyText(state.hostRoomCode, els.btnStageCopyCode));
  els.btnCopyIpCode.addEventListener('click', () => copyText(state.hostDirectIpCode, els.btnCopyIpCode));
  els.btnCopyWanAddr.addEventListener('click', () => copyText(els.hostWanAddr.textContent, els.btnCopyWanAddr));
  els.btnCopyLanAddr.addEventListener('click', () => copyText(els.hostLanAddr.textContent, els.btnCopyLanAddr));
  els.btnReprobeNet.addEventListener('click', () => sendAppCommand({ type: 'reprobe-net' }));
  els.optAllowInput.addEventListener('change', () => {
    for (const peer of state.hostPeers.values()) {
      sendControlStatusToPeer(peer);
    }
  });

  // Legacy RC2
  els.btnManualCreateOffer.addEventListener('click', () => createManualOffer().catch((e) => showToast(e.message, 'error')));
  els.btnCopyManualOffer.addEventListener('click', () => copyText(els.manualOfferOut.value, els.btnCopyManualOffer));
  els.btnManualFinish.addEventListener('click', () => acceptManualAnswer().catch((e) => showToast(e.message, 'error')));
  els.btnManualAcceptOffer.addEventListener('click', () => acceptManualOffer().catch((e) => showToast(e.message, 'error')));
  els.btnCopyManualAnswer.addEventListener('click', () => copyText(els.manualAnswerOut.value, els.btnCopyManualAnswer));

  // Stage HUD & Controls
  els.videoStage.addEventListener('pointermove', resetHudIdleTimer);
  els.btnToggleControl.addEventListener('click', () => {
    inputCapture.togglePointerLock();
  });
  els.btnFullscreen.addEventListener('click', () => {
    if (document.fullscreenElement === els.videoStage) {
      document.exitFullscreen().catch(() => {});
    } else {
      els.videoStage.requestFullscreen().catch(() => {});
    }
  });
  els.btnHudHangup.addEventListener('click', () => stopGuestSession(true));

  // Macro popover fallback only when Anchor Positioning isn't available
  if (!CSS.supports('position-area', 'block-end') && Object.hasOwn(HTMLElement.prototype, 'popover')) {
    els.macroMenu.addEventListener('beforetoggle', (e) => {
      if (e.newState !== 'open') return;
      const r = els.btnMacroMenu.getBoundingClientRect();
      els.macroMenu.style.position = 'fixed';
      els.macroMenu.style.top = `${Math.round(r.bottom + 8)}px`;
      els.macroMenu.style.left = `${Math.round(Math.max(8, Math.min(window.innerWidth - 240, r.left)))}px`;
    });
  }
  els.macroMenu.addEventListener('click', (e) => {
    const item = e.target.closest('[data-macro]');
    if (!item) return;
    triggerMacro(item.dataset.macro);
    els.macroMenu.hidePopover?.();
  });

  // IME-safe Chat
  els.chatInput.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && !e.shiftKey) {
      if (e.isComposing || e.keyCode === 229) return;
      e.preventDefault();
      sendChatMessage();
    }
  });
  els.btnChatSend.addEventListener('click', sendChatMessage);

  // Settings Controls
  els.setBitrate.addEventListener('input', () => {
    els.setBitrateVal.textContent = `${els.setBitrate.value} Мбит/с`;
  });
  els.setSens.addEventListener('input', () => {
    els.setSensVal.textContent = `${Number(els.setSens.value).toFixed(1)}x`;
  });
  els.btnSaveSettings.addEventListener('click', () => {
    settings.codec = els.setCodec.value;
    settings.theme = els.setTheme.value;
    settings.bitrateMbps = Number.parseInt(els.setBitrate.value, 10) || 25;
    settings.fps = Number.parseInt(els.setFps.value, 10) || 60;
    settings.mouseMode = els.setMouseMode.value;
    settings.sensitivity = Number.parseFloat(els.setSens.value) || 1.0;
    settings.virtualdesk = Boolean(els.setVirtualdesk.checked);
    settings.turnUrl = els.setTurnUrl.value.trim();
    settings.turnUser = els.setTurnUser.value.trim();
    settings.turnPass = els.setTurnPass.value;
    settings.customWs = els.setCustomWs.value.trim();

    saveSettings(settings);
    applyTheme(settings.theme);
    inputCapture.setSensitivity(settings.sensitivity);
    syncPresetHighlights();
    sendRawInputToNative(`cfg|virtualdesk|${settings.virtualdesk ? '1' : '0'}`);
    els.settingsDialog.close();
    showToast('Настройки сохранены', 'ok', 2000);
  });
}

async function init() {
  setupDialogs();
  bindEvents();
  syncPresetHighlights();
  renderRecentPeers();
  refreshTargetDetection();

  try {
    const res = await fetch('/api/local-info', { cache: 'no-store' });
    if (res.ok) {
      const info = await res.json();
      if (info.nativeApp) {
        state.nativeApp = true;
        state.isAdmin = Boolean(info.isAdmin);
        state.directPort = info.directPort || 38420;
        if (Array.isArray(info.iceServers) && info.iceServers.length > 0) {
          state.baseIceServers = info.iceServers;
        }
        els.adminBadgeText.textContent = state.isAdmin ? 'UAC Admin' : 'Без Admin';
        els.adminBadge.className = `status-chip ${state.isAdmin ? 'status-chip--ok' : 'status-chip--warn'}`;
        await connectLocalWs();
        return;
      }
    }
  } catch {}

  // Browser fallback when opened over HTTP on LAN/WAN host port
  state.nativeApp = false;
  els.adminBadgeText.textContent = 'Web-клиент';
  els.guestBrowserNote.classList.remove('hidden');
  els.tabHost.disabled = true;
  els.tabHost.title = 'Раздача экрана работает в настольном приложении RelayCast.exe';
  els.netText.textContent = 'Web P2P';
  try {
    const cfgRes = await fetch('/api/config', { cache: 'no-store' });
    if (cfgRes.ok) {
      const cfg = await cfgRes.json();
      if (Array.isArray(cfg.iceServers)) {
        state.baseIceServers = cfg.iceServers;
      }
    }
  } catch {}
}

init();
