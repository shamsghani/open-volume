use crate::audio::AudioMixer;
use crate::config::{hex_to_colorref, list_themes, BindingConfig, Config, Theme};
use crate::startup::{is_startup_enabled, set_startup_enabled};
use std::sync::{Arc, Mutex};
use windows::core::*;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

const WHEEL_SIZE: i32 = 176;
const WHEEL_X: i32 = 24;
const WHEEL_Y: i32 = 74;
const VAL_BAR_X: i32 = 214;
const VAL_BAR_Y: i32 = 74;
const VAL_BAR_W: i32 = 26;
const VAL_BAR_H: i32 = 176;

const THEME_ROLES: &[&str] = &[
    "Accent",
    "Window Bg",
    "Card Bg",
    "Selected Bg",
    "Primary Text",
    "Secondary Text",
    "Border",
    "Slider Track",
    "Danger / Mute",
    "Badge Text",
];

const BINDING_ACTIONS: &[(&str, &str)] = &[
    ("toggle_layer", "Toggle HUD Layer"),
    ("volume_up", "Volume Up (+)"),
    ("volume_down", "Volume Down (-)"),
    ("next_app", "Next App"),
    ("prev_app", "Previous App"),
    ("toggle_mute", "Toggle Mute"),
    ("toggle_mic_mute", "Global Mic Mute"),
    ("play_pause", "Play / Pause"),
    ("next_track", "Next Track"),
    ("exit_layer", "Exit HUD"),
];

const POSITIONS: &[(&str, &str, &str)] = &[
    ("top-left", "↖ Top-Left", "Top-Left"),
    ("top-center", "↑ Top-Center", "Top-Center"),
    ("top-right", "↗ Top-Right", "Top-Right"),
    ("bottom-left", "↙ Bottom-Left", "Bottom-Left"),
    ("bottom-center", "↓ Bottom-Center", "Bottom-Center"),
    ("bottom-right", "↘ Bottom-Right", "Bottom-Right"),
];

pub struct SettingsWindow {
    hwnd: HWND,
    config: Arc<Mutex<Config>>,
    mixer: Arc<Mutex<AudioMixer>>,
    recording_action: Option<String>,
    theme_editor_open: bool,
    draft_theme: Theme,
    selected_role: usize,
    wheel_h: f32,
    wheel_s: f32,
    wheel_v: f32,
    dragging_wheel: bool,
    dragging_val: bool,
    editing_name: bool,
    wheel_pixels: Vec<u32>,
    studio_status: Option<String>,
}

static mut SETTINGS_INSTANCE: Option<*mut SettingsWindow> = None;

impl SettingsWindow {
    pub fn new(config: Arc<Mutex<Config>>, mixer: Arc<Mutex<AudioMixer>>) -> Box<Self> {
        let draft_theme = {
            let cfg = config.lock().unwrap();
            Theme {
                id: "custom_1".to_string(),
                name: "My Custom Theme".to_string(),
                emoji: "🎨".to_string(),
                accent_color: cfg.appearance.accent_color.clone(),
                bg_color: cfg.appearance.bg_color.clone(),
                card_bg: cfg.appearance.card_bg.clone(),
                selected_bg: cfg.appearance.selected_bg.clone(),
                text_primary: cfg.appearance.text_primary.clone(),
                text_secondary: cfg.appearance.text_secondary.clone(),
                border_color: cfg.appearance.border_color.clone(),
                track_bg: cfg.appearance.track_bg.clone(),
                danger_color: cfg.appearance.danger_color.clone(),
                badge_text: cfg.appearance.badge_text.clone(),
            }
        };
        let (r, g, b) = hex_to_rgb(&draft_theme.accent_color);
        let (wheel_h, wheel_s, wheel_v) = rgb_to_hsv(r, g, b);

        let mut settings = Box::new(Self {
            hwnd: HWND(std::ptr::null_mut()),
            config,
            mixer,
            recording_action: None,
            theme_editor_open: false,
            draft_theme,
            selected_role: 0,
            wheel_h,
            wheel_s,
            wheel_v,
            dragging_wheel: false,
            dragging_val: false,
            editing_name: false,
            wheel_pixels: build_wheel_pixels(WHEEL_SIZE),
            studio_status: None,
        });

        settings.create_window();
        unsafe {
            SETTINGS_INSTANCE = Some(settings.as_mut() as *mut SettingsWindow);
        }
        settings
    }

