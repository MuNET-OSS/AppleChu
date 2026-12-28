use std::sync::{OnceLock, RwLock};

use egui::{self, Color32, CornerRadius, Stroke};

pub const CONTROL_HEIGHT: f32 = 30.0;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Palette {
    pub dark: bool,
    pub page_bg: Color32,
    pub sidebar_bg: Color32,
    pub card_bg: Color32,
    pub bottom_bg: Color32,
    pub nav_hover: Color32,
    pub nav_active: Color32,
    pub nav_inactive_text: Color32,
    pub border: Color32,
    pub input_bg: Color32,
    pub input_border: Color32,
    pub switch_track_off: Color32,
    pub switch_thumb_off: Color32,
    pub accent: Color32,
    pub accent_deep: Color32,
    pub selection_bg: Color32,
    pub primary_btn_bg: Color32,
    pub primary_btn_hover: Color32,
    pub primary_btn_fg: Color32,
    pub btn_bg: Color32,
    pub btn_hover: Color32,
    pub btn_active: Color32,
    pub text_primary: Color32,
    pub text_muted: Color32,
    pub banner_warn_bg: Color32,
    pub banner_warn_text: Color32,
    pub banner_err_bg: Color32,
    pub banner_err_text: Color32,
    pub banner_info_bg: Color32,
    pub banner_info_text: Color32,
    pub success_text: Color32,
}

impl Palette {
    pub const fn default_light() -> Self {
        Self {
            dark: false,
            page_bg: Color32::from_rgb(0xFE, 0xFC, 0xF7),
            sidebar_bg: Color32::from_rgb(0xFA, 0xF6, 0xEE),
            card_bg: Color32::from_rgb(0xF8, 0xF3, 0xE9),
            bottom_bg: Color32::from_rgb(0xF6, 0xF1, 0xE7),
            nav_hover: Color32::from_rgb(0xF6, 0xEE, 0xDC),
            nav_active: Color32::from_rgb(0xF2, 0xDF, 0xB8),
            nav_inactive_text: Color32::from_rgb(0x4A, 0x46, 0x3E),
            border: Color32::from_rgb(0xE2, 0xDA, 0xC9),
            input_bg: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            input_border: Color32::from_rgb(0xD8, 0xCE, 0xBC),
            switch_track_off: Color32::from_rgb(0xE4, 0xDC, 0xCC),
            switch_thumb_off: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            accent: Color32::from_rgb(0xD1, 0x9B, 0x00),
            accent_deep: Color32::from_rgb(0x9E, 0x6E, 0x00),
            selection_bg: Color32::from_rgb(0xF6, 0xDF, 0x9B),
            primary_btn_bg: Color32::from_rgb(0xF3, 0xCF, 0x65),
            primary_btn_hover: Color32::from_rgb(0xEB, 0xC1, 0x4B),
            primary_btn_fg: Color32::from_rgb(0x30, 0x31, 0x33),
            btn_bg: Color32::from_rgb(0xF4, 0xEE, 0xE2),
            btn_hover: Color32::from_rgb(0xED, 0xE6, 0xD5),
            btn_active: Color32::from_rgb(0xE7, 0xDD, 0xC8),
            text_primary: Color32::from_rgb(0x30, 0x31, 0x33),
            text_muted: Color32::from_rgb(0x6E, 0x68, 0x5E),
            banner_warn_bg: Color32::from_rgb(0xFF, 0xF1, 0xC9),
            banner_warn_text: Color32::from_rgb(0x7A, 0x52, 0x00),
            banner_err_bg: Color32::from_rgb(0xFD, 0xE4, 0xE4),
            banner_err_text: Color32::from_rgb(0x9E, 0x1C, 0x1C),
            banner_info_bg: Color32::from_rgb(0xE3, 0xF0, 0xFD),
            banner_info_text: Color32::from_rgb(0x16, 0x4E, 0x87),
            success_text: Color32::from_rgb(0x1F, 0x6F, 0x3D),
        }
    }

