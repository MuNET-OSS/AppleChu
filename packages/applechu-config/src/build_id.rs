//! 配置器与代理 DLL 之间的构建指纹定义和一致性检查。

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

const MAX_BUILD_ID_LEN: usize = 64;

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
    DllConsistencyReport {
        expected: BUILD_ID.to_owned(),
        winhttp: check_one_dll(&dir.join("winhttp.dll")),
        winmm: check_one_dll(&dir.join("winmm.dll")),
    }
}

fn check_one_dll(path: &Path) -> DllStatus {
    let bytes = match fs::read(path) {
        Ok(data) => data,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return DllStatus::Missing,
        Err(err) => return DllStatus::ReadError(err.to_string()),
    };
    match extract_build_id_from_bytes(&bytes) {
        Some(found) if found == BUILD_ID => DllStatus::Matched,
        found => DllStatus::Mismatch { found },
    }
}
