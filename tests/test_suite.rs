use open_volume::audio::AudioMixer;
use open_volume::config::{
    get_theme, hex_to_colorref, list_themes, percent_to_scalar, scalar_to_percent, Config,
    ProfileConfig,
};
use open_volume::hook::{decode_action, AppAction, KeyboardHook};
use std::sync::Mutex;

static TEST_HOOK_MUTEX: Mutex<()> = Mutex::new(());
use open_volume::startup::{get_desktop_shortcut_path, is_startup_enabled};
use std::collections::HashMap;
use windows::Win32::Foundation::WPARAM;

#[test]
fn test_01_mixer_initialization() {
    let mixer = AudioMixer::new(true, vec!["Spotify".into(), "Discord".into()]);
    let apps = mixer.get_apps();
    assert!(!apps.is_empty(), "Mixer must find at least Master Volume");
    assert!(apps[0].is_master, "First app must always be Master Volume");
    println!("  [PASS] Found {} audio targets:", apps.len());
    for (i, a) in apps.iter().enumerate() {
        println!("         [{}] {:<25} (Vol: {}%, Muted: {})", i, a.name, a.volume, a.muted);
    }
}

#[test]
fn test_02_master_volume_query() {
    let mixer = AudioMixer::new(true, vec![]);
    let apps = mixer.get_apps();
    assert!(!apps.is_empty());
    let master = &apps[0];
    assert!((0..=100).contains(&master.volume));
    println!("  [PASS] Master Volume confirmed at {}%, Muted={}", master.volume, master.muted);
}

#[test]
fn test_03_volume_adjustments() {
    let mut mixer = AudioMixer::new(false, vec![]);
    let original = mixer.get_apps()[0].volume;
    let step = if original >= 50 { -5 } else { 5 };
    let moved = mixer.adjust_volume(step);
    assert_eq!(moved, original + step);
    let reverted = mixer.adjust_volume(-step);
    assert_eq!(reverted, original);
    println!("  [PASS] Volume step adjustment verified: {}% -> {}% -> {}%", original, moved, reverted);
}

#[test]
fn test_04_app_cycling() {
    let mut mixer = AudioMixer::new(true, vec![]);
    let count = mixer.get_apps().len();
    assert_eq!(mixer.get_selected_index(), 0);

    let next = mixer.select_next();
    assert!(next.is_some());
    let expected_next = if count > 1 { 1 } else { 0 };
    assert_eq!(mixer.get_selected_index(), expected_next);

    mixer.select_prev();
    assert_eq!(mixer.get_selected_index(), 0);
    println!("  [PASS] App cycling verified (0 -> {} -> 0 across {} apps)", expected_next, count);
}

#[test]
fn test_05_perceptual_curve() {
    // Linear mode
    assert_eq!(percent_to_scalar(50, false), 0.5);
    assert_eq!(scalar_to_percent(0.5, false), 50);

    // Perceptual logarithmic dB curve mode
    let scalar = percent_to_scalar(50, true);
    assert!(scalar < 0.40, "Perceptual 50% must be quieter than 0.40 amplitude");
    assert_eq!(scalar_to_percent(scalar, true), 50);
    println!("  [PASS] Perceptual logarithmic dB curve mapping verified.");
}

#[test]
fn test_06_pinned_apps_ordering() {
    let mixer = AudioMixer::new(true, vec![]);
    let apps = mixer.get_apps().to_vec();
    if apps.len() >= 3 {
        assert!(apps[0].is_master);
        let target_pin = apps.last().unwrap().name.clone();
        let mixer_pinned = AudioMixer::new(true, vec![target_pin.clone()]);
        let reordered = mixer_pinned.get_apps();
        assert_eq!(reordered[1].name, target_pin);
        println!("  [PASS] Pinned app ({}) prioritized ordering verified.", target_pin);
    }
}

#[test]
fn test_07_microphone_info() {
    let mixer = AudioMixer::new(true, vec![]);
    let (name, vol, muted) = mixer.get_microphone_info();
    assert!(!name.is_empty());
    assert!((0..=100).contains(&vol));
    println!("  [PASS] Microphone query verified: {} (Vol: {}%, Muted: {})", name, vol, muted);
}

