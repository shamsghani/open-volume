use crate::config::{BindingConfig, Config};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{mpsc, Mutex, RwLock};
use std::thread::JoinHandle;
use windows::Win32::Foundation::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::System::Threading::{
    GetCurrentThread, GetCurrentThreadId, SetThreadPriority, THREAD_PRIORITY_HIGHEST,
};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Input::{
    GetRawInputData, RegisterRawInputDevices, HRAWINPUT, RAWINPUT, RAWINPUTDEVICE,
    RAWINPUTHEADER, RIDEV_INPUTSINK, RID_INPUT, RIM_TYPEKEYBOARD,
};
use windows::Win32::UI::WindowsAndMessaging::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppAction {
    LayerEnter,
    LayerExit,
    VolumeUp(i32),
    VolumeDown(i32),
    SelectNext,
    SelectPrev,
    ToggleMute,
    SelectIndex(usize),
    ToggleMicMute,
    PlayPause,
    NextTrack,
    PrevTrack,
}

#[derive(Debug, Clone, Copy, Default)]
struct FastBinding {
    valid: bool,
    vk: u32,
    ctrl: bool,
    alt: bool,
    shift: bool,
    win: bool,
}

impl FastBinding {
    const fn empty() -> Self {
        Self {
            valid: false,
            vk: 0,
            ctrl: false,
            alt: false,
            shift: false,
            win: false,
        }
    }

    fn from_opt(opt: Option<&BindingConfig>) -> Self {
        match opt {
            Some(b) => Self {
                valid: true,
                vk: b.vk,
                ctrl: b.ctrl,
                alt: b.alt,
                shift: b.shift,
                win: b.win,
            },
            None => Self::empty(),
        }
    }

    #[inline]
    fn matches(&self, vk: u32, ctrl: bool, alt: bool, shift: bool, win: bool) -> bool {
        self.valid
            && self.vk == vk
            && self.ctrl == ctrl
            && self.alt == alt
            && self.shift == shift
            && self.win == win
    }
}

#[derive(Debug, Clone, Copy)]
struct HookConfigSnapshot {
    ctrl_numlock: bool,
    double_tap_numlock: bool,
    double_tap_max_interval_ms: u64,
    step_percent: i32,
    fine_step_percent: i32,
    numpad_media_keys: bool,
    toggle_layer: FastBinding,
    exit_layer: FastBinding,
    volume_up: FastBinding,
    volume_down: FastBinding,
    next_app: FastBinding,
    prev_app: FastBinding,
    toggle_mute: FastBinding,
    toggle_mic_mute: FastBinding,
    play_pause: FastBinding,
    next_track: FastBinding,
    prev_track: FastBinding,
}

impl HookConfigSnapshot {
    const fn empty() -> Self {
        Self {
            ctrl_numlock: true,
            double_tap_numlock: true,
            double_tap_max_interval_ms: 400,
            step_percent: 5,
            fine_step_percent: 2,
            numpad_media_keys: true,
            toggle_layer: FastBinding::empty(),
            exit_layer: FastBinding::empty(),
            volume_up: FastBinding::empty(),
            volume_down: FastBinding::empty(),
            next_app: FastBinding::empty(),
            prev_app: FastBinding::empty(),
            toggle_mute: FastBinding::empty(),
            toggle_mic_mute: FastBinding::empty(),
            play_pause: FastBinding::empty(),
            next_track: FastBinding::empty(),
            prev_track: FastBinding::empty(),
        }
    }
}

impl Default for HookConfigSnapshot {
    fn default() -> Self {
        Self::from(&Config::default())
    }
}

