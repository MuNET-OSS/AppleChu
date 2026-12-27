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
    let option_conflict = crate::platform::vfs::option_conflict_diagnostic(config);
    if let Some(diagnostic) = &option_conflict {
        api.log_error(&diagnostic.message);
    }
    if !config.is_valid() || option_conflict.is_some() {
        if let Err(error) = config.ensure_initial_file() {
            api.log_warn(&format!("Failed to write initial AppleChu.toml: {error}"));
        }
        let mut errors: Vec<_> = config.diagnostics().to_vec();
        if let Some(diagnostic) = option_conflict {
            errors.push(diagnostic);
        }
        crate::util::fatal::show_config_error_and_exit(
            "AppleChu AM Daemon - 配置错误",
            &config.config_path(),
            &errors,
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