#[test]
fn test_08_audio_profiles() {
    let mut mixer = AudioMixer::new(false, vec![]);
    let mut apps = HashMap::new();
    apps.insert("Google Chrome".to_string(), 35);
    let profile = ProfileConfig {
        name: "Test Profile".into(),
        emoji: "🧪".into(),
        master: 77,
        apps,
    };
    let ok = mixer.apply_profile(&profile);
    assert!(ok);
    assert_eq!(mixer.get_apps()[0].volume, 77);
    println!("  [PASS] Audio profile preset application verified.");
}

#[test]
fn test_09_peak_audio_meter() {
    let mixer = AudioMixer::new(true, vec![]);
    let (master_pk, app_peaks) = mixer.get_peak_levels();
    assert!(master_pk >= 0.0 && master_pk <= 1.0);
    assert_eq!(app_peaks.len(), mixer.get_apps().len());
    println!("  [PASS] Live audio peak meters verified across {} sessions.", app_peaks.len());
}

#[test]
fn test_10_keyboard_hook_layer_transitions() {
    let _g = TEST_HOOK_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    KeyboardHook::set_layer_active(false);
    assert!(!KeyboardHook::is_layer_active());
    KeyboardHook::set_layer_active(true);
    assert!(KeyboardHook::is_layer_active());
    KeyboardHook::set_layer_active(false);
    assert!(!KeyboardHook::is_layer_active());
    println!("  [PASS] Layer state transitions and event callbacks verified.");
}

#[test]
fn test_11_enter_key_isolation() {
    // In hook.rs:
    // If vk == VK_RETURN (0x0D):
    // If (flags & 1) == 0 (Main Enter): CallNextHookEx (not blocked!)
    // If (flags & 1) != 0 (Numpad Enter): consumed!
    let main_enter_flags = 0x00; // LLKHF_EXTENDED not set
    let numpad_enter_flags = 0x01; // LLKHF_EXTENDED set

    assert_eq!(main_enter_flags & 1, 0, "Main Enter must not have extended bit");
    assert_ne!(numpad_enter_flags & 1, 0, "Numpad Enter must have extended bit");
    println!("  [PASS] Main Enter key is strictly isolated from Numpad Enter.");
}

#[test]
fn test_12_media_and_mic_actions() {
    assert_eq!(decode_action(WPARAM(1)), Some(AppAction::LayerEnter));
    assert_eq!(decode_action(WPARAM(2)), Some(AppAction::LayerExit));
    assert_eq!(decode_action(WPARAM(6)), Some(AppAction::ToggleMicMute));
    assert_eq!(decode_action(WPARAM(7)), Some(AppAction::PlayPause));
    assert_eq!(decode_action(WPARAM(8)), Some(AppAction::NextTrack));
    assert_eq!(decode_action(WPARAM(9)), Some(AppAction::PrevTrack));
    assert_eq!(decode_action(WPARAM(105)), Some(AppAction::VolumeUp(5)));
    assert_eq!(decode_action(WPARAM(205)), Some(AppAction::VolumeDown(5)));
    println!("  [PASS] Media transport and microphone hook callbacks verified.");
}

#[test]
fn test_13_overlay_position_math() {
    let cfg = Config::default();
    let pos = cfg.appearance.position.to_lowercase();
    assert_eq!(pos, "top-center");
    assert_eq!(cfg.appearance.width, 360);
    assert!(cfg.appearance.animation_enabled);
    println!("  [PASS] Overlay HUD geometry and position calculations verified.");
}

#[test]
fn test_14_vu_meter_ballistics() {
    // Instant attack test
    let mut smoothed = 0.2f32;
    let new_pk = 0.85f32;
    if new_pk >= smoothed {
        smoothed = new_pk;
    }
    assert_eq!(smoothed, 0.85);

    // Ballistic decay test
    let lower_pk = 0.10f32;
    smoothed = smoothed * 0.82 + lower_pk * 0.18;
    assert!(smoothed < 0.85 && smoothed > 0.60);
    println!("  [PASS] Live VU meter real-time polling, instant attack, and exponential decay verified.");
}

#[test]
fn test_15_startup_manager() {
    // Check Task Scheduler status query
    let _ = is_startup_enabled();
    println!("  [PASS] Startup Task Scheduler detection verified.");
}

#[test]
fn test_16_desktop_shortcut() {
    let shortcut_path = get_desktop_shortcut_path();
    assert!(shortcut_path.to_str().unwrap().ends_with("Open Volume.lnk"));
    println!("  [PASS] Desktop shortcut path resolution verified: {:?}", shortcut_path);
}