impl From<&Config> for HookConfigSnapshot {
    fn from(cfg: &Config) -> Self {
        Self {
            ctrl_numlock: cfg.hotkey.ctrl_numlock,
            double_tap_numlock: cfg.hotkey.double_tap_numlock,
            double_tap_max_interval_ms: cfg.hotkey.double_tap_max_interval_ms,
            step_percent: cfg.volume.step_percent,
            fine_step_percent: cfg.volume.fine_step_percent,
            numpad_media_keys: cfg.behavior.numpad_media_keys,
            toggle_layer: FastBinding::from_opt(cfg.custom_bindings.get("toggle_layer")),
            exit_layer: FastBinding::from_opt(cfg.custom_bindings.get("exit_layer")),
            volume_up: FastBinding::from_opt(cfg.custom_bindings.get("volume_up")),
            volume_down: FastBinding::from_opt(cfg.custom_bindings.get("volume_down")),
            next_app: FastBinding::from_opt(cfg.custom_bindings.get("next_app")),
            prev_app: FastBinding::from_opt(cfg.custom_bindings.get("prev_app")),
            toggle_mute: FastBinding::from_opt(cfg.custom_bindings.get("toggle_mute")),
            toggle_mic_mute: FastBinding::from_opt(cfg.custom_bindings.get("toggle_mic_mute")),
            play_pause: FastBinding::from_opt(cfg.custom_bindings.get("play_pause")),
            next_track: FastBinding::from_opt(cfg.custom_bindings.get("next_track")),
            prev_track: FastBinding::from_opt(cfg.custom_bindings.get("prev_track")),
        }
    }
}

static LAYER_ACTIVE: AtomicBool = AtomicBool::new(false);
static NUMLOCK_IS_DOWN: AtomicBool = AtomicBool::new(false);
static MULTIPLY_IS_DOWN: AtomicBool = AtomicBool::new(false);
static LAST_NUMLOCK_DOWN_MS: AtomicU64 = AtomicU64::new(0);
static LAST_MULTIPLY_DOWN_MS: AtomicU64 = AtomicU64::new(0);
static LAST_NUMLOCK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_LL_HOOK_MS: AtomicU64 = AtomicU64::new(0);
static LAST_REINSTALL_MS: AtomicU64 = AtomicU64::new(0);

static HOOK_THREAD_ID: AtomicU32 = AtomicU32::new(0);
static HOOK_RAW_HANDLE: AtomicUsize = AtomicUsize::new(0);
static MAIN_HWND_RAW: AtomicUsize = AtomicUsize::new(0);
static HOOK_THREAD_JOIN: Mutex<Option<JoinHandle<()>>> = Mutex::new(None);
static CONFIG_SNAPSHOT: RwLock<HookConfigSnapshot> = RwLock::new(HookConfigSnapshot::empty());

pub const WM_APP_ACTION: u32 = WM_USER + 100;
const WM_REINSTALL_HOOK: u32 = WM_USER + 201;
const RI_KEY_BREAK_FLAG: u32 = 1;
const RI_KEY_E0_FLAG: u32 = 2;

pub struct KeyboardHook;

impl KeyboardHook {
    pub fn install(main_hwnd: HWND, config: Config) -> bool {
        Self::uninstall();

        MAIN_HWND_RAW.store(main_hwnd.0 as usize, Ordering::SeqCst);
        if let Ok(mut snap) = CONFIG_SNAPSHOT.write() {
            *snap = HookConfigSnapshot::from(&config);
        }

        let (tx, rx) = mpsc::channel::<bool>();
        let spawn_res = std::thread::Builder::new()
            .name("open-volume-ll-hook".to_string())
            .spawn(move || unsafe {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);

                // Ensure Win32 message queue exists before publishing thread ID
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
                let tid = GetCurrentThreadId();
                HOOK_THREAD_ID.store(tid, Ordering::SeqCst);

                let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
                let mut hook = match SetWindowsHookExW(
                    WH_KEYBOARD_LL,
                    Some(low_level_keyboard_proc),
                    hinst,
                    0,
                ) {
                    Ok(h) => {
                        HOOK_RAW_HANDLE.store(h.0 as usize, Ordering::SeqCst);
                        LAST_LL_HOOK_MS.store(GetTickCount64(), Ordering::Relaxed);
                        let _ = tx.send(true);
                        h
                    }
                    Err(_) => {
                        HOOK_THREAD_ID.store(0, Ordering::SeqCst);
                        let _ = tx.send(false);
                        return;
                    }
                };

                while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                    if msg.message == WM_REINSTALL_HOOK {
                        let _ = UnhookWindowsHookEx(hook);
                        HOOK_RAW_HANDLE.store(0, Ordering::SeqCst);
                        if let Ok(new_h) = SetWindowsHookExW(
                            WH_KEYBOARD_LL,
                            Some(low_level_keyboard_proc),
                            hinst,
                            0,
                        ) {
                            hook = new_h;
                            HOOK_RAW_HANDLE.store(new_h.0 as usize, Ordering::SeqCst);
                            LAST_LL_HOOK_MS.store(GetTickCount64(), Ordering::Relaxed);
                        } else {
                            break;
                        }
                    } else {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }

                let _ = UnhookWindowsHookEx(hook);
                HOOK_RAW_HANDLE.store(0, Ordering::SeqCst);
                HOOK_THREAD_ID.store(0, Ordering::SeqCst);
            });

