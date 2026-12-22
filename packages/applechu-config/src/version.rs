//! 统一版本信息、渠道枚举与更新比较逻辑。

use std::cmp::Ordering;

pub const VERSION: &str = env!("APPLECHU_VERSION");
pub const SEMVER: &str = env!("APPLECHU_SEMVER");
pub const SEMVER_CSTR: &str = concat!(env!("APPLECHU_SEMVER"), "\0");
pub const GIT_COMMITS_STR: &str = env!("APPLECHU_GIT_COMMITS");
pub const GIT_HASH: &str = env!("APPLECHU_GIT_HASH");
pub const BUILD_TIMESTAMP_STR: &str = env!("APPLECHU_BUILD_TS");
pub const CHANNEL_STR: &str = env!("APPLECHU_CHANNEL");

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ReleaseChannel {
    Release,
    Ci,
    Dev,
}

impl ReleaseChannel {
    pub fn label(self) -> &'static str {
        match self {
            Self::Release => "正式版",
            Self::Ci => "CI 版",
            Self::Dev => "测试版",
        }
    }

    pub fn feed_key(self) -> Option<&'static str> {
        match self {
            Self::Release => Some("release"),
            Self::Ci => Some("ci"),
            Self::Dev => None,
        }
    }
}

pub fn build_timestamp() -> u64 {
    BUILD_TIMESTAMP_STR.parse::<u64>().unwrap_or(0)
}

pub fn git_commits() -> u64 {
    GIT_COMMITS_STR.parse::<u64>().unwrap_or(0)
}

