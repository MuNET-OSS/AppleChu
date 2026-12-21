use crate::config::{Config, DiagnosticLevel};
use crate::util::api::{Api, StandaloneLogger, API};

pub fn initialize(
    base_dir: &str,
    logger: StandaloneLogger,
) -> Result<(&'static Api, &'static Config), String> {
    let api =
        Api::standalone(logger).ok_or_else(|| "failed to inspect AM Daemon PE image".to_owned())?;
    api.install();
    let api = API
        .get()
        .ok_or_else(|| "failed to install standalone API".to_owned())?;
    let config = Config::global(base_dir);

    for diagnostic in config.diagnostics() {
        match diagnostic.level {
            DiagnosticLevel::Warning => api.log_warn(&diagnostic.message),
            DiagnosticLevel::Error => api.log_error(&diagnostic.message),
        }
    }
    if !config.is_valid() {
        if let Err(error) = config.ensure_initial_file() {
            api.log_warn(&format!("Failed to write initial AppleChu.toml: {error}"));
        }
        crate::util::fatal::show_config_error_and_exit(
            "AppleChu AM Daemon - 配置错误",
            &config.config_path(),
            config.diagnostics(),
        );
    }

    // 仅在文件缺失或从 v1 迁移时由 AM Daemon 侧负责落盘（原子写入避免与游戏侧竞争）
    if config.0.created_new || config.0.migrated_from_v1 {
        match config.sync() {
            Ok((true, Some(backup))) => api.log_info(&format!(
                "Migrated AppleChu.toml to v2 (backup saved to {})",
                backup.display()
            )),
            Ok(_) => {}
            Err(error) => api.log_warn(&format!("Failed to update AppleChu.toml: {error}")),
        }
    }

    Ok((api, config))
}
