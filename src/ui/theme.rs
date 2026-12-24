use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, Pos2, Rect, Sense,
    Stroke, Vec2,
};

// MeetMate — Dark Neutral Glass Design Tokens
pub const WINDOW_BG: Color32 = Color32::from_rgb(0x16, 0x19, 0x1F);
pub const SETTINGS_WINDOW_BG: Color32 = Color32::from_rgb(0x0B, 0x0F, 0x1A);
pub const SETTINGS_SIDEBAR_BG: Color32 = Color32::from_rgb(0x11, 0x1B, 0x2B);
pub const SETTINGS_CARD_BG: Color32 = Color32::from_rgb(0x1B, 0x20, 0x27);
pub const SETTINGS_INPUT_BG: Color32 = Color32::from_rgb(0x14, 0x1A, 0x22);
pub const TOOLBAR_BG: Color32 = Color32::from_rgb(0x20, 0x24, 0x2B);
pub const QUESTION_STRIP_BG: Color32 = Color32::from_rgb(0x1C, 0x21, 0x28);
pub const ANSWER_CARD_BG: Color32 = Color32::from_rgb(0x25, 0x2A, 0x32);
pub const TRANSCRIPT_CARD_BG: Color32 = Color32::from_rgb(0x1B, 0x20, 0x27);
pub const CODE_BLOCK_BG: Color32 = Color32::from_rgb(0x15, 0x18, 0x1E);
pub const CARD_BORDER: Color32 = Color32::from_rgb(0x45, 0x4B, 0x56);
pub const PRIMARY_ACCENT: Color32 = Color32::from_rgb(0x79, 0x55, 0xF5);
pub const BUTTON_HOVER: Color32 = Color32::from_rgb(0x91, 0x74, 0xFF);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0xF5, 0xF5, 0xF7);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(0xC5, 0xCB, 0xD5);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x92, 0x9B, 0xAA);
pub const THEM_SPEAKER: Color32 = Color32::from_rgb(0x3B, 0x82, 0xF6);
pub const ME_SPEAKER: Color32 = Color32::from_rgb(0x8B, 0x5C, 0xF6);
pub const LISTENING_GREEN: Color32 = Color32::from_rgb(0x35, 0xD9, 0x8A);
pub const PAUSED_AMBER: Color32 = Color32::from_rgb(0xF5, 0x9E, 0x0B);
pub const ERROR_RED: Color32 = Color32::from_rgb(0xEF, 0x33, 0x4D);

// Layout & Geometry Metrics
pub const WINDOW_RADIUS: u8 = 18;
pub const CARD_RADIUS: u8 = 18;
pub const BUTTON_RADIUS: u8 = 12;
pub const PILL_RADIUS: u8 = 255;
pub const OUTER_PADDING: i8 = 10;
#[allow(dead_code)]
pub const CARD_PADDING: i8 = 14;
pub const ANSWER_CARD_PADDING: i8 = 16;
pub const TRANSCRIPT_CARD_PADDING: i8 = 14;
pub const SECTION_SPACING: f32 = 8.0;
pub const CONTROL_SPACING: f32 = 8.0;
pub const TOOLBAR_HEIGHT: f32 = 48.0;
pub const QUESTION_STRIP_HEIGHT: f32 = 44.0;

pub fn with_alpha(color: Color32, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), alpha)
}

/// Load Windows `Segoe UI Variable` (with `Segoe UI` fallback) into egui's proportional fonts.
pub fn install_windows_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\SegUIVar.ttf",
        r"C:\Windows\Fonts\segoeui.ttf",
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

/// Configure MeetMate neutral dark glass visuals on an egui context.
fn base_glass_visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = with_alpha(TOOLBAR_BG, 245);
    visuals.window_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.window_corner_radius = CornerRadius::same(BUTTON_RADIUS);
    visuals.panel_fill = Color32::TRANSPARENT;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = PRIMARY_ACCENT;
    visuals.selection.stroke = Stroke::new(1.0, BUTTON_HOVER);

    visuals.widgets.noninteractive.bg_fill = with_alpha(TRANSCRIPT_CARD_BG, 225);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(BUTTON_RADIUS);

    visuals.widgets.inactive.bg_fill = with_alpha(TOOLBAR_BG, 225);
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
    visuals
}