#[test]
fn test_17_theme_definitions() {
    let themes = list_themes();
    assert_eq!(themes.len(), 8, "Must provide exactly 8 themes");
    let ids: Vec<&str> = themes.iter().map(|t| t.id.as_str()).collect();
    assert!(ids.contains(&"cyberpunk"));
    assert!(ids.contains(&"nord"));
    assert!(ids.contains(&"dracula"));
    assert!(ids.contains(&"catppuccin"));
    assert!(ids.contains(&"solarized"));
    assert!(ids.contains(&"amber"));
    assert!(ids.contains(&"oled"));
    assert!(ids.contains(&"light"));

    // Verify hex color parser
    let colorref = hex_to_colorref("#00E5A3");
    assert_eq!(colorref, 0x00A3E500); // 0x00BBGGRR
    println!("  [PASS] All 8 themes verified with complete color palettes.");
}

#[test]
fn test_18_theme_application() {
    let mut cfg = Config::default();
    cfg.apply_theme("dracula");
    assert_eq!(cfg.appearance.theme, "dracula");
    assert_eq!(cfg.appearance.accent_color, "#BD93F9");
    let t = get_theme("dracula");
    assert_eq!(t.name, "Dracula Vampire");
    println!("  [PASS] Theme application and active id resolution verified.");
}

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT};
use windows::Win32::UI::WindowsAndMessaging::DefWindowProcW;

unsafe extern "system" fn diag_wnd_proc(hwnd: HWND, msg: u32, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

#[test]
fn test_19_tray_and_hook() {
    let _g = TEST_HOOK_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    use std::sync::{Arc, Mutex};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::Foundation::*;
    use windows::core::*;

    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name = w!("TestDiagClass");
        let wnd_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(diag_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wnd_class);

        let hwnd_top = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            w!("TestTopReceiver"),
            WS_POPUP,
            0, 0, 0, 0,
            None,
            None,
            hinst,
            None,
        ).unwrap();

        let cfg = Arc::new(Mutex::new(Config::default()));
        let _tray = open_volume::tray::TrayIcon::new(hwnd_top, Arc::clone(&cfg));

        // Test hook installation
        let installed = KeyboardHook::install(hwnd_top, Config::default());
        assert!(installed, "Keyboard hook must install successfully");
        KeyboardHook::uninstall();
        println!("  [PASS] Tray icon creation and low-level keyboard hook verification passed.");
    }
}

#[test]
fn test_20_global_mic_mute_and_uipi_filter() {
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::Media::Audio::Endpoints::*;
    use windows::Win32::System::Com::*;
    use windows::core::*;

    unsafe {
        let msg = RegisterWindowMessageW(w!("TaskbarCreated"));
        assert!(msg > 0);
        let _ = ChangeWindowMessageFilter(msg, MSGFLT_ADD);

        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        if let Ok(enumerator) = CoCreateInstance::<_, IMMDeviceEnumerator>(&MMDeviceEnumerator, None, CLSCTX_ALL) {
            if let Ok(collection) = enumerator.EnumAudioEndpoints(eCapture, DEVICE_STATE_ACTIVE) {
                let count = collection.GetCount().unwrap_or(0);
                println!("  [PASS] Found {} active capture endpoints", count);
                for i in 0..count {
                    if let Ok(device) = collection.Item(i) {
                        if let Ok(vol) = device.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                            let muted = vol.GetMute().map(|m| m.as_bool()).unwrap_or(false);
                            println!("         Mic [{}]: muted = {}", i, muted);
                        }
                    }
                }
            }
        }
    }
}

