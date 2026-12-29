use crate::theme::ThemePalette;
use dgdm_core::config::{get_app_data_dir, AppSettings};
use egui::{Color32, ColorImage, Context, LayerId, Pos2, Rect, TextureHandle, TextureOptions, Vec2};
use image::imageops::FilterType;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

pub const WALLPAPER_FIT_MODES: &[(&str, &str)] = &[
    ("cover", "Fill (Cover)"),
    ("contain", "Fit (Contain)"),
    ("stretch", "Stretch"),
    ("tile", "Tile"),
    ("center", "Center"),
];

pub fn copy_wallpaper_to_appdata(src: &Path) -> Result<PathBuf, String> {
    let dir = get_app_data_dir().join("wallpapers");
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create wallpapers folder: {e}"))?;
    let ext = src
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_lowercase())
        .unwrap_or_else(|| "png".to_string());
    let stem = src
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("wallpaper")
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect::<String>();
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dest = dir.join(format!("{}_{}.{}", stem, stamp, ext));
    fs::copy(src, &dest).map_err(|e| format!("Failed to copy wallpaper: {e}"))?;
    Ok(dest)
}

#[derive(Default)]
pub struct WallpaperManager {
    texture: Option<TextureHandle>,
    loaded_path: String,
    loaded_blur: usize,
    loaded_mtime: Option<SystemTime>,
    image_size: Option<[usize; 2]>,
    pub error_msg: Option<String>,
}

impl WallpaperManager {
    pub fn image_size(&self) -> Option<[usize; 2]> {
        self.image_size
    }

    pub fn clear(&mut self) {
        self.texture = None;
        self.loaded_path.clear();
        self.loaded_blur = 0;
        self.loaded_mtime = None;
        self.image_size = None;
        self.error_msg = None;
    }

    pub fn force_reload(&mut self) {
        self.loaded_path.clear();
        self.loaded_mtime = None;
    }

    pub fn ensure_loaded(&mut self, ctx: &Context, path: &str, blur_radius: usize) {
        let trimmed = path.trim();
        if trimmed.is_empty() {
            if !self.loaded_path.is_empty() || self.texture.is_some() || self.error_msg.is_some() {
                self.clear();
            }
            return;
        }

        let p = Path::new(trimmed);
        let mtime = fs::metadata(p).and_then(|m| m.modified()).ok();
        if self.loaded_path == trimmed
            && self.loaded_blur == blur_radius
            && self.loaded_mtime == mtime
            && (self.texture.is_some() || self.error_msg.is_some())
        {
            return;
        }

        self.loaded_path = trimmed.to_string();
        self.loaded_blur = blur_radius;
        self.loaded_mtime = mtime;
        self.texture = None;
        self.image_size = None;
        self.error_msg = None;

        if !p.is_file() {
            self.error_msg = Some("Wallpaper file not found.".to_string());
            return;
        }

        match load_wallpaper_rgba(p, blur_radius) {
            Ok((w, h, rgba)) => {
                let color_img = ColorImage::from_rgba_unmultiplied([w, h], &rgba);
                let handle = ctx.load_texture("dgdm_wallpaper_tex", color_img, TextureOptions::LINEAR);
                self.texture = Some(handle);
                self.image_size = Some([w, h]);
            }
            Err(err) => {
                self.error_msg = Some(err);
            }
        }
    }

    pub fn is_active(&self, cfg: &AppSettings) -> bool {
        cfg.wallpaper_enabled && !cfg.wallpaper_path.trim().is_empty() && self.texture.is_some()
    }

