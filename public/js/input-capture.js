/**
 * Guest-side mouse, pointer-lock, wheel, and physical keyboard capture.
 */
export class RemoteInputCapture {
  constructor({ stageEl, videoEl, onFastCommand, onReliableCommand, onPointerLockChange }) {
    this.stageEl = stageEl;
    this.videoEl = videoEl;
    this.onFastCommand = onFastCommand;
    this.onReliableCommand = onReliableCommand;
    this.onPointerLockChange = onPointerLockChange || (() => {});

    this.enabled = true;
    this.activeSession = false;
    this.isLocked = false;
    this.sensitivity = 1.0;
    this.pressedKeys = new Set();
    this.pressedButtons = new Set();

    if (!this.stageEl.hasAttribute('tabindex')) {
      this.stageEl.tabIndex = 0;
    }

    this._pendingAbs = null;
    this._pendingRelX = 0;
    this._pendingRelY = 0;
    this._rafId = 0;

    this._bindEvents();
  }

  setSessionActive(active) {
    this.activeSession = active;
    this._updateStageClass();
    if (!active) {
      this.releaseAll();
      if (document.pointerLockElement === this.stageEl) {
        document.exitPointerLock();
      }
    }
  }

  setEnabled(enabled) {
    this.enabled = Boolean(enabled);
    this._updateStageClass();
    if (!this.enabled) {
      this.releaseAll();
      if (document.pointerLockElement === this.stageEl) {
        document.exitPointerLock();
      }
    }
  }

  setSensitivity(value) {
    const parsed = Number(value);
    if (Number.isFinite(parsed) && parsed > 0) {
      this.sensitivity = Math.max(0.2, Math.min(3.0, parsed));
    }
  }

  async togglePointerLock() {
    if (!this.activeSession || !this.enabled) return;
    if (document.pointerLockElement === this.stageEl) {
      document.exitPointerLock();
      return;
    }
    try {
      await this.stageEl.requestPointerLock({ unadjustedMovement: true });
    } catch {
      try {
        this.stageEl.requestPointerLock();
      } catch {
        // Ignore if browser blocks pointer lock.
      }
    }
  }

  async lockKeyboardIfFullscreen() {
    if (!this.activeSession || !this.enabled) return;
    if (document.fullscreenElement !== this.stageEl) return;
    if (navigator.keyboard && typeof navigator.keyboard.lock === 'function') {
      try {
        await navigator.keyboard.lock([
          'Escape',
          'Tab',
          'AltLeft',
          'AltRight',
          'MetaLeft',
          'MetaRight',
        ]);
      } catch {
        // Browser may decline keyboard lock outside fullscreen.
      }
    }
  }

  unlockKeyboard() {
    if (navigator.keyboard && typeof navigator.keyboard.unlock === 'function') {
      try {
        navigator.keyboard.unlock();
      } catch {}
    }
  }

  releaseAll() {
    if (this.pressedKeys.size === 0 && this.pressedButtons.size === 0) return;
    this.pressedKeys.clear();
    this.pressedButtons.clear();
    this._pendingAbs = null;
    this._pendingRelX = 0;
    this._pendingRelY = 0;
    this.onReliableCommand('x');
  }

  _updateStageClass() {
    const active = this.activeSession && this.enabled;
    this.stageEl.classList.toggle('is-controlling', active);
  }

  _isInputFocused() {
    const active = document.activeElement;
    if (!active) return false;
    if (active.closest('dialog[open]')) return true;
    const tag = active.tagName;
    return tag === 'INPUT' || tag === 'TEXTAREA' || tag === 'SELECT' || active.isContentEditable;
  }

  _computeNormalizedCoords(clientX, clientY) {
    const rect = this.videoEl.getBoundingClientRect();
    if (rect.width <= 0 || rect.height <= 0) return null;

    const vw = this.videoEl.videoWidth || rect.width;
    const vh = this.videoEl.videoHeight || rect.height;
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

    const nx = (clientX - rect.left - offsetX) / renderW;
    const ny = (clientY - rect.top - offsetY) / renderH;
    if (nx < 0 || nx > 1 || ny < 0 || ny > 1) return null;

    return {
      nx: Math.max(0, Math.min(1, nx)),
      ny: Math.max(0, Math.min(1, ny)),
    };
  }