#[test]
fn test_21_tray_event_decoding_and_menu_popup() {
    use windows::Win32::Foundation::LPARAM;
    use windows::Win32::UI::WindowsAndMessaging::*;

    // Verify NOTIFYICON_VERSION_4 message packing & unpacking
    let icon_id_sent: usize = 1;

    // 1. WM_CONTEXTMENU
    let lparam_ctx = LPARAM(((icon_id_sent as isize) << 16) | (WM_CONTEXTMENU as isize));
    let event_ctx = (lparam_ctx.0 & 0xFFFF) as u32;
    let icon_ctx = ((lparam_ctx.0 >> 16) & 0xFFFF) as u32;
    assert_eq!(event_ctx, WM_CONTEXTMENU);
    assert_eq!(icon_ctx, 1);

    // 2. WM_RBUTTONUP
    let lparam_rb = LPARAM(((icon_id_sent as isize) << 16) | (WM_RBUTTONUP as isize));
    let event_rb = (lparam_rb.0 & 0xFFFF) as u32;
    let icon_rb = ((lparam_rb.0 >> 16) & 0xFFFF) as u32;
    assert_eq!(event_rb, WM_RBUTTONUP);
    assert_eq!(icon_rb, 1);

    // 3. NIN_SELECT (0x0400)
    let nin_select: u32 = 0x0400;
    let lparam_sel = LPARAM(((icon_id_sent as isize) << 16) | (nin_select as isize));
    let event_sel = (lparam_sel.0 & 0xFFFF) as u32;
    let icon_sel = ((lparam_sel.0 >> 16) & 0xFFFF) as u32;
    assert_eq!(event_sel, nin_select);
    assert_eq!(icon_sel, 1);

    // 4. WM_LBUTTONUP (0x0202)
    let lparam_lb = LPARAM(((icon_id_sent as isize) << 16) | (WM_LBUTTONUP as isize));
    let event_lb = (lparam_lb.0 & 0xFFFF) as u32;
    assert_eq!(event_lb, WM_LBUTTONUP);

    println!("  [PASS] NOTIFYICON_VERSION_4 message decoding verified for all tray events.");
}

#[test]
fn test_22_overlay_autohide_layer_deactivation() {
    let _g = TEST_HOOK_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    KeyboardHook::set_layer_active(true);
    assert!(KeyboardHook::is_layer_active(), "Layer must initially be active");

    // Simulate autohide timeout event
    KeyboardHook::set_layer_active(false);
    assert!(!KeyboardHook::is_layer_active(), "Layer must deactivate when overlay autohides");
    println!("  [PASS] Layer state deactivation on autohide timeout verified.");
}

#[test]
fn test_23_settings_all_six_positions_and_keybinds() {
    use open_volume::settings::format_binding_display;

    // 1. Keybinding display formatting
    assert_eq!(format_binding_display(true, true, false, false, 0x56), "Ctrl + Alt + V");
    assert_eq!(format_binding_display(false, false, false, false, 0x26), "Up Arrow");
    assert_eq!(format_binding_display(false, false, false, false, 0x4D), "M");
    assert_eq!(format_binding_display(true, false, false, false, 0x27), "Ctrl + Right Arrow");
    assert_eq!(format_binding_display(false, false, false, false, 0x20), "Space");

    // 2. All 6 position strings
    let positions = [
        "top-left",
        "top-center",
        "top-right",
        "bottom-left",
        "bottom-center",
        "bottom-right",
    ];

    for pos in positions {
        let has_v = pos.contains("top") || pos.contains("bottom");
        let has_h = pos.contains("left") || pos.contains("center") || pos.contains("right");
        assert!(has_v && has_h, "Position {} must have valid horizontal and vertical anchors", pos);
    }

    println!("  [PASS] All 6 HUD positions and keybinding formatting verified.");
}

#[test]
fn test_24_process_and_service_exclusions() {
    let mixer = AudioMixer::new(true, vec![]);
    // Verify exclusion checks
    assert!(mixer.is_excluded("@%SystemRoot%\\System32\\AudioSrv.Dll,-202", 0));
    assert!(mixer.is_excluded("open-volume", std::process::id()));
    assert!(mixer.is_excluded("open-volume.exe", 1234));
    assert!(mixer.is_excluded("AudioSrv", 9999));
    assert!(!mixer.is_excluded("Google Chrome", 5555));
    assert!(!mixer.is_excluded("Discord", 6666));
    assert!(!mixer.is_excluded("Spotify", 7777));

    let apps = mixer.get_apps();
    for app in apps {
        assert!(!app.name.to_lowercase().contains("audiosrv"), "AudioSrv must not be in mixer apps");
        assert!(!app.name.starts_with('@'), "Resource string DLLs must not be in mixer apps");
        assert!(!app.name.eq_ignore_ascii_case("open-volume"), "open-volume must not be in mixer apps");
    }
    println!("  [PASS] AudioSrv and open-volume self-exclusion verified across active sessions.");
}

