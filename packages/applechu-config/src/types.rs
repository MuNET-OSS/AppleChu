//! 配置枚举与基础值类型（VirtualKey / CabinetMode / AimeMode / ControllerMode）。

use std::fmt;

/// Windows 虚拟键码封装。规范化输出优先使用可读键名，生僻键码输出十六进制，绝不输出十进制整数。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct VirtualKey(pub u8);

impl VirtualKey {
    pub const fn new(code: u8) -> Self {
        Self(code)
    }

    pub const fn raw(self) -> u8 {
        self.0
    }

    pub const fn code(self) -> i32 {
        self.0 as i32
    }

    pub fn parse_value(value: &toml::Value) -> Option<Self> {
        match value {
            toml::Value::Integer(code) => u8::try_from(*code).ok().map(Self),
            toml::Value::String(text) => Self::parse_str(text),
            _ => None,
        }
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        let key = value.trim();
        if key.is_empty() {
            return None;
        }
        if let Some(hex) = key.strip_prefix("0x").or_else(|| key.strip_prefix("0X")) {
            return u8::from_str_radix(hex, 16).ok().map(Self);
        }
        // 单字符必须在清理 '-', '_', ' ' 之前处理，避免 '-' 被删空，并防止单字母误落入前缀分支
        if key.len() == 1 {
            let ch = key.as_bytes()[0];
            let code = match ch {
                b'0'..=b'9' => 0x30 + (ch - b'0'),
                b'A'..=b'Z' | b'a'..=b'z' => ch.to_ascii_uppercase(),
                b';' => 0xBA,
                b'=' | b'+' => 0xBB,
                b',' => 0xBC,
                b'-' => 0xBD,
                b'.' => 0xBE,
                b'/' => 0xBF,
                b'`' | b'~' => 0xC0,
                b'[' => 0xDB,
                b'\\' => 0xDC,
                b']' => 0xDD,
                b'\'' => 0xDE,
                _ => return None,
            };
            return Some(Self(code));
        }

        let normalized = key.replace([' ', '-', '_'], "").to_ascii_uppercase();
        let normalized = normalized.strip_prefix("VK").unwrap_or(&normalized);
        let code = match normalized {
            "NONE" => 0x00,
            "BACKSPACE" | "BACK" => 0x08,
            "TAB" => 0x09,
            "ENTER" | "RETURN" => 0x0D,
            "SHIFT" => 0x10,
            "CTRL" | "CONTROL" => 0x11,
            "ALT" | "MENU" => 0x12,
            "PAUSE" => 0x13,
            "CAPSLOCK" | "CAPITAL" => 0x14,
            "ESC" | "ESCAPE" => 0x1B,
            "SPACE" => 0x20,
            "PAGEUP" | "PRIOR" => 0x21,
            "PAGEDOWN" | "NEXT" => 0x22,
            "END" => 0x23,
            "HOME" => 0x24,
            "LEFT" | "LEFTARROW" => 0x25,
            "UP" | "UPARROW" => 0x26,
            "RIGHT" | "RIGHTARROW" => 0x27,
            "DOWN" | "DOWNARROW" => 0x28,
            "INSERT" => 0x2D,
            "DELETE" | "DEL" => 0x2E,
            "KEYPADMULTIPLY" | "NUMPADMULTIPLY" | "MULTIPLY" => 0x6A,
            "KEYPADPLUS" | "NUMPADPLUS" | "NUMPADADD" | "ADD" => 0x6B,
            "KEYPADMINUS" | "NUMPADMINUS" | "NUMPADSUBTRACT" | "SUBTRACT" => 0x6D,
            "KEYPADPERIOD" | "NUMPADPERIOD" | "NUMPADDECIMAL" | "DECIMAL" => 0x6E,
            "KEYPADDIVIDE" | "NUMPADDIVIDE" | "DIVIDE" => 0x6F,
            "SEMICOLON" | "OEM1" => 0xBA,
            "EQUALS" | "EQUAL" | "PLUS" | "OEMPLUS" => 0xBB,
            "COMMA" | "OEMCOMMA" => 0xBC,
            "MINUS" | "OEMMINUS" => 0xBD,
            "PERIOD" | "OEMPERIOD" => 0xBE,
            "SLASH" | "OEM2" => 0xBF,
            "BACKQUOTE" | "BACKTICK" | "GRAVE" | "OEM3" => 0xC0,
            "LEFTBRACKET" | "OPENBRACKET" | "OEM4" => 0xDB,
            "BACKSLASH" | "OEM5" => 0xDC,
            "RIGHTBRACKET" | "CLOSEBRACKET" | "OEM6" => 0xDD,
            "QUOTE" | "APOSTROPHE" | "OEM7" => 0xDE,
            key => {
                if let Some(digit) = parse_digit_suffix(key, &["ALPHA", "DIGIT", "D"]) {
                    0x30 + digit
                } else if let Some(digit) = parse_digit_suffix(key, &["KEYPAD", "NUMPAD"]) {
                    0x60 + digit
                } else {
                    let rest = key.strip_prefix('F')?;
                    let number = rest.parse::<u8>().ok()?;
                    (1..=24).contains(&number).then_some(0x70 + number - 1)?
                }
            }
        };
        Some(Self(code))
    }

