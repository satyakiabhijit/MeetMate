use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Pos2, Rect, Sense,
    Stroke, Vec2,
};

// MeetMate — Windows 11 Glass Overlay Color Palette
pub const WINDOW_BG: Color32 = Color32::from_rgb(0x0B, 0x0F, 0x1A);
pub const ANSWER_CARD_BG: Color32 = Color32::from_rgb(0x1E, 0x29, 0x3B);
pub const ANSWER_CARD_BRIGHT_BG: Color32 = Color32::from_rgb(0x21, 0x2D, 0x45);
pub const TRANSCRIPT_CARD_BG: Color32 = Color32::from_rgb(0x0F, 0x17, 0x2A);
pub const TRANSCRIPT_CARD_QUIET_BG: Color32 = Color32::from_rgb(0x0C, 0x12, 0x20);
pub const CARD_BORDER: Color32 = Color32::from_rgb(0x33, 0x41, 0x55);
pub const PRIMARY_ACCENT: Color32 = Color32::from_rgb(0x63, 0x66, 0xF1);
pub const BUTTON_HOVER: Color32 = Color32::from_rgb(0x7C, 0x8C, 0xFF);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF8, 0xFA, 0xFC);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x94, 0xA3, 0xB8);
pub const THEM_SPEAKER: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
pub const ME_SPEAKER: Color32 = Color32::from_rgb(0xA8, 0x55, 0xF7);
pub const LISTENING_GREEN: Color32 = Color32::from_rgb(0x22, 0xC5, 0x5E);
pub const PAUSED_AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const ERROR_RED: Color32 = Color32::from_rgb(0xEF, 0x44, 0x44);

// Layout & Geometry Metrics
pub const WINDOW_RADIUS: u8 = 16;
pub const CARD_RADIUS: u8 = 14;
pub const BUTTON_RADIUS: u8 = 8;
pub const PILL_RADIUS: u8 = 255;
pub const OUTER_PADDING: i8 = 16;
pub const CARD_PADDING: i8 = 12;
pub const ANSWER_CARD_PADDING: i8 = 16;
pub const TRANSCRIPT_CARD_PADDING: i8 = 10;
pub const SECTION_SPACING: f32 = 12.0;
pub const CONTROL_SPACING: f32 = 8.0;

pub fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// Load Windows `Segoe UI` static font into egui's proportional fonts.
pub fn install_windows_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\segoeui.ttf",
        r"C:\Windows\Fonts\SegUIVar.ttf",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = FontDefinitions::default();
            fonts.font_data.insert(
                "segoe_ui".to_owned(),
                Arc::new(FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(FontFamily::Proportional)
                .or_default()
                .insert(0, "segoe_ui".to_owned());
            ctx.set_fonts(fonts);
            tracing::info!(font = path, "Loaded Windows UI font");
            return;
        }
    }
}

/// Configure MeetMate dark-navy glass visuals on an egui context.
pub fn configure_glass_visuals(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::TRANSPARENT;
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = PRIMARY_ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, BUTTON_HOVER);

    visuals.widgets.noninteractive.bg_fill = with_alpha(TRANSCRIPT_CARD_BG, 210);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(BUTTON_RADIUS);

    visuals.widgets.inactive.bg_fill = with_alpha(ANSWER_CARD_BG, 225);
    visuals.widgets.inactive.weak_bg_fill = with_alpha(ANSWER_CARD_BG, 225);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(BUTTON_RADIUS);

    visuals.widgets.hovered.bg_fill = with_alpha(BUTTON_HOVER, 215);
    visuals.widgets.hovered.weak_bg_fill = with_alpha(PRIMARY_ACCENT, 190);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BUTTON_HOVER);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(BUTTON_RADIUS);

    visuals.widgets.active.bg_fill = PRIMARY_ACCENT;
    visuals.widgets.active.weak_bg_fill = PRIMARY_ACCENT;
    visuals.widgets.active.fg_stroke = Stroke::new(1.5, Color32::WHITE);
    visuals.widgets.active.corner_radius = CornerRadius::same(BUTTON_RADIUS);

    ctx.set_visuals(visuals);
}

#[derive(Clone, Copy)]
pub enum HeaderIcon {
    Pause,
    Play,
    Trash,
    Export,
    Settings,
    Minimize,
    Close,
}