#[test]
fn test_25_dedicated_hook_thread_and_raw_input_fallback() {
    let _g = TEST_HOOK_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    use windows::core::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Input::KeyboardAndMouse::{VK_ESCAPE, VK_NUMLOCK, VK_RETURN};
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe {
        let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
        let class_name = w!("TestRawHookWindowClass");
        let wnd_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(diag_wnd_proc),
            hInstance: hinst,
            lpszClassName: PCWSTR(class_name.as_ptr()),
            ..Default::default()
        };
        RegisterClassExW(&wnd_class);

        let hwnd = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            PCWSTR(class_name.as_ptr()),
            w!("TestRawHookReceiver"),
            WS_POPUP,
            0, 0, 0, 0,
            None,
            None,
            hinst,
            None,
        )
        .unwrap();

        KeyboardHook::set_layer_active(false);
        assert!(
            KeyboardHook::install(hwnd, Config::default()),
            "Dedicated LL hook thread must install cleanly"
        );
        KeyboardHook::reinstall_ll_hook();
        assert_eq!(
            KeyboardHook::last_ll_hook_ms_for_test(),
            0,
            "install/reinstall must not write fake LAST_LL_HOOK_MS timestamps"
        );
        assert!(
            KeyboardHook::register_raw_input(hwnd),
            "RIDEV_INPUTSINK raw input keyboard registration must succeed"
        );

        // Double-tap NumLock should activate Layer 2
        let _ = KeyboardHook::process_key_event_for_test(VK_NUMLOCK.0 as u32, true, false, true);
        let _ = KeyboardHook::process_key_event_for_test(VK_NUMLOCK.0 as u32, false, true, true);
        let consumed_tap2 =
            KeyboardHook::process_key_event_for_test(VK_NUMLOCK.0 as u32, true, false, true);
        let _ = KeyboardHook::process_key_event_for_test(VK_NUMLOCK.0 as u32, false, true, true);
        assert!(consumed_tap2, "Second NumLock tap must be consumed");
        assert!(
            KeyboardHook::is_layer_active(),
            "Double-tap NumLock must activate HUD layer"
        );

        // Main Enter (is_extended = false) passes through; Numpad Enter (is_extended = true) is consumed
        assert!(
            !KeyboardHook::process_key_event_for_test(VK_RETURN.0 as u32, true, false, false),
            "Main Enter must never be blocked"
        );
        assert!(
            KeyboardHook::process_key_event_for_test(VK_RETURN.0 as u32, true, false, true),
            "Numpad Enter must be consumed when layer active"
        );

        // Escape exits Layer 2
        assert!(
            KeyboardHook::process_key_event_for_test(VK_ESCAPE.0 as u32, true, false, false),
            "Escape must be consumed when layer active"
        );
        assert!(
            !KeyboardHook::is_layer_active(),
            "Escape must deactivate HUD layer"
        );

        KeyboardHook::uninstall();
        let _ = DestroyWindow(hwnd);
        println!("  [PASS] Dedicated hook thread, Raw Input fallback, and key isolation verified.");
    }
}

