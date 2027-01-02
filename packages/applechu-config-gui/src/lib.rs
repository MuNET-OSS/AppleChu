//! 可嵌入的 AppleChu v2 配置编辑器纯 `egui` 库。

pub mod app_compat;
mod editor;
mod keys;
mod model;
pub mod theme;

pub use applechu_config;
pub use editor::{
    section_card, ConfigEditor, EditorAction, EditorOutput, EditorShowOptions, FilePickKind,
};
pub use keys::egui_key_to_vk;
pub use model::{
    has_non_ascii_path, is_config_file, is_valid_aime_card, random_aime_card, ComPortInfo,
    DropTarget, EnvironmentOptions, KeySlot, MonitorInfo, Page,
};