pub fn current_channel() -> ReleaseChannel {
    match CHANNEL_STR {
        "release" => ReleaseChannel::Release,
        "ci" => ReleaseChannel::Ci,
        _ => ReleaseChannel::Dev,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedVersion {
    pub semver: (u64, u64, u64),
    pub commits: u64,
    pub git_hash: Option<String>,
    pub suffix: Option<String>,
}

/// 解析 AppleChu 版本号，支持以下格式：
/// - `v2.2` / `v2.2.0` / `2.3.0`
/// - `v2.2.0-5-g89fd326`
/// - `v2.2.0-5-g89fd326-feat-dirty`
/// - `v2.2.0-dirty`
pub fn parse_version(raw: &str) -> Option<ParsedVersion> {
    let trimmed = raw.trim();
    let without_v = trimmed
        .strip_prefix('v')
        .or_else(|| trimmed.strip_prefix('V'))
        .unwrap_or(trimmed);
    if without_v.is_empty() {
        return None;
    }

    let (core, rest) = match without_v.split_once('-') {
        Some((core, rest)) => (core, Some(rest)),
        None => (without_v, None),
    };

    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = match parts.next() {
        None => 0,
        Some(s) => s.parse::<u64>().ok()?,
    };
    let patch = match parts.next() {
        None => 0,
        Some(s) => s.parse::<u64>().ok()?,
    };
    if parts.next().is_some() {
        return None;
    }

    let mut commits = 0u64;
    let mut git_hash = None;
    let mut suffix = None;

    if let Some(rest_str) = rest {
        if !rest_str.is_empty() {
            let mut segs = rest_str.splitn(3, '-');
            let first = segs.next().unwrap_or("");
            let second = segs.next();
            let third = segs.next();

            if let (Ok(count), Some(hash_seg)) = (first.parse::<u64>(), second) {
                if let Some(hash) = hash_seg.strip_prefix('g') {
                    if !hash.is_empty() && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
                        commits = count;
                        git_hash = Some(hash.to_ascii_lowercase());
                        suffix = third.filter(|s| !s.is_empty()).map(str::to_owned);
                    } else {
                        suffix = Some(rest_str.to_owned());
                    }
                } else {
                    suffix = Some(rest_str.to_owned());
                }
            } else {
                suffix = Some(rest_str.to_owned());
            }
        }
    }

    Some(ParsedVersion {
        semver: (major, minor, patch),
        commits,
        git_hash,
        suffix,
    })
}

/// 判断指定渠道的远端版本是否比当前本地版本更新。
/// - `Release`：仅按三段 `semver` 比较。
/// - `Ci`：先比较 `(semver, commits)`；若相等但 hash 不同且 `remote_published_at > local_built_at`，也视为更新。
/// - `Dev`：不自动提示更新。
pub fn is_remote_newer(
    channel: ReleaseChannel,
    local_version: &str,
    local_built_at: u64,
    remote_version: &str,
    remote_published_at: u64,
) -> bool {
    if channel == ReleaseChannel::Dev {
        return false;
    }
    let Some(local) = parse_version(local_version) else {
        return false;
    };
    let Some(remote) = parse_version(remote_version) else {
        return false;
    };

    match channel {
        ReleaseChannel::Release => remote.semver > local.semver,
        ReleaseChannel::Ci => {
            match (remote.semver, remote.commits).cmp(&(local.semver, local.commits)) {
                Ordering::Greater => true,
                Ordering::Less => false,
                Ordering::Equal => {
                    remote.git_hash != local.git_hash && remote_published_at > local_built_at
                }
            }
        }
        ReleaseChannel::Dev => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_version_supports_two_part_three_part_ci_and_suffixes() {
        assert_eq!(
            parse_version("v2.2"),
            Some(ParsedVersion {
                semver: (2, 2, 0),
                commits: 0,
                git_hash: None,
                suffix: None,
            })
        );
        assert_eq!(
            parse_version("2.3.4"),
            Some(ParsedVersion {
                semver: (2, 3, 4),
                commits: 0,
                git_hash: None,
                suffix: None,
            })
        );
        assert_eq!(
            parse_version("v2.2.0-5-g89FD326"),
            Some(ParsedVersion {
                semver: (2, 2, 0),
                commits: 5,
                git_hash: Some("89fd326".to_owned()),
                suffix: None,
            })
        );
        assert_eq!(
            parse_version("v2.2.0-5-g89fd326-feat-dirty"),
            Some(ParsedVersion {
                semver: (2, 2, 0),
                commits: 5,
                git_hash: Some("89fd326".to_owned()),
                suffix: Some("feat-dirty".to_owned()),
            })
        );
        assert_eq!(
            parse_version("v2.2.0-dirty"),
            Some(ParsedVersion {
                semver: (2, 2, 0),
                commits: 0,
                git_hash: None,
                suffix: Some("dirty".to_owned()),
            })
        );
        assert_eq!(parse_version(""), None);
        assert_eq!(parse_version("1.2.3.4"), None);
        assert_eq!(parse_version("v2.abc"), None);
        assert_eq!(parse_version("v2.2.xyz"), None);
        assert_eq!(parse_version("v2..0"), None);
    }

    #[test]
    fn is_remote_newer_follows_channel_rules() {
        // 正式版仅比较三段 semver
        assert!(is_remote_newer(
            ReleaseChannel::Release,
            "v2.2.0",
            100,
            "v2.3.0",
            50
        ));
        assert!(is_remote_newer(
            ReleaseChannel::Release,
            "v2.2",
            100,
            "v2.2.1",
            100
        ));
        assert!(!is_remote_newer(
            ReleaseChannel::Release,
            "v2.2.0",
            100,
            "v2.2.0",
            200
        ));
        assert!(!is_remote_newer(
            ReleaseChannel::Release,
            "v2.3.0",
            100,
            "v2.2.9",
            200
        ));

        // CI 版比较 (semver, commits)，同值不同 hash 时用 publishedAt 兜底
        assert!(is_remote_newer(
            ReleaseChannel::Ci,
            "v2.2.0-5-gabcdef1",
            100,
            "v2.2.0-6-g1234567",
            90
        ));
        assert!(!is_remote_newer(
            ReleaseChannel::Ci,
            "v2.2.0-6-gabcdef1",
            100,
            "v2.2.0-5-g1234567",
            200
        ));
        assert!(is_remote_newer(
            ReleaseChannel::Ci,
            "v2.2.0-5-gabcdef1",
            100,
            "v2.2.0-5-g1234567",
            101
        ));
        assert!(!is_remote_newer(
            ReleaseChannel::Ci,
            "v2.2.0-5-gabcdef1",
            100,
            "v2.2.0-5-gabcdef1",
            200
        ));
        assert!(!is_remote_newer(
            ReleaseChannel::Ci,
            "v2.2.0-5-gabcdef1",
            100,
            "v2.2.0-5-g1234567",
            100
        ));
        // 新 tag 后的 CI 始终大于旧 tag 后的 CI
        assert!(is_remote_newer(
            ReleaseChannel::Ci,
            "v2.2.0-10-gabcdef1",
            100,
            "v2.3.0-1-g1234567",
            100
        ));

        // Dev 渠道不自动提示更新
        assert!(!is_remote_newer(
            ReleaseChannel::Dev,
            "v2.2.0-1-gabcdef1-feat",
            100,
            "v9.9.9",
            999
        ));
    }
}
