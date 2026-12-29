use dgdm_core::config::AppSettings;
use egui::{Color32, CornerRadius, Stroke, Style, Visuals};

pub const THEME_PRESETS: &[(&str, &str)] = &[
    ("midnight", "Midnight"),
    ("ocean", "Ocean"),
    ("amethyst", "Amethyst"),
    ("emerald", "Emerald"),
    ("sunset", "Sunset"),
    ("slate", "Slate"),
    ("light", "Light"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemePalette {
    pub is_dark: bool,
    pub bg_main: Color32,
    pub bg_sidebar: Color32,
    pub bg_surface: Color32,
    pub bg_elevated: Color32,
    pub bg_hover: Color32,
    pub border: Color32,
    pub accent: Color32,
    pub accent_dark: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub error: Color32,
    pub purple: Color32,
    pub text_primary: Color32,
    pub text_secondary: Color32,
    pub text_muted: Color32,
    pub selection_bg: Color32,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self::preset("midnight")
    }
}

impl ThemePalette {
    pub fn preset(name: &str) -> Self {
        match name.to_lowercase().as_str() {
            "ocean" => Self {
                is_dark: true,
                bg_main: Color32::from_rgb(0x07, 0x13, 0x1A),
                bg_sidebar: Color32::from_rgb(0x0A, 0x19, 0x22),
                bg_surface: Color32::from_rgb(0x0E, 0x22, 0x2D),
                bg_elevated: Color32::from_rgb(0x15, 0x2F, 0x3D),
                bg_hover: Color32::from_rgb(0x1C, 0x3D, 0x4F),
                border: Color32::from_rgb(0x21, 0x47, 0x59),
                accent: Color32::from_rgb(0x2D, 0xD4, 0xBF),
                accent_dark: Color32::from_rgb(0x0D, 0x94, 0x88),
                success: Color32::from_rgb(0x22, 0xC5, 0x5E),
                warning: Color32::from_rgb(0xF5, 0x9E, 0x0B),
                error: Color32::from_rgb(0xF8, 0x71, 0x71),
                purple: Color32::from_rgb(0xA7, 0x8B, 0xFA),
                text_primary: Color32::from_rgb(0xEC, 0xFE, 0xFF),
                text_secondary: Color32::from_rgb(0x88, 0xB3, 0xBC),
                text_muted: Color32::from_rgb(0x5E, 0x83, 0x8E),
                selection_bg: Color32::from_rgb(0x11, 0x47, 0x52),
            },
            "amethyst" => Self {
                is_dark: true,
                bg_main: Color32::from_rgb(0x10, 0x0C, 0x1B),
                bg_sidebar: Color32::from_rgb(0x15, 0x10, 0x24),
                bg_surface: Color32::from_rgb(0x1B, 0x15, 0x2E),
                bg_elevated: Color32::from_rgb(0x25, 0x1D, 0x3D),
                bg_hover: Color32::from_rgb(0x31, 0x26, 0x4F),
                border: Color32::from_rgb(0x3D, 0x30, 0x61),
                accent: Color32::from_rgb(0xC0, 0x84, 0xFC),
                accent_dark: Color32::from_rgb(0x7E, 0x22, 0xCE),
                success: Color32::from_rgb(0x4A, 0xDE, 0x80),
                warning: Color32::from_rgb(0xFB, 0xBF, 0x24),
                error: Color32::from_rgb(0xFB, 0x71, 0x85),
                purple: Color32::from_rgb(0xE8, 0x79, 0xF9),
                text_primary: Color32::from_rgb(0xF5, 0xF3, 0xFF),
                text_secondary: Color32::from_rgb(0xA9, 0x9C, 0xC4),
                text_muted: Color32::from_rgb(0x7B, 0x6E, 0x96),
                selection_bg: Color32::from_rgb(0x3A, 0x22, 0x5C),
            },
            "emerald" => Self {
                is_dark: true,
                bg_main: Color32::from_rgb(0x09, 0x14, 0x10),
                bg_sidebar: Color32::from_rgb(0x0C, 0x1B, 0x16),
                bg_surface: Color32::from_rgb(0x11, 0x23, 0x1D),
                bg_elevated: Color32::from_rgb(0x18, 0x30, 0x27),
                bg_hover: Color32::from_rgb(0x21, 0x3E, 0x33),
                border: Color32::from_rgb(0x27, 0x4A, 0x3D),
                accent: Color32::from_rgb(0x34, 0xD3, 0x99),
                accent_dark: Color32::from_rgb(0x05, 0x96, 0x69),
                success: Color32::from_rgb(0x4A, 0xDE, 0x80),
                warning: Color32::from_rgb(0xFB, 0xBF, 0x24),
                error: Color32::from_rgb(0xF8, 0x71, 0x71),
                purple: Color32::from_rgb(0xA7, 0x8B, 0xFA),
                text_primary: Color32::from_rgb(0xEC, 0xFD, 0xF5),
                text_secondary: Color32::from_rgb(0x88, 0xB3, 0xA2),
                text_muted: Color32::from_rgb(0x5E, 0x84, 0x75),
                selection_bg: Color32::from_rgb(0x12, 0x45, 0x34),
            },
            "sunset" => Self {
                is_dark: true,
                bg_main: Color32::from_rgb(0x16, 0x0E, 0x12),
                bg_sidebar: Color32::from_rgb(0x1D, 0x12, 0x18),
                bg_surface: Color32::from_rgb(0x25, 0x17, 0x1E),
                bg_elevated: Color32::from_rgb(0x32, 0x1F, 0x29),
                bg_hover: Color32::from_rgb(0x40, 0x28, 0x34),
                border: Color32::from_rgb(0x4F, 0x32, 0x41),
                accent: Color32::from_rgb(0xFB, 0x92, 0x3C),
                accent_dark: Color32::from_rgb(0xC2, 0x41, 0x0C),
                success: Color32::from_rgb(0x4A, 0xDE, 0x80),
                warning: Color32::from_rgb(0xFA, 0xCC, 0x15),
                error: Color32::from_rgb(0xFB, 0x71, 0x85),
                purple: Color32::from_rgb(0xC0, 0x84, 0xFC),
                text_primary: Color32::from_rgb(0xFF, 0xF7, 0xED),
                text_secondary: Color32::from_rgb(0xC4, 0xA1, 0x9C),
                text_muted: Color32::from_rgb(0x8F, 0x70, 0x70),
                selection_bg: Color32::from_rgb(0x4E, 0x27, 0x22),
            },
            "slate" => Self {
                is_dark: true,
                bg_main: Color32::from_rgb(0x14, 0x17, 0x1C),
                bg_sidebar: Color32::from_rgb(0x1A, 0x1E, 0x24),
                bg_surface: Color32::from_rgb(0x20, 0x25, 0x2D),
                bg_elevated: Color32::from_rgb(0x2A, 0x31, 0x3B),
                bg_hover: Color32::from_rgb(0x34, 0x3C, 0x48),
                border: Color32::from_rgb(0x3F, 0x48, 0x56),
                accent: Color32::from_rgb(0x60, 0xA5, 0xFA),
                accent_dark: Color32::from_rgb(0x25, 0x63, 0xEB),
                success: Color32::from_rgb(0x22, 0xC5, 0x5E),
                warning: Color32::from_rgb(0xF5, 0x9E, 0x0B),
                error: Color32::from_rgb(0xEF, 0x44, 0x44),
                purple: Color32::from_rgb(0xA8, 0x55, 0xF7),
                text_primary: Color32::from_rgb(0xF3, 0xF4, 0xF6),
                text_secondary: Color32::from_rgb(0x9C, 0xA3, 0xAF),
                text_muted: Color32::from_rgb(0x6B, 0x72, 0x80),
                selection_bg: Color32::from_rgb(0x23, 0x3B, 0x5C),
            },
            "light" => Self {
                is_dark: false,
                bg_main: Color32::from_rgb(0xF4, 0xF6, 0xF9),
                bg_sidebar: Color32::from_rgb(0xEA, 0xEE, 0xF4),
                bg_surface: Color32::from_rgb(0xFF, 0xFF, 0xFF),
                bg_elevated: Color32::from_rgb(0xE8, 0xEC, 0xF2),
                bg_hover: Color32::from_rgb(0xDC, 0xE3, 0xEC),
                border: Color32::from_rgb(0xCB, 0xD5, 0xE1),
                accent: Color32::from_rgb(0x02, 0x84, 0xC7),
                accent_dark: Color32::from_rgb(0x03, 0x69, 0xA1),
                success: Color32::from_rgb(0x16, 0xA3, 0x4A),
                warning: Color32::from_rgb(0xD9, 0x77, 0x06),
                error: Color32::from_rgb(0xDC, 0x26, 0x26),
                purple: Color32::from_rgb(0x7C, 0x3A, 0xED),
                text_primary: Color32::from_rgb(0x0F, 0x17, 0x2A),
                text_secondary: Color32::from_rgb(0x47, 0x55, 0x69),
                text_muted: Color32::from_rgb(0x64, 0x74, 0x8B),
                selection_bg: Color32::from_rgb(0xBA, 0xE6, 0xFD),
            },
            _ => Self {
                is_dark: true,
                bg_main: Color32::from_rgb(0x0D, 0x11, 0x17),
                bg_sidebar: Color32::from_rgb(0x11, 0x16, 0x1E),
                bg_surface: Color32::from_rgb(0x16, 0x1B, 0x22),
                bg_elevated: Color32::from_rgb(0x1F, 0x26, 0x30),
                bg_hover: Color32::from_rgb(0x27, 0x30, 0x3D),
                border: Color32::from_rgb(0x2B, 0x33, 0x3E),
                accent: Color32::from_rgb(0x38, 0xBD, 0xF8),
                accent_dark: Color32::from_rgb(0x02, 0x84, 0xC7),
                success: Color32::from_rgb(0x22, 0xC5, 0x5E),
                warning: Color32::from_rgb(0xF5, 0x9E, 0x0B),
                error: Color32::from_rgb(0xEF, 0x44, 0x44),
                purple: Color32::from_rgb(0xA8, 0x55, 0xF7),
                text_primary: Color32::from_rgb(0xF0, 0xF6, 0xFC),
                text_secondary: Color32::from_rgb(0x8B, 0x94, 0x9E),
                text_muted: Color32::from_rgb(0x6E, 0x76, 0x81),
                selection_bg: Color32::from_rgb(0x1D, 0x3A, 0x54),
            },
        }
    }

    pub fn from_settings(cfg: &AppSettings) -> Self {
        let mut p = Self::preset(&cfg.theme_preset);
        if let Some(custom) = parse_hex_color(&cfg.accent_color_hex) {
            p.accent = custom;
            p.accent_dark = darken_color(custom, 0.72);
            p.selection_bg = if p.is_dark {
                mix_color(p.bg_main, custom, 0.28)
            } else {
                mix_color(Color32::WHITE, custom, 0.22)
            };
        }
        p
    }

    pub fn with_alpha(&self, color: Color32, alpha: f32) -> Color32 {
        let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), a)
    }

    pub fn panel_fill(&self, base: Color32, wallpaper_active: bool, panel_opacity: f64) -> Color32 {
        if wallpaper_active {
            self.with_alpha(base, (panel_opacity as f32).clamp(0.05, 1.0))
        } else {
            base
        }
    }
}

