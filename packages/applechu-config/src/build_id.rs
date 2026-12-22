//! 配置器与代理 DLL 之间的构建指纹定义、新旧比较和一致性检查。

use std::cmp::Ordering;
use std::fs;
use std::path::Path;

pub const BUILD_ID: &str = env!("APPLECHU_BUILD_ID");
pub const BUILD_MARKER_PREFIX: &[u8] = b"APPLECHU_BUILD_ID=";
pub const BUILD_MARKER_BYTES: &[u8] =
    concat!("APPLECHU_BUILD_ID=", env!("APPLECHU_BUILD_ID"), "\0").as_bytes();
pub const BUILD_MARKER_LEN: usize = BUILD_MARKER_BYTES.len();
pub const BUILD_MARKER_ARRAY: [u8; BUILD_MARKER_LEN] =
    *concat!("APPLECHU_BUILD_ID=", env!("APPLECHU_BUILD_ID"), "\0")
        .as_bytes()
        .first_chunk::<BUILD_MARKER_LEN>()
        .unwrap();

const MAX_BUILD_ID_LEN: usize = 96;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedBuildId {
    pub semver: (u64, u64, u64),
    /// 旧版 AppleChu 构建指纹不含时间戳，解析为 `None`。
    pub timestamp: Option<u64>,
    pub hash: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DllVersionRelation {
    /// 磁盘 DLL 比内置版本更旧（或是不带时间戳的旧版 AppleChu）。
    Older,
    /// 磁盘 DLL 比内置版本更新。
    Newer,
    /// 版本号与时间戳相同但构建内容或字节不同。
    Different,
    /// 磁盘 DLL 缺少可识别的 AppleChu 构建标记。
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DllStatus {
    Matched,
    Missing,
    Mismatch { found: Option<String> },
    ReadError(String),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DllConsistencyReport {
    pub expected: String,
    pub winhttp: DllStatus,
    pub winmm: DllStatus,
}

impl DllConsistencyReport {
    pub fn is_ok(&self) -> bool {
        self.winhttp == DllStatus::Matched && self.winmm == DllStatus::Matched
    }

    pub fn has_mismatch(&self) -> bool {
        matches!(self.winhttp, DllStatus::Mismatch { .. })
            || matches!(self.winmm, DllStatus::Mismatch { .. })
    }

    pub fn has_missing(&self) -> bool {
        self.winhttp == DllStatus::Missing || self.winmm == DllStatus::Missing
    }

    pub fn both_missing(&self) -> bool {
        self.winhttp == DllStatus::Missing && self.winmm == DllStatus::Missing
    }

    pub fn has_read_error(&self) -> bool {
        matches!(self.winhttp, DllStatus::ReadError(_))
            || matches!(self.winmm, DllStatus::ReadError(_))
    }

    pub fn read_errors(&self) -> Vec<(&'static str, &str)> {
        let mut errors = Vec::new();
        if let DllStatus::ReadError(msg) = &self.winhttp {
            errors.push(("winhttp.dll", msg.as_str()));
        }
        if let DllStatus::ReadError(msg) = &self.winmm {
            errors.push(("winmm.dll", msg.as_str()));
        }
        errors
    }

    pub fn relation_for(&self, status: &DllStatus) -> Option<DllVersionRelation> {
        match status {
            DllStatus::Mismatch { found } => {
                Some(compare_build_ids(&self.expected, found.as_deref()))
            }
            _ => None,
        }
    }

    /// 汇总不匹配 DLL 的整体新旧关系；优先级：Unknown > Newer > Older > Different。
    pub fn overall_mismatch_relation(&self) -> Option<DllVersionRelation> {
        let relations: Vec<DllVersionRelation> = [&self.winhttp, &self.winmm]
            .into_iter()
            .filter_map(|s| self.relation_for(s))
            .collect();
        if relations.is_empty() {
            return None;
        }
        if relations.contains(&DllVersionRelation::Unknown) {
            Some(DllVersionRelation::Unknown)
        } else if relations.contains(&DllVersionRelation::Newer) {
            Some(DllVersionRelation::Newer)
        } else if relations.contains(&DllVersionRelation::Older) {
            Some(DllVersionRelation::Older)
        } else {
            Some(DllVersionRelation::Different)
        }
    }

    pub fn missing_names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if self.winhttp == DllStatus::Missing {
            names.push("winhttp.dll");
        }
        if self.winmm == DllStatus::Missing {
            names.push("winmm.dll");
        }
        names
    }

    pub fn mismatch_names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if matches!(self.winhttp, DllStatus::Mismatch { .. }) {
            names.push("winhttp.dll");
        }
        if matches!(self.winmm, DllStatus::Mismatch { .. }) {
            names.push("winmm.dll");
        }
        names
    }

    /// 按固定顺序返回所有缺失或不匹配的 DLL 名称（去重）。
    pub fn affected_names(&self) -> Vec<&'static str> {
        let mut names = Vec::new();
        if matches!(
            self.winhttp,
            DllStatus::Missing | DllStatus::Mismatch { .. }
        ) {
            names.push("winhttp.dll");
        }
        if matches!(self.winmm, DllStatus::Missing | DllStatus::Mismatch { .. }) {
            names.push("winmm.dll");
        }
        names
    }
}

