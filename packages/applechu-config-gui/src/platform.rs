//! 平台能力封装：串口与显示器枚举、目录扫描、文件对话框、默认打开、虚拟卡号与路径规整。

use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MonitorInfo {
    pub index: i32,
    pub label: String,
}

/// 扫描目录下可用作 ChuniIO / AimeIO 的 DLL，排除代理本体与系统运行库。
pub fn scan_local_dlls(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dlls = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".dll") {
            continue;
        }
        if matches!(lower.as_str(), "winhttp.dll" | "winmm.dll" | "dbghelp.dll")
            || lower.starts_with("d3dcompiler_")
        {
            continue;
        }
        dlls.push(name.to_owned());
    }
    dlls.sort_by_key(|name| name.to_ascii_lowercase());
    dlls
}

/// 若文件位于游戏目录内，转换为相对路径；否则保留原绝对路径。
pub fn to_relative_if_inside(base_dir: &Path, picked: &Path) -> String {
    let base = fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    let file = fs::canonicalize(picked).unwrap_or_else(|_| picked.to_path_buf());
    if let Ok(rel) = file.strip_prefix(&base) {
        let text = rel.to_string_lossy().to_string();
        #[cfg(windows)]
        return text.replace('/', "\\");
        #[cfg(not(windows))]
        return text;
    }
    if let Ok(rel) = picked.strip_prefix(base_dir) {
        let text = rel.to_string_lossy().to_string();
        #[cfg(windows)]
        return text.replace('/', "\\");
        #[cfg(not(windows))]
        return text;
    }
    picked.to_string_lossy().to_string()
}

pub fn pick_folder(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = start {
            if dir.is_dir() {
                dialog = dialog.set_directory(dir);
            }
        }
        dialog.pick_folder()
    }));
    result.ok().flatten()
}

pub fn pick_file(
    title: &str,
    start: Option<&Path>,
    filter_name: &str,
    extensions: &[&str],
) -> Option<PathBuf> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(filter_name, extensions);
        if let Some(dir) = start {
            if dir.is_dir() {
                dialog = dialog.set_directory(dir);
            }
        }
        dialog.pick_file()
    }));
    result.ok().flatten()
}

pub fn read_aime_card(path: &Path) -> String {
    fs::read_to_string(path)
        .map(|text| text.trim().to_owned())
        .unwrap_or_default()
}

pub fn write_aime_card(path: &Path, card: &str) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    fs::write(path, format!("{card}\r\n"))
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

#[cfg(windows)]
pub use windows_impl::*;

#[cfg(not(windows))]
pub use fallback::*;

#[cfg(not(windows))]
mod fallback {
    use super::*;

