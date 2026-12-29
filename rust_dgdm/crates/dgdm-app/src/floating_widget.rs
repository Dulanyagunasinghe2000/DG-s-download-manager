use crate::theme::ThemePalette;
use dgdm_core::utils::format_speed;
use egui::{Align, CornerRadius, Layout, Pos2, Sense, Stroke, Vec2, ViewportBuilder, ViewportCommand, ViewportId};
use std::collections::VecDeque;

pub enum FloatingAction {
    None,
    RestoreMain,
    OpenAddUrl,
    TogglePauseAll,
    HideWidget,
    DroppedFile(String),
}

pub struct FloatingWidgetState {
    pub visible: bool,
    pub history: VecDeque<f64>,
    pub init_x: i32,
    pub init_y: i32,
}

impl FloatingWidgetState {
    pub fn new(visible: bool, init_x: i32, init_y: i32) -> Self {
        Self {
            visible,
            history: VecDeque::from(vec![0.0; 28]),
            init_x,
            init_y,
        }
    }

    pub fn push_speed(&mut self, dl_bps: f64) {
        if self.history.len() >= 28 {
            self.history.pop_front();
        }
        self.history.push_back(dl_bps);
    }

    pub fn render(
        &mut self,
        ctx: &egui::Context,
        dl_bps: f64,
        ul_bps: f64,
        active_count: usize,
        palette: &ThemePalette,
    ) -> FloatingAction {
        if !self.visible {
            return FloatingAction::None;
        }

        let mut action = FloatingAction::None;
        let id = ViewportId::from_hash_of("dgdm_floating_speed_pill");
        let mut builder = ViewportBuilder::default()
            .with_title("DGDM Speed")
            .with_decorations(false)
            .with_always_on_top()
            .with_transparent(true)
            .with_resizable(false)
            .with_inner_size([232.0, 68.0])
            .with_taskbar(false);

        if self.init_x >= 0 && self.init_y >= 0 {
            builder = builder.with_position(Pos2::new(self.init_x as f32, self.init_y as f32));
        }

        ctx.show_viewport_immediate(id, builder, |v_ctx, _class| {
            let dropped: Vec<String> = v_ctx.input(|i| {
                i.raw
                    .dropped_files
                    .iter()
                    .filter_map(|f| f.path.as_ref().map(|p| p.to_string_lossy().to_string()))
                    .collect()
            });
            if let Some(first) = dropped.into_iter().next() {
                action = FloatingAction::DroppedFile(first);
            }

            let frame = egui::Frame::NONE
                .fill(palette.bg_main)
                .stroke(Stroke::new(1.0_f32, palette.border))
                .corner_radius(CornerRadius::same(6))
                .inner_margin(egui::Margin::symmetric(8, 6));

            egui::CentralPanel::default().frame(frame).show(v_ctx, |ui| {
                let drag_resp = ui.interact(
                    ui.max_rect(),
                    ui.id().with("drag_bg"),
                    Sense::click_and_drag(),
                );
                if drag_resp.drag_started() {
                    v_ctx.send_viewport_cmd(ViewportCommand::StartDrag);
                }
                if drag_resp.double_clicked() {
                    action = FloatingAction::RestoreMain;
                }

                ui.horizontal(|ui| {
                    let dot_color = if active_count > 0 || dl_bps > 0.0 {
                        palette.success
                    } else {
                        palette.text_muted
                    };
                    ui.colored_label(dot_color, "●");
                    ui.label(
                        egui::RichText::new("DGDM")
                            .strong()
                            .size(11.0)
                            .color(palette.text_primary),
                    );
                    let status_txt = if active_count > 0 || dl_bps > 0.0 {
                        format!("{active_count} active")
                    } else {
                        "Idle".to_string()
                    };
                    ui.label(
                        egui::RichText::new(status_txt)
                            .size(11.0)
                            .color(palette.text_secondary),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if ui
                            .small_button(egui::RichText::new("×").color(palette.text_secondary))
                            .clicked()
                        {
                            action = FloatingAction::HideWidget;
                        }
                        if ui
                            .small_button(egui::RichText::new("⏯").color(palette.accent))
                            .clicked()
                        {
                            action = FloatingAction::TogglePauseAll;
                        }
                        if ui
                            .small_button(egui::RichText::new("+").color(palette.success))
                            .clicked()
                        {
                            action = FloatingAction::OpenAddUrl;
                        }
                    });
                });

                ui.add_space(2.0);
                ui.horizontal(|ui| {
                    let ul_part = if ul_bps > 1024.0 {
                        format!(" ↑{}", format_speed(ul_bps))
                    } else {
                        String::new()
                    };
                    ui.label(
                        egui::RichText::new(format!("↓ {}{}", format_speed(dl_bps), ul_part))
                            .monospace()
                            .strong()
                            .size(12.5)
                            .color(palette.accent),
                    );

                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let (rect, _) = ui.allocate_exact_size(Vec2::new(92.0, 24.0), Sense::hover());
                        let painter = ui.painter_at(rect);
                        painter.rect_filled(rect, 2.0, palette.bg_surface);
                        painter.rect_stroke(
                            rect,
                            2.0,
                            Stroke::new(1.0_f32, palette.border),
                            egui::StrokeKind::Inside,
                        );
                        let peak = self
                            .history
                            .iter()
                            .copied()
                            .fold(1024.0f64, f64::max);
                        let n = self.history.len().max(2);
                        let mut pts = Vec::with_capacity(n);
                        for (idx, val) in self.history.iter().enumerate() {
                            let x = rect.left() + 2.0 + (idx as f32 / (n - 1) as f32) * (rect.width() - 4.0);
                            let y = rect.bottom() - 2.0 - ((*val / peak) as f32 * (rect.height() - 4.0));
                            pts.push(Pos2::new(x, y));
                        }
                        if pts.len() >= 2 {
                            painter.line(pts, Stroke::new(1.5_f32, palette.accent));
                        }
                    });
                });
            });
        });

        action
    }
}
