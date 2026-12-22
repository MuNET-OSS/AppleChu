//! 供游戏侧启动和 AM Daemon 侧共享的配置支持。

mod launch;
mod process;
#[cfg(windows)]
mod process_args;
#[cfg(windows)]
mod process_windows;
mod runtime;

pub use launch::{
    append_config_args, config_files, hide_window, install_command_line_hooks,
    install_wgetmainargs_hook, INHERIT_CONSOLE_ENV,
};
pub use process::{auto_start, stop_auto_started};
#[cfg(windows)]
pub(crate) use process_args::quote_windows_arg;
pub use runtime::initialize;

pub fn crash_handler_enabled(base_dir: &str) -> bool {
    crate::system_config::is_crash_handler_enabled(crate::config::Config::global(base_dir))
}