    /// 输出用于 TOML 的可读键名（或十六进制字符串），保证保存后不会变成十进制数字。
    pub fn display_name(self) -> String {
        let named = match self.0 {
            0x08 => Some("Backspace"),
            0x09 => Some("Tab"),
            0x0D => Some("Enter"),
            0x10 => Some("Shift"),
            0x11 => Some("Ctrl"),
            0x12 => Some("Alt"),
            0x13 => Some("Pause"),
            0x14 => Some("CapsLock"),
            0x1B => Some("Esc"),
            0x20 => Some("Space"),
            0x21 => Some("PageUp"),
            0x22 => Some("PageDown"),
            0x23 => Some("End"),
            0x24 => Some("Home"),
            0x25 => Some("Left"),
            0x26 => Some("Up"),
            0x27 => Some("Right"),
            0x28 => Some("Down"),
            0x2D => Some("Insert"),
            0x2E => Some("Delete"),
            0x30..=0x39 => {
                return format!("Alpha{}", self.0 - 0x30);
            }
            0x41..=0x5A => {
                return char::from(self.0).to_string();
            }
            0x60..=0x69 => {
                return format!("Keypad{}", self.0 - 0x60);
            }
            0x6A => Some("KeypadMultiply"),
            0x6B => Some("KeypadPlus"),
            0x6D => Some("KeypadMinus"),
            0x6E => Some("KeypadPeriod"),
            0x6F => Some("KeypadDivide"),
            0x70..=0x87 => {
                return format!("F{}", self.0 - 0x70 + 1);
            }
            0xBA => Some("Semicolon"),
            0xBB => Some("Equals"),
            0xBC => Some("Comma"),
            0xBD => Some("Minus"),
            0xBE => Some("Period"),
            0xBF => Some("Slash"),
            0xC0 => Some("BackQuote"),
            0xDB => Some("LeftBracket"),
            0xDC => Some("Backslash"),
            0xDD => Some("RightBracket"),
            0xDE => Some("Quote"),
            _ => None,
        };
        match named {
            Some(name) => name.to_owned(),
            None => format!("0x{:02X}", self.0),
        }
    }
}

fn parse_digit_suffix(s: &str, prefixes: &[&str]) -> Option<u8> {
    for prefix in prefixes {
        if let Some(rest) = s.strip_prefix(prefix) {
            if rest.len() == 1 && rest.as_bytes()[0].is_ascii_digit() {
                return Some(rest.as_bytes()[0] - b'0');
            }
        }
    }
    None
}

impl fmt::Display for VirtualKey {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.display_name())
    }
}

/// 机台模式：SP 固定 120Hz，CVT 固定 60Hz。
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum CabinetMode {
    #[default]
    Sp,
    Cvt,
}

impl CabinetMode {
    pub fn is_sp(self) -> bool {
        matches!(self, Self::Sp)
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Sp => "SP",
            Self::Cvt => "CVT",
        }
    }

    pub fn dipsw(self, lan_slave: bool) -> [bool; 3] {
        let is_cvt = matches!(self, Self::Cvt);
        [
            !lan_slave, is_cvt,
            // CVT 同时要求 60Hz 与机台模式拨码，避免生成硬件不存在的组合
            is_cvt,
        ]
    }

    pub fn parse_str(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "sp" => Some(Self::Sp),
            "cvt" => Some(Self::Cvt),
            _ => None,
        }
    }
}

