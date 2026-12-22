//! 致命配置错误提示：无论是否启用控制台，均通过原生弹窗明确告知用户并终止启动。

use std::path::Path;

use crate::config::{ConfigDiagnostic, DiagnosticLevel};

pub fn show_config_error_and_exit(
    title: &str,
    config_path: &Path,
    diagnostics: &[ConfigDiagnostic],
) -> ! {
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
    message.push_str("\n\n请修正配置文件后重新启动游戏。");

    show_error_box(title, &message);
}

#[cfg(windows)]
fn show_error_box(title: &str, message: &str) -> ! {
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
        ExitProcess(1);
    }
}

#[cfg(not(windows))]
fn show_error_box(title: &str, message: &str) -> ! {
    eprintln!("[{title}] {message}");
    std::process::exit(1);
}
