//! 从 AppleChu v1 配置自动差量迁移到 v2（完整规则在 Commit 2 实现）。

use crate::schema::{Config, ConfigDiagnostic, ExplicitFlags};

pub fn migrate_v1_to_v2(_root: &toml::Table) -> (Config, ExplicitFlags, Vec<ConfigDiagnostic>) {
    (
        Config::default(),
        ExplicitFlags::default(),
        vec![ConfigDiagnostic::warning(
            "检测到旧版 v1 配置，迁移器将在下一步启用".to_owned(),
        )],
    )
}