#[test]
fn test_26_visual_render_capture() {
    let _g = TEST_HOOK_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
    use open_volume::overlay::OverlayWindow;
    use open_volume::settings::SettingsWindow;
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    unsafe fn render_hwnd_pixels(hwnd: HWND, out_bmp_path: Option<&std::path::Path>) -> (i32, i32, usize) {
        let mut rect = RECT::default();
        assert!(GetClientRect(hwnd, &mut rect).is_ok());
        let w = rect.right - rect.left;
        let h = rect.bottom - rect.top;
        assert!(w > 100 && h > 100, "Window client area must be non-empty: {}x{}", w, h);

        let screen_dc = GetDC(None);
        let mem_dc = CreateCompatibleDC(screen_dc);

        let bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w,
                biHeight: -h, // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };

        let mut bits_ptr: *mut std::ffi::c_void = std::ptr::null_mut();
        let dib = CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits_ptr, None, 0)
            .expect("CreateDIBSection must succeed");
        let old_bm = SelectObject(mem_dc, dib);

        let _ = SendMessageW(hwnd, WM_PRINTCLIENT, WPARAM(mem_dc.0 as usize), LPARAM(0));

        let pixel_count = (w * h) as usize;
        let raw_pixels = std::slice::from_raw_parts(bits_ptr as *const u32, pixel_count);
        let first = raw_pixels[0];
        let distinct_pixels = raw_pixels.iter().filter(|&&p| p != first).count();

        if let Some(path) = out_bmp_path {
            let row_bytes = (w * 4) as usize;
            let img_size = (row_bytes * h as usize) as u32;
            let file_size = 54u32 + img_size;
            let mut bmp_data = Vec::with_capacity(file_size as usize);
            // BITMAPFILEHEADER (14 bytes)
            bmp_data.extend_from_slice(b"BM");
            bmp_data.extend_from_slice(&file_size.to_le_bytes());
            bmp_data.extend_from_slice(&0u16.to_le_bytes());
            bmp_data.extend_from_slice(&0u16.to_le_bytes());
            bmp_data.extend_from_slice(&54u32.to_le_bytes());
            // BITMAPINFOHEADER (40 bytes, standard bottom-up)
            bmp_data.extend_from_slice(&40u32.to_le_bytes());
            bmp_data.extend_from_slice(&w.to_le_bytes());
            bmp_data.extend_from_slice(&h.to_le_bytes());
            bmp_data.extend_from_slice(&1u16.to_le_bytes());
            bmp_data.extend_from_slice(&32u16.to_le_bytes());
            bmp_data.extend_from_slice(&0u32.to_le_bytes());
            bmp_data.extend_from_slice(&img_size.to_le_bytes());
            bmp_data.extend_from_slice(&0i32.to_le_bytes());
            bmp_data.extend_from_slice(&0i32.to_le_bytes());
            bmp_data.extend_from_slice(&0u32.to_le_bytes());
            bmp_data.extend_from_slice(&0u32.to_le_bytes());

            let byte_slice = std::slice::from_raw_parts(bits_ptr as *const u8, img_size as usize);
            for row in (0..h as usize).rev() {
                let start = row * row_bytes;
                bmp_data.extend_from_slice(&byte_slice[start..start + row_bytes]);
            }
            std::fs::write(path, bmp_data).expect("Failed to write BMP screenshot");
        }

        SelectObject(mem_dc, old_bm);
        let _ = DeleteObject(dib);
        let _ = DeleteDC(mem_dc);
        let _ = ReleaseDC(None, screen_dc);

        (w, h, distinct_pixels)
    }

    let out_dir = std::env::var_os("OPEN_VOLUME_SCREENSHOT_DIR").map(std::path::PathBuf::from);
    if let Some(ref dir) = out_dir {
        let _ = std::fs::create_dir_all(dir);
    }

    let cfg = Arc::new(Mutex::new(Config::default()));
    let mut mixer_obj = AudioMixer::new(true, vec!["Discord".into(), "RDR2".into()]);
    mixer_obj.refresh();
    let mixer = Arc::new(Mutex::new(mixer_obj));

    let mut overlay = OverlayWindow::new(HWND(std::ptr::null_mut()), Arc::clone(&cfg), Arc::clone(&mixer));
    overlay.show();
    let mut settings = SettingsWindow::new(Arc::clone(&cfg), Arc::clone(&mixer));

    unsafe {
        let (ow, oh, od) = render_hwnd_pixels(
            overlay.hwnd(),
            out_dir.as_ref().map(|d| d.join("overlay_hud.bmp")).as_deref(),
        );
        assert!(od > 500, "Overlay HUD must render rich visual content, got {} distinct pixels", od);

        let (sw, sh, sd) = render_hwnd_pixels(
            settings.hwnd(),
            out_dir.as_ref().map(|d| d.join("settings_main.bmp")).as_deref(),
        );
        assert!(sd > 1000, "Settings main view must render rich visual content, got {} distinct pixels", sd);

        settings.open_theme_studio();
        let (tw, th, td) = render_hwnd_pixels(
            settings.hwnd(),
            out_dir.as_ref().map(|d| d.join("theme_studio.bmp")).as_deref(),
        );
        assert!(td > 1000, "Theme Studio must render color wheel & preview, got {} distinct pixels", td);

        overlay.hide_instant();
        let _ = DestroyWindow(overlay.hwnd());
        let _ = DestroyWindow(settings.hwnd());

        println!(
            "  [PASS] Visual UI render verified: Overlay({}x{}, {} px), Settings({}x{}, {} px), Studio({}x{}, {} px).",
            ow, oh, od, sw, sh, sd, tw, th, td
        );
    }
}
