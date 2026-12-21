//! 致命配置错误提示：无论是否启用控制台，均通过原生弹窗明确告知用户并在退出前按需拉起配置器。

use std::path::{Path, PathBuf};

use crate::config::{ConfigDiagnostic, DiagnosticLevel};

const CONFIG_EDITOR_EXE: &str = "AppleChuConfig.exe";

pub fn show_config_error_and_exit(
    title: &str,
    config_path: &Path,
    diagnostics: &[ConfigDiagnostic],
) -> ! {
    let editor_exe = find_config_editor(config_path);
    let message = format_error_message(config_path, diagnostics, editor_exe.is_some());

    show_error_box(title, &message, editor_exe.as_deref(), config_path);
}

fn find_config_editor(config_path: &Path) -> Option<PathBuf> {
    let dir = config_path.parent()?;
    let candidate = if dir.as_os_str().is_empty() {
        PathBuf::from(CONFIG_EDITOR_EXE)
    } else {
        dir.join(CONFIG_EDITOR_EXE)
    };
    candidate.is_file().then_some(candidate)
}

fn format_error_message(
    config_path: &Path,
    diagnostics: &[ConfigDiagnostic],
    has_editor: bool,
) -> String {
    let mut message = format!(
        "AppleChu 配置文件存在错误，无法继续启动。\n\n配置文件：{}\n\n错误详情：",
        config_path.display()
    );
    let mut count = 0usize;
    for diagnostic in diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.level == DiagnosticLevel::Error)
    {
        count += 1;
        message.push_str(&format!("\n{count}. {}", diagnostic.message));
    }
    if count == 0 {
        message.push_str("\n- 未知配置错误");
    }
    if has_editor {
        message.push_str(&format!(
            "\n\n点击确定后将自动启动 {CONFIG_EDITOR_EXE}，修正配置后请重新启动游戏。"
        ));
    } else {
        message.push_str("\n\n请修正配置文件后重新启动游戏。");
    }
    message
}

#[cfg(windows)]
fn show_error_box(title: &str, message: &str, editor_exe: Option<&Path>, config_path: &Path) -> ! {
    use windows_sys::Win32::System::Threading::ExitProcess;
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_TOPMOST};

    let wide_title: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let wide_message: Vec<u16> = message.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            wide_message.as_ptr(),
            wide_title.as_ptr(),
            MB_ICONERROR | MB_TOPMOST,
        );
        if let Some(exe) = editor_exe {
            launch_config_editor(exe, config_path);
        }
        ExitProcess(1);
    }
}

#[cfg(windows)]
fn launch_config_editor(exe: &Path, config_path: &Path) {
    use std::os::windows::ffi::OsStrExt;
    use std::ptr::null;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::Threading::{
        CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW,
    };

    let target_arg = if config_path.exists() {
        config_path
    } else {
        config_path.parent().unwrap_or(config_path)
    };
    let application: Vec<u16> = exe.as_os_str().encode_wide().chain(Some(0)).collect();
    let cmd_str = format!(
        "{} {}",
        crate::amdaemon::quote_windows_arg(&exe.to_string_lossy()),
        crate::amdaemon::quote_windows_arg(&target_arg.to_string_lossy()),
    );
    let mut command_line: Vec<u16> = cmd_str.encode_utf16().chain(Some(0)).collect();
    let current_dir: Option<Vec<u16>> = config_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(|dir| dir.as_os_str().encode_wide().chain(Some(0)).collect());

    let mut startup: STARTUPINFOW = unsafe { std::mem::zeroed() };
    startup.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
    let mut process_info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let created = unsafe {
        CreateProcessW(
            application.as_ptr(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            0,
            0,
            null(),
            current_dir.as_ref().map_or(null(), Vec::as_ptr),
            &startup,
            &mut process_info,
        )
    };
    if created != 0 {
        unsafe {
            let _ = CloseHandle(process_info.hThread);
            let _ = CloseHandle(process_info.hProcess);
        }
    }
}

#[cfg(not(windows))]
fn show_error_box(
    title: &str,
    message: &str,
    _editor_exe: Option<&Path>,
    _config_path: &Path,
) -> ! {
    eprintln!("[{title}] {message}");
    std::process::exit(1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_config_editor_checks_same_directory() {
        let dir = std::env::temp_dir().join(format!("applechu-fatal-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let config_path = dir.join("AppleChu.toml");

        assert!(find_config_editor(&config_path).is_none());

        let editor = dir.join(CONFIG_EDITOR_EXE);
        std::fs::write(&editor, b"").unwrap();
        assert_eq!(find_config_editor(&config_path), Some(editor));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn format_error_message_reflects_editor_presence() {
        let path = Path::new("/game/bin/AppleChu.toml");
        let diags = vec![ConfigDiagnostic::error("测试错误".to_owned())];

        let with_editor = format_error_message(path, &diags, true);
        assert!(with_editor.contains("1. 测试错误"));
        assert!(with_editor.contains("点击确定后将自动启动 AppleChuConfig.exe"));

        let without_editor = format_error_message(path, &diags, false);
        assert!(without_editor.contains("1. 测试错误"));
        assert!(without_editor.contains("请修正配置文件后重新启动游戏。"));
        assert!(!without_editor.contains("AppleChuConfig.exe"));
    }
}