        match spawn_res {
            Ok(handle) => {
                let ok = rx.recv().unwrap_or(false);
                if ok {
                    *HOOK_THREAD_JOIN.lock().unwrap() = Some(handle);
                } else {
                    let _ = handle.join();
                }
                ok
            }
            Err(_) => false,
        }
    }

    pub fn uninstall() {
        let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_QUIT, WPARAM(0), LPARAM(0));
            }
        }
        if let Ok(mut guard) = HOOK_THREAD_JOIN.lock() {
            if let Some(handle) = guard.take() {
                let _ = handle.join();
            }
        }
        HOOK_RAW_HANDLE.store(0, Ordering::SeqCst);
        HOOK_THREAD_ID.store(0, Ordering::SeqCst);
    }

    pub fn reinstall_ll_hook() {
        let tid = HOOK_THREAD_ID.load(Ordering::SeqCst);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_REINSTALL_HOOK, WPARAM(0), LPARAM(0));
            }
        }
    }

    pub fn register_raw_input(hwnd: HWND) -> bool {
        if hwnd.0.is_null() {
            return false;
        }
        let rid = RAWINPUTDEVICE {
            usUsagePage: 0x01, // Generic Desktop Controls
            usUsage: 0x06,     // Keyboard
            dwFlags: RIDEV_INPUTSINK,
            hwndTarget: hwnd,
        };
        unsafe {
            RegisterRawInputDevices(&[rid], std::mem::size_of::<RAWINPUTDEVICE>() as u32).is_ok()
        }
    }

    pub fn handle_raw_input(lparam: LPARAM) {
        let mut raw_buf = [0u8; std::mem::size_of::<RAWINPUT>() + 32];
        let mut size = raw_buf.len() as u32;
        let header_size = std::mem::size_of::<RAWINPUTHEADER>() as u32;

        let copied = unsafe {
            GetRawInputData(
                HRAWINPUT(lparam.0 as *mut _),
                RID_INPUT,
                Some(raw_buf.as_mut_ptr() as *mut _),
                &mut size,
                header_size,
            )
        };
        if copied == u32::MAX || (copied as usize) < std::mem::size_of::<RAWINPUTHEADER>() {
            return;
        }

        let raw = unsafe { &*(raw_buf.as_ptr() as *const RAWINPUT) };
        if raw.header.dwType != RIM_TYPEKEYBOARD.0 {
            return;
        }

        let kb = unsafe { raw.data.keyboard };
        let vk = kb.VKey as u32;
        if vk == 0 || vk == 0xFF {
            return;
        }

        let flags = kb.Flags as u32;
        let is_up = (flags & RI_KEY_BREAK_FLAG) != 0;
        let is_down = !is_up;
        let is_extended = (flags & RI_KEY_E0_FLAG) != 0;

        let now_ms = unsafe { GetTickCount64() };
        let last_ll = LAST_LL_HOOK_MS.load(Ordering::Relaxed);
        if now_ms.saturating_sub(last_ll) < 250 {
            // WH_KEYBOARD_LL is alive and already handled this key event
            return;
        }

        // WH_KEYBOARD_LL appears dropped or bypassed; trigger throttled self-heal and handle key via Raw Input
        let last_reinstall = LAST_REINSTALL_MS.load(Ordering::Relaxed);
        if now_ms.saturating_sub(last_reinstall) >= 3000 {
            LAST_REINSTALL_MS.store(now_ms, Ordering::Relaxed);
            crate::log_event("WH_KEYBOARD_LL stale while Raw Input active; reinstalling LL hook.");
            Self::reinstall_ll_hook();
        }

        let _ = process_key_event(vk, is_down, is_up, is_extended);
    }

    pub fn is_layer_active() -> bool {
        LAYER_ACTIVE.load(Ordering::SeqCst)
    }

    pub fn set_layer_active(active: bool) {
        LAYER_ACTIVE.store(active, Ordering::SeqCst);
    }

    pub fn update_config(config: Config) {
        if let Ok(mut snap) = CONFIG_SNAPSHOT.write() {
            *snap = HookConfigSnapshot::from(&config);
        }
    }

    pub fn process_key_event_for_test(
        vk: u32,
        is_down: bool,
        is_up: bool,
        is_extended: bool,
    ) -> bool {
        process_key_event(vk, is_down, is_up, is_extended)
    }
}