/// Compact 26×26 vector icon button so icons never render as missing Unicode boxes.
pub fn icon_button(ui: &mut egui::Ui, icon: HeaderIcon, tooltip: &str) -> egui::Response {
    let size = Vec2::splat(26.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let down = resp.is_pointer_button_down_on();

    if hovered {
        let fill = if matches!(icon, HeaderIcon::Close) {
            with_alpha(ERROR_RED, if down { 220 } else { 170 })
        } else {
            with_alpha(PRIMARY_ACCENT, if down { 190 } else { 110 })
        };
        ui.painter()
            .rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), fill);
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(BUTTON_RADIUS),
            Stroke::new(
                1.0,
                if matches!(icon, HeaderIcon::Close) {
                    ERROR_RED
                } else {
                    BUTTON_HOVER
                },
            ),
            egui::StrokeKind::Inside,
        );
    }

    let color = if hovered {
        Color32::WHITE
    } else {
        Color32::from_rgb(0xCB, 0xD5, 0xE1)
    };
    let stroke = Stroke::new(1.6, color);
    let c = rect.center();
    let p = ui.painter();

    match icon {
        HeaderIcon::Pause => {
            p.line_segment(
                [Pos2::new(c.x - 3.0, c.y - 5.0), Pos2::new(c.x - 3.0, c.y + 5.0)],
                Stroke::new(2.0, color),
            );
            p.line_segment(
                [Pos2::new(c.x + 3.0, c.y - 5.0), Pos2::new(c.x + 3.0, c.y + 5.0)],
                Stroke::new(2.0, color),
            );
        }
        HeaderIcon::Play => {
            let pts = vec![
                Pos2::new(c.x - 3.5, c.y - 5.0),
                Pos2::new(c.x + 5.0, c.y),
                Pos2::new(c.x - 3.5, c.y + 5.0),
            ];
            p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
        }
        HeaderIcon::Trash => {
            p.line_segment(
                [Pos2::new(c.x - 5.5, c.y - 3.5), Pos2::new(c.x + 5.5, c.y - 3.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 2.0, c.y - 5.5), Pos2::new(c.x + 2.0, c.y - 5.5)],
                stroke,
            );
            let body = Rect::from_center_size(Pos2::new(c.x, c.y + 1.5), Vec2::new(8.5, 8.0));
            p.rect_stroke(body, CornerRadius::same(1), stroke, egui::StrokeKind::Middle);
        }
        HeaderIcon::Export => {
            // Upward arrow out of tray icon for exporting session.
            p.line_segment(
                [Pos2::new(c.x, c.y + 2.0), Pos2::new(c.x, c.y - 5.2)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 3.2, c.y - 2.2), Pos2::new(c.x, c.y - 5.4)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x + 3.2, c.y - 2.2), Pos2::new(c.x, c.y - 5.4)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 5.0, c.y + 2.2), Pos2::new(c.x - 5.0, c.y + 5.0)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 5.0, c.y + 5.0), Pos2::new(c.x + 5.0, c.y + 5.0)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x + 5.0, c.y + 5.0), Pos2::new(c.x + 5.0, c.y + 2.2)],
                stroke,
            );
        }
        HeaderIcon::Settings => {
            p.circle_stroke(c, 3.3, stroke);
            for i in 0..6 {
                let angle = (i as f32) * std::f32::consts::TAU / 6.0;
                let dir = Vec2::new(angle.cos(), angle.sin());
                p.line_segment([c + dir * 4.5, c + dir * 6.5], stroke);
            }
        }
        HeaderIcon::Minimize => {
            p.line_segment(
                [Pos2::new(c.x - 5.0, c.y + 2.5), Pos2::new(c.x + 5.0, c.y + 2.5)],
                stroke,
            );
        }
        HeaderIcon::Close => {
            p.line_segment(
                [Pos2::new(c.x - 4.5, c.y - 4.5), Pos2::new(c.x + 4.5, c.y + 4.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x + 4.5, c.y - 4.5), Pos2::new(c.x - 4.5, c.y + 4.5)],
                stroke,
            );
        }
    }

    resp.on_hover_text(tooltip)
}

/// Paint the Copilot audio-wave logo mark in the header.
pub fn paint_brand_icon(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(20.0), Sense::hover());
    let c = rect.center();
    let heights = [4.0, 9.0, 14.0, 8.0];
    let p = ui.painter();
    for (idx, h) in heights.iter().enumerate() {
        let x = c.x - 6.0 + (idx as f32) * 4.0;
        let color = if idx < 2 { PRIMARY_ACCENT } else { ME_SPEAKER };
        p.line_segment(
            [Pos2::new(x, c.y - h * 0.5), Pos2::new(x, c.y + h * 0.5)],
            Stroke::new(2.2, color),
        );
    }
}

/// Paint a tiny 4-point sparkle accent icon for Suggested Answer.
pub fn paint_sparkle_icon(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    p.line_segment(
        [Pos2::new(c.x, c.y - 5.5), Pos2::new(c.x, c.y + 5.5)],
        Stroke::new(1.8, color),
    );
    p.line_segment(
        [Pos2::new(c.x - 5.5, c.y), Pos2::new(c.x + 5.5, c.y)],
        Stroke::new(1.8, color),
    );
}

