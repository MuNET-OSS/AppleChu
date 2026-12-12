use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::util::api::Api;

// AdvertiseLogoObject::Impl 初始化时的第 0 阶段对应 AS_warning_in/out。
// 只修改 `mov [esi+0x230], 0` 的立即数，使原生状态机从第 1 阶段
// AS_sega_in/out 开始，并继续执行后续全部场景转换。
const WARNING_STAGE_PATTERN: &[u8] = &[
    0x6A, 0x01, 0x8B, 0xCB, 0xE8, 0, 0, 0, 0, 0x8B, 0xCB, 0xE8, 0, 0, 0, 0, 0xC7, 0x86, 0x30, 0x02,
    0x00, 0x00, 0, 0x00, 0x00, 0x00, 0x8B, 0x0D, 0, 0, 0, 0, 0xE8, 0, 0, 0, 0, 0x84, 0xC0, 0x74,
    0x09,
];
const WARNING_STAGE_MASK: &str = "xxxxx????xxx????xxxxxx?xxxxx????x????xxxx";
const WARNING_STAGE_VALUE_OFFSET: usize = 22;
const KNOWN_WARNING_STAGE_RVAS: &[usize] = &[0x893226, 0x8ABE96];
const WARNING_STAGE_EXPECTED: u8 = 0;
const WARNING_STAGE_PATCHED: u8 = 1;

static API: OnceLock<Api> = OnceLock::new();
static WARNING_APPLIED: AtomicBool = AtomicBool::new(false);
static WARNING_PATCH_ADDRESS: AtomicUsize = AtomicUsize::new(0);
static WARNING_PATCH_ORIGINAL: AtomicU8 = AtomicU8::new(0);

pub(crate) fn register_skip_warning(api: &Api, enabled: bool) -> Result<(), String> {
    if !enabled {
        return Ok(());
    }
    let _ = API.set(*api);
    install_warning_patch(api)
}

pub(crate) fn shutdown() {
    if WARNING_APPLIED.swap(false, Ordering::AcqRel) {
        if let Some(api) = API.get() {
            let address = WARNING_PATCH_ADDRESS.load(Ordering::Acquire);
            let original = WARNING_PATCH_ORIGINAL.load(Ordering::Acquire);
            if address != 0 {
                let _ = api.mem_write(address, &[original]);
            }
        }
    }
    WARNING_PATCH_ADDRESS.store(0, Ordering::Release);
    WARNING_PATCH_ORIGINAL.store(0, Ordering::Release);
}

fn install_warning_patch(api: &Api) -> Result<(), String> {
    if WARNING_APPLIED.load(Ordering::Acquire) {
        return Ok(());
    }
    let address = find_warning_stage_address(api)
        .ok_or_else(|| "warning stage signature was not found".to_owned())?;
    let mut current = [0u8; 1];
    if !api.mem_read(address, &mut current) {
        return Err(format!(
            "warning stage byte could not be read at 0x{address:08X}"
        ));
    }
    if current[0] == WARNING_STAGE_PATCHED {
        WARNING_PATCH_ADDRESS.store(address, Ordering::Release);
        WARNING_PATCH_ORIGINAL.store(WARNING_STAGE_EXPECTED, Ordering::Release);
    } else if current[0] == WARNING_STAGE_EXPECTED {
        if !api.mem_write(address, &[WARNING_STAGE_PATCHED]) {
            return Err(format!(
                "warning stage patch could not be written at 0x{address:08X}"
            ));
        }
        WARNING_PATCH_ADDRESS.store(address, Ordering::Release);
        WARNING_PATCH_ORIGINAL.store(current[0], Ordering::Release);
    } else {
        return Err(format!(
            "warning stage signature mismatch at 0x{address:08X}: found 0x{:02X}",
            current[0]
        ));
    }
    WARNING_APPLIED.store(true, Ordering::Release);
    api.log_info(&format!(
        "SkipWarning: Advertise starts at stage 1; warning stage skipped at 0x{address:08X}"
    ));
    Ok(())
}

fn find_warning_stage_address(api: &Api) -> Option<usize> {
    let text = api.aob_scan(
        api.text_base(),
        api.text_size(),
        WARNING_STAGE_PATTERN,
        WARNING_STAGE_MASK,
    );
    if text != 0 {
        return text.checked_add(WARNING_STAGE_VALUE_OFFSET);
    }

    let image = api.aob_scan(
        api.game_base(),
        api.game_size(),
        WARNING_STAGE_PATTERN,
        WARNING_STAGE_MASK,
    );
    if image != 0 {
        return image.checked_add(WARNING_STAGE_VALUE_OFFSET);
    }

    let text_start = api.text_base();
    let text_end = text_start.checked_add(api.text_size() as usize)?;
    for &rva in KNOWN_WARNING_STAGE_RVAS {
        let addr = api.game_base().checked_add(rva)?;
        let Some(base) = addr.checked_sub(WARNING_STAGE_VALUE_OFFSET) else {
            continue;
        };
        if (text_start..text_end).contains(&addr) && matches_pattern(api, base) {
            return Some(addr);
        }
    }
    None
}

fn matches_pattern(api: &Api, base: usize) -> bool {
    let mut bytes = [0u8; WARNING_STAGE_PATTERN.len()];
    api.mem_read(base, &mut bytes)
        && matches_slice_pattern(&bytes, WARNING_STAGE_PATTERN, WARNING_STAGE_MASK)
}

fn matches_slice_pattern(bytes: &[u8], pattern: &[u8], mask: &str) -> bool {
    bytes.len() == pattern.len()
        && pattern.len() == mask.len()
        && bytes
            .iter()
            .zip(pattern.iter().zip(mask.as_bytes()))
            .all(|(actual, (expected, kind))| *kind != b'x' || actual == expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn warning_stage_mask_aligns_with_immediate_byte() {
        assert_eq!(WARNING_STAGE_PATTERN.len(), WARNING_STAGE_MASK.len());
        assert_eq!(
            WARNING_STAGE_MASK.as_bytes()[WARNING_STAGE_VALUE_OFFSET],
            b'?'
        );
    }

    #[test]
    fn warning_stage_pattern_matches_255_sequence_before_and_after_patch() {
        // Given: 2.55 rva 0x8abe80..0x8abea9 真实字节序列
        let mut bytes = [
            0x6A, 0x01, 0x8B, 0xCB, 0xE8, 0xD8, 0x5C, 0x77, 0xFF, 0x8B, 0xCB, 0xE8, 0x5E, 0xF0,
            0x79, 0xFF, 0xC7, 0x86, 0x30, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x8B, 0x0D,
            0xCC, 0x1E, 0xCF, 0x01, 0xE8, 0x53, 0x5D, 0x7B, 0xFF, 0x84, 0xC0, 0x74, 0x09,
        ];
        assert!(matches_slice_pattern(
            &bytes,
            WARNING_STAGE_PATTERN,
            WARNING_STAGE_MASK
        ));
        assert_eq!(bytes[WARNING_STAGE_VALUE_OFFSET], WARNING_STAGE_EXPECTED);

        // When/Then: 已打补丁为 1 时仍可识别，避免重复或重启后无法卸载
        bytes[WARNING_STAGE_VALUE_OFFSET] = WARNING_STAGE_PATCHED;
        assert!(matches_slice_pattern(
            &bytes,
            WARNING_STAGE_PATTERN,
            WARNING_STAGE_MASK
        ));
    }
}