fn dispatch(action: AppAction) {
    let raw_hwnd = MAIN_HWND_RAW.load(Ordering::Relaxed);
    if raw_hwnd != 0 {
        let hwnd = HWND(raw_hwnd as *mut _);
        let action_id = match action {
            AppAction::LayerEnter => 1,
            AppAction::LayerExit => 2,
            AppAction::VolumeUp(step) => 100 + step as usize,
            AppAction::VolumeDown(step) => 200 + step as usize,
            AppAction::SelectNext => 3,
            AppAction::SelectPrev => 4,
            AppAction::ToggleMute => 5,
            AppAction::SelectIndex(idx) => 300 + idx,
            AppAction::ToggleMicMute => 6,
            AppAction::PlayPause => 7,
            AppAction::NextTrack => 8,
            AppAction::PrevTrack => 9,
        };
        unsafe {
            let _ = PostMessageW(hwnd, WM_APP_ACTION, WPARAM(action_id), LPARAM(0));
        }
    }
}

pub fn decode_action(wparam: WPARAM) -> Option<AppAction> {
    let val = wparam.0;
    match val {
        1 => Some(AppAction::LayerEnter),
        2 => Some(AppAction::LayerExit),
        3 => Some(AppAction::SelectNext),
        4 => Some(AppAction::SelectPrev),
        5 => Some(AppAction::ToggleMute),
        6 => Some(AppAction::ToggleMicMute),
        7 => Some(AppAction::PlayPause),
        8 => Some(AppAction::NextTrack),
        9 => Some(AppAction::PrevTrack),
        100..=199 => Some(AppAction::VolumeUp((val - 100) as i32)),
        200..=299 => Some(AppAction::VolumeDown((val - 200) as i32)),
        300..=399 => Some(AppAction::SelectIndex(val - 300)),
        _ => None,
    }
}

#[inline]
fn is_pure_modifier_vk(vk: u32) -> bool {
    matches!(
        VIRTUAL_KEY(vk as u16),
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LWIN
            | VK_RWIN
    )
}

#[inline]
fn query_live_modifiers() -> (bool, bool, bool, bool) {
    unsafe {
        let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_LCONTROL.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RCONTROL.0 as i32) as u16 & 0x8000) != 0;
        let alt = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0;
        let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_LSHIFT.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RSHIFT.0 as i32) as u16 & 0x8000) != 0;
        let win = (GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0
            || (GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0;
        (ctrl, alt, shift, win)
    }
}