/// Paint a crisp violet-blue checkmark icon aligned with answer bullet text.
pub fn paint_check_icon(ui: &mut egui::Ui, row_height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(14.0, row_height), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    let stroke = Stroke::new(1.8, color);
    p.line_segment(
        [Pos2::new(c.x - 4.2, c.y + 0.3), Pos2::new(c.x - 1.2, c.y + 3.4)],
        stroke,
    );
    p.line_segment(
        [Pos2::new(c.x - 1.2, c.y + 3.4), Pos2::new(c.x + 4.5, c.y - 3.2)],
        stroke,
    );
}

/// Paint a tiny chat bubble icon for Transcript.
pub fn paint_chat_icon(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(14.0), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    let bubble = Rect::from_center_size(Pos2::new(c.x, c.y - 0.5), Vec2::new(11.0, 8.0));
    p.rect_stroke(
        bubble,
        CornerRadius::same(3),
        Stroke::new(1.4, color),
        egui::StrokeKind::Middle,
    );
    p.line_segment(
        [
            Pos2::new(c.x - 3.0, c.y + 3.5),
            Pos2::new(c.x - 4.2, c.y + 5.6),
        ],
        Stroke::new(1.4, color),
    );
}

/// Paint a diagonal resize grip in the bottom-right corner.
pub fn paint_resize_grip(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(12.0), Sense::hover());
    let p = ui.painter();
    let stroke = Stroke::new(1.3, with_alpha(TEXT_MUTED, 160));
    p.line_segment(
        [
            Pos2::new(rect.right() - 9.0, rect.bottom() - 1.0),
            Pos2::new(rect.right() - 1.0, rect.bottom() - 9.0),
        ],
        stroke,
    );
    p.line_segment(
        [
            Pos2::new(rect.right() - 4.5, rect.bottom() - 1.0),
            Pos2::new(rect.right() - 1.0, rect.bottom() - 4.5),
        ],
        stroke,
    );
}

/// Sleek Win11-style pill toggle switch.
pub fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = Vec2::new(38.0, 20.0);
    let (rect, mut resp) = ui.allocate_exact_size(desired_size, Sense::click());
    if resp.clicked() {
        *on = !*on;
        resp.mark_changed();
    }
    let how_on = ui.ctx().animate_bool_responsive(resp.id, *on);
    let track_fill = if *on {
        PRIMARY_ACCENT
    } else {
        Color32::from_rgb(0x33, 0x41, 0x55)
    };
    ui.painter()
        .rect_filled(rect, CornerRadius::same(PILL_RADIUS), track_fill);
    let radius = rect.height() * 0.5 - 2.5;
    let x = egui::lerp((rect.left() + radius + 2.5)..=(rect.right() - radius - 2.5), how_on);
    ui.painter()
        .circle_filled(Pos2::new(x, rect.center().y), radius, Color32::WHITE);
    resp
}

/// Segmented LED-style live audio level meter.
pub fn segmented_level_meter(ui: &mut egui::Ui, level: f32, active: bool, segments: usize) {
    let seg_w = 5.0;
    let seg_h = 10.0;
    let gap = 2.0;
    let total_w = (segments as f32) * (seg_w + gap) - gap;
    let (rect, _) = ui.allocate_exact_size(Vec2::new(total_w, seg_h), Sense::hover());
    let p = ui.painter();
    let lit = if active {
        (level.clamp(0.0, 1.0) * (segments as f32)).round() as usize
    } else {
        0
    };

    for i in 0..segments {
        let x = rect.left() + (i as f32) * (seg_w + gap);
        let seg_rect = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(seg_w, seg_h));
        let color = if i < lit {
            if i >= segments.saturating_sub(2) {
                PAUSED_AMBER
            } else {
                LISTENING_GREEN
            }
        } else {
            with_alpha(CARD_BORDER, 140)
        };
        p.rect_filled(seg_rect, CornerRadius::same(2), color);
    }
}

/// Primary violet-indigo action button matching `#6366F1` / `#7C8CFF`.
pub fn accent_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).size(12.0).color(Color32::WHITE))
        .fill(if enabled {
            PRIMARY_ACCENT
        } else {
            with_alpha(CARD_BORDER, 150)
        })
        .stroke(Stroke::new(1.0, with_alpha(BUTTON_HOVER, 120)))
        .corner_radius(CornerRadius::same(BUTTON_RADIUS));
    ui.add_enabled(enabled, btn)
}
