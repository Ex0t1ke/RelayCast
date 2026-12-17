use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

#[cfg(target_os = "windows")]
use windows::Win32::Foundation::{CloseHandle, GetLastError, HANDLE};
#[cfg(target_os = "windows")]
use windows::Win32::Security::{
    GetTokenInformation, TokenElevation, TOKEN_ELEVATION, TOKEN_QUERY,
};
#[cfg(target_os = "windows")]
use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
#[cfg(target_os = "windows")]
use windows::Win32::UI::HiDpi::{
    SetProcessDpiAwarenessContext, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::Input::KeyboardAndMouse::{
    MapVirtualKeyW, SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, INPUT_MOUSE, KEYBDINPUT,
    KEYBD_EVENT_FLAGS, KEYEVENTF_EXTENDEDKEY, KEYEVENTF_KEYUP, MAPVK_VK_TO_VSC, MOUSEINPUT,
    MOUSEEVENTF_ABSOLUTE, MOUSEEVENTF_HWHEEL, MOUSEEVENTF_LEFTDOWN, MOUSEEVENTF_LEFTUP,
    MOUSEEVENTF_MIDDLEDOWN, MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MOVE, MOUSEEVENTF_RIGHTDOWN,
    MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_VIRTUALDESK, MOUSEEVENTF_WHEEL, MOUSEEVENTF_XDOWN,
    MOUSEEVENTF_XUP, MOUSE_EVENT_FLAGS, VIRTUAL_KEY,
};
#[cfg(target_os = "windows")]
use windows::Win32::UI::WindowsAndMessaging::SetProcessDPIAware;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyBinding {
    pub vk: u16,
    pub extended: bool,
}

fn build_key_map() -> HashMap<&'static str, KeyBinding> {
    let mut m = HashMap::with_capacity(128);

    // Letters A-Z
    const LETTERS: [(&str, u16); 26] = [
        ("KeyA", 0x41), ("KeyB", 0x42), ("KeyC", 0x43), ("KeyD", 0x44),
        ("KeyE", 0x45), ("KeyF", 0x46), ("KeyG", 0x47), ("KeyH", 0x48),
        ("KeyI", 0x49), ("KeyJ", 0x4A), ("KeyK", 0x4B), ("KeyL", 0x4C),
        ("KeyM", 0x4D), ("KeyN", 0x4E), ("KeyO", 0x4F), ("KeyP", 0x50),
        ("KeyQ", 0x51), ("KeyR", 0x52), ("KeyS", 0x53), ("KeyT", 0x54),
        ("KeyU", 0x55), ("KeyV", 0x56), ("KeyW", 0x57), ("KeyX", 0x58),
        ("KeyY", 0x59), ("KeyZ", 0x5A),
    ];
    for (code, vk) in LETTERS {
        m.insert(code, KeyBinding { vk, extended: false });
    }

    // Top row digits 0-9
    const DIGITS: [(&str, u16); 10] = [
        ("Digit0", 0x30), ("Digit1", 0x31), ("Digit2", 0x32), ("Digit3", 0x33),
        ("Digit4", 0x34), ("Digit5", 0x35), ("Digit6", 0x36), ("Digit7", 0x37),
        ("Digit8", 0x38), ("Digit9", 0x39),
    ];
    for (code, vk) in DIGITS {
        m.insert(code, KeyBinding { vk, extended: false });
    }

    // Function keys F1-F24
    const FN_KEYS: [(&str, u16); 24] = [
        ("F1", 0x70), ("F2", 0x71), ("F3", 0x72), ("F4", 0x73),
        ("F5", 0x74), ("F6", 0x75), ("F7", 0x76), ("F8", 0x77),
        ("F9", 0x78), ("F10", 0x79), ("F11", 0x7A), ("F12", 0x7B),
        ("F13", 0x7C), ("F14", 0x7D), ("F15", 0x7E), ("F16", 0x7F),
        ("F17", 0x80), ("F18", 0x81), ("F19", 0x82), ("F20", 0x83),
        ("F21", 0x84), ("F22", 0x85), ("F23", 0x86), ("F24", 0x87),
    ];
    for (code, vk) in FN_KEYS {
        m.insert(code, KeyBinding { vk, extended: false });
    }

    // Numpad
    const NUMPAD: [(&str, u16, bool); 16] = [
        ("Numpad0", 0x60, false), ("Numpad1", 0x61, false), ("Numpad2", 0x62, false),
        ("Numpad3", 0x63, false), ("Numpad4", 0x64, false), ("Numpad5", 0x65, false),
        ("Numpad6", 0x66, false), ("Numpad7", 0x67, false), ("Numpad8", 0x68, false),
        ("Numpad9", 0x69, false),
        ("NumpadMultiply", 0x6A, false),
        ("NumpadAdd", 0x6B, false),
        ("NumpadSubtract", 0x6D, false),
        ("NumpadDecimal", 0x6E, false),
        ("NumpadDivide", 0x6F, true),
        ("NumpadEnter", 0x0D, true),
    ];
    for (code, vk, extended) in NUMPAD {
        m.insert(code, KeyBinding { vk, extended });
    }

    // Control, navigation, modifiers
    const MISC: [(&str, u16, bool); 42] = [
        ("Backspace", 0x08, false),
        ("Tab", 0x09, false),
        ("Enter", 0x0D, false),
        ("Pause", 0x13, false),
        ("CapsLock", 0x14, false),
        ("Escape", 0x1B, false),
        ("Space", 0x20, false),
        ("PageUp", 0x21, true),
        ("PageDown", 0x22, true),
        ("End", 0x23, true),
        ("Home", 0x24, true),
        ("ArrowLeft", 0x25, true),
        ("ArrowUp", 0x26, true),
        ("ArrowRight", 0x27, true),
        ("ArrowDown", 0x28, true),
        ("PrintScreen", 0x2C, true),
        ("Insert", 0x2D, true),
        ("Delete", 0x2E, true),
        ("MetaLeft", 0x5B, true),
        ("OSLeft", 0x5B, true),
        ("MetaRight", 0x5C, true),
        ("OSRight", 0x5C, true),
        ("ContextMenu", 0x5D, true),
        ("NumLock", 0x90, true),
        ("ScrollLock", 0x91, false),
        ("ShiftLeft", 0xA0, false),
        ("ShiftRight", 0xA1, false),
        ("ControlLeft", 0xA2, false),
        ("ControlRight", 0xA3, true),
        ("AltLeft", 0xA4, false),
        ("AltRight", 0xA5, true),
        ("Semicolon", 0xBA, false),
        ("Equal", 0xBB, false),
        ("Comma", 0xBC, false),
        ("Minus", 0xBD, false),
        ("Period", 0xBE, false),
        ("Slash", 0xBF, false),
        ("Backquote", 0xC0, false),
        ("BracketLeft", 0xDB, false),
        ("Backslash", 0xDC, false),
        ("BracketRight", 0xDD, false),
        ("Quote", 0xDE, false),
    ];
    for (code, vk, extended) in MISC {
        m.insert(code, KeyBinding { vk, extended });
    }

    m.insert("IntlBackslash", KeyBinding { vk: 0xE2, extended: false });
    m.insert("AudioVolumeMute", KeyBinding { vk: 0xAD, extended: true });
    m.insert("AudioVolumeDown", KeyBinding { vk: 0xAE, extended: true });
    m.insert("AudioVolumeUp", KeyBinding { vk: 0xAF, extended: true });
    m.insert("MediaTrackNext", KeyBinding { vk: 0xB0, extended: true });
    m.insert("MediaTrackPrevious", KeyBinding { vk: 0xB1, extended: true });
    m.insert("MediaStop", KeyBinding { vk: 0xB2, extended: true });
    m.insert("MediaPlayPause", KeyBinding { vk: 0xB3, extended: true });

    m
}