pub fn parse_hex_color(hex: &str) -> Option<Color32> {
    let s = hex.trim().trim_start_matches('#');
    if s.len() != 6 {
        return None;
    }
    let r = u8::from_str_radix(&s[0..2], 16).ok()?;
    let g = u8::from_str_radix(&s[2..4], 16).ok()?;
    let b = u8::from_str_radix(&s[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

pub fn color_to_hex(c: Color32) -> String {
    format!("#{:02X}{:02X}{:02X}", c.r(), c.g(), c.b())
}

fn darken_color(c: Color32, factor: f32) -> Color32 {
    let f = factor.clamp(0.0, 1.0);
    Color32::from_rgb(
        (c.r() as f32 * f).round() as u8,
        (c.g() as f32 * f).round() as u8,
        (c.b() as f32 * f).round() as u8,
    )
}

fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgb(
        (a.r() as f32 * inv + b.r() as f32 * t).round() as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round() as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round() as u8,
    )
}

pub fn apply_theme(
    ctx: &egui::Context,
    palette: &ThemePalette,
    wallpaper_active: bool,
    panel_opacity: f64,
) {
    let mut visuals = if palette.is_dark {
        Visuals::dark()
    } else {
        Visuals::light()
    };

    let win_alpha = if wallpaper_active {
        ((panel_opacity as f32) + 0.16).clamp(0.78, 0.96)
    } else {
        1.0
    };
    let panel_fill = palette.panel_fill(palette.bg_main, wallpaper_active, panel_opacity);
    let faint_fill = palette.panel_fill(
        palette.bg_surface,
        wallpaper_active,
        (panel_opacity * 0.65).clamp(0.05, 0.85),
    );
    let widget_alpha = if wallpaper_active {
        ((panel_opacity as f32) + 0.10).clamp(0.45, 0.96)
    } else {
        1.0
    };

    visuals.window_fill = palette.with_alpha(palette.bg_main, win_alpha);
    visuals.window_stroke = Stroke::new(1.0_f32, palette.border);
    visuals.panel_fill = panel_fill;
    visuals.faint_bg_color = faint_fill;
    visuals.extreme_bg_color = palette.with_alpha(palette.bg_surface, widget_alpha);
    visuals.override_text_color = Some(palette.text_primary);
    visuals.selection.bg_fill = palette.selection_bg;
    visuals.selection.stroke = Stroke::new(1.0_f32, palette.accent);

    visuals.widgets.noninteractive.bg_fill = palette.with_alpha(palette.bg_surface, widget_alpha);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.border);

    visuals.widgets.inactive.bg_fill = palette.with_alpha(palette.bg_elevated, widget_alpha);
    visuals.widgets.inactive.weak_bg_fill = palette.with_alpha(palette.bg_elevated, widget_alpha);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.border);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);

    visuals.widgets.hovered.bg_fill = palette.bg_hover;
    visuals.widgets.hovered.weak_bg_fill = palette.bg_hover;
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);

    visuals.widgets.active.bg_fill = palette.accent_dark;
    visuals.widgets.active.weak_bg_fill = palette.accent_dark;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::WHITE);
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);

    visuals.widgets.open.bg_fill = palette.bg_hover;
    visuals.widgets.open.weak_bg_fill = palette.bg_hover;
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.text_primary);
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.open.corner_radius = CornerRadius::same(4);

    let mut style = Style::default();
    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(6.0, 5.0);
    style.spacing.button_padding = egui::vec2(9.0, 5.0);
    ctx.set_style(style);
}