pub fn configure_glass_visuals(ctx: &egui::Context) {
    ctx.set_visuals(base_glass_visuals());
}

/// Configure MeetMate Settings window visuals (`#0B0F1A` / `#141A22` / `#7955F5` + focus rings).
pub fn configure_settings_visuals(ctx: &egui::Context) {
    let mut visuals = base_glass_visuals();
    visuals.extreme_bg_color = SETTINGS_INPUT_BG;
    visuals.text_edit_bg_color = Some(SETTINGS_INPUT_BG);
    visuals.widgets.inactive.bg_fill = SETTINGS_INPUT_BG;
    visuals.widgets.inactive.weak_bg_fill = SETTINGS_INPUT_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, CARD_BORDER);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(10);
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, BUTTON_HOVER);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(10);
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, PRIMARY_ACCENT);
    visuals.widgets.active.corner_radius = CornerRadius::same(10);
    visuals.selection.bg_fill = with_alpha(PRIMARY_ACCENT, 190);
    visuals.selection.stroke = Stroke::new(1.5, BUTTON_HOVER);
    ctx.set_visuals(visuals);
}

#[derive(Clone, Copy)]
pub enum HeaderIcon {
    Return,
    Trash,
    Screenshot,
    Chat,
    Move,
    Expand,
    Collapse,
    More,
    Minimize,
    Close,
    ChevronUp,
    ChevronDown,
    Gear,
    Speaker,
    Chip,
    Palette,
    Shield,
    Keyboard,
    Reset,
    Info,
}