    pub const fn default_dark() -> Self {
        Self {
            dark: true,
            page_bg: Color32::from_rgb(0x1F, 0x1D, 0x1E),
            sidebar_bg: Color32::from_rgb(0x25, 0x23, 0x24),
            card_bg: Color32::from_rgb(0x2C, 0x29, 0x2B),
            bottom_bg: Color32::from_rgb(0x25, 0x23, 0x24),
            nav_hover: Color32::from_rgb(0x36, 0x32, 0x35),
            nav_active: Color32::from_rgb(0x47, 0x35, 0x3B),
            nav_inactive_text: Color32::from_rgb(0xB8, 0xB2, 0xB5),
            border: Color32::from_rgb(0x3A, 0x36, 0x38),
            input_bg: Color32::from_rgb(0x22, 0x20, 0x21),
            input_border: Color32::from_rgb(0x52, 0x4C, 0x4F),
            switch_track_off: Color32::from_rgb(0x3F, 0x3A, 0x3D),
            switch_thumb_off: Color32::from_rgb(0xD8, 0xD2, 0xD5),
            accent: Color32::from_rgb(0xE0, 0x83, 0x9B),
            accent_deep: Color32::from_rgb(0xEE, 0x9D, 0xB2),
            selection_bg: Color32::from_rgb(0x56, 0x38, 0x41),
            primary_btn_bg: Color32::from_rgb(0xE0, 0x83, 0x9B),
            primary_btn_hover: Color32::from_rgb(0xEE, 0x9D, 0xB2),
            primary_btn_fg: Color32::from_rgb(0x10, 0x10, 0x10),
            btn_bg: Color32::from_rgb(0x32, 0x2F, 0x31),
            btn_hover: Color32::from_rgb(0x3D, 0x39, 0x3C),
            btn_active: Color32::from_rgb(0x4A, 0x44, 0x48),
            text_primary: Color32::from_rgb(0xF0, 0xEC, 0xEE),
            text_muted: Color32::from_rgb(0xB4, 0xAE, 0xB1),
            banner_warn_bg: Color32::from_rgb(0x3D, 0x2E, 0x14),
            banner_warn_text: Color32::from_rgb(0xFC, 0xD3, 0x4D),
            banner_err_bg: Color32::from_rgb(0x3D, 0x1A, 0x1E),
            banner_err_text: Color32::from_rgb(0xFC, 0xA5, 0xA5),
            banner_info_bg: Color32::from_rgb(0x16, 0x2C, 0x42),
            banner_info_text: Color32::from_rgb(0x93, 0xC5, 0xFD),
            success_text: Color32::from_rgb(0x4A, 0xDE, 0x80),
        }
    }

    pub fn from_spec(spec: &str) -> Option<Self> {
        let mut dark: Option<bool> = None;
        let mut bg = None;
        let mut surface = None;
        let mut surface2 = None;
        let mut hover = None;
        let mut active = None;
        let mut line = None;
        let mut line_strong = None;
        let mut accent = None;
        let mut accent_hover = None;
        let mut accent_fg = None;
        let mut accent_soft = None;
        let mut text = None;
        let mut text_dim = None;

        for pair in spec.split(';') {
            let Some((k, v)) = pair.split_once('=') else {
                continue;
            };
            let key = k.trim();
            let val = v.trim();
            match key {
                "dark" => {
                    dark = match val {
                        "1" => Some(true),
                        "0" => Some(false),
                        _ if val.eq_ignore_ascii_case("true") => Some(true),
                        _ if val.eq_ignore_ascii_case("false") => Some(false),
                        _ => return None,
                    };
                }
                "bg" => bg = parse_hex_color(val),
                "surface" => surface = parse_hex_color(val),
                "surface2" => surface2 = parse_hex_color(val),
                "hover" => hover = parse_hex_color(val),
                "active" => active = parse_hex_color(val),
                "line" => line = parse_hex_color(val),
                "lineStrong" => line_strong = parse_hex_color(val),
                "accent" => accent = parse_hex_color(val),
                "accentHover" => accent_hover = parse_hex_color(val),
                "accentFg" => accent_fg = parse_hex_color(val),
                "accentSoft" => accent_soft = parse_hex_color(val),
                "text" => text = parse_hex_color(val),
                "textDim" => text_dim = parse_hex_color(val),
                _ => {}
            }
        }

        let is_dark = dark?;
        let mut p = if is_dark {
            Self::default_dark()
        } else {
            Self::default_light()
        };

        if let Some(c) = bg {
            p.page_bg = c;
            if is_dark {
                p.input_bg = c;
            }
        }
        if let Some(c) = surface {
            p.sidebar_bg = c;
            p.bottom_bg = c;
            if !is_dark {
                p.card_bg = c;
            }
        }
        if let Some(c) = surface2 {
            p.card_bg = c;
            p.btn_bg = c;
        }
        if let Some(c) = hover {
            p.nav_hover = c;
            p.btn_hover = c;
        }
        if let Some(c) = active {
            p.btn_active = c;
        }
        if let Some(c) = line {
            p.border = c;
        }
        if let Some(c) = line_strong {
            p.input_border = c;
        }
        if let Some(c) = accent {
            p.accent = c;
            p.primary_btn_bg = c;
        }
        if let Some(c) = accent_hover {
            p.accent_deep = c;
            p.primary_btn_hover = c;
        }
        if let Some(c) = accent_fg {
            p.primary_btn_fg = c;
        }
        if let Some(c) = accent_soft {
            p.nav_active = c;
            p.selection_bg = c;
        }
        if let Some(c) = text {
            p.text_primary = c;
        }
        if let Some(c) = text_dim {
            p.text_muted = c;
            p.nav_inactive_text = c;
        }

        p.switch_track_off = blend(p.card_bg, p.input_border, if is_dark { 0.55 } else { 0.65 });
        p.switch_thumb_off = if is_dark {
            blend(p.text_primary, p.text_muted, 0.35)
        } else {
            Color32::WHITE
        };

        Some(p)
    }
}