#[allow(dead_code)]
pub fn apply_dark_theme(ctx: &egui::Context) {
    apply_theme(ctx, &ThemePalette::default(), false, 1.0);
}

pub fn generate_app_icon_rgba(size: u32) -> Vec<u8> {
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    let s = size as f32;
    let pad = (s / 16.0).max(2.0);
    let r = (s / 4.0).max(4.0);

    let set_px = |buf: &mut [u8], x: u32, y: u32, c: [u8; 4]| {
        if x < size && y < size {
            let i = ((y * size + x) * 4) as usize;
            buf[i] = c[0];
            buf[i + 1] = c[1];
            buf[i + 2] = c[2];
            buf[i + 3] = c[3];
        }
    };

    let bg = [13, 17, 23, 255];
    let border = [56, 189, 248, 255];
    let green = [34, 197, 94, 255];

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            let dx = (pad + r - fx).max(0.0).max(fx - (s - pad - r));
            let dy = (pad + r - fy).max(0.0).max(fy - (s - pad - r));
            let dist = (dx * dx + dy * dy).sqrt();
            if fx >= pad && fx <= s - pad && fy >= pad && fy <= s - pad && dist <= r {
                if dist >= r - (s / 16.0).max(1.8)
                    || fx <= pad + 1.8
                    || fx >= s - pad - 1.8
                    || fy <= pad + 1.8
                    || fy >= s - pad - 1.8
                {
                    set_px(&mut rgba, x, y, border);
                } else {
                    set_px(&mut rgba, x, y, bg);
                }
            }
        }
    }

    let cx = s * 0.5;
    let shaft_half = (s / 12.0).max(2.0);
    let top_y = s * 0.24;
    let mid_y = s * 0.56;
    let tip_y = s * 0.74;
    let head_w = s * 0.24;

    for y in 0..size {
        for x in 0..size {
            let fx = x as f32 + 0.5;
            let fy = y as f32 + 0.5;
            if fy >= top_y && fy <= mid_y && (fx - cx).abs() <= shaft_half {
                set_px(&mut rgba, x, y, border);
            } else if fy >= mid_y - 0.5 && fy <= tip_y {
                let t = (fy - mid_y) / (tip_y - mid_y).max(1.0);
                let allowed = head_w * (1.0 - t);
                if (fx - cx).abs() <= allowed {
                    set_px(&mut rgba, x, y, border);
                }
            } else if fy >= s * 0.80 && fy <= s * 0.87 && fx >= s * 0.24 && fx <= s * 0.76 {
                set_px(&mut rgba, x, y, green);
            }
        }
    }
    rgba
}