/// Paint a crisp Apple SF-Symbols-inspired outline vector icon centered at `c`.
pub fn draw_vector_icon(p: &egui::Painter, c: Pos2, icon: HeaderIcon, color: Color32) {
    let stroke = Stroke::new(1.55, color);
    match icon {
        HeaderIcon::Return => {
            // Apple SF Symbols `return` (↵): vertical stem down, horizontal left, chevron head.
            p.line_segment(
                [Pos2::new(c.x + 4.5, c.y - 4.0), Pos2::new(c.x + 4.5, c.y + 1.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x + 4.5, c.y + 1.5), Pos2::new(c.x - 4.8, c.y + 1.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 1.6, c.y - 1.7), Pos2::new(c.x - 5.0, c.y + 1.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 1.6, c.y + 4.7), Pos2::new(c.x - 5.0, c.y + 1.5)],
                stroke,
            );
        }
        HeaderIcon::Trash => {
            // Apple SF Symbols `trash`
            p.line_segment(
                [Pos2::new(c.x - 5.2, c.y - 3.5), Pos2::new(c.x + 5.2, c.y - 3.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x - 2.0, c.y - 5.4), Pos2::new(c.x + 2.0, c.y - 5.4)],
                stroke,
            );
            let body = Rect::from_center_size(Pos2::new(c.x, c.y + 1.4), Vec2::new(7.8, 7.6));
            p.rect_stroke(body, CornerRadius::same(2), stroke, egui::StrokeKind::Middle);
        }
        HeaderIcon::Screenshot => {
            // Apple SF Symbols `camera.viewfinder`: 4 corner viewfinder brackets + center circle.
            let r = 5.5_f32;
            let b = 2.6_f32;
            // Top-left
            p.line_segment([Pos2::new(c.x - r, c.y - r + b), Pos2::new(c.x - r, c.y - r)], stroke);
            p.line_segment([Pos2::new(c.x - r, c.y - r), Pos2::new(c.x - r + b, c.y - r)], stroke);
            // Top-right
            p.line_segment([Pos2::new(c.x + r - b, c.y - r), Pos2::new(c.x + r, c.y - r)], stroke);
            p.line_segment([Pos2::new(c.x + r, c.y - r), Pos2::new(c.x + r, c.y - r + b)], stroke);
            // Bottom-left
            p.line_segment([Pos2::new(c.x - r, c.y + r - b), Pos2::new(c.x - r, c.y + r)], stroke);
            p.line_segment([Pos2::new(c.x - r, c.y + r), Pos2::new(c.x - r + b, c.y + r)], stroke);
            // Bottom-right
            p.line_segment([Pos2::new(c.x + r - b, c.y + r), Pos2::new(c.x + r, c.y + r)], stroke);
            p.line_segment([Pos2::new(c.x + r, c.y + r), Pos2::new(c.x + r, c.y + r - b)], stroke);
            p.circle_stroke(c, 2.2, stroke);
        }
        HeaderIcon::Chat => {
            // Apple SF Symbols `bubble.left`
            let bubble = Rect::from_center_size(Pos2::new(c.x, c.y - 0.5), Vec2::new(11.5, 8.5));
            p.rect_stroke(bubble, CornerRadius::same(3), stroke, egui::StrokeKind::Middle);
            p.line_segment(
                [
                    Pos2::new(c.x - 3.0, c.y + 3.8),
                    Pos2::new(c.x - 4.2, c.y + 5.8),
                ],
                stroke,
            );
        }
        HeaderIcon::Move => {
            // Apple SF Symbols `arrow.up.and.down.and.arrow.left.and.right`
            p.line_segment([Pos2::new(c.x - 5.4, c.y), Pos2::new(c.x + 5.4, c.y)], stroke);
            p.line_segment([Pos2::new(c.x, c.y - 5.4), Pos2::new(c.x, c.y + 5.4)], stroke);
            p.line_segment([Pos2::new(c.x - 2.0, c.y - 3.4), Pos2::new(c.x, c.y - 5.5)], stroke);
            p.line_segment([Pos2::new(c.x + 2.0, c.y - 3.4), Pos2::new(c.x, c.y - 5.5)], stroke);
            p.line_segment([Pos2::new(c.x - 2.0, c.y + 3.4), Pos2::new(c.x, c.y + 5.5)], stroke);
            p.line_segment([Pos2::new(c.x + 2.0, c.y + 3.4), Pos2::new(c.x, c.y + 5.5)], stroke);
        }
        HeaderIcon::Expand => {
            // Apple SF Symbols `arrow.up.left.and.arrow.down.right`
            p.line_segment([Pos2::new(c.x - 4.5, c.y + 4.5), Pos2::new(c.x + 4.5, c.y - 4.5)], stroke);
            p.line_segment([Pos2::new(c.x + 1.0, c.y - 4.5), Pos2::new(c.x + 4.5, c.y - 4.5)], stroke);
            p.line_segment([Pos2::new(c.x + 4.5, c.y - 1.0), Pos2::new(c.x + 4.5, c.y - 4.5)], stroke);
            p.line_segment([Pos2::new(c.x - 4.5, c.y + 1.0), Pos2::new(c.x - 4.5, c.y + 4.5)], stroke);
            p.line_segment([Pos2::new(c.x - 1.0, c.y + 4.5), Pos2::new(c.x - 4.5, c.y + 4.5)], stroke);
        }
        HeaderIcon::Collapse => {
            // Apple SF Symbols `arrow.down.right.and.arrow.up.left`
            p.line_segment([Pos2::new(c.x - 5.0, c.y - 5.0), Pos2::new(c.x - 1.2, c.y - 1.2)], stroke);
            p.line_segment([Pos2::new(c.x + 5.0, c.y + 5.0), Pos2::new(c.x + 1.2, c.y + 1.2)], stroke);
            p.line_segment([Pos2::new(c.x - 3.8, c.y - 1.2), Pos2::new(c.x - 1.2, c.y - 1.2)], stroke);
            p.line_segment([Pos2::new(c.x - 1.2, c.y - 3.8), Pos2::new(c.x - 1.2, c.y - 1.2)], stroke);
            p.line_segment([Pos2::new(c.x + 3.8, c.y + 1.2), Pos2::new(c.x + 1.2, c.y + 1.2)], stroke);
            p.line_segment([Pos2::new(c.x + 1.2, c.y + 3.8), Pos2::new(c.x + 1.2, c.y + 1.2)], stroke);
        }
        HeaderIcon::More => {
            // Apple SF Symbols `ellipsis`: horizontal 3 clean dots
            for dx in [-4.2_f32, 0.0, 4.2] {
                p.circle_filled(Pos2::new(c.x + dx, c.y), 1.35, color);
            }
        }
        HeaderIcon::Minimize => {
            // Apple SF Symbols `minus`
            p.line_segment(
                [Pos2::new(c.x - 4.8, c.y), Pos2::new(c.x + 4.8, c.y)],
                Stroke::new(1.75, color),
            );
        }
        HeaderIcon::Close => {
            // Apple SF Symbols `xmark`
            p.line_segment(
                [Pos2::new(c.x - 4.0, c.y - 4.0), Pos2::new(c.x + 4.0, c.y + 4.0)],
                Stroke::new(1.7, color),
            );
            p.line_segment(
                [Pos2::new(c.x + 4.0, c.y - 4.0), Pos2::new(c.x - 4.0, c.y + 4.0)],
                Stroke::new(1.7, color),
            );
        }
        HeaderIcon::ChevronUp => {
            p.line_segment(
                [Pos2::new(c.x - 4.5, c.y + 2.0), Pos2::new(c.x, c.y - 2.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x, c.y - 2.5), Pos2::new(c.x + 4.5, c.y + 2.0)],
                stroke,
            );
        }
        HeaderIcon::ChevronDown => {
            p.line_segment(
                [Pos2::new(c.x - 4.5, c.y - 2.0), Pos2::new(c.x, c.y + 2.5)],
                stroke,
            );
            p.line_segment(
                [Pos2::new(c.x, c.y + 2.5), Pos2::new(c.x + 4.5, c.y - 2.0)],
                stroke,
            );
        }
        HeaderIcon::Gear => {
            p.circle_stroke(c, 3.0, stroke);
            for i in 0..6 {
                let a = (i as f32) * std::f32::consts::TAU / 6.0;
                let dir = Vec2::new(a.cos(), a.sin());
                p.line_segment([c + dir * 4.2, c + dir * 6.0], stroke);
            }
        }
        HeaderIcon::Speaker => {
            let pts = vec![
                Pos2::new(c.x - 5.2, c.y - 2.2),
                Pos2::new(c.x - 2.6, c.y - 2.2),
                Pos2::new(c.x + 0.5, c.y - 4.6),
                Pos2::new(c.x + 0.5, c.y + 4.6),
                Pos2::new(c.x - 2.6, c.y + 2.2),
                Pos2::new(c.x - 5.2, c.y + 2.2),
            ];
            p.add(egui::Shape::closed_line(pts, stroke));
            p.line_segment([Pos2::new(c.x + 3.0, c.y - 2.5), Pos2::new(c.x + 3.0, c.y + 2.5)], stroke);
            p.line_segment([Pos2::new(c.x + 5.2, c.y - 4.2), Pos2::new(c.x + 5.2, c.y + 4.2)], stroke);
        }
        HeaderIcon::Chip => {
            let box_r = Rect::from_center_size(c, Vec2::splat(8.5));
            p.rect_stroke(box_r, CornerRadius::same(2), stroke, egui::StrokeKind::Middle);
            p.rect_stroke(
                Rect::from_center_size(c, Vec2::splat(3.5)),
                CornerRadius::same(1),
                stroke,
                egui::StrokeKind::Middle,
            );
            for d in [-2.2_f32, 2.2] {
                p.line_segment([Pos2::new(c.x + d, c.y - 4.3), Pos2::new(c.x + d, c.y - 6.2)], stroke);
                p.line_segment([Pos2::new(c.x + d, c.y + 4.3), Pos2::new(c.x + d, c.y + 6.2)], stroke);
                p.line_segment([Pos2::new(c.x - 4.3, c.y + d), Pos2::new(c.x - 6.2, c.y + d)], stroke);
                p.line_segment([Pos2::new(c.x + 4.3, c.y + d), Pos2::new(c.x + 6.2, c.y + d)], stroke);
            }
        }
        HeaderIcon::Palette => {
            p.circle_stroke(c, 5.5, stroke);
            p.circle_filled(Pos2::new(c.x - 2.2, c.y - 1.6), 1.0, color);
            p.circle_filled(Pos2::new(c.x + 1.4, c.y - 2.4), 1.0, color);
            p.circle_filled(Pos2::new(c.x + 2.4, c.y + 0.8), 1.0, color);
        }
        HeaderIcon::Shield => {
            let pts = vec![
                Pos2::new(c.x, c.y - 5.8),
                Pos2::new(c.x + 4.8, c.y - 3.6),
                Pos2::new(c.x + 4.2, c.y + 1.5),
                Pos2::new(c.x, c.y + 5.6),
                Pos2::new(c.x - 4.2, c.y + 1.5),
                Pos2::new(c.x - 4.8, c.y - 3.6),
            ];
            p.add(egui::Shape::closed_line(pts, stroke));
        }
        HeaderIcon::Keyboard => {
            let kb = Rect::from_center_size(c, Vec2::new(12.0, 8.0));
            p.rect_stroke(kb, CornerRadius::same(2), stroke, egui::StrokeKind::Middle);
            for dx in [-3.2_f32, 0.0, 3.2] {
                p.circle_filled(Pos2::new(c.x + dx, c.y - 1.2), 0.8, color);
            }
            p.line_segment([Pos2::new(c.x - 3.0, c.y + 1.6), Pos2::new(c.x + 3.0, c.y + 1.6)], stroke);
        }
        HeaderIcon::Reset => {
            p.circle_stroke(c, 4.5, stroke);
            p.line_segment([Pos2::new(c.x + 2.5, c.y - 5.2), Pos2::new(c.x + 4.8, c.y - 2.5)], stroke);
        }
        HeaderIcon::Info => {
            p.circle_stroke(c, 5.5, stroke);
            p.circle_filled(Pos2::new(c.x, c.y - 2.4), 0.9, color);
            p.line_segment([Pos2::new(c.x, c.y - 0.5), Pos2::new(c.x, c.y + 3.0)], stroke);
        }
    }
}