    fn create_window(&mut self) {
        unsafe {
            let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
            let class_name = w!("OpenVolumeSettingsClass");
            let wnd_class = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                style: CS_HREDRAW | CS_VREDRAW,
                lpfnWndProc: Some(settings_wnd_proc),
                hInstance: hinst,
                lpszClassName: PCWSTR(class_name.as_ptr()),
                hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or(HCURSOR(std::ptr::null_mut())),
                hbrBackground: HBRUSH(std::ptr::null_mut()),
                ..Default::default()
            };

            RegisterClassExW(&wnd_class);

            let screen_w = GetSystemMetrics(SM_CXSCREEN);
            let screen_h = GetSystemMetrics(SM_CYSCREEN);
            let win_w = 640;
            let win_h = 785;
            let x = (screen_w - win_w) / 2;
            let y = (screen_h - win_h) / 2;

            let h_title = HSTRING::from(concat!(
                "Open-Volume v",
                env!("CARGO_PKG_VERSION"),
                " — Settings & Customization"
            ));
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_name.as_ptr()),
                PCWSTR(h_title.as_ptr()),
                WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX,
                x,
                y,
                win_w,
                win_h,
                None,
                None,
                hinst,
                None,
            );

            if let Ok(h) = hwnd {
                self.hwnd = h;
            }
        }
    }

    pub fn hwnd(&self) -> HWND {
        self.hwnd
    }

    pub fn show(&self) {
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(self.hwnd);
            let _ = InvalidateRect(self.hwnd, None, true);
        }
    }

    pub fn handle_key_down(&mut self, vk: u32) -> bool {
        if self.recording_action.is_none() {
            return false;
        }

        // Cancel on Escape if no modifiers are held
        if vk == VK_ESCAPE.0 as u32 {
            self.recording_action = None;
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
            return true;
        }

        // Ignore standalone modifier presses (wait for the actual key)
        if vk == VK_CONTROL.0 as u32
            || vk == VK_LCONTROL.0 as u32
            || vk == VK_RCONTROL.0 as u32
            || vk == VK_MENU.0 as u32
            || vk == VK_LMENU.0 as u32
            || vk == VK_RMENU.0 as u32
            || vk == VK_SHIFT.0 as u32
            || vk == VK_LSHIFT.0 as u32
            || vk == VK_RSHIFT.0 as u32
            || vk == VK_LWIN.0 as u32
            || vk == VK_RWIN.0 as u32
        {
            return true;
        }

        let ctrl = unsafe { (GetKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0 };
        let alt = unsafe { (GetKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
        let shift = unsafe { (GetKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0 };
        let win = unsafe {
            ((GetKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0)
                || ((GetKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0)
        };

        let display = format_binding_display(ctrl, alt, shift, win, vk);

        if let Some(act) = self.recording_action.take() {
            let mut cfg = self.config.lock().unwrap();
            cfg.custom_bindings.insert(
                act,
                BindingConfig {
                    vk,
                    ctrl,
                    alt,
                    shift,
                    win,
                    display,
                },
            );
            cfg.save();
            crate::hook::KeyboardHook::update_config(cfg.clone());
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
        }

        true
    }

    pub fn open_theme_studio(&mut self) {
        let cfg = self.config.lock().unwrap();
        let next_idx = cfg.custom_themes.len() + 1;
        let existing_custom = cfg
            .custom_themes
            .iter()
            .find(|t| t.id.eq_ignore_ascii_case(&cfg.appearance.theme))
            .cloned();
        self.draft_theme = existing_custom.unwrap_or_else(|| Theme {
            id: format!("custom_{}", next_idx),
            name: format!("Custom Theme {}", next_idx),
            emoji: "🎨".to_string(),
            accent_color: cfg.appearance.accent_color.clone(),
            bg_color: cfg.appearance.bg_color.clone(),
            card_bg: cfg.appearance.card_bg.clone(),
            selected_bg: cfg.appearance.selected_bg.clone(),
            text_primary: cfg.appearance.text_primary.clone(),
            text_secondary: cfg.appearance.text_secondary.clone(),
            border_color: cfg.appearance.border_color.clone(),
            track_bg: cfg.appearance.track_bg.clone(),
            danger_color: cfg.appearance.danger_color.clone(),
            badge_text: cfg.appearance.badge_text.clone(),
        });
        drop(cfg);
        self.selected_role = 0;
        self.sync_hsv_from_role();
        self.editing_name = false;
        self.studio_status = None;
        self.theme_editor_open = true;
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn sync_hsv_from_role(&mut self) {
        let hex = get_role_hex(&self.draft_theme, self.selected_role);
        let (r, g, b) = hex_to_rgb(hex);
        let (h, s, v) = rgb_to_hsv(r, g, b);
        self.wheel_h = h;
        self.wheel_s = s;
        self.wheel_v = v;
    }

    fn apply_hsv_to_role(&mut self) {
        let (r, g, b) = hsv_to_rgb(self.wheel_h, self.wheel_s, self.wheel_v);
        let hex = rgb_to_hex(r, g, b);
        set_role_hex(&mut self.draft_theme, self.selected_role, hex);
        self.studio_status = None;
    }

    fn handle_wheel_point(&mut self, x: i32, y: i32) {
        let cx = WHEEL_X as f32 + WHEEL_SIZE as f32 / 2.0;
        let cy = WHEEL_Y as f32 + WHEEL_SIZE as f32 / 2.0;
        let radius = (WHEEL_SIZE as f32 / 2.0) - 4.0;
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        let dist = (dx * dx + dy * dy).sqrt();
        let s = (dist / radius).clamp(0.0, 1.0);
        let mut h = dy.atan2(dx).to_degrees();
        if h < 0.0 {
            h += 360.0;
        }
        self.wheel_h = h;
        self.wheel_s = s;
        if self.wheel_v < 0.08 {
            self.wheel_v = 1.0;
        }
        self.apply_hsv_to_role();
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn handle_val_point(&mut self, y: i32) {
        let rel = ((y - VAL_BAR_Y) as f32 / VAL_BAR_H as f32).clamp(0.0, 1.0);
        self.wheel_v = 1.0 - rel;
        self.apply_hsv_to_role();
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn handle_mouse_move(&mut self, x: i32, y: i32) {
        if !self.theme_editor_open {
            return;
        }
        if self.dragging_wheel {
            self.handle_wheel_point(x, y);
        } else if self.dragging_val {
            self.handle_val_point(y);
        }
    }

    fn handle_mouse_up(&mut self) {
        if self.dragging_wheel || self.dragging_val {
            self.dragging_wheel = false;
            self.dragging_val = false;
            unsafe {
                let _ = ReleaseCapture();
            }
        }
    }

    fn handle_char(&mut self, ch: u32) -> bool {
        if !self.theme_editor_open || !self.editing_name {
            return false;
        }
        if ch == 8 {
            // Backspace
            self.draft_theme.name.pop();
        } else if ch == 13 || ch == 27 {
            // Enter or Escape
            self.editing_name = false;
        } else if let Some(c) = char::from_u32(ch) {
            if !c.is_control() && self.draft_theme.name.chars().count() < 24 {
                self.draft_theme.name.push(c);
            }
        }
        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
        true
    }

    fn handle_click(&mut self, x: i32, y: i32) {
        if self.theme_editor_open {
            self.handle_studio_click(x, y);
            return;
        }

        let mut rect = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rect);
        }
        let width = rect.right - rect.left;

        // 1. GitHub button (x: width - 24 - 120..width - 24, y: 16..46)
        let gh_x = width - 24 - 120;
        if x >= gh_x && x <= gh_x + 120 && (16..=46).contains(&y) {
            unsafe {
                ShellExecuteW(
                    None,
                    w!("open"),
                    w!("https://github.com/shamsghani/open-volume"),
                    None,
                    None,
                    SW_SHOWNORMAL,
                );
            }
            return;
        }

        // 1b. Theme Studio button (x: width - 24 - 130..width - 24, y: 64..88)
        let studio_x = width - 24 - 130;
        if x >= studio_x && x <= studio_x + 130 && (64..=88).contains(&y) {
            self.open_theme_studio();
            return;
        }

        let themes = list_themes();
        let mut cfg = self.config.lock().unwrap();

        // 2. Theme grid clicks (y: 92..168)
        let theme_w = (width - 48 - 3 * 8) / 4;
        let theme_h = 32;
        for (idx, t) in themes.iter().enumerate() {
            let r = (idx / 4) as i32;
            let c = (idx % 4) as i32;
            let btn_x = 24 + c * (theme_w + 8);
            let btn_y = 92 + r * (theme_h + 6);
            if x >= btn_x && x <= btn_x + theme_w && y >= btn_y && y <= btn_y + theme_h {
                cfg.apply_theme(&t.id);
                cfg.save();
                drop(cfg);
                crate::overlay::refresh_overlay_position();
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, true);
                }
                return;
            }
        }

        // 3. HUD Position Screen Rectangle (y: 206..302, 6 options)
        let frame_x = 24;
        let frame_y = 206;
        let frame_w = 340;
        let cell_w = (frame_w - 16 - 2 * 6) / 3;
        let cell_h = 36;

        for (idx, (pos_id, _, _)) in POSITIONS.iter().enumerate() {
            let row = (idx / 3) as i32;
            let col = (idx % 3) as i32;
            let cx = frame_x + 8 + col * (cell_w + 6);
            let cy = frame_y + 8 + row * (cell_h + 6);

            if x >= cx && x <= cx + cell_w && y >= cy && y <= cy + cell_h {
                cfg.appearance.position = pos_id.to_string();
                cfg.save();
                drop(cfg);
                crate::overlay::refresh_overlay_position();
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, true);
                }
                return;
            }
        }

        // 4. Reset Defaults Button (x: width - 24 - 130..width - 24, y: 318..346)
        let reset_x = width - 24 - 130;
        if x >= reset_x && x <= reset_x + 130 && (318..=346).contains(&y) {
            cfg.custom_bindings = Config::default().custom_bindings;
            cfg.save();
            crate::hook::KeyboardHook::update_config(cfg.clone());
            self.recording_action = None;
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
            return;
        }

        // 5. Keybinding rows (y: 352..500)
        let col_w = (width - 48 - 18) / 2;
        let btn_w = 110;
        let btn_h = 24;

        for (idx, (act_key, _)) in BINDING_ACTIONS.iter().enumerate() {
            let col_idx = (idx / 5) as i32;
            let row_idx = (idx % 5) as i32;
            let col_x = if col_idx == 0 { 24 } else { 24 + col_w + 18 };
            let row_y = 352 + row_idx * 28;
            let bx = col_x + col_w - btn_w;
            let by = row_y - 2;

            if x >= bx && x <= bx + btn_w && y >= by && y <= by + btn_h {
                self.recording_action = Some(act_key.to_string());
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, true);
                }
                return;
            }
        }

        // If clicked outside while recording, cancel recording
        if self.recording_action.is_some() {
            self.recording_action = None;
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
        }

        // 6. Option checkboxes (y: 554..684)
        if (554..=684).contains(&y) {
            if (554..=576).contains(&y) {
                cfg.behavior.follow_focus = !cfg.behavior.follow_focus;
            } else if (580..=602).contains(&y) {
                cfg.volume.perceptual_curve = !cfg.volume.perceptual_curve;
                let mut mixer = self.mixer.lock().unwrap();
                mixer.set_perceptual_curve(cfg.volume.perceptual_curve);
                mixer.refresh();
                crate::overlay::refresh_overlay_display();
            } else if (606..=628).contains(&y) {
                cfg.volume.windows_volume_readout = !cfg.volume.windows_volume_readout;
                crate::overlay::refresh_overlay_display();
            } else if (632..=654).contains(&y) {
                cfg.behavior.numpad_media_keys = !cfg.behavior.numpad_media_keys;
            } else if (658..=682).contains(&y) {
                let cur = is_startup_enabled();
                let _ = set_startup_enabled(!cur);
                cfg.behavior.start_on_boot = !cur;
            }
            cfg.save();
            crate::hook::KeyboardHook::update_config(cfg.clone());
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, true);
            }
        }
    }

    fn paint(&self, hdc: HDC) {
        if self.theme_editor_open {
            self.paint_studio(hdc);
            return;
        }
        unsafe {
            let mut rect = RECT::default();
            GetClientRect(self.hwnd, &mut rect);
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;

            // Double-buffer via memory DC for flicker-free rendering
            let mem_dc = CreateCompatibleDC(hdc);
            let mem_bm = CreateCompatibleBitmap(hdc, width, height);
            let old_bm = SelectObject(mem_dc, mem_bm);

            let cfg = self.config.lock().unwrap().clone();
            let app_cfg = &cfg.appearance;

            // Dynamic theme colors applied everywhere!
            let bg_col = hex_to_colorref(&app_cfg.bg_color);
            let card_col = hex_to_colorref(&app_cfg.card_bg);
            let sel_col = hex_to_colorref(&app_cfg.selected_bg);
            let accent_col = hex_to_colorref(&app_cfg.accent_color);
            let text_prim = hex_to_colorref(&app_cfg.text_primary);
            let text_sec = hex_to_colorref(&app_cfg.text_secondary);
            let border_col = hex_to_colorref(&app_cfg.border_color);

            // 1. Window Background
            let bg_brush = CreateSolidBrush(COLORREF(bg_col));
            FillRect(mem_dc, &rect, bg_brush);
            DeleteObject(bg_brush);

            SetBkMode(mem_dc, TRANSPARENT);

            let font_h1 = create_font("Segoe UI", 17, true);
            let font_h2 = create_font("Segoe UI", 12, true);
            let font_body = create_font("Segoe UI", 10, false);
            let font_bold = create_font("Segoe UI", 10, true);
            let font_small = create_font("Segoe UI", 9, false);

            // Header Section
            SelectObject(mem_dc, font_h1);
            SetTextColor(mem_dc, COLORREF(text_prim));
            draw_text(mem_dc, "Open Volume — Settings & Customization", 24, 16, width - 160, 26);

            SelectObject(mem_dc, font_body);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(
                mem_dc,
                concat!(
                    "v",
                    env!("CARGO_PKG_VERSION"),
                    "  •  Native Win32 audio mixer, HUD overlay, and macropad layer."
                ),
                24,
                44,
                width - 160,
                18,
            );

            // GitHub Button (Header right)
            let gh_x = width - 24 - 120;
            let gh_brush = CreateSolidBrush(COLORREF(card_col));
            let gh_pen = CreatePen(PS_SOLID, 1, COLORREF(accent_col));
            SelectObject(mem_dc, gh_brush);
            SelectObject(mem_dc, gh_pen);
            RoundRect(mem_dc, gh_x, 16, gh_x + 120, 46, 6, 6);
            DeleteObject(gh_brush);
            DeleteObject(gh_pen);

            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "⭐ View GitHub", gh_x + 16, 23, 100, 18);

            // Section 1: Themes
            SelectObject(mem_dc, font_h2);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "🎨 THEME PALETTES", 24, 70, 170, 18);

            // Custom Theme Studio Button (Section 1 right)
            let studio_x = width - 24 - 130;
            let st_brush = CreateSolidBrush(COLORREF(card_col));
            let st_pen = CreatePen(PS_SOLID, 1, COLORREF(accent_col));
            SelectObject(mem_dc, st_brush);
            SelectObject(mem_dc, st_pen);
            RoundRect(mem_dc, studio_x, 64, studio_x + 130, 88, 6, 6);
            DeleteObject(st_brush);
            DeleteObject(st_pen);

            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "🎨 Theme Studio", studio_x + 12, 68, 110, 18);

            let cur_theme = &app_cfg.theme;
            let themes = list_themes();
            if let Some(custom) = cfg.custom_themes.iter().find(|t| t.id.eq_ignore_ascii_case(cur_theme)) {
                SelectObject(mem_dc, font_small);
                SetTextColor(mem_dc, COLORREF(text_sec));
                let active_txt = format!("Active: ★ {}", custom.name);
                draw_text(mem_dc, &active_txt, 196, 71, studio_x - 204, 16);
            }
            let theme_w = (width - 48 - 3 * 8) / 4;
            let theme_h = 32;

            for (idx, t) in themes.iter().enumerate() {
                let r = (idx / 4) as i32;
                let c = (idx % 4) as i32;
                let btn_x = 24 + c * (theme_w + 8);
                let btn_y = 92 + r * (theme_h + 6);
                let is_sel = t.id.eq_ignore_ascii_case(cur_theme);

                let btn_bg = if is_sel { sel_col } else { card_col };
                let b_col = if is_sel { accent_col } else { border_col };

                let brush = CreateSolidBrush(COLORREF(btn_bg));
                let pen = CreatePen(PS_SOLID, if is_sel { 2 } else { 1 }, COLORREF(b_col));
                SelectObject(mem_dc, brush);
                SelectObject(mem_dc, pen);
                RoundRect(mem_dc, btn_x, btn_y, btn_x + theme_w, btn_y + theme_h, 6, 6);
                DeleteObject(brush);
                DeleteObject(pen);

                SelectObject(mem_dc, font_bold);
                SetTextColor(mem_dc, if is_sel { COLORREF(accent_col) } else { COLORREF(text_prim) });
                let label = format!("{} {}", t.emoji, t.name);
                draw_text(mem_dc, &label, btn_x + 8, btn_y + 8, theme_w - 16, 18);
            }

            // Section 2: HUD Position (Illustrated Monitor Rectangle with all 6 positions)
            SelectObject(mem_dc, font_h2);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "📐 HUD SCREEN POSITION", 24, 182, 220, 18);

            let frame_x = 24;
            let frame_y = 206;
            let frame_w = 340;
            let frame_h = 96;

            // Monitor Outer Frame
            let frame_brush = CreateSolidBrush(COLORREF(card_col));
            let frame_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
            SelectObject(mem_dc, frame_brush);
            SelectObject(mem_dc, frame_pen);
            RoundRect(mem_dc, frame_x, frame_y, frame_x + frame_w, frame_y + frame_h, 8, 8);
            DeleteObject(frame_brush);
            DeleteObject(frame_pen);

            let cell_w = (frame_w - 16 - 2 * 6) / 3;
            let cell_h = 36;
            let cur_pos = app_cfg.position.to_lowercase();

            for (idx, (pos_id, icon_label, _)) in POSITIONS.iter().enumerate() {
                let row = (idx / 3) as i32;
                let col = (idx % 3) as i32;
                let cx = frame_x + 8 + col * (cell_w + 6);
                let cy = frame_y + 8 + row * (cell_h + 6);
                let is_sel = pos_id.eq_ignore_ascii_case(&cur_pos);

                let cell_bg = if is_sel { sel_col } else { bg_col };
                let cell_border = if is_sel { accent_col } else { border_col };

                let brush = CreateSolidBrush(COLORREF(cell_bg));
                let pen = CreatePen(PS_SOLID, if is_sel { 2 } else { 1 }, COLORREF(cell_border));
                SelectObject(mem_dc, brush);
                SelectObject(mem_dc, pen);
                RoundRect(mem_dc, cx, cy, cx + cell_w, cy + cell_h, 4, 4);
                DeleteObject(brush);
                DeleteObject(pen);

                SelectObject(mem_dc, font_bold);
                SetTextColor(mem_dc, if is_sel { COLORREF(accent_col) } else { COLORREF(text_sec) });
                draw_text(mem_dc, icon_label, cx + 8, cy + 9, cell_w - 16, 18);
            }

            // Right side of monitor rectangle: Position info & explanation
            let info_x = frame_x + frame_w + 16;
            let info_w = width - info_x - 24;

            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(mem_dc, "Active Dock Anchor:", info_x, frame_y + 8, info_w, 16);

            SelectObject(mem_dc, font_h2);
            SetTextColor(mem_dc, COLORREF(accent_col));
            let active_display_name = POSITIONS
                .iter()
                .find(|(id, _, _)| id.eq_ignore_ascii_case(&cur_pos))
                .map(|(_, _, name)| *name)
                .unwrap_or("Top-Center");
            draw_text(mem_dc, active_display_name, info_x, frame_y + 26, info_w, 20);

            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text_wrapped(
                mem_dc,
                "Click any anchor inside the monitor frame to dock the HUD overlay to that screen edge.",
                info_x,
                frame_y + 50,
                info_w,
                44,
            );

            // Section 3: Custom Shortcuts & Keybindings
            SelectObject(mem_dc, font_h2);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "⌨️ CUSTOM KEYBINDINGS & SHORTCUTS", 24, 322, 320, 18);

            // Reset Defaults Button
            let reset_x = width - 24 - 130;
            let r_brush = CreateSolidBrush(COLORREF(card_col));
            let r_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
            SelectObject(mem_dc, r_brush);
            SelectObject(mem_dc, r_pen);
            RoundRect(mem_dc, reset_x, 318, reset_x + 130, 346, 4, 4);
            DeleteObject(r_brush);
            DeleteObject(r_pen);

            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(mem_dc, "🔄 Reset Defaults", reset_x + 14, 324, 110, 18);

            // Keybinding Table (2 columns of 5 actions)
            let col_w = (width - 48 - 18) / 2;
            let btn_w = 110;
            let btn_h = 24;

            for (idx, (act_key, act_name)) in BINDING_ACTIONS.iter().enumerate() {
                let col_idx = (idx / 5) as i32;
                let row_idx = (idx % 5) as i32;
                let col_x = if col_idx == 0 { 24 } else { 24 + col_w + 18 };
                let row_y = 352 + row_idx * 28;
                let bx = col_x + col_w - btn_w;
                let by = row_y - 2;

                // Action label
                SelectObject(mem_dc, font_bold);
                SetTextColor(mem_dc, COLORREF(text_prim));
                draw_text(mem_dc, act_name, col_x, row_y + 2, col_w - btn_w - 8, 18);

                // Button
                let is_recording = self.recording_action.as_deref() == Some(*act_key);
                let btn_bg = if is_recording { sel_col } else { card_col };
                let btn_border = if is_recording { accent_col } else { border_col };

                let b_brush = CreateSolidBrush(COLORREF(btn_bg));
                let b_pen = CreatePen(PS_SOLID, if is_recording { 2 } else { 1 }, COLORREF(btn_border));
                SelectObject(mem_dc, b_brush);
                SelectObject(mem_dc, b_pen);
                RoundRect(mem_dc, bx, by, bx + btn_w, by + btn_h, 4, 4);
                DeleteObject(b_brush);
                DeleteObject(b_pen);

                let display_str = if is_recording {
                    "[ Press Key... ]".to_string()
                } else {
                    cfg.custom_bindings
                        .get(*act_key)
                        .map(|b| b.display.clone())
                        .unwrap_or_else(|| "None".to_string())
                };

                SelectObject(mem_dc, font_bold);
                SetTextColor(mem_dc, COLORREF(accent_col));
                draw_text(mem_dc, &display_str, bx + 6, by + 4, btn_w - 12, 18);
            }

            // Hint under keybindings
            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(
                mem_dc,
                "💡 Click any shortcut button, then press your desired key or combination. Press Escape to cancel.",
                24,
                502,
                width - 48,
                16,
            );

            // Section 4: Options & Behavior
            SelectObject(mem_dc, font_h2);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "⚙️ OPTIONS & BEHAVIOR", 24, 530, 220, 18);

            let options = [
                (cfg.behavior.follow_focus, "Follow Focus (Auto-select active foreground window on layer activation)"),
                (cfg.volume.perceptual_curve, "Perceptual Logarithmic Volume Curve (Natural acoustic human hearing response)"),
                (cfg.volume.windows_volume_readout, "Match Windows Volume Readout (Show Windows linear % instead of dB-adjusted %)"),
                (cfg.behavior.numpad_media_keys, "Numpad Media Keys (7 = Prev Track, 9 = Next Track, 3 = Play / Pause)"),
                (is_startup_enabled(), "Start automatically on Windows login (High Integrity / No UAC prompt)"),
            ];

            let mut opt_y = 554;
            for (checked, desc) in options {
                let check_char = if checked { "☑" } else { "☐" };
                SelectObject(mem_dc, font_bold);
                SetTextColor(mem_dc, if checked { COLORREF(accent_col) } else { COLORREF(text_sec) });
                draw_text(mem_dc, check_char, 24, opt_y, 20, 18);

                SelectObject(mem_dc, font_body);
                SetTextColor(mem_dc, COLORREF(text_prim));
                draw_text(mem_dc, desc, 48, opt_y, width - 60, 18);
                opt_y += 26;
            }

            // Footer note + Version badge
            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(
                mem_dc,
                "Settings and keybindings are automatically saved to config.json.",
                24,
                height - 30,
                width - 120,
                16,
            );
            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(
                mem_dc,
                concat!("v", env!("CARGO_PKG_VERSION")),
                width - 84,
                height - 30,
                60,
                16,
            );

            // Blit to screen and cleanup
            let _ = BitBlt(hdc, 0, 0, width, height, mem_dc, 0, 0, SRCCOPY);

            SelectObject(mem_dc, old_bm);
            DeleteObject(mem_bm);
            DeleteDC(mem_dc);

            DeleteObject(font_h1);
            DeleteObject(font_h2);
            DeleteObject(font_body);
            DeleteObject(font_bold);
            DeleteObject(font_small);
        }
    }

    fn handle_studio_click(&mut self, x: i32, y: i32) {
        let mut rect = RECT::default();
        unsafe {
            GetClientRect(self.hwnd, &mut rect);
        }
        let width = rect.right - rect.left;
        self.editing_name = false;

        // 1. Back to Settings button (x: width - 154..width - 24, y: 16..46)
        let back_x = width - 154;
        if x >= back_x && x <= back_x + 130 && (16..=46).contains(&y) {
            self.theme_editor_open = false;
            self.studio_status = None;
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
            return;
        }

        // 2. Color Wheel hit test
        let cx = WHEEL_X as f32 + WHEEL_SIZE as f32 / 2.0;
        let cy = WHEEL_Y as f32 + WHEEL_SIZE as f32 / 2.0;
        let radius = WHEEL_SIZE as f32 / 2.0;
        let dx = x as f32 - cx;
        let dy = y as f32 - cy;
        if (dx * dx + dy * dy).sqrt() <= radius {
            self.dragging_wheel = true;
            unsafe {
                SetCapture(self.hwnd);
            }
            self.handle_wheel_point(x, y);
            return;
        }

        // 3. Brightness / Value bar hit test
        if x >= VAL_BAR_X && x <= VAL_BAR_X + VAL_BAR_W && y >= VAL_BAR_Y && y <= VAL_BAR_Y + VAL_BAR_H {
            self.dragging_val = true;
            unsafe {
                SetCapture(self.hwnd);
            }
            self.handle_val_point(y);
            return;
        }

        // 4. Auto-Harmonize Palette button (x: 24..240, y: 308..340)
        if (24..=240).contains(&x) && (308..=340).contains(&y) {
            auto_harmonize_from_accent(&mut self.draft_theme);
            self.sync_hsv_from_role();
            self.studio_status = Some("Palette harmonized from accent!".to_string());
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
            return;
        }

        // 5. Theme Name input box (x: 24..240, y: 374..404)
        if (24..=240).contains(&x) && (374..=404).contains(&y) {
            self.editing_name = true;
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
            return;
        }

        // 6. Save & Apply Theme button (x: 24..240, y: 416..450)
        if (24..=240).contains(&x) && (416..=450).contains(&y) {
            let trimmed = self.draft_theme.name.trim().to_string();
            if trimmed.is_empty() {
                self.draft_theme.name = "Custom Theme".to_string();
            } else {
                self.draft_theme.name = trimmed;
            }
            let slug: String = self
                .draft_theme
                .name
                .to_lowercase()
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect();
            self.draft_theme.id = format!("custom_{}", slug.trim_matches('_'));
            if self.draft_theme.id == "custom_" {
                self.draft_theme.id = "custom_theme".to_string();
            }

            let mut cfg = self.config.lock().unwrap();
            cfg.save_custom_theme(self.draft_theme.clone());
            cfg.save();
            drop(cfg);
            crate::overlay::refresh_overlay_display();
            self.studio_status = Some("Saved & Applied!".to_string());
            unsafe {
                let _ = InvalidateRect(self.hwnd, None, false);
            }
            return;
        }

        // 7. Color Role Selector grid (x: 268..width - 24, y: 74..254)
        let right_x = 268;
        let right_w = width - right_x - 24;
        let role_w = (right_w - 8) / 2;
        let role_h = 32;
        for idx in 0..THEME_ROLES.len() {
            let r = (idx / 2) as i32;
            let c = (idx % 2) as i32;
            let rx = right_x + c * (role_w + 8);
            let ry = 74 + r * (role_h + 4);
            if x >= rx && x <= rx + role_w && y >= ry && y <= ry + role_h {
                self.selected_role = idx;
                self.sync_hsv_from_role();
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                return;
            }
        }

        // 8. Saved Custom Themes list (y: 496..690)
        let custom_themes = self.config.lock().unwrap().custom_themes.clone();
        let card_w = (width - 48 - 10) / 2;
        let card_h = 34;
        for (idx, ct) in custom_themes.iter().take(8).enumerate() {
            let r = (idx / 2) as i32;
            let c = (idx % 2) as i32;
            let cx_card = 24 + c * (card_w + 10);
            let cy_card = 496 + r * (card_h + 6);
            if x >= cx_card && x <= cx_card + card_w && y >= cy_card && y <= cy_card + card_h {
                // Delete button on far right of card
                let del_x = cx_card + card_w - 28;
                if x >= del_x {
                    let mut cfg = self.config.lock().unwrap();
                    cfg.delete_custom_theme(&ct.id);
                    cfg.save();
                    drop(cfg);
                    crate::overlay::refresh_overlay_display();
                    self.studio_status = Some(format!("Deleted '{}'", ct.name));
                } else {
                    // Load into editor & apply
                    self.draft_theme = ct.clone();
                    self.sync_hsv_from_role();
                    let mut cfg = self.config.lock().unwrap();
                    cfg.apply_theme(&ct.id);
                    cfg.save();
                    drop(cfg);
                    crate::overlay::refresh_overlay_display();
                    self.studio_status = Some(format!("Loaded '{}'", ct.name));
                }
                unsafe {
                    let _ = InvalidateRect(self.hwnd, None, false);
                }
                return;
            }
        }

        unsafe {
            let _ = InvalidateRect(self.hwnd, None, false);
        }
    }

    fn paint_studio(&self, hdc: HDC) {
        unsafe {
            let mut rect = RECT::default();
            GetClientRect(self.hwnd, &mut rect);
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;

            let mem_dc = CreateCompatibleDC(hdc);
            let mem_bm = CreateCompatibleBitmap(hdc, width, height);
            let old_bm = SelectObject(mem_dc, mem_bm);

            let cfg = self.config.lock().unwrap().clone();
            let app_cfg = &cfg.appearance;

            let bg_col = hex_to_colorref(&app_cfg.bg_color);
            let card_col = hex_to_colorref(&app_cfg.card_bg);
            let sel_col = hex_to_colorref(&app_cfg.selected_bg);
            let accent_col = hex_to_colorref(&app_cfg.accent_color);
            let text_prim = hex_to_colorref(&app_cfg.text_primary);
            let text_sec = hex_to_colorref(&app_cfg.text_secondary);
            let border_col = hex_to_colorref(&app_cfg.border_color);

            let bg_brush = CreateSolidBrush(COLORREF(bg_col));
            FillRect(mem_dc, &rect, bg_brush);
            DeleteObject(bg_brush);
            SetBkMode(mem_dc, TRANSPARENT);

            let font_h1 = create_font("Segoe UI", 16, true);
            let font_h2 = create_font("Segoe UI", 11, true);
            let font_body = create_font("Segoe UI", 10, false);
            let font_bold = create_font("Segoe UI", 10, true);
            let font_small = create_font("Segoe UI", 9, false);

            // Header
            SelectObject(mem_dc, font_h1);
            SetTextColor(mem_dc, COLORREF(text_prim));
            draw_text(mem_dc, "🎨 Custom Theme Studio", 24, 16, width - 190, 26);

            SelectObject(mem_dc, font_body);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(mem_dc, "Pick colors on the HSV wheel, harmonize, and preview live.", 24, 42, width - 190, 18);

            // Back button
            let back_x = width - 154;
            let back_brush = CreateSolidBrush(COLORREF(card_col));
            let back_pen = CreatePen(PS_SOLID, 1, COLORREF(accent_col));
            SelectObject(mem_dc, back_brush);
            SelectObject(mem_dc, back_pen);
            RoundRect(mem_dc, back_x, 16, back_x + 130, 46, 6, 6);
            DeleteObject(back_brush);
            DeleteObject(back_pen);
            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "← Back to Settings", back_x + 12, 23, 112, 18);

            // Left Column: HSV Color Wheel (DIB)
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: WHEEL_SIZE,
                    biHeight: -WHEEL_SIZE, // top-down
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let wheel_rgn = CreateEllipticRgn(WHEEL_X + 2, WHEEL_Y + 2, WHEEL_X + WHEEL_SIZE - 2, WHEEL_Y + WHEEL_SIZE - 2);
            SelectClipRgn(mem_dc, wheel_rgn);
            SetDIBitsToDevice(
                mem_dc,
                WHEEL_X,
                WHEEL_Y,
                WHEEL_SIZE as u32,
                WHEEL_SIZE as u32,
                0,
                0,
                0,
                WHEEL_SIZE as u32,
                self.wheel_pixels.as_ptr() as *const _,
                &bmi,
                DIB_RGB_COLORS,
            );
            SelectClipRgn(mem_dc, None);
            DeleteObject(wheel_rgn);

            // Crisp ring around wheel
            let hollow = GetStockObject(HOLLOW_BRUSH);
            let ring_pen = CreatePen(PS_SOLID, 2, COLORREF(border_col));
            SelectObject(mem_dc, hollow);
            SelectObject(mem_dc, ring_pen);
            let _ = Ellipse(
                mem_dc,
                WHEEL_X + 2,
                WHEEL_Y + 2,
                WHEEL_X + WHEEL_SIZE - 2,
                WHEEL_Y + WHEEL_SIZE - 2,
            );
            DeleteObject(ring_pen);

            // Crosshair on wheel at (wheel_h, wheel_s)
            let rad_ang = self.wheel_h.to_radians();
            let r_px = self.wheel_s * ((WHEEL_SIZE as f32 / 2.0) - 4.0);
            let px = (WHEEL_X as f32 + WHEEL_SIZE as f32 / 2.0 + rad_ang.cos() * r_px).round() as i32;
            let py = (WHEEL_Y as f32 + WHEEL_SIZE as f32 / 2.0 + rad_ang.sin() * r_px).round() as i32;
            let ch_pen = CreatePen(PS_SOLID, 2, COLORREF(0x00FFFFFF));
            let ch_pen_in = CreatePen(PS_SOLID, 1, COLORREF(0x00000000));
            SelectObject(mem_dc, hollow);
            SelectObject(mem_dc, ch_pen);
            let _ = Ellipse(mem_dc, px - 6, py - 6, px + 6, py + 6);
            SelectObject(mem_dc, ch_pen_in);
            let _ = Ellipse(mem_dc, px - 5, py - 5, px + 5, py + 5);
            DeleteObject(ch_pen);
            DeleteObject(ch_pen_in);

            // Value / Brightness vertical bar
            for step in 0..VAL_BAR_H {
                let v = 1.0 - (step as f32 / (VAL_BAR_H - 1) as f32);
                let (r, g, b) = hsv_to_rgb(self.wheel_h, self.wheel_s, v);
                let cref = ((b as u32) << 16) | ((g as u32) << 8) | (r as u32);
                let row_brush = CreateSolidBrush(COLORREF(cref));
                let row_rect = RECT {
                    left: VAL_BAR_X,
                    top: VAL_BAR_Y + step,
                    right: VAL_BAR_X + VAL_BAR_W,
                    bottom: VAL_BAR_Y + step + 1,
                };
                FillRect(mem_dc, &row_rect, row_brush);
                DeleteObject(row_brush);
            }
            let vb_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
            SelectObject(mem_dc, hollow);
            SelectObject(mem_dc, vb_pen);
            let _ = Rectangle(mem_dc, VAL_BAR_X, VAL_BAR_Y, VAL_BAR_X + VAL_BAR_W, VAL_BAR_Y + VAL_BAR_H);
            DeleteObject(vb_pen);

            // Value thumb indicator
            let thumb_y = VAL_BAR_Y + ((1.0 - self.wheel_v) * (VAL_BAR_H - 1) as f32).round() as i32;
            let th_pen = CreatePen(PS_SOLID, 2, COLORREF(0x00FFFFFF));
            SelectObject(mem_dc, th_pen);
            MoveToEx(mem_dc, VAL_BAR_X - 3, thumb_y, None);
            LineTo(mem_dc, VAL_BAR_X + VAL_BAR_W + 3, thumb_y);
            DeleteObject(th_pen);

            // Active Swatch + Hex readout (y: 264..298)
            let cur_hex = get_role_hex(&self.draft_theme, self.selected_role);
            let cur_cref = hex_to_colorref(cur_hex);
            let sw_brush = CreateSolidBrush(COLORREF(cur_cref));
            let sw_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
            SelectObject(mem_dc, sw_brush);
            SelectObject(mem_dc, sw_pen);
            RoundRect(mem_dc, 24, 264, 62, 298, 6, 6);
            DeleteObject(sw_brush);
            DeleteObject(sw_pen);

            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(text_prim));
            let role_lbl = format!("{}: {}", THEME_ROLES[self.selected_role], cur_hex);
            draw_text(mem_dc, &role_lbl, 70, 266, 174, 16);

            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(text_sec));
            let hsv_lbl = format!(
                "H:{:.0}°  S:{:.0}%  V:{:.0}%",
                self.wheel_h,
                self.wheel_s * 100.0,
                self.wheel_v * 100.0
            );
            draw_text(mem_dc, &hsv_lbl, 70, 283, 174, 14);

            // Auto-Harmonize Button (y: 308..340)
            let harm_brush = CreateSolidBrush(COLORREF(sel_col));
            let harm_pen = CreatePen(PS_SOLID, 1, COLORREF(accent_col));
            SelectObject(mem_dc, harm_brush);
            SelectObject(mem_dc, harm_pen);
            RoundRect(mem_dc, 24, 308, 240, 340, 6, 6);
            DeleteObject(harm_brush);
            DeleteObject(harm_pen);
            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "✨ Auto-Harmonize Palette", 36, 316, 196, 18);

            // Theme Name Input (y: 354..404)
            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(text_sec));
            draw_text(mem_dc, "Theme Name (click to type):", 24, 354, 216, 16);

            let name_brush = CreateSolidBrush(COLORREF(card_col));
            let name_pen = CreatePen(
                PS_SOLID,
                if self.editing_name { 2 } else { 1 },
                COLORREF(if self.editing_name { accent_col } else { border_col }),
            );
            SelectObject(mem_dc, name_brush);
            SelectObject(mem_dc, name_pen);
            RoundRect(mem_dc, 24, 374, 240, 404, 6, 6);
            DeleteObject(name_brush);
            DeleteObject(name_pen);
            SelectObject(mem_dc, font_body);
            SetTextColor(mem_dc, COLORREF(text_prim));
            let name_txt = if self.editing_name {
                format!("{}|", self.draft_theme.name)
            } else {
                self.draft_theme.name.clone()
            };
            draw_text(mem_dc, &name_txt, 32, 381, 200, 18);

            // Save & Apply Button (y: 416..450)
            let save_brush = CreateSolidBrush(COLORREF(accent_col));
            let save_pen = CreatePen(PS_SOLID, 1, COLORREF(accent_col));
            SelectObject(mem_dc, save_brush);
            SelectObject(mem_dc, save_pen);
            RoundRect(mem_dc, 24, 416, 240, 450, 6, 6);
            DeleteObject(save_brush);
            DeleteObject(save_pen);
            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(hex_to_colorref(&app_cfg.badge_text)));
            draw_text(mem_dc, "💾 Save & Apply Theme", 44, 424, 180, 18);

            // Right Column: 10 Color Role Slots (y: 74..254)
            let right_x = 268;
            let right_w = width - right_x - 24;
            let role_w = (right_w - 8) / 2;
            let role_h = 32;

            for (idx, role_name) in THEME_ROLES.iter().enumerate() {
                let r = (idx / 2) as i32;
                let c = (idx % 2) as i32;
                let rx = right_x + c * (role_w + 8);
                let ry = 74 + r * (role_h + 4);
                let is_sel = idx == self.selected_role;

                let r_brush = CreateSolidBrush(COLORREF(if is_sel { sel_col } else { card_col }));
                let r_pen = CreatePen(
                    PS_SOLID,
                    if is_sel { 2 } else { 1 },
                    COLORREF(if is_sel { accent_col } else { border_col }),
                );
                SelectObject(mem_dc, r_brush);
                SelectObject(mem_dc, r_pen);
                RoundRect(mem_dc, rx, ry, rx + role_w, ry + role_h, 5, 5);
                DeleteObject(r_brush);
                DeleteObject(r_pen);

                let role_hex = get_role_hex(&self.draft_theme, idx);
                let dot_brush = CreateSolidBrush(COLORREF(hex_to_colorref(role_hex)));
                let dot_pen = CreatePen(PS_SOLID, 1, COLORREF(border_col));
                SelectObject(mem_dc, dot_brush);
                SelectObject(mem_dc, dot_pen);
                RoundRect(mem_dc, rx + 7, ry + 7, rx + 25, ry + 25, 4, 4);
                DeleteObject(dot_brush);
                DeleteObject(dot_pen);

                SelectObject(mem_dc, if is_sel { font_bold } else { font_small });
                SetTextColor(mem_dc, COLORREF(if is_sel { accent_col } else { text_prim }));
                draw_text(mem_dc, role_name, rx + 31, ry + 8, role_w - 36, 16);
            }

            // Right Column Bottom: Live Mini-HUD Preview (y: 266..450)
            let pv_x = right_x;
            let pv_y = 266;
            let pv_w = right_w;
            let pv_h = 184;

            let d_bg = hex_to_colorref(&self.draft_theme.bg_color);
            let d_card = hex_to_colorref(&self.draft_theme.card_bg);
            let d_sel = hex_to_colorref(&self.draft_theme.selected_bg);
            let d_acc = hex_to_colorref(&self.draft_theme.accent_color);
            let d_tp = hex_to_colorref(&self.draft_theme.text_primary);
            let d_ts = hex_to_colorref(&self.draft_theme.text_secondary);
            let d_bd = hex_to_colorref(&self.draft_theme.border_color);
            let d_trk = hex_to_colorref(&self.draft_theme.track_bg);
            let d_dng = hex_to_colorref(&self.draft_theme.danger_color);
            let d_bt = hex_to_colorref(&self.draft_theme.badge_text);

            let pv_brush = CreateSolidBrush(COLORREF(d_bg));
            let pv_pen = CreatePen(PS_SOLID, 1, COLORREF(d_bd));
            SelectObject(mem_dc, pv_brush);
            SelectObject(mem_dc, pv_pen);
            RoundRect(mem_dc, pv_x, pv_y, pv_x + pv_w, pv_y + pv_h, 10, 10);
            DeleteObject(pv_brush);
            DeleteObject(pv_pen);

            // Mini HUD Header + Badge
            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(d_ts));
            draw_text(mem_dc, "LIVE HUD PREVIEW", pv_x + 12, pv_y + 10, 140, 16);

            let b_brush = CreateSolidBrush(COLORREF(d_acc));
            let b_pen = CreatePen(PS_SOLID, 1, COLORREF(d_acc));
            SelectObject(mem_dc, b_brush);
            SelectObject(mem_dc, b_pen);
            RoundRect(mem_dc, pv_x + pv_w - 78, pv_y + 8, pv_x + pv_w - 12, pv_y + 24, 4, 4);
            DeleteObject(b_brush);
            DeleteObject(b_pen);
            SelectObject(mem_dc, font_small);
            SetTextColor(mem_dc, COLORREF(d_bt));
            draw_text(mem_dc, "ACTIVE", pv_x + pv_w - 66, pv_y + 9, 50, 14);

            // Mini Selected Card
            let mc_brush = CreateSolidBrush(COLORREF(d_card));
            let mc_pen = CreatePen(PS_SOLID, 1, COLORREF(d_bd));
            SelectObject(mem_dc, mc_brush);
            SelectObject(mem_dc, mc_pen);
            RoundRect(mem_dc, pv_x + 12, pv_y + 34, pv_x + pv_w - 12, pv_y + 92, 8, 8);
            DeleteObject(mc_brush);
            DeleteObject(mc_pen);

            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(d_tp));
            draw_text(mem_dc, "System (Master Volume)", pv_x + 22, pv_y + 42, 180, 18);
            SetTextColor(mem_dc, COLORREF(d_acc));
            draw_text(mem_dc, "72%", pv_x + pv_w - 50, pv_y + 42, 34, 18);

            // Slider track + fill
            let t_brush = CreateSolidBrush(COLORREF(d_trk));
            let t_pen = CreatePen(PS_SOLID, 1, COLORREF(d_bd));
            SelectObject(mem_dc, t_brush);
            SelectObject(mem_dc, t_pen);
            RoundRect(mem_dc, pv_x + 22, pv_y + 68, pv_x + pv_w - 22, pv_y + 76, 4, 4);
            DeleteObject(t_brush);
            DeleteObject(t_pen);

            let f_brush = CreateSolidBrush(COLORREF(d_acc));
            let f_pen = CreatePen(PS_SOLID, 1, COLORREF(d_acc));
            SelectObject(mem_dc, f_brush);
            SelectObject(mem_dc, f_pen);
            let fill_end = pv_x + 22 + (((pv_w - 44) as f32) * 0.72) as i32;
            RoundRect(mem_dc, pv_x + 22, pv_y + 68, fill_end, pv_y + 76, 4, 4);
            DeleteObject(f_brush);
            DeleteObject(f_pen);

            // Mini Selected Row + Muted Row
            let sr_brush = CreateSolidBrush(COLORREF(d_sel));
            let sr_pen = CreatePen(PS_SOLID, 1, COLORREF(d_bd));
            SelectObject(mem_dc, sr_brush);
            SelectObject(mem_dc, sr_pen);
            RoundRect(mem_dc, pv_x + 12, pv_y + 102, pv_x + pv_w - 12, pv_y + 128, 6, 6);
            DeleteObject(sr_brush);
            DeleteObject(sr_pen);

            SelectObject(mem_dc, font_bold);
            SetTextColor(mem_dc, COLORREF(d_tp));
            draw_text(mem_dc, "► Spotify", pv_x + 22, pv_y + 107, 150, 16);
            SetTextColor(mem_dc, COLORREF(d_acc));
            draw_text(mem_dc, "80%", pv_x + pv_w - 50, pv_y + 107, 34, 16);

            SelectObject(mem_dc, font_body);
            SetTextColor(mem_dc, COLORREF(d_ts));
            draw_text(mem_dc, "[2] Discord", pv_x + 22, pv_y + 138, 150, 16);
            SetTextColor(mem_dc, COLORREF(d_dng));
            draw_text(mem_dc, "MUTED", pv_x + pv_w - 58, pv_y + 138, 46, 16);

            // Bottom Section: Saved Custom Themes
            SelectObject(mem_dc, font_h2);
            SetTextColor(mem_dc, COLORREF(accent_col));
            draw_text(mem_dc, "💾 SAVED CUSTOM THEMES (Click to load & apply, × to delete)", 24, 470, width - 48, 18);

            if cfg.custom_themes.is_empty() {
                SelectObject(mem_dc, font_body);
                SetTextColor(mem_dc, COLORREF(text_sec));
                draw_text(
                    mem_dc,
                    "No custom themes yet. Pick an Accent color on the wheel, click Auto-Harmonize, name it, and Save!",
                    24,
                    502,
                    width - 48,
                    20,
                );
            } else {
                let card_w = (width - 48 - 10) / 2;
                let card_h = 34;
                for (idx, ct) in cfg.custom_themes.iter().take(8).enumerate() {
                    let r = (idx / 2) as i32;
                    let c = (idx % 2) as i32;
                    let cx_card = 24 + c * (card_w + 10);
                    let cy_card = 496 + r * (card_h + 6);
                    let is_act = ct.id.eq_ignore_ascii_case(&app_cfg.theme);

                    let c_brush = CreateSolidBrush(COLORREF(if is_act { sel_col } else { card_col }));
                    let c_pen = CreatePen(
                        PS_SOLID,
                        if is_act { 2 } else { 1 },
                        COLORREF(if is_act { accent_col } else { border_col }),
                    );
                    SelectObject(mem_dc, c_brush);
                    SelectObject(mem_dc, c_pen);
                    RoundRect(mem_dc, cx_card, cy_card, cx_card + card_w, cy_card + card_h, 6, 6);
                    DeleteObject(c_brush);
                    DeleteObject(c_pen);

                    let sw_b = CreateSolidBrush(COLORREF(hex_to_colorref(&ct.accent_color)));
                    let sw_p = CreatePen(PS_SOLID, 1, COLORREF(border_col));
                    SelectObject(mem_dc, sw_b);
                    SelectObject(mem_dc, sw_p);
                    let _ = Ellipse(mem_dc, cx_card + 10, cy_card + 9, cx_card + 26, cy_card + 25);
                    DeleteObject(sw_b);
                    DeleteObject(sw_p);

                    SelectObject(mem_dc, font_bold);
                    SetTextColor(mem_dc, COLORREF(if is_act { accent_col } else { text_prim }));
                    draw_text(mem_dc, &ct.name, cx_card + 34, cy_card + 8, card_w - 68, 18);

                    SetTextColor(mem_dc, COLORREF(text_sec));
                    draw_text(mem_dc, "×", cx_card + card_w - 20, cy_card + 7, 16, 18);
                }
            }

            if let Some(ref msg) = self.studio_status {
                SelectObject(mem_dc, font_bold);
                SetTextColor(mem_dc, COLORREF(accent_col));
                draw_text(mem_dc, msg, 24, height - 30, width - 48, 18);
            } else {
                SelectObject(mem_dc, font_small);
                SetTextColor(mem_dc, COLORREF(text_sec));
                draw_text(mem_dc, "Custom themes are saved to config.json and appear in the Tray menu.", 24, height - 30, width - 48, 16);
            }

            let _ = BitBlt(hdc, 0, 0, width, height, mem_dc, 0, 0, SRCCOPY);
            SelectObject(mem_dc, old_bm);
            DeleteObject(mem_bm);
            DeleteDC(mem_dc);

            DeleteObject(font_h1);
            DeleteObject(font_h2);
            DeleteObject(font_body);
            DeleteObject(font_bold);
            DeleteObject(font_small);
        }
    }
}

