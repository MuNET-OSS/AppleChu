use crate::config::Config;
use crate::patch_engine::{apply_patch, PatchVariant, VersionedPatch};
use crate::util::memory::{patch_bytes, PatchMemory, PatchResult};
use crate::util::pattern;

const BYPASS_1080P_EXPECTED: &[u8] = &[
    0x81, 0xBC, 0x24, 0x34, 0x02, 0x00, 0x00, 0x80, 0x07, 0x00, 0x00, 0x75, 0x1F, 0x81, 0xBC, 0x24,
    0x38, 0x02, 0x00, 0x00, 0x38, 0x04, 0x00, 0x00, 0x75, 0x12,
];

const BYPASS_1080P_PATCH: &[u8] = &[
    0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90,
    0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90,
];

// chusanApp 内置 4 份结构相同的反篡改自杀桩，不同小版本会轮换启用其中一份，必须全量绕过
const APPUSER_STUB_PATTERN: &str =
    "83 7C 24 04 00 75 1A 56 E8 ?? ?? FF FF 8B 70 04 E8 9B FF FF FF 56 8B C8 E8 13 FF FF FF 83 C4 04 5E C3";
const APPUSER_STUB_PATCHED_PATTERN: &str =
    "83 7C 24 04 00 EB 1A 56 E8 ?? ?? FF FF 8B 70 04 E8 9B FF FF FF 56 8B C8 E8 13 FF FF FF 83 C4 04 5E C3";
const APPUSER_STUB_LEN: usize = 34;

pub(crate) fn apply_early<M: PatchMemory>(api: &M, config: &Config) {
    // 1080p 补丁会把紧随其后的分辨率比较字节清为 NOP，必须先完成 120Hz 特征匹配与改写
    apply_bypass_120hz(api, config);
    apply_bypass_1080p(api, config);
    apply_bypass_appuser(api, config);
}

fn apply_bypass_appuser<M: PatchMemory>(api: &M, config: &Config) {
    if !config.advanced.bypass_appuser {
        return;
    }

    let base = api.game_base();
    let end = base.saturating_add(api.game_size() as usize);
    let mut cursor = base;
    let mut applied = 0usize;

    while end.saturating_sub(cursor) >= APPUSER_STUB_LEN {
        let remaining = (end - cursor).min(u32::MAX as usize) as u32;
        let addr = pattern::scan_range(api, cursor, remaining, APPUSER_STUB_PATTERN);
        if addr == 0 {
            break;
        }
        if patch_bytes(api, addr + 5, &[0x75], &[0xEB]) == PatchResult::Applied {
            applied += 1;
        }
        cursor = addr + APPUSER_STUB_LEN;
    }

    if applied > 0 {
        api.log_info(&format!(
            "Patch applied: bypass AppUser check ({applied} sites)"
        ));
        return;
    }

    if pattern::scan(api, APPUSER_STUB_PATCHED_PATTERN) != 0 {
        api.log_info("Patch already applied: bypass AppUser check");
        return;
    }

    apply_patch(
        api,
        &VersionedPatch {
            name: "bypass AppUser check",
            variants: &[
                PatchVariant {
                    pattern: None,
                    pattern_offset: 0,
                    known_offsets: &[0x89075],
                    expected: &[0x75],
                    patch: &[0xEB],
                },
                PatchVariant {
                    pattern: Some("83 7C 24 04 00 75"),
                    pattern_offset: 5,
                    known_offsets: &[],
                    expected: &[0x75],
                    patch: &[0xEB],
                },
            ],
        },
    );
}

fn apply_bypass_120hz<M: PatchMemory>(api: &M, config: &Config) {
    if !config.advanced.bypass_120hz {
        return;
    }
    apply_patch(
        api,
        &VersionedPatch {
            name: "bypass 120Hz check",
            variants: &[PatchVariant {
                pattern: Some(
                    "85 C0 74 3F ?? ?? ?? ?? ?? ?? ?? ?? ?? ?? 81 BC 24 34 02 00 00 80 07 00 00",
                ),
                pattern_offset: 0,
                known_offsets: &[],
                expected: &[0x85, 0xC0, 0x74, 0x3F],
                patch: &[0xEB, 0x30, 0xEB, 0x2E],
            }],
        },
    );
}

fn apply_bypass_1080p<M: PatchMemory>(api: &M, config: &Config) {
    if !config.advanced.bypass_1080p {
        return;
    }
    apply_patch(
        api,
        &VersionedPatch {
            name: "bypass 1080p check",
            variants: &[PatchVariant {
                pattern: Some(
                    "81 BC 24 34 02 00 00 80 07 00 00 75 1F 81 BC 24 38 02 00 00 38 04 00 00 75 12",
                ),
                pattern_offset: 0,
                known_offsets: &[],
                expected: BYPASS_1080P_EXPECTED,
                patch: BYPASS_1080P_PATCH,
            }],
        },
    );
}
