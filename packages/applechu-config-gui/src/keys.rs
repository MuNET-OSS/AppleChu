//! egui 按键事件到 Windows 虚拟键码的映射，用于一键录制按键绑定。

use applechu_config::VirtualKey;
use egui::Key;

pub fn egui_key_to_vk(key: Key) -> Option<VirtualKey> {
    let code = match key {
        Key::A => 0x41,
        Key::B => 0x42,
        Key::C => 0x43,
        Key::D => 0x44,
        Key::E => 0x45,
        Key::F => 0x46,
        Key::G => 0x47,
        Key::H => 0x48,
        Key::I => 0x49,
        Key::J => 0x4A,
        Key::K => 0x4B,
        Key::L => 0x4C,
        Key::M => 0x4D,
        Key::N => 0x4E,
        Key::O => 0x4F,
        Key::P => 0x50,
        Key::Q => 0x51,
        Key::R => 0x52,
        Key::S => 0x53,
        Key::T => 0x54,
        Key::U => 0x55,
        Key::V => 0x56,
        Key::W => 0x57,
        Key::X => 0x58,
        Key::Y => 0x59,
        Key::Z => 0x5A,
        Key::Num0 => 0x30,
        Key::Num1 => 0x31,
        Key::Num2 => 0x32,
        Key::Num3 => 0x33,
        Key::Num4 => 0x34,
        Key::Num5 => 0x35,
        Key::Num6 => 0x36,
        Key::Num7 => 0x37,
        Key::Num8 => 0x38,
        Key::Num9 => 0x39,
        Key::F1 => 0x70,
        Key::F2 => 0x71,
        Key::F3 => 0x72,
        Key::F4 => 0x73,
        Key::F5 => 0x74,
        Key::F6 => 0x75,
        Key::F7 => 0x76,
        Key::F8 => 0x77,
        Key::F9 => 0x78,
        Key::F10 => 0x79,
        Key::F11 => 0x7A,
        Key::F12 => 0x7B,
        Key::F13 => 0x7C,
        Key::F14 => 0x7D,
        Key::F15 => 0x7E,
        Key::F16 => 0x7F,
        Key::F17 => 0x80,
        Key::F18 => 0x81,
        Key::F19 => 0x82,
        Key::F20 => 0x83,
        Key::F21 => 0x84,
        Key::F22 => 0x85,
        Key::F23 => 0x86,
        Key::F24 => 0x87,
        Key::Backspace => 0x08,
        Key::Tab => 0x09,
        Key::Enter => 0x0D,
        Key::Escape => 0x1B,
        Key::Space => 0x20,
        Key::PageUp => 0x21,
        Key::PageDown => 0x22,
        Key::End => 0x23,
        Key::Home => 0x24,
        Key::ArrowLeft => 0x25,
        Key::ArrowUp => 0x26,
        Key::ArrowRight => 0x27,
        Key::ArrowDown => 0x28,
        Key::Insert => 0x2D,
        Key::Delete => 0x2E,
        Key::Semicolon => 0xBA,
        Key::Equals | Key::Plus => 0xBB,
        Key::Comma => 0xBC,
        Key::Minus => 0xBD,
        Key::Period => 0xBE,
        Key::Slash => 0xBF,
        Key::Backtick => 0xC0,
        Key::OpenBracket => 0xDB,
        Key::Backslash => 0xDC,
        Key::CloseBracket => 0xDD,
        Key::Quote => 0xDE,
        _ => return None,
    };
    Some(VirtualKey::new(code))
}

fn resolve_key_with_checker(key: Key, is_down: impl Fn(u8) -> bool) -> Option<VirtualKey> {
    let pair = match key {
        Key::Num0 => (0x60, 0x30),
        Key::Num1 => (0x61, 0x31),
        Key::Num2 => (0x62, 0x32),
        Key::Num3 => (0x63, 0x33),
        Key::Num4 => (0x64, 0x34),
        Key::Num5 => (0x65, 0x35),
        Key::Num6 => (0x66, 0x36),
        Key::Num7 => (0x67, 0x37),
        Key::Num8 => (0x68, 0x38),
        Key::Num9 => (0x69, 0x39),
        Key::Plus => (0x6B, 0xBB),
        Key::Minus => (0x6D, 0xBD),
        Key::Period => (0x6E, 0xBE),
        Key::Slash => (0x6F, 0xBF),
        _ => return egui_key_to_vk(key),
    };
    let code = if is_down(pair.0) { pair.0 } else { pair.1 };
    Some(VirtualKey::new(code))
}