fn parse_hex_color(raw: &str) -> Option<Color32> {
    let hex = raw.strip_prefix('#')?;
    if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
    let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
    let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
    Some(Color32::from_rgb(r, g, b))
}

pub fn blend(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let mix = |x: u8, y: u8| ((f32::from(x) * (1.0 - t) + f32::from(y) * t).round()) as u8;
    Color32::from_rgb(mix(a.r(), b.r()), mix(a.g(), b.g()), mix(a.b(), b.b()))
}

pub fn switch_thumb_on() -> Color32 {
    let c = accent();
    let lum = 0.2126 * f32::from(c.r()) + 0.7152 * f32::from(c.g()) + 0.0722 * f32::from(c.b());
    if lum > 165.0 {
        Color32::from_rgb(0x18, 0x18, 0x1B)
    } else {
        Color32::WHITE
    }
}

pub fn banner_border(fg: Color32, bg: Color32) -> Color32 {
    blend(bg, fg, 0.28)
}

static ACTIVE_PALETTE: OnceLock<RwLock<Palette>> = OnceLock::new();

fn palette_lock() -> &'static RwLock<Palette> {
    ACTIVE_PALETTE.get_or_init(|| RwLock::new(Palette::default_light()))
}

pub fn palette() -> Palette {
    *palette_lock().read().unwrap_or_else(|e| e.into_inner())
}

pub fn set_palette(next: Palette) {
    *palette_lock().write().unwrap_or_else(|e| e.into_inner()) = next;
}

pub fn page_bg() -> Color32 {
    palette().page_bg
}
pub fn sidebar_bg() -> Color32 {
    palette().sidebar_bg
}
pub fn card_bg() -> Color32 {
    palette().card_bg
}
pub fn bottom_bg() -> Color32 {
    palette().bottom_bg
}
pub fn nav_hover() -> Color32 {
    palette().nav_hover
}
pub fn nav_active() -> Color32 {
    palette().nav_active
}
pub fn nav_inactive_text() -> Color32 {
    palette().nav_inactive_text
}
pub fn border() -> Color32 {
    palette().border
}
pub fn input_border() -> Color32 {
    palette().input_border
}
pub fn switch_track_off() -> Color32 {
    palette().switch_track_off
}
pub fn switch_thumb_off() -> Color32 {
    palette().switch_thumb_off
}
pub fn accent() -> Color32 {
    palette().accent
}
pub fn accent_deep() -> Color32 {
    palette().accent_deep
}
pub fn primary_btn_bg() -> Color32 {
    palette().primary_btn_bg
}
pub fn primary_btn_hover() -> Color32 {
    palette().primary_btn_hover
}
pub fn primary_btn_fg() -> Color32 {
    palette().primary_btn_fg
}
pub fn text_primary() -> Color32 {
    palette().text_primary
}
pub fn text_muted() -> Color32 {
    palette().text_muted
}
pub fn banner_warn_bg() -> Color32 {
    palette().banner_warn_bg
}
pub fn banner_warn_text() -> Color32 {
    palette().banner_warn_text
}
pub fn banner_err_bg() -> Color32 {
    palette().banner_err_bg
}
pub fn banner_err_text() -> Color32 {
    palette().banner_err_text
}
pub fn banner_info_bg() -> Color32 {
    palette().banner_info_bg
}
pub fn banner_info_text() -> Color32 {
    palette().banner_info_text
}
pub fn success_text() -> Color32 {
    palette().success_text
}

