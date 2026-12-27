//! 统一的 Option 目录解析与多目录冲突检测（供游戏 DLL、AM Daemon 与配置器共用）。

use std::collections::HashSet;
use std::fs;
use std::path::{Component, Path, PathBuf};

/// 未显式指定时的默认 Option 相对路径。
pub const DEFAULT_OPTION_DIR: &str = "../option";

/// 自动搜索命中的单个候选目录。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct OptionDirCandidate {
    pub relative: &'static str,
    pub path: PathBuf,
}

/// Option 目录解析结果。
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum OptionDirResolution {
    /// 用户显式指定了 `[Advanced] Option`。
    Configured {
        configured: String,
        resolved: PathBuf,
    },
    /// 未指定时自动搜索到唯一的非空候选目录。
    AutoDetected {
        display_relative: &'static str,
        resolved: PathBuf,
    },
    /// 未指定且未找到任何非空候选目录，回退到默认路径。
    AutoFallback {
        display_relative: &'static str,
        resolved: PathBuf,
    },
    /// 未指定且检测到多个不同位置的非空候选目录。
    Conflict { matches: Vec<OptionDirCandidate> },
}

impl OptionDirResolution {
    pub fn is_conflict(&self) -> bool {
        matches!(self, Self::Conflict { .. })
    }

    /// 当存在多目录冲突时返回统一的中文错误提示。
    pub fn conflict_message(&self) -> Option<String> {
        let Self::Conflict { matches } = self else {
            return None;
        };
        let mut msg = String::from("检测到多个非空 Option 目录，未指定 Option 路径时禁止启动：");
        for candidate in matches {
            msg.push_str(&format!("\n- {}", candidate.path.display()));
        }
        msg.push_str(
            "\n请合并或清理多余目录，或在高级设置（[Advanced] Option）中指定 Option 路径。",
        );
        Some(msg)
    }
}

/// 解析 Option 目录：
/// - `configured` 去除空白后非空时直接使用该路径，不做自动搜索冲突判定；
/// - 未指定时按 `option`、`../option`、`options`、`../options` 搜索非空目录，
///   并按规范化底层目录身份去重，命中两个及以上时返回 `Conflict`。
pub fn resolve_option_dir(base_dir: &Path, configured: Option<&str>) -> OptionDirResolution {
    let abs_base = absolutize_lexical(base_dir);

    if let Some(raw) = configured.map(str::trim).filter(|s| !s.is_empty()) {
        let raw_path = Path::new(raw);
        let resolved = if raw_path.is_absolute() {
            normalize_lexical(raw_path)
        } else {
            normalize_lexical(&abs_base.join(raw_path))
        };
        return OptionDirResolution::Configured {
            configured: raw.to_owned(),
            resolved,
        };
    }

    let mut candidates = Vec::with_capacity(4);
    candidates.push(("option", abs_base.join("option")));
    if let Some(parent) = abs_base.parent() {
        candidates.push(("../option", parent.join("option")));
    }
    candidates.push(("options", abs_base.join("options")));
    if let Some(parent) = abs_base.parent() {
        candidates.push(("../options", parent.join("options")));
    }

    let mut seen = HashSet::new();
    let mut matches = Vec::new();
    for (relative, path) in candidates {
        if !is_non_empty_directory(&path) {
            continue;
        }
        let identity = directory_identity(&path);
        if seen.insert(identity) {
            matches.push(OptionDirCandidate { relative, path });
        }
    }

    match matches.len() {
        0 => {
            let resolved = abs_base
                .parent()
                .map(|parent| parent.join("option"))
                .unwrap_or_else(|| abs_base.join("option"));
            OptionDirResolution::AutoFallback {
                display_relative: DEFAULT_OPTION_DIR,
                resolved,
            }
        }
        1 => {
            let matched = matches.into_iter().next().expect("length checked as 1");
            OptionDirResolution::AutoDetected {
                display_relative: matched.relative,
                resolved: matched.path,
            }
        }
        _ => OptionDirResolution::Conflict { matches },
    }
}

fn absolutize_lexical(path: &Path) -> PathBuf {
    let joined = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .map(|cwd| cwd.join(path))
            .unwrap_or_else(|_| path.to_path_buf())
    };
    normalize_lexical(&joined)
}

fn normalize_lexical(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                // 仅当末尾是普通目录段时才弹栈，避免相对路径或根路径被错误截断
                if matches!(
                    normalized.components().next_back(),
                    Some(Component::Normal(_))
                ) {
                    normalized.pop();
                } else {
                    normalized.push(component);
                }
            }
            other => normalized.push(other),
        }
    }
    normalized
}

fn directory_identity(path: &Path) -> String {
    let canonical = fs::canonicalize(path).unwrap_or_else(|_| normalize_lexical(path));
    let text = canonical.to_string_lossy();
    if cfg!(windows) {
        text.to_ascii_lowercase()
    } else {
        text.into_owned()
    }
}

