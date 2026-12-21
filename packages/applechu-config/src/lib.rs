//! AppleChu v2 配置单一真相源：强类型定义、解析校验、自动推导、规范化渲染与 v1 迁移。

mod migrate;
mod render;
mod schema;
mod types;

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

pub use migrate::migrate_v1_to_v2;
pub use render::{render_example_toml, render_full_toml, render_initial_toml, render_user_toml};
pub use schema::{
    AdvancedAmdaemonConfig, AdvancedConfig, AdvancedDnsConfig, AdvancedHardwareConfig,
    AdvancedKeychipConfig, AdvancedKeysConfig, AdvancedPlatformConfig, CabinetConfig, Config,
    ConfigDiagnostic, DiagnosticLevel, DisplayConfig, ExplicitFlags, GameplayConfig, ServerConfig,
    UnknownEntries, UnlockerConfig, DEFAULT_CELLS, DEFAULT_IR,
};
pub use types::{AimeMode, CabinetMode, ControllerMode, VirtualKey};

pub const CONFIG_VERSION: i64 = 2;
pub const CONFIG_FILENAME: &str = "AppleChu.toml";

#[derive(Debug)]
pub enum ConfigError {
    Parse(toml::de::Error),
    Io(std::io::Error),
}

impl fmt::Display for ConfigError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(error) => write!(formatter, "TOML 语法解析失败: {error}"),
            Self::Io(error) => write!(formatter, "配置文件读写失败: {error}"),
        }
    }
}

impl std::error::Error for ConfigError {}

/// 加载后的完整配置对象，包含诊断信息、显式字段集合与写回所需的原始文本。
#[derive(Clone, Debug)]
pub struct LoadedConfig {
    pub base_dir: PathBuf,
    pub config: Config,
    pub explicit: ExplicitFlags,
    pub unknown: UnknownEntries,
    pub diagnostics: Vec<ConfigDiagnostic>,
    pub valid: bool,
    pub migrated_from_v1: bool,
    pub created_new: bool,
    pub original_text: Option<String>,
}

impl std::ops::Deref for LoadedConfig {
    type Target = Config;

    fn deref(&self) -> &Self::Target {
        &self.config
    }
}

impl LoadedConfig {
    pub fn config_path(&self) -> PathBuf {
        self.base_dir.join(CONFIG_FILENAME)
    }

    pub fn is_valid(&self) -> bool {
        self.valid
    }

    pub fn diagnostics(&self) -> &[ConfigDiagnostic] {
        &self.diagnostics
    }

