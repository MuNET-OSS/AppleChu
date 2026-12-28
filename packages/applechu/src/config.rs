//! 游戏侧与 AM Daemon 侧共享的配置入口，直接封装 `applechu-config` 单一真相源。

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

pub use applechu_config::{
    current_channel, AimeMode, CabinetMode, ConfigDiagnostic, ConfigError, ControllerMode,
    DiagnosticLevel, LoadedConfig, ReleaseChannel, UnlockerConfig, VirtualKey, BUILD_MARKER_ARRAY,
    BUILD_MARKER_LEN, SEMVER, SEMVER_CSTR, VERSION,
};

static GLOBAL_CONFIG: OnceLock<Config> = OnceLock::new();

#[derive(Clone, Debug)]
pub struct Config(pub LoadedConfig);

impl Deref for Config {
    type Target = applechu_config::Config;

    fn deref(&self) -> &Self::Target {
        &self.0.config
    }
}

impl Config {
    pub fn global(base_dir: &str) -> &'static Self {
        GLOBAL_CONFIG.get_or_init(|| Self(LoadedConfig::load_from_dir(base_dir)))
    }

    pub fn parse(base_dir: impl AsRef<Path>, source: &str) -> Result<Self, ConfigError> {
        LoadedConfig::parse(base_dir, source).map(Self)
    }

    pub fn base_dir(&self) -> &Path {
        &self.0.base_dir
    }

    pub fn config_path(&self) -> PathBuf {
        self.0.config_path()
    }

    pub fn diagnostics(&self) -> &[ConfigDiagnostic] {
        self.0.diagnostics()
    }

    pub fn is_valid(&self) -> bool {
        self.0.is_valid()
    }

    pub fn to_toml(&self) -> String {
        self.0.to_toml()
    }

    /// 若配置有效且内容有变化（或初次创建/从 v1 迁移），原子写入磁盘。
    /// 返回 `(是否实际写入, 备份路径)`。
    pub fn sync(&self) -> std::io::Result<(bool, Option<PathBuf>)> {
        self.0.save_if_needed()
    }

    /// 首次缺少配置文件时写出初始模板，便于没有配置器时用户直接编辑磁盘文件。
    pub fn ensure_initial_file(&self) -> std::io::Result<bool> {
        self.0.write_initial_if_missing()
    }
}

/// 仅在启用设备模拟（`hook_devices`）时校验激活的外部 IO DLL 架构。
pub fn io_dll_arch_diagnostics(config: &Config) -> Vec<ConfigDiagnostic> {
    if !config.advanced.platform.hook_devices {
        return Vec::new();
    }
    applechu_config::inspect_configured_io_dlls(config.base_dir(), config)
        .into_iter()
        .map(|issue| ConfigDiagnostic::error(issue.message()))
        .collect()
}