    pub fn enumerate_com_ports() -> Vec<u32> {
        Vec::new()
    }

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        vec![MonitorInfo {
            index: 0,
            label: "0（主显示器）".to_owned(),
        }]
    }

    pub fn open_file_default(path: &Path) -> Result<(), String> {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("打开文件失败：{err}"))
    }

    pub fn show_error_dialog(_title: &str, message: &str) {
        eprintln!("{message}");
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;

    use windows_sys::Win32::Foundation::{BOOL, LPARAM, RECT, TRUE};
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, HKEY, HKEY_LOCAL_MACHINE, KEY_READ, REG_SZ,
    };
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        MessageBoxW, MB_ICONERROR, MB_OK, SW_SHOWNORMAL,
    };

    const MONITORINFOF_PRIMARY: u32 = 1;

    pub fn enumerate_com_ports() -> Vec<u32> {
        let mut ports = Vec::new();
        let subkey: Vec<u16> = "HARDWARE\\DEVICEMAP\\SERIALCOMM\0".encode_utf16().collect();
        let mut hkey: HKEY = ptr::null_mut();
        // SAFETY: subkey 以 NUL 结尾且 hkey 为栈上输出指针
        let status =
            unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != 0 || hkey.is_null() {
            return ports;
        }

        let mut index = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = [0u8; 256];
            let mut data_len = data_buf.len() as u32;
            let mut value_type = 0u32;
            // SAFETY: 所有缓冲区及长度指针在调用期间有效
            let ret = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null_mut(),
                    &mut value_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if ret != 0 {
                break;
            }
            index += 1;
            if value_type != REG_SZ || data_len < 2 {
                continue;
            }
            let u16_len = (data_len as usize) / 2;
            let wide: Vec<u16> = data_buf[..u16_len * 2]
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_le_bytes(*pair))
                .collect();
            let text = String::from_utf16_lossy(&wide);
            let trimmed = text.trim_end_matches('\0').trim();
            if let Some(num_str) = trimmed
                .strip_prefix("COM")
                .or_else(|| trimmed.strip_prefix("com"))
            {
                if let Ok(port) = num_str.parse::<u32>() {
                    if (1..=255).contains(&port) {
                        ports.push(port);
                    }
                }
            }
        }
        // SAFETY: hkey 由 RegOpenKeyExW 成功打开
        unsafe { RegCloseKey(hkey) };
        ports.sort_unstable();
        ports.dedup();
        ports
    }

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        let mut raw: Vec<(i32, i32, bool)> = Vec::new();
        unsafe extern "system" fn callback(
            hmonitor: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let list = &mut *(lparam as *mut Vec<(i32, i32, bool)>);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmonitor, &mut info) != 0 {
                let width = info.rcMonitor.right - info.rcMonitor.left;
                let height = info.rcMonitor.bottom - info.rcMonitor.top;
                let primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;
                list.push((width, height, primary));
            }
            TRUE
        }
        // SAFETY: raw 存活于 EnumDisplayMonitors 同步回调期间
        unsafe {
            EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(callback),
                (&mut raw as *mut Vec<(i32, i32, bool)>) as LPARAM,
            );
        }
        if raw.is_empty() {
            return vec![MonitorInfo {
                index: 0,
                label: "0（主显示器）".to_owned(),
            }];
        }
        raw.into_iter()
            .enumerate()
            .map(|(index, (w, h, primary))| {
                let label = if primary {
                    format!("{index}: {w}×{h}（主显示器）")
                } else {
                    format!("{index}: {w}×{h}")
                };
                MonitorInfo {
                    index: index as i32,
                    label,
                }
            })
            .collect()
    }

    pub fn open_file_default(path: &Path) -> Result<(), String> {
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: 字符串均以 NUL 结尾且调用期间有效
        let result = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if result <= 32 {
            Err(format!("无法用默认程序打开文件（错误码 {result}）"))
        } else {
            Ok(())
        }
    }

    pub fn show_error_dialog(title: &str, message: &str) {
        let title_w: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        let msg_w: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        // SAFETY: 仅在主界面启动失败时调用，不在 DllMain / loader lock 中
        unsafe {
            MessageBoxW(
                ptr::null_mut(),
                msg_w.as_ptr(),
                title_w.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aime_card_validation_and_generation() {
        let card = random_aime_card();
        assert!(is_valid_aime_card(&card));
        assert!(!card.starts_with('3'));
        assert!(!is_valid_aime_card("12345"));
        assert!(!is_valid_aime_card("1234567890123456789a"));
    }

    #[test]
    fn relative_path_inside_and_outside_base_dir() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-rel-{}", std::process::id()));
        let sub = dir.join("DEVICE");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&sub).unwrap();
        let inner = sub.join("aime.txt");
        fs::write(&inner, "01234567890123456789").unwrap();

        let rel = to_relative_if_inside(&dir, &inner);
        assert!(rel == "DEVICE/aime.txt" || rel == "DEVICE\\aime.txt");

        let outside = PathBuf::from("/some/external/path.dll");
        assert_eq!(
            to_relative_if_inside(&dir, &outside),
            "/some/external/path.dll"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