    pub fn errors(&self) -> Vec<&ConfigDiagnostic> {
        self.diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.level == DiagnosticLevel::Error)
            .collect()
    }

    /// 按字符串解析（用于测试及内存解析）。
    pub fn parse(base_dir: impl AsRef<Path>, source: &str) -> Result<Self, ConfigError> {
        let root = source.parse::<toml::Table>().map_err(ConfigError::Parse)?;
        Ok(Self::from_table(
            base_dir.as_ref(),
            &root,
            Some(source.to_owned()),
        ))
    }

    /// 从目录加载 `AppleChu.toml`。文件不存在时构造预填初始配置（不立即写盘）。
    pub fn load_from_dir(base_dir: impl AsRef<Path>) -> Self {
        let base_dir = base_dir.as_ref();
        let path = base_dir.join(CONFIG_FILENAME);
        match fs::read_to_string(&path) {
            Ok(source) => {
                // 去除可能存在的 UTF-8 BOM，避免 Windows 记事本保存后解析失败
                let cleaned = source.strip_prefix('\u{feff}').unwrap_or(&source);
                match cleaned.parse::<toml::Table>() {
                    Ok(root) => Self::from_table(base_dir, &root, Some(source)),
                    Err(error) => Self::invalid(base_dir, format!("TOML 语法解析失败: {error}")),
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Self::initial(base_dir),
            Err(error) => Self::invalid(base_dir, format!("无法读取 {CONFIG_FILENAME}: {error}")),
        }
    }

    /// 首次生成配置：预填常用默认服务器（含 Aimedb），后续用户删除则自动回退 Default。
    pub fn initial(base_dir: impl AsRef<Path>) -> Self {
        let (config, explicit) = Config::initial_preset();
        Self {
            base_dir: base_dir.as_ref().to_owned(),
            config,
            explicit,
            unknown: UnknownEntries::default(),
            diagnostics: Vec::new(),
            valid: true,
            migrated_from_v1: false,
            created_new: true,
            original_text: None,
        }
    }

    fn invalid(base_dir: &Path, message: String) -> Self {
        Self {
            base_dir: base_dir.to_owned(),
            config: Config::default(),
            explicit: ExplicitFlags::default(),
            unknown: UnknownEntries::default(),
            diagnostics: vec![ConfigDiagnostic::error(message)],
            valid: false,
            migrated_from_v1: false,
            created_new: false,
            original_text: None,
        }
    }

    fn from_table(base_dir: &Path, root: &toml::Table, original_text: Option<String>) -> Self {
        let version = detect_version(root);
        let (config, explicit, unknown, mut diagnostics, migrated_from_v1) = match version {
            Ok(Some(v)) if v == CONFIG_VERSION => {
                let (cfg, exp, unk, diag) = schema::parse_v2(root);
                (cfg, exp, unk, diag, false)
            }
            Ok(Some(v)) if v > CONFIG_VERSION => {
                let diag = vec![ConfigDiagnostic::error(format!(
                    "ConfigVersion = {v} 高于当前 AppleChu 支持的版本 {CONFIG_VERSION}，请更新 AppleChu"
                ))];
                return Self {
                    base_dir: base_dir.to_owned(),
                    config: Config::default(),
                    explicit: ExplicitFlags::default(),
                    unknown: UnknownEntries::default(),
                    diagnostics: diag,
                    valid: false,
                    migrated_from_v1: false,
                    created_new: false,
                    original_text,
                };
            }
            Ok(_) => {
                let (cfg, exp, diag) = migrate::migrate_v1_to_v2(root);
                (cfg, exp, UnknownEntries::default(), diag, true)
            }
            Err(message) => {
                return Self::invalid(base_dir, message);
            }
        };

        schema::validate(&config, &mut diagnostics);
        let valid = !diagnostics
            .iter()
            .any(|diagnostic| diagnostic.level == DiagnosticLevel::Error);

        Self {
            base_dir: base_dir.to_owned(),
            config,
            explicit,
            unknown,
            diagnostics,
            valid,
            migrated_from_v1,
            created_new: false,
            original_text,
        }
    }

    /// 渲染当前配置为规范化 TOML 文本。
    pub fn to_toml(&self) -> String {
        render::render_user_toml(&self.config, &self.explicit, &self.unknown)
    }

    /// 仅在配置有效且内容发生变化时写入磁盘；从 v1 迁移前会先备份原文件。
    /// 返回是否实际执行了写盘以及备份文件路径（若有）。
    pub fn save_if_needed(&self) -> Result<(bool, Option<PathBuf>), std::io::Error> {
        if !self.valid {
            return Ok((false, None));
        }
        let target = self.config_path();
        let rendered = self.to_toml();

        if !self.created_new && !self.migrated_from_v1 {
            if let Some(original) = &self.original_text {
                if original == &rendered {
                    return Ok((false, None));
                }
            }
        }

        let backup_path = if self.migrated_from_v1 {
            if let Some(original) = &self.original_text {
                Some(backup_v1_file(&self.base_dir, original)?)
            } else {
                None
            }
        } else {
            None
        };

        write_atomic(&target, &rendered)?;
        Ok((true, backup_path))
    }
}

fn detect_version(root: &toml::Table) -> Result<Option<i64>, String> {
    let raw = schema::find_key(root, "ConfigVersion").or_else(|| schema::find_key(root, "Version"));
    let Some(value) = raw else {
        return Ok(None);
    };
    match value {
        toml::Value::Integer(version) => Ok(Some(*version)),
        toml::Value::String(text) => {
            let trimmed = text.trim();
            if let Ok(parsed) = trimmed.parse::<i64>() {
                Ok(Some(parsed))
            } else {
                // 兼容类似 "1.0" 的旧版本字符串，按 v1 处理
                let major = trimmed.split('.').next().unwrap_or("");
                major
                    .parse::<i64>()
                    .map(Some)
                    .map_err(|_| format!("无效的 ConfigVersion 值: {trimmed}"))
            }
        }
        _ => Err("ConfigVersion 必须是整数".to_owned()),
    }
}

fn backup_v1_file(base_dir: &Path, original: &str) -> Result<PathBuf, std::io::Error> {
    let first = base_dir.join(format!("{CONFIG_FILENAME}.v1.bak"));
    if !first.exists() {
        write_atomic(&first, original)?;
        return Ok(first);
    }
    for index in 1..=999 {
        let candidate = base_dir.join(format!("{CONFIG_FILENAME}.v1.{index}.bak"));
        if !candidate.exists() {
            write_atomic(&candidate, original)?;
            return Ok(candidate);
        }
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::AlreadyExists,
        "无法创建 v1 配置备份文件，备份槽位已满",
    ))
}

fn write_atomic(target: &Path, content: &str) -> Result<(), std::io::Error> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    let temp = target.with_extension(format!("toml.{}.tmp", std::process::id()));
    fs::write(&temp, content)?;
    if let Err(_rename_err) = fs::rename(&temp, target) {
        // Windows 上 rename 遇到已存在文件可能失败，退回先写入目标再清理临时文件
        let write_result = fs::write(target, content);
        let _ = fs::remove_file(&temp);
        write_result?;
    }
    Ok(())
}

/// 判断两个 TOML 键名或 section 名在忽略大小写与下划线后是否相等。
pub fn keys_equal(left: &str, right: &str) -> bool {
    let left = left.chars().filter(|ch| *ch != '_');
    let right = right.chars().filter(|ch| *ch != '_');
    left.flat_map(char::to_lowercase)
        .eq(right.flat_map(char::to_lowercase))
}