/// Aime 读卡器模式（单一真相源）。
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum AimeMode {
    /// 真实串口读卡器（直通游戏默认 COM 口）。
    #[default]
    Com,
    /// 真实串口读卡器，并将游戏打开的读卡器端口重定向到指定物理 COM 口。
    ComRedirect(u32),
    /// 本地卡号文件模拟（`None` 表示使用 `[Advanced.Hardware] AimePath`）。
    File(Option<String>),
    /// 外部 AimeIO DLL（自动开启读卡器协议模拟）。
    Dll(String),
}

impl AimeMode {
    pub fn parse_str(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(
                "Aime 不能为空，请填写 \"com\" / \"com<数字>\" / \"file\" / \"*.txt\" / \"*.dll\""
                    .to_owned(),
            );
        }
        let lower = trimmed.to_ascii_lowercase();
        if lower == "com" {
            return Ok(Self::Com);
        }
        if lower == "file" {
            return Ok(Self::File(None));
        }
        if let Some(rest) = lower.strip_prefix("com") {
            if !rest.is_empty() && rest.bytes().all(|byte| byte.is_ascii_digit()) {
                let port = rest
                    .parse::<u32>()
                    .map_err(|_| format!("Aime = \"{trimmed}\" 端口号无效，有效范围为 1~255"))?;
                if (1..=255).contains(&port) {
                    return Ok(Self::ComRedirect(port));
                }
                return Err(format!(
                    "Aime = \"{trimmed}\" 端口号超出范围，有效范围为 1~255"
                ));
            }
        }
        if lower.ends_with(".txt") {
            return Ok(Self::File(Some(trimmed.to_owned())));
        }
        if lower.ends_with(".dll") {
            return Ok(Self::Dll(trimmed.to_owned()));
        }
        Err(format!(
            "Aime = \"{trimmed}\" 无效，请填写 \"com\" / \"com<数字>\" / \"file\" / \"*.txt\" / \"*.dll\""
        ))
    }

    pub fn to_config_string(&self) -> String {
        match self {
            Self::Com => "com".to_owned(),
            Self::ComRedirect(port) => format!("com{port}"),
            Self::File(None) => "file".to_owned(),
            Self::File(Some(path)) => path.clone(),
            Self::Dll(path) => path.clone(),
        }
    }

    pub fn is_emulated(&self) -> bool {
        matches!(self, Self::File(_) | Self::Dll(_))
    }
}

/// 控制器模式（单一真相源）。
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub enum ControllerMode {
    /// 内置键盘模拟。
    #[default]
    Keyboard,
    /// 官拆 / 真机硬件直通（自动关闭 IO4 / Slider / Led15093 / Vfd 模拟）。
    Native,
    /// 单个外部 ChuniIO DLL（自动通过 chu2to3 桥接 64 位 AM Daemon）。
    Dll(String),
    /// 32/64 位分离的外部 ChuniIO DLL（配合 ChuniIo32 / ChuniIo64）。
    Split,
}

impl ControllerMode {
    pub fn parse_str(value: &str) -> Result<Self, String> {
        let trimmed = value.trim();
        if trimmed.is_empty() {
            return Err(
                "Controller 不能为空，请填写 \"keyboard\" / \"native\" / \"split\" / \"*.dll\""
                    .to_owned(),
            );
        }
        let lower = trimmed.to_ascii_lowercase();
        match lower.as_str() {
            "keyboard" => Ok(Self::Keyboard),
            "native" => Ok(Self::Native),
            "split" => Ok(Self::Split),
            _ if lower.ends_with(".dll") => Ok(Self::Dll(trimmed.to_owned())),
            _ => Err(format!(
                "Controller = \"{trimmed}\" 无效，请填写 \"keyboard\" / \"native\" / \"split\" / \"*.dll\""
            )),
        }
    }

    pub fn to_config_string(&self) -> String {
        match self {
            Self::Keyboard => "keyboard".to_owned(),
            Self::Native => "native".to_owned(),
            Self::Split => "split".to_owned(),
            Self::Dll(path) => path.clone(),
        }
    }
}