#[cfg(windows)]
pub fn apply_windows_titlebar_mode(hwnd_val: isize, dark: bool) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe {
        let hwnd: HWND = if hwnd_val != 0 {
            hwnd_val as HWND
        } else {
            GetForegroundWindow()
        };
        if !hwnd.is_null() {
            let val: i32 = if dark { 1 } else { 0 };
            let _ = DwmSetWindowAttribute(
                hwnd,
                20,
                &val as *const i32 as *const _,
                std::mem::size_of::<i32>() as u32,
            );
        }
    }
}

#[cfg(windows)]
pub fn find_main_window_hwnd() -> isize {
    use std::sync::atomic::{AtomicIsize, Ordering};
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindowTextW, GetWindowThreadProcessId,
    };

    static FOUND_HWND: AtomicIsize = AtomicIsize::new(0);
    FOUND_HWND.store(0, Ordering::SeqCst);

    unsafe extern "system" fn enum_proc(hwnd: HWND, target_pid: LPARAM) -> BOOL {
        let mut pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == target_pid as u32 {
            let mut buf = [0u16; 128];
            let len = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
            if len > 0 {
                let title = String::from_utf16_lossy(&buf[..len as usize]);
                if title == "DG Download Manager" {
                    FOUND_HWND.store(hwnd as isize, Ordering::SeqCst);
                    return 0;
                }
            }
        }
        1
    }

    unsafe {
        let pid = GetCurrentProcessId();
        EnumWindows(Some(enum_proc), pid as LPARAM);
    }
    FOUND_HWND.load(Ordering::SeqCst)
}

