//! 跨平台纯数据结构与辅助函数，供可嵌入编辑器库与独立桌面入口复用。

use std::path::Path;

use applechu_config::CONFIG_FILENAME;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MonitorInfo {
    pub index: i32,
    pub label: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ComPortInfo {
    pub port: u32,
    pub name: Option<String>,
}

impl ComPortInfo {
    pub fn display_label(&self) -> String {
        let Some(raw) = self.name.as_deref() else {
            return format!("COM{}", self.port);
        };
        let cleaned = strip_com_suffix(raw.trim(), self.port);
        if cleaned.is_empty() {
            format!("COM{}", self.port)
        } else {
            format!("COM{} - {cleaned}", self.port)
        }
    }
}

fn strip_com_suffix(name: &str, port: u32) -> &str {
    let suffix = format!("(COM{port})");
    if name.len() >= suffix.len() {
        let split = name.len() - suffix.len();
        if name.is_char_boundary(split) && name[split..].eq_ignore_ascii_case(&suffix) {
            return name[..split].trim();
        }
    }
    name
}

/// 可选的运行环境枚举信息（嵌入式场景下可为空，界面会自动退化为手动输入）。
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct EnvironmentOptions {
    pub com_ports: Vec<ComPortInfo>,
    pub monitors: Vec<MonitorInfo>,
    pub local_dlls: Vec<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Page {
    Server,
    Cabinet,
    Input,
    Display,
    Audio,
    Gameplay,
    Unlocker,
    Debug,
    Advanced,
    DoNotDisable,
}

impl Page {
    pub const ALL: [Page; 10] = [
        Page::Server,
        Page::Cabinet,
        Page::Input,
        Page::Display,
        Page::Audio,
        Page::Gameplay,
        Page::Unlocker,
        Page::Debug,
        Page::Advanced,
        Page::DoNotDisable,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Page::Server => "服务器",
            Page::Cabinet => "机台设置",
            Page::Input => "输入设备",
            Page::Display => "显示",
            Page::Audio => "音频",
            Page::Gameplay => "游玩设置",
            Page::Unlocker => "内容解锁",
            Page::Debug => "调试工具",
            Page::Advanced => "高级设置",
            Page::DoNotDisable => "不建议关闭",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum KeySlot {
    Test,
    Service,
    Coin,
    Autoplay,
    RestartSong,
    SkipSong,
    EndPlay,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DropTarget {
    Aime,
    ControllerDll,
    ChuniIo32,
    ChuniIo64,
}

impl DropTarget {
    pub fn accepts_path(self, path: &Path) -> bool {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase());
        match self {
            DropTarget::Aime => matches!(ext.as_deref(), Some("dll" | "txt")),
            DropTarget::ControllerDll | DropTarget::ChuniIo32 | DropTarget::ChuniIo64 => {
                matches!(ext.as_deref(), Some("dll"))
            }
        }
    }

    pub fn rejected_hint(self) -> &'static str {
        match self {
            DropTarget::Aime => "此处仅支持 .dll 或 .txt 文件",
            DropTarget::ControllerDll | DropTarget::ChuniIo32 | DropTarget::ChuniIo64 => {
                "此处仅支持 .dll 文件"
            }
        }
    }
}

pub fn is_config_file(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(|name| name.eq_ignore_ascii_case(CONFIG_FILENAME))
}

pub fn is_valid_aime_card(card: &str) -> bool {
    card.len() == 20 && card.bytes().all(|byte| byte.is_ascii_digit())
}

/// 生成 20 位虚拟卡号，首位避开 3（Bananapass 卡段）。
pub fn random_aime_card() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};

    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0x9e37_79b9_7f4a_7c15)
        | 1;
    let mut next = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed.wrapping_mul(0x2545_f491_4f6c_dd1d)
    };

    let mut card = String::with_capacity(20);
    card.push(b"012456789"[(next() % 9) as usize] as char);
    for _ in 1..20 {
        card.push((b'0' + (next() % 10) as u8) as char);
    }
    card
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn com_port_display_label_formats_and_strips_suffix() {
        assert_eq!(
            ComPortInfo {
                port: 3,
                name: Some("USB-Serial CH340 (COM3)".to_owned()),
            }
            .display_label(),
            "COM3 - USB-Serial CH340"
        );
        assert_eq!(
            ComPortInfo {
                port: 4,
                name: Some("SEGA Aime Reader".to_owned()),
            }
            .display_label(),
            "COM4 - SEGA Aime Reader"
        );
        assert_eq!(
            ComPortInfo {
                port: 5,
                name: None,
            }
            .display_label(),
            "COM5"
        );
        assert_eq!(
            ComPortInfo {
                port: 6,
                name: Some("(com6)".to_owned()),
            }
            .display_label(),
            "COM6"
        );
    }

    #[test]
    fn aime_card_validation_and_generation() {
        let card = random_aime_card();
        assert!(is_valid_aime_card(&card));
        assert!(!card.starts_with('3'));
        assert!(!is_valid_aime_card("12345"));
        assert!(!is_valid_aime_card("1234567890123456789a"));
    }

    #[test]
    fn drop_target_filters_extensions() {
        assert!(DropTarget::Aime.accepts_path(Path::new("aimeio.dll")));
        assert!(DropTarget::Aime.accepts_path(Path::new("aime.txt")));
        assert!(!DropTarget::Aime.accepts_path(Path::new("image.png")));

        assert!(DropTarget::ControllerDll.accepts_path(Path::new("chuniio.dll")));
        assert!(!DropTarget::ControllerDll.accepts_path(Path::new("aime.txt")));
        assert!(!DropTarget::ChuniIo32.accepts_path(Path::new("note.md")));
        assert!(DropTarget::ChuniIo64.accepts_path(Path::new("io_x64.DLL")));
        assert!(is_config_file(Path::new("/tmp/AppleChu.toml")));
        assert!(!is_config_file(Path::new("/tmp/other.toml")));
    }
}