pub fn format_binding_display(ctrl: bool, alt: bool, shift: bool, win: bool, vk: u32) -> String {
    let mut parts = Vec::new();
    if ctrl { parts.push("Ctrl".to_string()); }
    if alt { parts.push("Alt".to_string()); }
    if shift { parts.push("Shift".to_string()); }
    if win { parts.push("Win".to_string()); }

    let key_name = match vk {
        0x08 => "Backspace".to_string(),
        0x09 => "Tab".to_string(),
        0x0D => "Enter".to_string(),
        0x1B => "Escape".to_string(),
        0x20 => "Space".to_string(),
        0x21 => "Page Up".to_string(),
        0x22 => "Page Down".to_string(),
        0x23 => "End".to_string(),
        0x24 => "Home".to_string(),
        0x25 => "Left Arrow".to_string(),
        0x26 => "Up Arrow".to_string(),
        0x27 => "Right Arrow".to_string(),
        0x28 => "Down Arrow".to_string(),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x30..=0x39 => format!("{}", (vk - 0x30) as u8 as char),
        0x41..=0x5A => format!("{}", (vk - 0x41 + b'A' as u32) as u8 as char),
        0x60..=0x69 => format!("Num {}", vk - 0x60),
        0x6A => "Num *".to_string(),
        0x6B => "Num +".to_string(),
        0x6D => "Num -".to_string(),
        0x6E => "Num .".to_string(),
        0x6F => "Num /".to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x90 => "NumLock".to_string(),
        0x91 => "ScrollLock".to_string(),
        0xBA => ";".to_string(),
        0xBB => "=".to_string(),
        0xBC => ",".to_string(),
        0xBD => "-".to_string(),
        0xBE => ".".to_string(),
        0xBF => "/".to_string(),
        0xC0 => "`".to_string(),
        0xDB => "[".to_string(),
        0xDC => "\\".to_string(),
        0xDD => "]".to_string(),
        0xDE => "'".to_string(),
        _ => format!("Key 0x{:02X}", vk),
    };
    parts.push(key_name);
    parts.join(" + ")
}