pub(crate) fn resolve_recorded_key(key: Key) -> Option<VirtualKey> {
    resolve_key_with_checker(key, is_vk_down)
}

pub(crate) fn resolve_recorded_text(text: &str) -> Option<VirtualKey> {
    // egui 没有星号对应的 Key 枚举，录制时通过文本事件补抓小键盘 *
    if text == "*" && is_vk_down(0x6A) {
        return Some(VirtualKey::new(0x6A));
    }
    None
}

#[cfg(windows)]
fn is_vk_down(vk: u8) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn GetAsyncKeyState(vkey: i32) -> i16;
    }
    unsafe { GetAsyncKeyState(vk as i32) & (0x8000u16 as i16) != 0 }
}

#[cfg(not(windows))]
fn is_vk_down(_vk: u8) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_common_keys_to_windows_vk() {
        assert_eq!(egui_key_to_vk(Key::F1), Some(VirtualKey::new(0x70)));
        assert_eq!(egui_key_to_vk(Key::Home), Some(VirtualKey::new(0x24)));
        assert_eq!(egui_key_to_vk(Key::Num0), Some(VirtualKey::new(0x30)));
        assert_eq!(egui_key_to_vk(Key::A), Some(VirtualKey::new(0x41)));
        assert_eq!(egui_key_to_vk(Key::Semicolon), Some(VirtualKey::new(0xBA)));
        assert_eq!(egui_key_to_vk(Key::Equals), Some(VirtualKey::new(0xBB)));
        assert_eq!(egui_key_to_vk(Key::Plus), Some(VirtualKey::new(0xBB)));
        assert_eq!(egui_key_to_vk(Key::Comma), Some(VirtualKey::new(0xBC)));
        assert_eq!(egui_key_to_vk(Key::Minus), Some(VirtualKey::new(0xBD)));
        assert_eq!(egui_key_to_vk(Key::Period), Some(VirtualKey::new(0xBE)));
        assert_eq!(egui_key_to_vk(Key::Slash), Some(VirtualKey::new(0xBF)));
        assert_eq!(egui_key_to_vk(Key::Backtick), Some(VirtualKey::new(0xC0)));
        assert_eq!(
            egui_key_to_vk(Key::OpenBracket),
            Some(VirtualKey::new(0xDB))
        );
        assert_eq!(egui_key_to_vk(Key::Backslash), Some(VirtualKey::new(0xDC)));
        assert_eq!(
            egui_key_to_vk(Key::CloseBracket),
            Some(VirtualKey::new(0xDD))
        );
        assert_eq!(egui_key_to_vk(Key::Quote), Some(VirtualKey::new(0xDE)));
    }

    #[test]
    fn distinguishes_main_and_keypad_keys() {
        assert_eq!(
            resolve_key_with_checker(Key::Num1, |vk| vk == 0x61),
            Some(VirtualKey::new(0x61))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Num1, |_| false),
            Some(VirtualKey::new(0x31))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Num0, |vk| vk == 0x60),
            Some(VirtualKey::new(0x60))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Num9, |vk| vk == 0x69),
            Some(VirtualKey::new(0x69))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Plus, |vk| vk == 0x6B),
            Some(VirtualKey::new(0x6B))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Plus, |_| false),
            Some(VirtualKey::new(0xBB))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Minus, |vk| vk == 0x6D),
            Some(VirtualKey::new(0x6D))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Minus, |_| false),
            Some(VirtualKey::new(0xBD))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Period, |vk| vk == 0x6E),
            Some(VirtualKey::new(0x6E))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Period, |_| false),
            Some(VirtualKey::new(0xBE))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Slash, |vk| vk == 0x6F),
            Some(VirtualKey::new(0x6F))
        );
        assert_eq!(
            resolve_key_with_checker(Key::Slash, |_| false),
            Some(VirtualKey::new(0xBF))
        );
    }
}