pub fn lookup_key(code: &str) -> Option<KeyBinding> {
    static MAP: OnceLock<HashMap<&'static str, KeyBinding>> = OnceLock::new();
    MAP.get_or_init(build_key_map).get(code).copied()
}

pub fn enable_dpi_awareness() {
    #[cfg(target_os = "windows")]
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2).is_ok() {
            return;
        }
        let _ = SetProcessDPIAware();
    }
}

pub fn is_administrator() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        let mut token: HANDLE = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token).is_err() {
            return false;
        }
        let mut elevation = TOKEN_ELEVATION::default();
        let mut ret_len = 0u32;
        let ok = GetTokenInformation(
            token,
            TokenElevation,
            Some((&mut elevation as *mut TOKEN_ELEVATION).cast()),
            std::mem::size_of::<TOKEN_ELEVATION>() as u32,
            &mut ret_len,
        )
        .is_ok();
        let _ = CloseHandle(token);
        ok && elevation.TokenIsElevated != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

#[derive(Default)]
struct InputState {
    pressed_keys: HashSet<String>,
    pressed_buttons: HashSet<i32>,
    rel_rem_x: f64,
    rel_rem_y: f64,
    use_virtual_desk: bool,
    paused: bool,
}

pub struct InputInjector {
    state: Mutex<InputState>,
}

impl InputInjector {
    pub fn new() -> Self {
        Self {
            state: Mutex::new(InputState::default()),
        }
    }