    pub fn render_background(&self, ctx: &Context, cfg: &AppSettings, palette: &ThemePalette) {
        let screen = ctx.screen_rect();
        // Panels in egui 0.31 all paint into `LayerId::background()`. Drawing into
        // the same layer *before* any panel `.show()` guarantees the wallpaper stays
        // strictly behind all panels (a separate custom Background LayerId gets
        // drained after `area_order` and covers the whole UI).
        let painter = ctx.layer_painter(LayerId::background());

        painter.rect_filled(screen, 0.0, palette.bg_main);

        if !cfg.wallpaper_enabled {
            return;
        }
        let (Some(tex), Some([img_w, img_h])) = (&self.texture, self.image_size) else {
            return;
        };
        if img_w == 0 || img_h == 0 || screen.width() <= 0.0 || screen.height() <= 0.0 {
            return;
        }

        let opacity = (cfg.wallpaper_opacity as f32).clamp(0.05, 1.0);
        let tint = Color32::from_rgba_unmultiplied(255, 255, 255, (opacity * 255.0).round() as u8);
        let clipped = painter.with_clip_rect(screen);
        let iw = img_w as f32;
        let ih = img_h as f32;
        let sw = screen.width();
        let sh = screen.height();

        match cfg.wallpaper_fit.as_str() {
            "contain" => {
                let scale = (sw / iw).min(sh / ih);
                let dw = iw * scale;
                let dh = ih * scale;
                let draw_rect = Rect::from_center_size(screen.center(), Vec2::new(dw, dh));
                clipped.image(
                    tex.id(),
                    draw_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    tint,
                );
            }
            "stretch" => {
                clipped.image(
                    tex.id(),
                    screen,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    tint,
                );
            }
            "tile" => {
                let cols = (sw / iw).ceil().max(1.0) as i32;
                let rows = (sh / ih).ceil().max(1.0) as i32;
                let uv = Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0));
                for r in 0..rows {
                    for c in 0..cols {
                        let min = Pos2::new(screen.left() + c as f32 * iw, screen.top() + r as f32 * ih);
                        let tile_rect = Rect::from_min_size(min, Vec2::new(iw, ih));
                        clipped.image(tex.id(), tile_rect, uv, tint);
                    }
                }
            }
            "center" => {
                let draw_rect = Rect::from_center_size(screen.center(), Vec2::new(iw, ih));
                clipped.image(
                    tex.id(),
                    draw_rect,
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                    tint,
                );
            }
            _ => {
                // "cover" (default)
                let screen_aspect = sw / sh;
                let img_aspect = iw / ih;
                let uv = if img_aspect > screen_aspect {
                    let frac = (screen_aspect / img_aspect).clamp(0.01, 1.0);
                    let pad = (1.0 - frac) * 0.5;
                    Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
                } else {
                    let frac = (img_aspect / screen_aspect).clamp(0.01, 1.0);
                    let pad = (1.0 - frac) * 0.5;
                    Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
                };
                clipped.image(tex.id(), screen, uv, tint);
            }
        }

        let dim = (cfg.wallpaper_dim as f32).clamp(0.0, 0.92);
        if dim > 0.005 {
            let scrim = palette.with_alpha(palette.bg_main, dim);
            clipped.rect_filled(screen, 0.0, scrim);
        }
    }

    pub fn render_thumbnail_preview(
        &self,
        ui: &mut egui::Ui,
        size: Vec2,
        cfg: &AppSettings,
        palette: &ThemePalette,
    ) {
        let (rect, _) = ui.allocate_exact_size(size, egui::Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 6.0, palette.bg_main);

        if cfg.wallpaper_enabled {
            if let (Some(tex), Some([img_w, img_h])) = (&self.texture, self.image_size) {
                let iw = img_w as f32;
                let ih = img_h as f32;
                let rw = rect.width();
                let rh = rect.height();
                let opacity = (cfg.wallpaper_opacity as f32).clamp(0.05, 1.0);
                let tint = Color32::from_rgba_unmultiplied(
                    255,
                    255,
                    255,
                    (opacity * 255.0).round() as u8,
                );
                let draw_rect = rect;
                let uv = if cfg.wallpaper_fit == "stretch" {
                    Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0))
                } else {
                    let ra = rw / rh.max(1.0);
                    let ia = iw / ih.max(1.0);
                    if ia > ra {
                        let frac = (ra / ia).clamp(0.01, 1.0);
                        let pad = (1.0 - frac) * 0.5;
                        Rect::from_min_max(Pos2::new(pad, 0.0), Pos2::new(1.0 - pad, 1.0))
                    } else {
                        let frac = (ia / ra).clamp(0.01, 1.0);
                        let pad = (1.0 - frac) * 0.5;
                        Rect::from_min_max(Pos2::new(0.0, pad), Pos2::new(1.0, 1.0 - pad))
                    }
                };
                painter.image(tex.id(), draw_rect, uv, tint);
                let dim = (cfg.wallpaper_dim as f32).clamp(0.0, 0.92);
                if dim > 0.005 {
                    painter.rect_filled(rect, 6.0, palette.with_alpha(palette.bg_main, dim));
                }
            }
        }

        // Draw miniature translucent panel mockup so user immediately sees panel opacity & accent
        let panel_a = if cfg.wallpaper_enabled && self.texture.is_some() {
            (cfg.wallpaper_panel_opacity as f32).clamp(0.1, 1.0)
        } else {
            1.0
        };
        let top_bar = Rect::from_min_max(rect.min, Pos2::new(rect.right(), rect.top() + 18.0));
        painter.rect_filled(top_bar, 0.0, palette.with_alpha(palette.bg_surface, panel_a));
        let side_bar = Rect::from_min_max(
            Pos2::new(rect.left(), rect.top() + 18.0),
            Pos2::new(rect.left() + 44.0, rect.bottom()),
        );
        painter.rect_filled(side_bar, 0.0, palette.with_alpha(palette.bg_sidebar, panel_a));
        let accent_btn = Rect::from_min_size(
            Pos2::new(rect.left() + 6.0, rect.top() + 4.0),
            Vec2::new(30.0, 10.0),
        );
        painter.rect_filled(accent_btn, 2.0, palette.accent_dark);
        let row_line = Rect::from_min_size(
            Pos2::new(rect.left() + 52.0, rect.top() + 30.0),
            Vec2::new((rect.width() - 62.0).max(10.0), 6.0),
        );
        painter.rect_filled(row_line, 2.0, palette.with_alpha(palette.accent, 0.85));

        painter.rect_stroke(
            rect,
            6.0,
            egui::Stroke::new(1.0_f32, palette.border),
            egui::StrokeKind::Inside,
        );
    }
}