unsafe fn create_font(name: &str, size: i32, bold: bool) -> HFONT {
    let hname = HSTRING::from(name);
    CreateFontW(
        -size,
        0,
        0,
        0,
        if bold { FW_BOLD.0 as i32 } else { FW_NORMAL.0 as i32 },
        0,
        0,
        0,
        DEFAULT_CHARSET.0 as u32,
        OUT_DEFAULT_PRECIS.0 as u32,
        CLIP_DEFAULT_PRECIS.0 as u32,
        CLEARTYPE_QUALITY.0 as u32,
        VARIABLE_PITCH.0 as u32,
        PCWSTR(hname.as_ptr()),
    )
}

unsafe fn draw_text_flags(hdc: HDC, text: &str, x: i32, y: i32, w: i32, h: i32, flags: DRAW_TEXT_FORMAT) {
    let mut rect = RECT {
        left: x,
        top: y,
        right: x + w,
        bottom: y + h,
    };
    let hstr = HSTRING::from(text);
    let mut wide: Vec<u16> = hstr.as_wide().to_vec();
    DrawTextW(hdc, &mut wide, &mut rect, flags);
}

unsafe fn draw_text(hdc: HDC, text: &str, x: i32, y: i32, w: i32, h: i32) {
    draw_text_flags(hdc, text, x, y, w, h, DT_LEFT | DT_SINGLELINE | DT_NOPREFIX);
}