    pub fn set_virtual_desk(&self, enabled: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.use_virtual_desk = enabled;
        }
    }

    pub fn set_paused(&self, paused: bool) {
        if let Ok(mut guard) = self.state.lock() {
            guard.paused = paused;
        }
        if paused {
            self.release_all();
        }
    }

    pub fn is_paused(&self) -> bool {
        self.state.lock().map(|g| g.paused).unwrap_or(false)
    }

    /// Processes a single wire command line (`m|...`, `r|...`, `b|...`, `w|...`, `k|...`, `x`).
    /// Returns `Some(win32_error)` if Windows `SendInput` failed (e.g. `5` = UIPI blocked).
    pub fn handle_command(&self, line: &str) -> Option<u32> {
        let mut parts = line.split('|');
        let cmd = parts.next()?;

        if cmd == "x" {
            self.release_all();
            return None;
        }

        if self.is_paused() {
            return None;
        }

        match cmd {
            "m" => {
                let nx = parts.next()?.parse::<f64>().ok()?;
                let ny = parts.next()?.parse::<f64>().ok()?;
                self.move_absolute(nx, ny)
            }
            "r" => {
                let dx = parts.next()?.parse::<f64>().ok()?;
                let dy = parts.next()?.parse::<f64>().ok()?;
                self.move_relative(dx, dy)
            }
            "b" => {
                let btn = parts.next()?.parse::<i32>().ok()?;
                let down = parts.next()? == "1";
                self.mouse_button(btn, down)
            }
            "w" => {
                let dx = parts.next()?.parse::<f64>().ok()?;
                let dy = parts.next()?.parse::<f64>().ok()?;
                self.mouse_wheel(dx, dy)
            }
            "k" => {
                let code = parts.next()?;
                let down = parts.next()? == "1";
                self.key(code, down)
            }
            _ => None,
        }
    }

    pub fn move_absolute(&self, nx: f64, ny: f64) -> Option<u32> {
        if !nx.is_finite() || !ny.is_finite() {
            return None;
        }
        let cx = nx.clamp(0.0, 1.0);
        let cy = ny.clamp(0.0, 1.0);
        let virtual_desk = self
            .state
            .lock()
            .map(|g| g.use_virtual_desk)
            .unwrap_or(false);

        #[cfg(target_os = "windows")]
        {
            let mut flags = MOUSEEVENTF_MOVE | MOUSEEVENTF_ABSOLUTE;
            if virtual_desk {
                flags |= MOUSEEVENTF_VIRTUALDESK;
            }
            let input = make_mouse_input(
                (cx * 65535.0).round() as i32,
                (cy * 65535.0).round() as i32,
                0,
                flags,
            );
            return send_single(input);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (cx, cy, virtual_desk);
            None
        }
    }

    pub fn move_relative(&self, dx: f64, dy: f64) -> Option<u32> {
        if !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        let (ix, iy) = {
            let mut guard = self.state.lock().ok()?;
            guard.rel_rem_x += dx;
            guard.rel_rem_y += dy;
            let ix = guard.rel_rem_x.trunc() as i32;
            let iy = guard.rel_rem_y.trunc() as i32;
            guard.rel_rem_x -= ix as f64;
            guard.rel_rem_y -= iy as f64;
            (ix, iy)
        };

        if ix == 0 && iy == 0 {
            return None;
        }

        #[cfg(target_os = "windows")]
        {
            let input = make_mouse_input(ix, iy, 0, MOUSEEVENTF_MOVE);
            return send_single(input);
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (ix, iy);
            None
        }
    }

    pub fn mouse_button(&self, button: i32, down: bool) -> Option<u32> {
        #[cfg(target_os = "windows")]
        let (flag, mouse_data): (MOUSE_EVENT_FLAGS, u32) = match button {
            0 => (if down { MOUSEEVENTF_LEFTDOWN } else { MOUSEEVENTF_LEFTUP }, 0),
            1 => (if down { MOUSEEVENTF_MIDDLEDOWN } else { MOUSEEVENTF_MIDDLEUP }, 0),
            2 => (if down { MOUSEEVENTF_RIGHTDOWN } else { MOUSEEVENTF_RIGHTUP }, 0),
            3 => (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, 0x0001),
            4 => (if down { MOUSEEVENTF_XDOWN } else { MOUSEEVENTF_XUP }, 0x0002),
            _ => return None,
        };

        #[cfg(not(target_os = "windows"))]
        if !(0..=4).contains(&button) {
            return None;
        }

        if let Ok(mut guard) = self.state.lock() {
            if down {
                guard.pressed_buttons.insert(button);
            } else {
                guard.pressed_buttons.remove(&button);
            }
        }

        #[cfg(target_os = "windows")]
        {
            return send_single(make_mouse_input(0, 0, mouse_data, flag));
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }

    pub fn mouse_wheel(&self, dx: f64, dy: f64) -> Option<u32> {
        if !dx.is_finite() || !dy.is_finite() {
            return None;
        }
        #[cfg(target_os = "windows")]
        {
            let mut err = None;
            if dy.abs() > 0.01 {
                let mut wheel_delta = (-dy * 1.2).round() as i32;
                if wheel_delta == 0 {
                    wheel_delta = if dy > 0.0 { -120 } else { 120 };
                }
                err = send_single(make_mouse_input(
                    0,
                    0,
                    wheel_delta as u32,
                    MOUSEEVENTF_WHEEL,
                ));
            }
            if dx.abs() > 0.01 {
                let mut h_delta = (dx * 1.2).round() as i32;
                if h_delta == 0 {
                    h_delta = if dx > 0.0 { 120 } else { -120 };
                }
                let e2 = send_single(make_mouse_input(
                    0,
                    0,
                    h_delta as u32,
                    MOUSEEVENTF_HWHEEL,
                ));
                if err.is_none() {
                    err = e2;
                }
            }
            err
        }
        #[cfg(not(target_os = "windows"))]
        {
            None
        }
    }

    pub fn key(&self, code: &str, down: bool) -> Option<u32> {
        let binding = lookup_key(code)?;
        if let Ok(mut guard) = self.state.lock() {
            if down {
                guard.pressed_keys.insert(code.to_string());
            } else {
                guard.pressed_keys.remove(code);
            }
        }
        send_key_binding(binding, down)
    }

    pub fn release_all(&self) {
        let (keys, buttons) = match self.state.lock() {
            Ok(mut guard) => {
                let keys: Vec<String> = guard.pressed_keys.drain().collect();
                let buttons: Vec<i32> = guard.pressed_buttons.drain().collect();
                guard.rel_rem_x = 0.0;
                guard.rel_rem_y = 0.0;
                (keys, buttons)
            }
            Err(_) => return,
        };

        for code in keys {
            if let Some(binding) = lookup_key(&code) {
                let _ = send_key_binding(binding, false);
            }
        }
        for button in buttons {
            let _ = self.mouse_button(button, false);
        }
    }
}