/// Draw an outline section/sidebar icon directly in a 16×16 box.
pub fn paint_outline_icon(ui: &mut egui::Ui, icon: HeaderIcon, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    draw_vector_icon(ui.painter(), rect.center(), icon, color);
}

/// Sidebar / tab navigation button for Settings (`#7955F5` filled when selected).
pub fn settings_nav_button(
    ui: &mut egui::Ui,
    icon: HeaderIcon,
    label: &str,
    active: bool,
    width: f32,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 36.0), Sense::click());
    let hovered = resp.hovered();
    let fill = if active {
        PRIMARY_ACCENT
    } else if hovered {
        with_alpha(CARD_BORDER, 90)
    } else {
        Color32::TRANSPARENT
    };
    if fill != Color32::TRANSPARENT {
        ui.painter()
            .rect_filled(rect, CornerRadius::same(10), fill);
    }
    if resp.has_focus() {
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(10),
            Stroke::new(1.5, BUTTON_HOVER),
            egui::StrokeKind::Inside,
        );
    }
    let fg = if active {
        Color32::WHITE
    } else if hovered {
        TEXT_PRIMARY
    } else {
        TEXT_SECONDARY
    };
    let clipped = ui.painter().with_clip_rect(rect.shrink(2.0));
    if width < 76.0 {
        draw_vector_icon(&clipped, rect.center(), icon, fg);
        return resp.on_hover_text(label);
    }
    let compact = width < 126.0;
    let icon_x = if compact {
        rect.left() + 14.0
    } else {
        rect.left() + 18.0
    };
    let text_x = if compact {
        rect.left() + 26.0
    } else {
        rect.left() + 34.0
    };
    draw_vector_icon(&clipped, Pos2::new(icon_x, rect.center().y), icon, fg);
    let font_size = if compact { 12.0 } else { 13.0 };
    let galley = clipped.layout_no_wrap(
        label.to_string(),
        egui::FontId::proportional(font_size),
        fg,
    );
    clipped.galley(
        Pos2::new(text_x, rect.center().y - galley.size().y * 0.5),
        galley,
        fg,
    );
    resp
}