/// 解析新旧两种格式的构建指纹：
/// - 新格式：`major.minor.patch+<unix_timestamp>+<hash>`
/// - 旧格式：`major.minor.patch+<hash>`
pub fn parse_build_id(raw: &str) -> Option<ParsedBuildId> {
    let trimmed = raw.trim();
    let (ver_str, rest) = trimmed.split_once('+')?;
    let mut ver_parts = ver_str.split('.');
    let major = ver_parts.next()?.parse::<u64>().ok()?;
    let minor = ver_parts.next()?.parse::<u64>().ok()?;
    let patch = ver_parts.next()?.parse::<u64>().ok()?;
    if ver_parts.next().is_some() {
        return None;
    }

    let (timestamp, hash) = if let Some((ts_str, hash_str)) = rest.split_once('+') {
        let ts = ts_str.parse::<u64>().ok()?;
        (Some(ts), hash_str)
    } else {
        (None, rest)
    };

    if hash.is_empty() || !hash.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }

    Some(ParsedBuildId {
        semver: (major, minor, patch),
        timestamp,
        hash: hash.to_owned(),
    })
}

/// 比较磁盘 DLL 构建指纹相对内置配置器版本的新旧关系。
pub fn compare_build_ids(embedded_id: &str, disk_id: Option<&str>) -> DllVersionRelation {
    let Some(disk_raw) = disk_id else {
        return DllVersionRelation::Unknown;
    };
    let Some(disk) = parse_build_id(disk_raw) else {
        return DllVersionRelation::Unknown;
    };
    let Some(embedded) = parse_build_id(embedded_id) else {
        return DllVersionRelation::Different;
    };

    match disk.semver.cmp(&embedded.semver) {
        Ordering::Less => return DllVersionRelation::Older,
        Ordering::Greater => return DllVersionRelation::Newer,
        Ordering::Equal => {}
    }

    match (disk.timestamp, embedded.timestamp) {
        // 没带时间戳的旧版 AppleChu 视为更旧，提示用户更新
        (None, Some(_)) => DllVersionRelation::Older,
        (Some(_), None) => DllVersionRelation::Newer,
        (Some(d), Some(e)) => match d.cmp(&e) {
            Ordering::Less => DllVersionRelation::Older,
            Ordering::Greater => DllVersionRelation::Newer,
            Ordering::Equal => DllVersionRelation::Different,
        },
        (None, None) => DllVersionRelation::Different,
    }
}

/// 从 DLL 原始字节中扫描 `APPLECHU_BUILD_ID=<id>\0` 标记，不加载 DLL、不触发 DllMain。
pub fn extract_build_id_from_bytes(bytes: &[u8]) -> Option<String> {
    let prefix = BUILD_MARKER_PREFIX;
    let mut offset = 0;
    while offset + prefix.len() <= bytes.len() {
        let rel = bytes[offset..]
            .windows(prefix.len())
            .position(|window| window == prefix)?;
        let start = offset + rel + prefix.len();
        let end = (start + MAX_BUILD_ID_LEN).min(bytes.len());
        let slice = &bytes[start..end];
        if let Some(nul) = slice.iter().position(|&b| b == 0) {
            let candidate = &slice[..nul];
            if !candidate.is_empty() && candidate.iter().all(|&b| b.is_ascii_graphic() && b != b'=')
            {
                return std::str::from_utf8(candidate).ok().map(str::to_owned);
            }
        }
        offset = start;
    }
    None
}

/// 检查指定目录中的 `winhttp.dll` 与 `winmm.dll` 是否与当前配置器同批次构建。
pub fn verify_dll_consistency(dir: &Path) -> DllConsistencyReport {
    verify_dll_consistency_with_embedded(dir, None, None)
}

/// 优先使用内置 DLL 原始字节做精确一致性校验；未嵌入时回退构建指纹字符串校验。
pub fn verify_dll_consistency_with_embedded(
    dir: &Path,
    embedded_winhttp: Option<&[u8]>,
    embedded_winmm: Option<&[u8]>,
) -> DllConsistencyReport {
    let expected = embedded_winhttp
        .and_then(extract_build_id_from_bytes)
        .or_else(|| embedded_winmm.and_then(extract_build_id_from_bytes))
        .unwrap_or_else(|| BUILD_ID.to_owned());

    DllConsistencyReport {
        expected,
        winhttp: check_one_dll(&dir.join("winhttp.dll"), embedded_winhttp),
        winmm: check_one_dll(&dir.join("winmm.dll"), embedded_winmm),
    }
}

fn check_one_dll(path: &Path, embedded: Option<&[u8]>) -> DllStatus {
    let bytes = match fs::read(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return DllStatus::Missing,
        Err(err) => return DllStatus::ReadError(err.to_string()),
    };

    if let Some(expected_bytes) = embedded {
        if bytes == expected_bytes {
            return DllStatus::Matched;
        }
        return DllStatus::Mismatch {
            found: extract_build_id_from_bytes(&bytes),
        };
    }

    match extract_build_id_from_bytes(&bytes) {
        Some(found) if found == BUILD_ID => DllStatus::Matched,
        found => DllStatus::Mismatch { found },
    }
}