#[cfg(target_os = "windows")]
fn make_mouse_input(dx: i32, dy: i32, mouse_data: u32, flags: MOUSE_EVENT_FLAGS) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: mouse_data,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

#[cfg(target_os = "windows")]
fn send_key_binding(binding: KeyBinding, down: bool) -> Option<u32> {
    let mut flags = if down {
        KEYBD_EVENT_FLAGS(0)
    } else {
        KEYEVENTF_KEYUP
    };
    if binding.extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    let scan = unsafe { MapVirtualKeyW(binding.vk as u32, MAPVK_VK_TO_VSC) } as u16;
    let input = INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VIRTUAL_KEY(binding.vk),
                wScan: scan,
                dwFlags: flags,
                time: 0,
                dwExtraInfo: 0,
            },
        },
    };
    send_single(input)
}

#[cfg(not(target_os = "windows"))]
fn send_key_binding(_binding: KeyBinding, _down: bool) -> Option<u32> {
    None
}

#[cfg(target_os = "windows")]
fn send_single(input: INPUT) -> Option<u32> {
    let sent = unsafe { SendInput(&[input], std::mem::size_of::<INPUT>() as i32) };
    if sent == 0 {
        let err = unsafe { GetLastError().0 };
        if err != 0 {
            return Some(err);
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keymap_covers_standard_and_extended_keys() {
        assert_eq!(lookup_key("KeyW"), Some(KeyBinding { vk: 0x57, extended: false }));
        assert_eq!(lookup_key("Digit1"), Some(KeyBinding { vk: 0x31, extended: false }));
        assert_eq!(lookup_key("Escape"), Some(KeyBinding { vk: 0x1B, extended: false }));
        assert_eq!(lookup_key("ArrowUp"), Some(KeyBinding { vk: 0x26, extended: true }));
        assert_eq!(lookup_key("ControlRight"), Some(KeyBinding { vk: 0xA3, extended: true }));
        assert_eq!(lookup_key("NumpadEnter"), Some(KeyBinding { vk: 0x0D, extended: true }));
        assert_eq!(lookup_key("UnknownKey"), None);
    }

    #[test]
    fn subpixel_relative_accumulator_preserves_fractions() {
        let inj = InputInjector::new();
        {
            let mut g = inj.state.lock().unwrap();
            g.rel_rem_x = 0.6;
            g.rel_rem_y = 0.4;
        }
        // Accumulating another 0.6 in X should cross 1.0 cleanly.
        {
            let mut g = inj.state.lock().unwrap();
            g.rel_rem_x += 0.6;
            let ix = g.rel_rem_x.trunc() as i32;
            assert_eq!(ix, 1);
            g.rel_rem_x -= ix as f64;
            assert!((g.rel_rem_x - 0.2).abs() < 1e-6);
        }
    }
}