unsafe fn draw_text_wrapped(hdc: HDC, text: &str, x: i32, y: i32, w: i32, h: i32) {
    draw_text_flags(hdc, text, x, y, w, h, DT_LEFT | DT_WORDBREAK | DT_NOPREFIX);
}

unsafe extern "system" fn settings_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_LBUTTONDOWN => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &mut *inst_ptr;
                inst.handle_click(x, y);
            }
            LRESULT(0)
        }
        WM_MOUSEMOVE => {
            let x = (lparam.0 & 0xFFFF) as i16 as i32;
            let y = ((lparam.0 >> 16) & 0xFFFF) as i16 as i32;
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &mut *inst_ptr;
                inst.handle_mouse_move(x, y);
            }
            LRESULT(0)
        }
        WM_LBUTTONUP => {
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &mut *inst_ptr;
                inst.handle_mouse_up();
            }
            LRESULT(0)
        }
        WM_CHAR => {
            let ch = wparam.0 as u32;
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &mut *inst_ptr;
                if inst.handle_char(ch) {
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_KEYDOWN | WM_SYSKEYDOWN => {
            let vk = wparam.0 as u32;
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &mut *inst_ptr;
                if inst.handle_key_down(vk) {
                    return LRESULT(0);
                }
            }
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let hdc = BeginPaint(hwnd, &mut ps);
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &*inst_ptr;
                inst.paint(hdc);
            }
            EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_PRINTCLIENT => {
            let hdc = HDC(wparam.0 as *mut _);
            if let Some(inst_ptr) = SETTINGS_INSTANCE {
                let inst = &*inst_ptr;
                inst.paint(hdc);
            }
            LRESULT(0)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => {
            let _ = ShowWindow(hwnd, SW_HIDE);
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wparam, lparam),
    }
}