  _scheduleMoveFlush() {
    if (this._rafId) return;
    this._rafId = requestAnimationFrame(() => {
      this._rafId = 0;
      if (!this.activeSession || !this.enabled) return;

      if (this.isLocked && (this._pendingRelX !== 0 || this._pendingRelY !== 0)) {
        const dx = (this._pendingRelX * this.sensitivity).toFixed(3);
        const dy = (this._pendingRelY * this.sensitivity).toFixed(3);
        this._pendingRelX = 0;
        this._pendingRelY = 0;
        this.onFastCommand(`r|${dx}|${dy}`);
        return;
      }

      if (this._pendingAbs) {
        const { nx, ny } = this._pendingAbs;
        this._pendingAbs = null;
        this.onFastCommand(`m|${nx.toFixed(5)}|${ny.toFixed(5)}`);
      }
    });
  }

  _bindEvents() {
    this.stageEl.addEventListener('contextmenu', (e) => {
      if (this.activeSession && this.enabled) {
        e.preventDefault();
      }
    });

    this.stageEl.addEventListener('pointerdown', (e) => {
      if (!this.activeSession || !this.enabled) return;
      if (e.target.closest('.stage-hud, .macro-menu, .host-stage-overlay, .stage-empty')) return;
      this.stageEl.focus({ preventScroll: true });

      if (!this.isLocked) {
        const coords = this._computeNormalizedCoords(e.clientX, e.clientY);
        if (!coords) return;
        this.onFastCommand(`m|${coords.nx.toFixed(5)}|${coords.ny.toFixed(5)}`);
      }

      this.pressedButtons.add(e.button);
      this.onReliableCommand(`b|${e.button}|1`);
    });

    window.addEventListener('pointerup', (e) => {
      if (!this.pressedButtons.has(e.button)) return;
      this.pressedButtons.delete(e.button);
      if (this.activeSession && this.enabled) {
        this.onReliableCommand(`b|${e.button}|0`);
      }
    });

    this.stageEl.addEventListener('pointermove', (e) => {
      if (!this.activeSession || !this.enabled) return;
      if (this.isLocked) {
        this._pendingRelX += e.movementX || 0;
        this._pendingRelY += e.movementY || 0;
        this._scheduleMoveFlush();
        return;
      }

      if (e.target.closest('.stage-hud, .macro-menu, .host-stage-overlay, .stage-empty')) return;
      const coords = this._computeNormalizedCoords(e.clientX, e.clientY);
      if (!coords) return;
      this._pendingAbs = coords;
      this._scheduleMoveFlush();
    });

    this.stageEl.addEventListener(
      'wheel',
      (e) => {
        if (!this.activeSession || !this.enabled) return;
        if (e.target.closest('.stage-hud, .macro-menu, .host-stage-overlay, .stage-empty')) return;
        e.preventDefault();

        const mult = e.deltaMode === 1 ? 32 : e.deltaMode === 2 ? 240 : 1;
        const dx = Math.round(e.deltaX * mult);
        const dy = Math.round(e.deltaY * mult);
        if (dx !== 0 || dy !== 0) {
          this.onReliableCommand(`w|${dx}|${dy}`);
        }
      },
      { passive: false }
    );

    window.addEventListener('keydown', (e) => {
      if (!this.activeSession || !this.enabled) return;
      if (this._isInputFocused()) return;
      if (!this.isLocked && document.activeElement !== this.stageEl) return;

      // Keep F11 or Ctrl+Shift+M / Ctrl+Shift+L local so user can always control fullscreen/pointer lock.
      if (
        e.code === 'F11' ||
        (e.ctrlKey && e.shiftKey && (e.code === 'KeyM' || e.code === 'KeyL'))
      ) {
        if (e.ctrlKey && e.shiftKey && (e.code === 'KeyM' || e.code === 'KeyL')) {
          e.preventDefault();
          this.togglePointerLock();
        }
        return;
      }

      e.preventDefault();
      if (e.repeat) return;
      this.pressedKeys.add(e.code);
      this.onReliableCommand(`k|${e.code}|1`);
    });

    window.addEventListener('keyup', (e) => {
      if (!this.pressedKeys.has(e.code)) return;
      this.pressedKeys.delete(e.code);
      e.preventDefault();
      if (this.activeSession && this.enabled) {
        this.onReliableCommand(`k|${e.code}|0`);
      }
    });

    document.addEventListener('pointerlockchange', () => {
      this.isLocked = document.pointerLockElement === this.stageEl;
      this.onPointerLockChange(this.isLocked);
      if (!this.isLocked) {
        this.releaseAll();
      }
    });

    document.addEventListener('fullscreenchange', () => {
      if (document.fullscreenElement === this.stageEl) {
        this.lockKeyboardIfFullscreen();
      } else {
        this.unlockKeyboard();
      }
    });

    window.addEventListener('blur', () => {
      this.releaseAll();
    });
  }
}