fn load_wallpaper_rgba(path: &Path, blur_radius: usize) -> Result<(usize, usize, Vec<u8>), String> {
    let img = match image::open(path) {
        Ok(i) => i,
        Err(primary_err) => {
            // Fallback via bundled ffmpeg.exe for formats like WebP / AVIF / GIF
            match decode_with_ffmpeg(path) {
                Ok(i) => i,
                Err(_) => {
                    return Err(format!(
                        "Could not decode image ({primary_err}). Supported: PNG, JPG, BMP, TIFF (and WebP/GIF with ffmpeg)."
                    ));
                }
            }
        }
    };

    let max_dim: u32 = if blur_radius > 0 { 1280 } else { 2560 };
    let resized = if img.width() > max_dim || img.height() > max_dim {
        img.resize(max_dim, max_dim, FilterType::Triangle)
    } else {
        img
    };

    let mut rgba_img = resized.to_rgba8();
    let w = rgba_img.width() as usize;
    let h = rgba_img.height() as usize;
    let buf = rgba_img.as_mut();

    if blur_radius > 0 {
        let r = blur_radius.clamp(1, 20);
        // Two passes of separable box blur produces a smooth frosted-glass look
        box_blur_rgba(buf, w, h, r);
        box_blur_rgba(buf, w, h, r);
    }

    Ok((w, h, rgba_img.into_raw()))
}

fn decode_with_ffmpeg(path: &Path) -> Result<image::DynamicImage, String> {
    let tmp_png = std::env::temp_dir().join(format!(
        "dgdm_wp_decode_{}_{}.png",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    let ffmpeg_bin = find_ffmpeg_binary().ok_or_else(|| "ffmpeg not found".to_string())?;
    let mut cmd = Command::new(ffmpeg_bin);
    cmd.args([
        "-y",
        "-loglevel",
        "error",
        "-i",
        &path.to_string_lossy(),
        "-frames:v",
        "1",
        &tmp_png.to_string_lossy(),
    ]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    let status = cmd.status().map_err(|e| e.to_string())?;
    if !status.success() {
        let _ = fs::remove_file(&tmp_png);
        return Err("ffmpeg decode failed".to_string());
    }
    let decoded = image::open(&tmp_png).map_err(|e| e.to_string());
    let _ = fs::remove_file(&tmp_png);
    decoded
}

fn find_ffmpeg_binary() -> Option<PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("ffmpeg.exe");
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    let local = PathBuf::from("ffmpeg.exe");
    if local.is_file() {
        return Some(local);
    }
    Some(PathBuf::from("ffmpeg"))
}

fn box_blur_rgba(data: &mut [u8], width: usize, height: usize, radius: usize) {
    if width == 0 || height == 0 || radius == 0 {
        return;
    }
    let r = radius.min(width.saturating_sub(1)).min(height.saturating_sub(1));
    if r == 0 {
        return;
    }
    let mut tmp = vec![0u8; data.len()];

    // Horizontal pass (sliding window)
    let win = (2 * r + 1) as u32;
    for y in 0..height {
        let row = y * width * 4;
        let mut sum = [0u32; 4];
        for i in -(r as isize)..=(r as isize) {
            let xi = i.clamp(0, width as isize - 1) as usize;
            let idx = row + xi * 4;
            for c in 0..4 {
                sum[c] += data[idx + c] as u32;
            }
        }
        for x in 0..width {
            let out_idx = row + x * 4;
            for c in 0..4 {
                tmp[out_idx + c] = (sum[c] / win) as u8;
            }
            let remove_x = (x as isize - r as isize).max(0) as usize;
            let add_x = (x + r + 1).min(width - 1);
            let rem_idx = row + remove_x * 4;
            let add_idx = row + add_x * 4;
            for c in 0..4 {
                sum[c] = sum[c] + data[add_idx + c] as u32 - data[rem_idx + c] as u32;
            }
        }
    }

    // Vertical pass (sliding window)
    for x in 0..width {
        let mut sum = [0u32; 4];
        for i in -(r as isize)..=(r as isize) {
            let yi = i.clamp(0, height as isize - 1) as usize;
            let idx = (yi * width + x) * 4;
            for c in 0..4 {
                sum[c] += tmp[idx + c] as u32;
            }
        }
        for y in 0..height {
            let out_idx = (y * width + x) * 4;
            for c in 0..4 {
                data[out_idx + c] = (sum[c] / win) as u8;
            }
            let remove_y = (y as isize - r as isize).max(0) as usize;
            let add_y = (y + r + 1).min(height - 1);
            let rem_idx = (remove_y * width + x) * 4;
            let add_idx = (add_y * width + x) * 4;
            for c in 0..4 {
                sum[c] = sum[c] + tmp[add_idx + c] as u32 - tmp[rem_idx + c] as u32;
            }
        }
    }
}
