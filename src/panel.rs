//! The settings page, which takes the place of the results.

use std::f32::consts::TAU;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, RichText, Sense, Slider, Stroke, StrokeKind, Vec2, pos2,
    vec2,
};

use crate::{
    App, Row,
    settings::{Corners, MAX_TRANSPARENCY, Settings, Size, THEMES},
};

const COLUMNS: usize = 5;
const GAP: f32 = 8.0;
const LABEL: f32 = 130.0;
/// Frosted glass shows only through a background that is at least this transparent.
const FROSTED_LEAST: u8 = 25;

impl App {
    pub fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.spacing_mut().item_spacing = vec2(GAP, 7.0);
        self.schemes(ui);
        ui.add_space(4.0);
        let settings = &mut self.settings;
        let dim = settings.theme().dim;
        let line = |ui: &mut egui::Ui, label: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
            ui.horizontal(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(LABEL, 22.0), Sense::hover());
                let at = rect.left_center();
                ui.painter().text(at, Align2::LEFT_CENTER, label, FontId::proportional(13.5), dim);
                add(ui);
            });
        };
        line(ui, "Transparency", &mut |ui| {
            ui.spacing_mut().slider_width = 380.0;
            let slider = Slider::new(&mut settings.transparency, 0..=MAX_TRANSPARENCY).suffix(" %");
            ui.add(slider.trailing_fill(true));
        });
        line(ui, "Result size", &mut |ui| {
            for &size in Size::ALL {
                ui.selectable_value(&mut settings.size, size, size.name());
            }
        });
        // Only Windows 11 has these.
        if self.effects {
            line(ui, "Corners", &mut |ui| {
                for &corners in Corners::ALL {
                    ui.selectable_value(&mut settings.corners, corners, corners.name());
                }
            });
            line(ui, "Window", &mut |ui| {
                if ui.checkbox(&mut settings.frosted, "Frosted glass").changed() && settings.frosted {
                    settings.transparency = settings.transparency.max(FROSTED_LEAST);
                }
                ui.checkbox(&mut settings.border, "Coloured border");
                ui.checkbox(&mut settings.fade, "Fade in");
            });
        } else {
            line(ui, "Window", &mut |ui| {
                ui.checkbox(&mut settings.fade, "Fade in");
            });
        }
        line(ui, "Results", &mut |ui| {
            ui.checkbox(&mut settings.icons, "Icons");
            ui.checkbox(&mut settings.highlight, "Highlight matching letters");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("Reset all").clicked() {
                    *settings = Settings::default();
                }
            });
        });
        ui.add_space(2.0);
        self.sample(ui);
    }

    fn schemes(&mut self, ui: &mut egui::Ui) {
        let width = (ui.available_width() - GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
        for (row, themes) in THEMES.chunks(COLUMNS).enumerate() {
            ui.horizontal(|ui| {
                for (column, theme) in themes.iter().enumerate() {
                    let number = row * COLUMNS + column;
                    let (rect, tile) = ui.allocate_exact_size(vec2(width, 42.0), Sense::click());
                    let chosen = self.settings.theme == number;
                    let painter = ui.painter();
                    let edge = if chosen || tile.hovered() { theme.accent } else { theme.selected };
                    let stroke = Stroke::new(if chosen { 2.0 } else { 1.0 }, edge);
                    painter.rect(rect, CornerRadius::same(7), theme.background, stroke, StrokeKind::Inside);
                    let at = rect.min + vec2(10.0, 13.0);
                    painter.text(at, Align2::LEFT_CENTER, theme.name, FontId::proportional(12.5), theme.text);
                    for (i, color) in [theme.accent, theme.text, theme.dim, theme.selected].into_iter().enumerate() {
                        painter.circle_filled(pos2(rect.min.x + 15.0 + 14.0 * i as f32, rect.max.y - 12.0), 4.5, color);
                    }
                    if tile.clicked() {
                        self.settings.theme = number;
                    }
                }
            });
        }
    }

    /// What a result looks like with these settings.
    fn sample(&mut self, ui: &mut egui::Ui) {
        #[cfg(windows)]
        let (name, dir) = ("explorer.exe", std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into()));
        #[cfg(not(windows))]
        let (name, dir) = ("explorer", String::from("/usr/bin"));
        let height = self.row_height();
        let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        let row = Row { name, dir: &dir, query: "explorer", folder: false, selected: true, hovered: false };
        self.paint_row(ui, rect, &row);
    }

    /// The cog in the top right corner.
    pub fn cog(&mut self, ui: &mut egui::Ui) {
        let theme = self.settings.theme();
        let (rect, cog) = ui.allocate_exact_size(vec2(30.0, 30.0), Sense::click());
        if cog.hovered() || self.settings_open {
            ui.painter().rect_filled(rect, CornerRadius::same(6), theme.selected);
        }
        let color: Color32 = if self.settings_open { theme.accent } else { theme.dim };
        // Painted, as the fonts have no cog.
        for tooth in 0..8 {
            let direction = Vec2::angled(tooth as f32 * TAU / 8.0);
            let ends = [rect.center() + direction * 5.5, rect.center() + direction * 9.0];
            ui.painter().line_segment(ends, Stroke::new(3.4, color));
        }
        ui.painter().circle_stroke(rect.center(), 5.0, Stroke::new(3.0, color));
        if cog.on_hover_text(RichText::new("Settings").color(theme.text)).clicked() {
            self.settings_open = !self.settings_open;
        }
    }
}