/// Compact square icon button for toolbar and panel controls.
pub fn icon_button(ui: &mut egui::Ui, icon: HeaderIcon, tooltip: &str) -> egui::Response {
    icon_button_active(ui, icon, false, tooltip)
}

/// Compact square icon button with optional active highlight state.
pub fn icon_button_active(
    ui: &mut egui::Ui,
    icon: HeaderIcon,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let size = Vec2::splat(30.0);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    let hovered = resp.hovered();
    let down = resp.is_pointer_button_down_on();
    let is_close = matches!(icon, HeaderIcon::Close);

    let fill = if is_close {
        if down {
            Color32::from_rgb(0xC9, 0x20, 0x39)
        } else if hovered {
            Color32::from_rgb(0xFF, 0x45, 0x5E)
        } else {
            with_alpha(ERROR_RED, 225)
        }
    } else if hovered {
        with_alpha(PRIMARY_ACCENT, if down { 200 } else { 115 })
    } else if active {
        with_alpha(PRIMARY_ACCENT, 85)
    } else {
        with_alpha(ANSWER_CARD_BG, 180)
    };
    let border = if is_close {
        with_alpha(ERROR_RED, 255)
    } else if hovered || active {
        BUTTON_HOVER
    } else {
        with_alpha(CARD_BORDER, 180)
    };

    ui.painter()
        .rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(BUTTON_RADIUS),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let color = if is_close || hovered || active {
        Color32::WHITE
    } else {
        TEXT_SECONDARY
    };
    draw_vector_icon(ui.painter(), rect.center(), icon, color);
    resp.on_hover_text(tooltip)
}

