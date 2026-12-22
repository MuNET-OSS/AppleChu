//! 参考 MuNET-UI DynamicLight（OKLCH hue = 85° 暖黄色系）的统一配色与 egui 样式。

use egui::{self, Color32, CornerRadius, Stroke};

pub const PAGE_BG: Color32 = Color32::from_rgb(0xFE, 0xFC, 0xF7);
pub const SIDEBAR_BG: Color32 = Color32::from_rgb(0xFA, 0xF6, 0xEE);
pub const CARD_BG: Color32 = Color32::from_rgb(0xF8, 0xF3, 0xE9);
pub const BOTTOM_BG: Color32 = Color32::from_rgb(0xF6, 0xF1, 0xE7);

pub const NAV_HOVER: Color32 = Color32::from_rgb(0xF6, 0xEE, 0xDC);
pub const NAV_ACTIVE: Color32 = Color32::from_rgb(0xF2, 0xDF, 0xB8);

pub const BORDER: Color32 = Color32::from_rgb(0xE2, 0xDA, 0xC9);
pub const INPUT_BG: Color32 = Color32::from_rgb(0xFF, 0xFF, 0xFF);
pub const INPUT_BORDER: Color32 = Color32::from_rgb(0xD8, 0xCE, 0xBC);

pub const ACCENT: Color32 = Color32::from_rgb(0xD1, 0x9B, 0x00);
pub const ACCENT_DEEP: Color32 = Color32::from_rgb(0x9E, 0x6E, 0x00);

pub const PRIMARY_BTN_BG: Color32 = Color32::from_rgb(0xF3, 0xCF, 0x65);
pub const PRIMARY_BTN_HOVER: Color32 = Color32::from_rgb(0xEB, 0xC1, 0x4B);

pub const BTN_BG: Color32 = Color32::from_rgb(0xF4, 0xEE, 0xE2);
pub const BTN_HOVER: Color32 = Color32::from_rgb(0xED, 0xE6, 0xD5);
pub const BTN_ACTIVE: Color32 = Color32::from_rgb(0xE7, 0xDD, 0xC8);

pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(0x30, 0x31, 0x33);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(0x6E, 0x68, 0x5E);

/// 统一单行输入框、按钮、下拉框与行容器高度。
pub const CONTROL_HEIGHT: f32 = 28.0;

pub fn build_visuals() -> egui::Visuals {
    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = PAGE_BG;
    visuals.window_fill = PAGE_BG;
    visuals.faint_bg_color = CARD_BG;
    visuals.extreme_bg_color = INPUT_BG;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = Color32::from_rgb(0xF6, 0xDF, 0x9B);
    visuals.selection.stroke = Stroke::new(1.0, ACCENT);
    visuals.window_stroke = Stroke::new(1.0, BORDER);
    visuals.window_corner_radius = CornerRadius::same(10);

    // 统一将 expansion 设为 0.0，避免悬停时控件尺寸/文字位置抖动
    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.weak_bg_fill = CARD_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);
    visuals.widgets.noninteractive.expansion = 0.0;

    visuals.widgets.inactive.bg_fill = BTN_BG;
    visuals.widgets.inactive.weak_bg_fill = BTN_BG;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, INPUT_BORDER);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(7);
    visuals.widgets.inactive.expansion = 0.0;

    visuals.widgets.hovered.bg_fill = BTN_HOVER;
    visuals.widgets.hovered.weak_bg_fill = BTN_HOVER;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(7);
    visuals.widgets.hovered.expansion = 0.0;

    visuals.widgets.active.bg_fill = BTN_ACTIVE;
    visuals.widgets.active.weak_bg_fill = BTN_ACTIVE;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0, ACCENT_DEEP);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.active.corner_radius = CornerRadius::same(7);
    visuals.widgets.active.expansion = 0.0;

    visuals.widgets.open.bg_fill = BTN_ACTIVE;
    visuals.widgets.open.weak_bg_fill = BTN_ACTIVE;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0, ACCENT);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0, TEXT_PRIMARY);
    visuals.widgets.open.corner_radius = CornerRadius::same(7);
    visuals.widgets.open.expansion = 0.0;

    visuals
}

/// 将内置暖黄主题局部应用到某个 `egui::Style`，避免嵌入时污染宿主全局主题。
pub fn apply_to_style(style: &mut egui::Style) {
    style.visuals = build_visuals();
    style.interaction.selectable_labels = false;
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.interact_size = egui::vec2(40.0, CONTROL_HEIGHT);
    style.spacing.button_padding = egui::vec2(10.0, 4.0);
}

/// 将内置暖黄主题应用到全局 `egui::Context`（供独立桌面程序使用）。
pub fn apply(ctx: &egui::Context) {
    let visuals = build_visuals();
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style_of(egui::Theme::Light)).clone();
    apply_to_style(&mut style);
    ctx.set_style_of(egui::Theme::Light, style);
}

/// 下拉菜单内统一去掉选项描边，确保未选中、悬停、按下与选中四种状态高度一致，避免出现滚动条。
pub fn combo_popup_style() -> egui::style::StyleModifier {
    egui::style::StyleModifier::new(|style: &mut egui::Style| {
        style.spacing.interact_size.y = 24.0;
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        style.visuals.widgets.inactive.weak_bg_fill = Color32::TRANSPARENT;
        style.visuals.widgets.inactive.bg_stroke = Stroke::NONE;
        style.visuals.widgets.inactive.expansion = 0.0;

        style.visuals.widgets.hovered.weak_bg_fill = NAV_HOVER;
        style.visuals.widgets.hovered.bg_fill = NAV_HOVER;
        style.visuals.widgets.hovered.bg_stroke = Stroke::NONE;
        style.visuals.widgets.hovered.expansion = 0.0;

        style.visuals.widgets.active.weak_bg_fill = NAV_ACTIVE;
        style.visuals.widgets.active.bg_fill = NAV_ACTIVE;
        style.visuals.widgets.active.bg_stroke = Stroke::NONE;
        style.visuals.widgets.active.expansion = 0.0;

        style.visuals.widgets.open.weak_bg_fill = NAV_ACTIVE;
        style.visuals.widgets.open.bg_fill = NAV_ACTIVE;
        style.visuals.widgets.open.bg_stroke = Stroke::NONE;
        style.visuals.widgets.open.expansion = 0.0;

        style.visuals.selection.bg_fill = NAV_ACTIVE;
        style.visuals.selection.stroke = Stroke::new(1.0, TEXT_PRIMARY);
    })
}