fn hex_to_rgb(hex: &str) -> (u8, u8, u8) {
    let clean = hex.trim_start_matches('#');
    if clean.len() == 6 {
        if let Ok(val) = u32::from_str_radix(clean, 16) {
            return (
                ((val >> 16) & 0xFF) as u8,
                ((val >> 8) & 0xFF) as u8,
                (val & 0xFF) as u8,
            );
        }
    }
    (0, 229, 163)
}

fn rgb_to_hex(r: u8, g: u8, b: u8) -> String {
    format!("#{:02X}{:02X}{:02X}", r, g, b)
}

fn hsv_to_rgb(h: f32, s: f32, v: f32) -> (u8, u8, u8) {
    let h = ((h % 360.0) + 360.0) % 360.0;
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0) % 2.0 - 1.0).abs());
    let m = v - c;
    let (r1, g1, b1) = if h < 60.0 {
        (c, x, 0.0)
    } else if h < 120.0 {
        (x, c, 0.0)
    } else if h < 180.0 {
        (0.0, c, x)
    } else if h < 240.0 {
        (0.0, x, c)
    } else if h < 300.0 {
        (x, 0.0, c)
    } else {
        (c, 0.0, x)
    };
    (
        ((r1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((g1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
        ((b1 + m) * 255.0).round().clamp(0.0, 255.0) as u8,
    )
}

fn rgb_to_hsv(r: u8, g: u8, b: u8) -> (f32, f32, f32) {
    let rf = r as f32 / 255.0;
    let gf = g as f32 / 255.0;
    let bf = b as f32 / 255.0;
    let max = rf.max(gf).max(bf);
    let min = rf.min(gf).min(bf);
    let delta = max - min;
    let h = if delta < 1e-5 {
        0.0
    } else if (max - rf).abs() < 1e-5 {
        60.0 * (((gf - bf) / delta) % 6.0)
    } else if (max - gf).abs() < 1e-5 {
        60.0 * (((bf - rf) / delta) + 2.0)
    } else {
        60.0 * (((rf - gf) / delta) + 4.0)
    };
    let h = if h < 0.0 { h + 360.0 } else { h };
    let s = if max < 1e-5 { 0.0 } else { delta / max };
    (h, s, max)
}

fn build_wheel_pixels(size: i32) -> Vec<u32> {
    let mut pixels = vec![0x001A1B24u32; (size * size) as usize];
    let center = size as f32 / 2.0;
    let radius = center - 2.0;
    for py in 0..size {
        for px in 0..size {
            let dx = px as f32 - center;
            let dy = py as f32 - center;
            let dist = (dx * dx + dy * dy).sqrt();
            if dist <= radius {
                let s = (dist / radius).clamp(0.0, 1.0);
                let mut h = dy.atan2(dx).to_degrees();
                if h < 0.0 {
                    h += 360.0;
                }
                let (r, g, b) = hsv_to_rgb(h, s, 1.0);
                pixels[(py * size + px) as usize] = ((r as u32) << 16) | ((g as u32) << 8) | (b as u32);
            }
        }
    }
    pixels
}

fn get_role_hex(t: &Theme, role: usize) -> &str {
    match role {
        0 => &t.accent_color,
        1 => &t.bg_color,
        2 => &t.card_bg,
        3 => &t.selected_bg,
        4 => &t.text_primary,
        5 => &t.text_secondary,
        6 => &t.border_color,
        7 => &t.track_bg,
        8 => &t.danger_color,
        _ => &t.badge_text,
    }
}

fn set_role_hex(t: &mut Theme, role: usize, hex: String) {
    match role {
        0 => t.accent_color = hex,
        1 => t.bg_color = hex,
        2 => t.card_bg = hex,
        3 => t.selected_bg = hex,
        4 => t.text_primary = hex,
        5 => t.text_secondary = hex,
        6 => t.border_color = hex,
        7 => t.track_bg = hex,
        8 => t.danger_color = hex,
        _ => t.badge_text = hex,
    }
}

fn auto_harmonize_from_accent(t: &mut Theme) {
    let (ar, ag, ab) = hex_to_rgb(&t.accent_color);
    let (h, s, _) = rgb_to_hsv(ar, ag, ab);

    let to_hex = |hue: f32, sat: f32, val: f32| {
        let (r, g, b) = hsv_to_rgb(hue, sat, val);
        rgb_to_hex(r, g, b)
    };

    t.bg_color = to_hex(h, (s * 0.35).min(0.32), 0.09);
    t.card_bg = to_hex(h, (s * 0.32).min(0.28), 0.13);
    t.selected_bg = to_hex(h, (s * 0.40).min(0.38), 0.21);
    t.border_color = to_hex(h, (s * 0.36).min(0.32), 0.25);
    t.track_bg = to_hex(h, (s * 0.30).min(0.26), 0.21);
    t.text_primary = "#FFFFFF".to_string();
    t.text_secondary = to_hex(h, 0.16, 0.66);
    t.danger_color = "#FF4B5C".to_string();

    let lum = 0.299 * (ar as f32) + 0.587 * (ag as f32) + 0.114 * (ab as f32);
    t.badge_text = if lum > 140.0 {
        "#121318".to_string()
    } else {
        "#FFFFFF".to_string()
    };
}