/// Paint the MeetMate audio-wave logo mark.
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

/// Paint an animated amber/green audio waveform badge for the live question strip.
pub fn paint_question_waveform(ui: &mut egui::Ui, active: bool) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(26.0, 22.0), Sense::hover());
    ui.painter().rect_filled(
        rect,
        CornerRadius::same(8),
        with_alpha(
            if active { PAUSED_AMBER } else { CARD_BORDER },
            if active { 28 } else { 45 },
        ),
    );
    let c = rect.center();
    let p = ui.painter();
    let t = if active { ui.input(|i| i.time) as f32 } else { 0.0 };
    let base = [5.0_f32, 11.0, 8.0, 12.0];
    let color = if active { PAUSED_AMBER } else { TEXT_MUTED };
    for (idx, b) in base.iter().enumerate() {
        let anim = if active {
            ((t * 6.0 + (idx as f32) * 1.4).sin() * 0.5 + 0.5) * 5.0
        } else {
            0.0
        };
        let h = (b + anim).min(14.0);
        let x = c.x - 6.0 + (idx as f32) * 4.0;
        p.line_segment(
            [Pos2::new(x, c.y - h * 0.5), Pos2::new(x, c.y + h * 0.5)],
            Stroke::new(2.0, color),
        );
    }
}

/// Paint a small 4-point sparkle accent icon for Suggested Answer.
pub fn paint_sparkle_icon(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    let c = rect.center();
    let p = ui.painter();
    p.line_segment(
        [Pos2::new(c.x, c.y - 6.0), Pos2::new(c.x, c.y + 6.0)],
        Stroke::new(1.8, color),
    );
    p.line_segment(
        [Pos2::new(c.x - 6.0, c.y), Pos2::new(c.x + 6.0, c.y)],
        Stroke::new(1.8, color),
    );
    p.circle_filled(c, 2.0, color);
}

/// Paint a crisp violet circular bullet marker aligned with answer bullet text.
pub fn paint_bullet_dot(ui: &mut egui::Ui, row_height: f32, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::new(12.0, row_height), Sense::hover());
    ui.painter().circle_filled(rect.center(), 3.2, color);
}

/// Paint a tiny chat bubble icon for Transcript & Question headers.
pub fn paint_chat_icon(ui: &mut egui::Ui, color: Color32) {
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(16.0), Sense::hover());
    draw_vector_icon(ui.painter(), rect.center(), HeaderIcon::Chat, color);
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
        Color32::from_rgb(0x45, 0x4B, 0x56)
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

/// Primary violet action button (`#7955F5` / `#9174FF`).
pub fn accent_button(ui: &mut egui::Ui, label: &str, enabled: bool) -> egui::Response {
    let btn = egui::Button::new(egui::RichText::new(label).strong().size(12.5).color(Color32::WHITE))
        .fill(if enabled {
            PRIMARY_ACCENT
        } else {
            with_alpha(CARD_BORDER, 150)
        })
        .stroke(Stroke::new(1.0, with_alpha(BUTTON_HOVER, 140)))
        .corner_radius(CornerRadius::same(BUTTON_RADIUS));
    ui.add_enabled(enabled, btn)
}

