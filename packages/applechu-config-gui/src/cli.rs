//! 独立桌面配置器命令行参数解析（基于 clap，预留后续子参数扩展）。

use std::path::PathBuf;

use clap::Parser;

#[derive(Parser, Debug, Clone, Default)]
#[command(name = "AppleChuConfig", about = "AppleChu 安装与配置工具")]
pub struct CliArgs {
    /// 目标游戏目录或 AppleChu.toml 文件路径
    pub target: Option<PathBuf>,

    /// 内部重启标志：启动后用内置组件更新目标目录并进入编辑界面
    #[arg(long, hide = true)]
    pub post_update_dlls: bool,

    /// 内部重启标志：安装界面更新重启完成后展示提示
    #[arg(long, hide = true)]
    pub post_update_done: bool,

    /// 安装界面更新重启后恢复选中的游戏目录
    #[arg(long, hide = true)]
    pub select_dir: Option<PathBuf>,

    /// 内部重启标志：清理更新前另一份可执行文件留下的临时文件
    #[arg(long, hide = true)]
    pub cleanup_exe: Option<PathBuf>,

    #[arg(long, hide = true)]
    pub embed_parent: Option<usize>,
}

impl CliArgs {
    /// 将位置参数解析为有效目录（传文件时取父目录，仅在存在时返回）。
    pub fn resolved_target_dir(&self) -> Option<PathBuf> {
        let path = self.target.as_ref()?;
        if path.is_file() {
            if let Some(parent) = path.parent() {
                if !parent.as_os_str().is_empty() {
                    return Some(parent.to_path_buf());
                }
                return Some(std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
            }
        }
        path.is_dir().then_some(path.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_post_update_flags_and_target_dir() {
        let args =
            CliArgs::try_parse_from(["AppleChuConfig", "--post-update-dlls", "/games/chuni/bin"])
                .unwrap();
        assert!(args.post_update_dlls);
        assert!(!args.post_update_done);
        assert_eq!(args.target, Some(PathBuf::from("/games/chuni/bin")));
        assert_eq!(args.select_dir, None);

        let inst = CliArgs::try_parse_from([
            "AppleChuConfig",
            "--post-update-done",
            "--select-dir",
            "/games/chuni/bin",
        ])
        .unwrap();
        assert!(inst.post_update_done);
        assert_eq!(inst.select_dir, Some(PathBuf::from("/games/chuni/bin")));

        let cleanup = CliArgs::try_parse_from([
            "AppleChuConfig",
            "--post-update-dlls",
            "--cleanup-exe",
            "/downloads/AppleChuConfig.exe",
            "/games/chuni/bin",
        ])
        .unwrap();
        assert!(cleanup.post_update_dlls);
        assert_eq!(
            cleanup.cleanup_exe,
            Some(PathBuf::from("/downloads/AppleChuConfig.exe"))
        );
        assert_eq!(cleanup.target, Some(PathBuf::from("/games/chuni/bin")));

        let embed = CliArgs::try_parse_from([
            "AppleChuConfig",
            "--embed-parent",
            "123456",
            "/games/chuni/bin",
        ])
        .unwrap();
        assert_eq!(embed.embed_parent, Some(123456));
        assert_eq!(embed.target, Some(PathBuf::from("/games/chuni/bin")));
    }
}