fn process_key_event(vk: u32, is_down: bool, is_up: bool, is_extended: bool) -> bool {
    let now_ms = unsafe { GetTickCount64() };

    if is_up {
        if vk == VK_NUMLOCK.0 as u32 {
            NUMLOCK_IS_DOWN.store(false, Ordering::SeqCst);
        } else if vk == VK_MULTIPLY.0 as u32 {
            MULTIPLY_IS_DOWN.store(false, Ordering::SeqCst);
        }
    }

    if is_pure_modifier_vk(vk) {
        return false;
    }

    let active = LAYER_ACTIVE.load(Ordering::SeqCst);

    // Non-blocking snapshot read; if temporarily write-locked during settings save, use default without stalling hook
    let cfg = match CONFIG_SNAPSHOT.try_read() {
        Ok(guard) => *guard,
        Err(_) => HookConfigSnapshot::empty(),
    };

    // Query live modifier state via GetAsyncKeyState (avoids sticky modifier flags across Alt+Tab)
    let (ctrl, alt, shift, win) = query_live_modifiers();
    let step = cfg.step_percent;
    let fine_step = cfg.fine_step_percent;

    // Autorepeat debounce with stuck-flag auto-recovery (> 1500ms without key-up resets flag)
    if is_down {
        if vk == VK_NUMLOCK.0 as u32 {
            let prev_down = LAST_NUMLOCK_DOWN_MS.swap(now_ms, Ordering::Relaxed);
            if NUMLOCK_IS_DOWN.swap(true, Ordering::SeqCst) && now_ms.saturating_sub(prev_down) < 1500 {
                return active;
            }
        } else if vk == VK_MULTIPLY.0 as u32 && ctrl {
            let prev_down = LAST_MULTIPLY_DOWN_MS.swap(now_ms, Ordering::Relaxed);
            if MULTIPLY_IS_DOWN.swap(true, Ordering::SeqCst) && now_ms.saturating_sub(prev_down) < 1500 {
                return active;
            }
        }
    }

    // 1. Check custom toggle shortcut (e.g. Ctrl + Alt + V)
    if is_down && cfg.toggle_layer.matches(vk, ctrl, alt, shift, win) {
        if active {
            LAYER_ACTIVE.store(false, Ordering::SeqCst);
            dispatch(AppAction::LayerExit);
        } else {
            LAYER_ACTIVE.store(true, Ordering::SeqCst);
            dispatch(AppAction::LayerEnter);
        }
        return true;
    }

    // 2. Check Numpad triggers (Ctrl + NumLock, Double-tap NumLock, Ctrl + Numpad *)
    if (vk == VK_NUMLOCK.0 as u32 || (ctrl && vk == VK_MULTIPLY.0 as u32)) && is_down {
        if ctrl && cfg.ctrl_numlock {
            if active {
                LAYER_ACTIVE.store(false, Ordering::SeqCst);
                dispatch(AppAction::LayerExit);
            } else {
                LAYER_ACTIVE.store(true, Ordering::SeqCst);
                dispatch(AppAction::LayerEnter);
            }
            return true;
        }

        if vk == VK_NUMLOCK.0 as u32 && cfg.double_tap_numlock {
            let max_interval = cfg.double_tap_max_interval_ms.max(500);
            let prev_ms = LAST_NUMLOCK_MS.load(Ordering::Relaxed);
            if prev_ms != 0 && now_ms.saturating_sub(prev_ms) <= max_interval {
                LAST_NUMLOCK_MS.store(0, Ordering::Relaxed);
                if active {
                    LAYER_ACTIVE.store(false, Ordering::SeqCst);
                    dispatch(AppAction::LayerExit);
                } else {
                    LAYER_ACTIVE.store(true, Ordering::SeqCst);
                    dispatch(AppAction::LayerEnter);
                }
                return true;
            }
            LAST_NUMLOCK_MS.store(now_ms, Ordering::Relaxed);
        }

        // Single press of NumLock while Layer 2 is active exits Layer 2
        if active && vk == VK_NUMLOCK.0 as u32 {
            LAYER_ACTIVE.store(false, Ordering::SeqCst);
            dispatch(AppAction::LayerExit);
            return true;
        }
    }

    // 3. Global hotkeys active outside Layer 2 (e.g. global mic mute)
    if cfg.toggle_mic_mute.matches(vk, ctrl, alt, shift, win) {
        if is_down {
            dispatch(AppAction::ToggleMicMute);
        }
        return true;
    }

    // 4. When Layer 2 is ACTIVE: handle custom bindings, media keys, and numpad controls
    if active {
        if cfg.exit_layer.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                LAYER_ACTIVE.store(false, Ordering::SeqCst);
                dispatch(AppAction::LayerExit);
            }
            return true;
        }
        if cfg.volume_up.matches(vk, ctrl, alt, shift, win) {
            let vstep = if shift { fine_step } else { step };
            if is_down {
                dispatch(AppAction::VolumeUp(vstep));
            }
            return true;
        }
        if cfg.volume_down.matches(vk, ctrl, alt, shift, win) {
            let vstep = if shift { fine_step } else { step };
            if is_down {
                dispatch(AppAction::VolumeDown(vstep));
            }
            return true;
        }
        if cfg.next_app.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                dispatch(AppAction::SelectNext);
            }
            return true;
        }
        if cfg.prev_app.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                dispatch(AppAction::SelectPrev);
            }
            return true;
        }
        if cfg.toggle_mute.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                dispatch(AppAction::ToggleMute);
            }
            return true;
        }
        if cfg.play_pause.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                dispatch(AppAction::PlayPause);
            }
            return true;
        }
        if cfg.next_track.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                dispatch(AppAction::NextTrack);
            }
            return true;
        }
        if cfg.prev_track.matches(vk, ctrl, alt, shift, win) {
            if is_down {
                dispatch(AppAction::PrevTrack);
            }
            return true;
        }

        // Strictly isolate Main Enter from Numpad Enter
        if vk == VK_RETURN.0 as u32 {
            if !is_extended {
                return false;
            }
            if is_down {
                dispatch(AppAction::ToggleMute);
            }
            return true;
        }

        // Escape exits Layer 2
        if vk == VK_ESCAPE.0 as u32 {
            if is_down {
                LAYER_ACTIVE.store(false, Ordering::SeqCst);
                dispatch(AppAction::LayerExit);
            }
            return true;
        }

        // Media keys on Numpad
        if cfg.numpad_media_keys {
            if vk == VK_NUMPAD7.0 as u32 {
                if is_down {
                    dispatch(AppAction::PrevTrack);
                }
                return true;
            }
            if vk == VK_NUMPAD9.0 as u32 {
                if is_down {
                    dispatch(AppAction::NextTrack);
                }
                return true;
            }
            if vk == VK_NUMPAD3.0 as u32 {
                if is_down {
                    dispatch(AppAction::PlayPause);
                }
                return true;
            }
        }

        // Microphone mute toggle
        if vk == VK_DECIMAL.0 as u32 || (vk == 0x4D && ctrl && alt) {
            if is_down {
                dispatch(AppAction::ToggleMicMute);
            }
            return true;
        }

        // Volume controls
        if vk == VK_ADD.0 as u32 {
            let vstep = if shift { fine_step } else { step };
            if is_down {
                dispatch(AppAction::VolumeUp(vstep));
            }
            return true;
        }
        if vk == VK_SUBTRACT.0 as u32 {
            let vstep = if shift { fine_step } else { step };
            if is_down {
                dispatch(AppAction::VolumeDown(vstep));
            }
            return true;
        }

        // App navigation & cycling
        if vk == VK_NUMPAD8.0 as u32
            || vk == VK_NUMPAD4.0 as u32
            || vk == VK_DIVIDE.0 as u32
            || vk == VK_LEFT.0 as u32
            || vk == VK_UP.0 as u32
        {
            if is_down {
                dispatch(AppAction::SelectPrev);
            }
            return true;
        }

        if vk == VK_NUMPAD2.0 as u32
            || vk == VK_NUMPAD6.0 as u32
            || vk == VK_MULTIPLY.0 as u32
            || vk == VK_RIGHT.0 as u32
            || vk == VK_DOWN.0 as u32
        {
            if is_down {
                dispatch(AppAction::SelectNext);
            }
            return true;
        }

        // Mute toggle (Numpad 5 or 'M')
        if vk == VK_NUMPAD5.0 as u32 || (vk == 0x4D && !ctrl && !alt) {
            if is_down {
                dispatch(AppAction::ToggleMute);
            }
            return true;
        }

        // Numpad 0 -> Master volume (index 0)
        if vk == VK_NUMPAD0.0 as u32 {
            if is_down {
                dispatch(AppAction::SelectIndex(0));
            }
            return true;
        }

        // Numpad 1..9 direct index selection
        if (VK_NUMPAD1.0 as u32..=VK_NUMPAD9.0 as u32).contains(&vk) && !cfg.numpad_media_keys {
            let idx = (vk - VK_NUMPAD1.0 as u32 + 1) as usize;
            if is_down {
                dispatch(AppAction::SelectIndex(idx));
            }
            return true;
        }
    }

    false
}

unsafe extern "system" fn low_level_keyboard_proc(
    n_code: i32,
    w_param: WPARAM,
    l_param: LPARAM,
) -> LRESULT {
    if n_code >= 0 {
        LAST_LL_HOOK_MS.store(GetTickCount64(), Ordering::Relaxed);
        let kb = *(l_param.0 as *const KBDLLHOOKSTRUCT);
        let msg = w_param.0 as u32;
        let is_down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        let is_up = msg == WM_KEYUP || msg == WM_SYSKEYUP;
        let is_extended = (kb.flags.0 & 1) != 0;

        if process_key_event(kb.vkCode, is_down, is_up, is_extended) {
            return LRESULT(1);
        }
    }

    let raw_h = HOOK_RAW_HANDLE.load(Ordering::Relaxed);
    let h = HHOOK(raw_h as *mut _);
    CallNextHookEx(h, n_code, w_param, l_param)
}