#[cfg(windows)]
pub fn win32_restore_and_focus_window(hwnd_val: isize) {
    if hwnd_val == 0 {
        return;
    }
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsIconic,
        SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };

    unsafe {
        let hwnd = hwnd_val as HWND;
        ShowWindow(hwnd, SW_SHOW);
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }

        let fg = GetForegroundWindow();
        let fg_tid = if !fg.is_null() {
            GetWindowThreadProcessId(fg, std::ptr::null_mut())
        } else {
            0
        };
        let cur_tid = GetCurrentThreadId();
        let attached = fg_tid != 0 && fg_tid != cur_tid && AttachThreadInput(cur_tid, fg_tid, 1) != 0;

        let _ = BringWindowToTop(hwnd);
        let _ = SetForegroundWindow(hwnd);

        if attached {
            let _ = AttachThreadInput(cur_tid, fg_tid, 0);
        }
        let _ = InvalidateRect(hwnd, std::ptr::null(), 0);
    }
}

#[cfg(windows)]
pub fn win32_hide_window(hwnd_val: isize) {
    if hwnd_val == 0 {
        return;
    }
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_HIDE};
    unsafe {
        ShowWindow(hwnd_val as HWND, SW_HIDE);
    }
}

#[cfg(windows)]
pub fn win32_is_window_visible_and_not_iconic(hwnd_val: isize) -> bool {
    if hwnd_val == 0 {
        return false;
    }
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{IsIconic, IsWindowVisible};
    unsafe {
        let hwnd = hwnd_val as HWND;
        IsWindowVisible(hwnd) != 0 && IsIconic(hwnd) == 0
    }
}

#[cfg(windows)]
pub fn win32_is_window_iconic(hwnd_val: isize) -> bool {
    if hwnd_val == 0 {
        return false;
    }
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::IsIconic;
    unsafe { IsIconic(hwnd_val as HWND) != 0 }
}