/// Primary Answer CTA button with crisp rounded corners and Apple Return (`↵`) icon.
pub fn answer_gradient_button(ui: &mut egui::Ui, label: &str, tooltip: &str) -> egui::Response {
    let font_id = egui::FontId::proportional(12.5);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id, Color32::WHITE);
    let width = (galley.size().x + 38.0).max(88.0);
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, 32.0), Sense::click());
    let hovered = resp.hovered();
    let down = resp.is_pointer_button_down_on();

    let base_col = if down {
        Color32::from_rgb(0x5E, 0x3D, 0xD6)
    } else if hovered {
        BUTTON_HOVER
    } else {
        PRIMARY_ACCENT
    };

    ui.painter()
        .rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), base_col);
    if !down {
        let top_gloss = Rect::from_min_max(
            Pos2::new(rect.left() + 1.0, rect.top() + 1.0),
            Pos2::new(rect.right() - 1.0, rect.center().y),
        );
        ui.painter().rect_filled(
            top_gloss,
            CornerRadius {
                nw: BUTTON_RADIUS.saturating_sub(1),
                ne: BUTTON_RADIUS.saturating_sub(1),
                sw: 2,
                se: 2,
            },
            with_alpha(Color32::WHITE, if hovered { 26 } else { 18 }),
        );
    }
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(BUTTON_RADIUS),
        Stroke::new(1.0, with_alpha(BUTTON_HOVER, 210)),
        egui::StrokeKind::Inside,
    );

    let ic = Pos2::new(rect.left() + 15.0, rect.center().y);
    draw_vector_icon(ui.painter(), ic, HeaderIcon::Return, Color32::WHITE);

    let text_pos = Pos2::new(
        rect.left() + 26.0,
        rect.center().y - galley.size().y * 0.5,
    );
    ui.painter().galley(text_pos, galley, Color32::WHITE);

    resp.on_hover_text(tooltip)
}

/// Compact pill button with outline icon + text label used inside the floating toolbar.
pub fn toolbar_pill_button(
    ui: &mut egui::Ui,
    icon: HeaderIcon,
    label: Option<&str>,
    active: bool,
    tooltip: &str,
) -> egui::Response {
    let icon_only = label.is_none();
    let (galley_opt, w) = match label {
        Some(txt) => {
            let g = ui.painter().layout_no_wrap(
                txt.to_string(),
                egui::FontId::proportional(12.0),
                TEXT_PRIMARY,
            );
            let w = g.size().x + 30.0;
            (Some(g), w)
        }
        None => (None, 32.0),
    };
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(w, 32.0), Sense::click());
    let hovered = resp.hovered();
    let down = resp.is_pointer_button_down_on();

    let fill = if down {
        with_alpha(PRIMARY_ACCENT, 140)
    } else if hovered {
        with_alpha(CARD_BORDER, 160)
    } else if active {
        with_alpha(PRIMARY_ACCENT, 75)
    } else {
        with_alpha(ANSWER_CARD_BG, 210)
    };
    let border = if active || hovered {
        BUTTON_HOVER
    } else {
        CARD_BORDER
    };

    ui.painter()
        .rect_filled(rect, CornerRadius::same(BUTTON_RADIUS), fill);
    ui.painter().rect_stroke(
        rect,
        CornerRadius::same(BUTTON_RADIUS),
        Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );

    let fg = if active || hovered {
        Color32::WHITE
    } else {
        TEXT_SECONDARY
    };
    let ic = if icon_only {
        rect.center()
    } else {
        Pos2::new(rect.left() + 13.0, rect.center().y)
    };
    draw_vector_icon(ui.painter(), ic, icon, fg);

    if let Some(galley) = galley_opt {
        let pos = Pos2::new(rect.left() + 23.0, rect.center().y - galley.size().y * 0.5);
        ui.painter().galley(pos, galley, fg);
    }
    resp.on_hover_text(tooltip)
}