pub fn build_visuals() -> egui::Visuals {
    let p = palette();
    let mut visuals = if p.dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    visuals.panel_fill = p.page_bg;
    visuals.window_fill = p.page_bg;
    visuals.faint_bg_color = p.card_bg;
    visuals.extreme_bg_color = p.input_bg;
    visuals.override_text_color = Some(p.text_primary);
    visuals.selection.bg_fill = p.selection_bg;
    visuals.selection.stroke = Stroke::new(1.0, p.accent);
    visuals.window_stroke = Stroke::new(1.0, p.border);
    visuals.window_corner_radius = CornerRadius::same(12);

    // 统一将 expansion 设为 0.0，避免悬停时控件尺寸/文字位置抖动
    visuals.widgets.noninteractive.bg_fill = p.card_bg;
    visuals.widgets.noninteractive.weak_bg_fill = p.card_bg;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(8);
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = p.btn_bg;
    visuals.widgets.inactive.weak_bg_fill = p.btn_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, p.border);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = p.btn_hover;
    visuals.widgets.hovered.weak_bg_fill = p.btn_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = p.btn_active;
    visuals.widgets.active.weak_bg_fill = p.btn_active;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, p.accent_deep);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.active.corner_radius = CornerRadius::same(8);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = p.btn_active;
    visuals.widgets.open.weak_bg_fill = p.btn_active;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, p.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, p.text_primary);
    visuals.widgets.open.corner_radius = CornerRadius::same(8);
    visuals.widgets.open.expansion = 0.0;

    visuals
}

pub fn apply_to_style(style: &mut egui::Style) {
    style.visuals = build_visuals();
    style.interaction.selectable_labels = false;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.interact_size = egui::vec2(40.0, CONTROL_HEIGHT);
    style.spacing.button_padding = egui::vec2(12.0, 5.0);
    style.spacing.scroll = egui::style::ScrollStyle {
        floating: true,
        bar_width: 5.0,
        floating_width: 3.0,
        handle_min_length: 24.0,
        ..egui::style::ScrollStyle::floating()
    };
}

pub fn apply(ctx: &egui::Context) {
    let p = palette();
    let visuals = build_visuals();
    let target = if p.dark {
        egui::Theme::Dark
    } else {
        egui::Theme::Light
    };
    ctx.set_theme(if p.dark {
        egui::ThemePreference::Dark
    } else {
        egui::ThemePreference::Light
    });
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style_of(target)).clone();
    apply_to_style(&mut style);
    ctx.set_style_of(target, style);
}

/// 下拉菜单内统一去掉选项描边，确保未选中、悬停、按下与选中四种状态高度一致，避免出现滚动条。
pub fn combo_popup_style() -> egui::style::StyleModifier {
    egui::style::StyleModifier::new(|style: &mut egui::Style| {
        let p = palette();
        style.spacing.interact_size.y = 28.0;
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
        style.visuals.window_corner_radius = CornerRadius::same(10);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        style.visuals.widgets.inactive.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.inactive.expansion = 0.0;

        style.visuals.widgets.hovered.weak_bg_fill = p.nav_hover;
        style.visuals.widgets.hovered.bg_fill = p.nav_hover;
        style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        style.visuals.widgets.hovered.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.hovered.expansion = 0.0;

        style.visuals.widgets.active.weak_bg_fill = p.nav_active;
        style.visuals.widgets.active.bg_fill = p.nav_active;
        style.visuals.widgets.active.bg_stroke = Stroke::NONE;
        style.visuals.widgets.active.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.active.expansion = 0.0;

        style.visuals.widgets.open.weak_bg_fill = p.nav_active;
        style.visuals.widgets.open.bg_fill = p.nav_active;
        style.visuals.widgets.open.bg_stroke = Stroke::NONE;
        style.visuals.widgets.open.corner_radius = CornerRadius::same(8);
        style.visuals.widgets.open.expansion = 0.0;

        style.visuals.selection.bg_fill = p.nav_active;
        style.visuals.selection.stroke = Stroke::new(1.0, p.text_primary);
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ccm_dark_and_light_theme_specs() {
        let dark = Palette::from_spec(
            "dark=1;bg=#1a1819;surface=#221f21;surface2=#2a2629;accent=#e0839b;accentFg=#101010;text=#ffffff",
        )
        .unwrap();
        assert!(dark.dark);
        assert_eq!(dark.page_bg, Color32::from_rgb(0x1A, 0x18, 0x19));
        assert_eq!(dark.sidebar_bg, Color32::from_rgb(0x22, 0x1F, 0x21));
        assert_eq!(dark.card_bg, Color32::from_rgb(0x2A, 0x26, 0x29));
        assert_eq!(dark.accent, Color32::from_rgb(0xE0, 0x83, 0x9B));
        assert_eq!(dark.primary_btn_fg, Color32::from_rgb(0x10, 0x10, 0x10));

        assert!(Palette::from_spec("invalid").is_none());
    }
}
