//! 字体与主题设置：加载系统中文字体，避免内嵌大型字体文件拖慢构建和增大体积。

use std::borrow::Cow;
use std::sync::Arc;

use eframe::egui::{self, FontFamily};

pub fn install(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();

    let mut proportional = Vec::new();
    for (key, path, index) in system_cjk_fonts() {
        if load_font(&mut fonts, key, &path, index) {
            proportional.push(key.to_owned());
        }
    }
    let mut monospace = Vec::new();
    for (key, path, index) in system_monospace_fonts() {
        if load_font(&mut fonts, key, &path, index) {
            monospace.push(key.to_owned());
        }
    }

    // 中文放在首位避免中英文基线错位，缺失字形再回退默认字体
    let prop_family = fonts.families.entry(FontFamily::Proportional).or_default();
    for key in proportional.iter().rev() {
        if !prop_family.contains(key) {
            prop_family.insert(0, key.clone());
        }
    }

    let mono_family = fonts.families.entry(FontFamily::Monospace).or_default();
    for key in monospace.into_iter().rev() {
        if !mono_family.contains(&key) {
            mono_family.insert(0, key);
        }
    }
    // 等宽字体无中文字形，把中文字体追加到末尾兜底以保留 ASCII 等宽
    for key in proportional {
        if !mono_family.contains(&key) {
            mono_family.push(key);
        }
    }

    ctx.set_fonts(fonts);
    ctx.set_theme(egui::ThemePreference::Light);
    ctx.set_visuals(egui::Visuals::light());

    let mut style = (*ctx.style_of(egui::Theme::Light)).clone();
    style.interaction.selectable_labels = false;
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    ctx.set_style_of(egui::Theme::Light, style);
}

#[cfg(windows)]
fn system_cjk_fonts() -> Vec<(&'static str, String, u32)> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_owned());
    [
        ("msyh", "msyh.ttc", 0),
        ("msyh-ttf", "msyh.ttf", 0),
        ("msyhbd", "msyhbd.ttc", 0),
        ("simhei", "simhei.ttf", 0),
        ("deng", "Deng.ttf", 0),
        ("simsun", "simsun.ttc", 0),
    ]
    .into_iter()
    .map(|(key, file, index)| (key, format!("{windir}\\Fonts\\{file}"), index))
    .collect()
}

#[cfg(not(windows))]
fn system_cjk_fonts() -> Vec<(&'static str, String, u32)> {
    [
        (
            "noto-cjk",
            "/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc",
            0,
        ),
        (
            "noto-cjk-sc",
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
            0,
        ),
        (
            "wqy-microhei",
            "/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc",
            0,
        ),
        (
            "wqy-zenhei",
            "/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc",
            0,
        ),
    ]
    .into_iter()
    .map(|(key, path, index)| (key, path.to_owned(), index))
    .collect()
}

#[cfg(windows)]
fn system_monospace_fonts() -> Vec<(&'static str, String, u32)> {
    let windir = std::env::var("WINDIR").unwrap_or_else(|_| "C:\\Windows".to_owned());
    [("consola", "consola.ttf", 0), ("cour", "cour.ttf", 0)]
        .into_iter()
        .map(|(key, file, index)| (key, format!("{windir}\\Fonts\\{file}"), index))
        .collect()
}

#[cfg(not(windows))]
fn system_monospace_fonts() -> Vec<(&'static str, String, u32)> {
    [("dejavu-mono", "/usr/share/fonts/TTF/DejaVuSansMono.ttf", 0)]
        .into_iter()
        .map(|(key, path, index)| (key, path.to_owned(), index))
        .collect()
}

fn load_font(fonts: &mut egui::FontDefinitions, key: &str, path: &str, index: u32) -> bool {
    if fonts.font_data.contains_key(key) {
        return true;
    }
    let Ok(bytes) = std::fs::read(path) else {
        return false;
    };
    fonts.font_data.insert(
        key.to_owned(),
        Arc::new(egui::FontData {
            font: Cow::Owned(bytes),
            index,
            tweak: Default::default(),
        }),
    );
    true
}