fn is_non_empty_directory(path: &Path) -> bool {
    let Ok(mut entries) = fs::read_dir(path) else {
        return false;
    };
    entries.next().is_some_and(|entry| entry.is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temporary_bin_dir(case: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间必须有效")
            .as_nanos();
        let parent = std::env::temp_dir().join(format!(
            "applechu-option-dir-{case}-{}-{nonce}",
            std::process::id()
        ));
        let bin = parent.join("bin");
        fs::create_dir_all(&bin).expect("必须能创建测试 bin 目录");
        bin
    }

    fn write_marker(dir: &Path) {
        fs::create_dir_all(dir).expect("必须能创建测试目录");
        fs::write(dir.join("A001.dat"), b"data").expect("必须能写入测试文件");
    }

    fn cleanup(bin: &Path) {
        if let Some(parent) = bin.parent() {
            let _ = fs::remove_dir_all(parent);
        }
    }

    #[test]
    fn configured_path_wins_and_ignores_conflicts() {
        let bin = temporary_bin_dir("configured");
        let parent = bin.parent().unwrap();
        write_marker(&bin.join("option"));
        write_marker(&parent.join("option"));

        let res = resolve_option_dir(&bin, Some("custom-option"));
        assert_eq!(
            res,
            OptionDirResolution::Configured {
                configured: "custom-option".to_owned(),
                resolved: bin.join("custom-option"),
            }
        );
        assert!(!res.is_conflict());
        assert_eq!(res.conflict_message(), None);

        cleanup(&bin);
    }

    #[test]
    fn empty_or_whitespace_configured_uses_auto_detection() {
        let bin = temporary_bin_dir("blank");
        let parent = bin.parent().unwrap();
        write_marker(&parent.join("option"));

        for input in [None, Some(""), Some("   \t ")] {
            let res = resolve_option_dir(&bin, input);
            assert_eq!(
                res,
                OptionDirResolution::AutoDetected {
                    display_relative: "../option",
                    resolved: parent.join("option"),
                }
            );
        }

        cleanup(&bin);
    }

    #[test]
    fn single_candidate_in_each_slot_is_detected() {
        let bin = temporary_bin_dir("single");
        let parent = bin.parent().unwrap();
        let slots = [
            ("option", bin.join("option")),
            ("../option", parent.join("option")),
            ("options", bin.join("options")),
            ("../options", parent.join("options")),
        ];

        for (rel, path) in &slots {
            write_marker(path);
            let res = resolve_option_dir(&bin, None);
            assert_eq!(
                res,
                OptionDirResolution::AutoDetected {
                    display_relative: rel,
                    resolved: path.clone(),
                }
            );
            fs::remove_dir_all(path).unwrap();
        }

        cleanup(&bin);
    }

    #[test]
    fn empty_sibling_directory_does_not_conflict() {
        let bin = temporary_bin_dir("empty-sibling");
        let parent = bin.parent().unwrap();
        fs::create_dir_all(bin.join("option")).unwrap();
        write_marker(&parent.join("option"));

        let res = resolve_option_dir(&bin, None);
        assert_eq!(
            res,
            OptionDirResolution::AutoDetected {
                display_relative: "../option",
                resolved: parent.join("option"),
            }
        );

        cleanup(&bin);
    }

    #[test]
    fn multiple_non_empty_candidates_report_conflict() {
        let bin = temporary_bin_dir("conflict");
        let parent = bin.parent().unwrap();
        let opt_in_bin = bin.join("option");
        let opt_in_parent = parent.join("option");
        write_marker(&opt_in_bin);
        write_marker(&opt_in_parent);

        let res = resolve_option_dir(&bin, None);
        assert!(res.is_conflict());
        assert_eq!(
            res,
            OptionDirResolution::Conflict {
                matches: vec![
                    OptionDirCandidate {
                        relative: "option",
                        path: opt_in_bin.clone(),
                    },
                    OptionDirCandidate {
                        relative: "../option",
                        path: opt_in_parent.clone(),
                    },
                ],
            }
        );
        let msg = res.conflict_message().expect("冲突必须生成中文提示");
        assert!(msg.contains("检测到多个非空 Option 目录"));
        assert!(msg.contains(&opt_in_bin.display().to_string()));
        assert!(msg.contains(&opt_in_parent.display().to_string()));
        assert!(msg.contains("[Advanced] Option"));

        cleanup(&bin);
    }

    #[test]
    fn missing_candidates_fall_back_to_default_option_dir() {
        let bin = temporary_bin_dir("fallback");
        let parent = bin.parent().unwrap();

        let res = resolve_option_dir(&bin, None);
        assert_eq!(
            res,
            OptionDirResolution::AutoFallback {
                display_relative: DEFAULT_OPTION_DIR,
                resolved: parent.join("option"),
            }
        );

        cleanup(&bin);
    }

    #[cfg(unix)]
    #[test]
    fn symlink_to_same_directory_is_deduplicated() {
        let bin = temporary_bin_dir("symlink");
        let parent = bin.parent().unwrap();
        let real = parent.join("option");
        write_marker(&real);
        std::os::unix::fs::symlink(&real, bin.join("option")).expect("必须能创建软链");

        let res = resolve_option_dir(&bin, None);
        assert_eq!(
            res,
            OptionDirResolution::AutoDetected {
                display_relative: "option",
                resolved: bin.join("option"),
            }
        );

        cleanup(&bin);
    }
}
