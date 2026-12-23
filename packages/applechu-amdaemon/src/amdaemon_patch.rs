use applechu::config::{AimeMode, Config};
use applechu::patch_engine::{apply_patch, PatchVariant, VersionedPatch};
use applechu::util::api::Api;
use applechu::util::memory::{PatchMemory, PatchResult};

const LOCALHOST_TEXT_ON: &str = "30 2F 38 00 31 32 37 2F 38 00 00 00 32 34 30 2F";
const LOCALHOST_TEXT_OFF: &str = "31 32 37 2F 38 00 00 00 32 34 30 2F";
const LOCALHOST_STUB: &str = "FF 15 ?? ?? ?? ?? 8B C0 48 83 C4 28 C3";
const LOCALHOST_STUB_V2: &str =
    "48 83 EC 28 FF 15 ?? ?? ?? ?? 8B C8 3D FF FF FF 00 77 0A B8 01 00 00 00 48 83 C4 28 C3";
const LOCALHOST_STUB_V2_OFFSET: usize = 4;
const LOCALHOST_STUB_ON: &[u8] = &[0x33, 0xC0, 0x48, 0x83, 0xC4, 0x28, 0xC3];
const CREDIT_FIELD: &str =
    "28 7C 4A 28 39 05 ?? ?? ?? ?? 74 05 0F B6 44 4A 29 88 84 11 C0 03 00 00";
const CREDIT_FIELD_ON: &str =
    "08 7C 4A 28 39 05 ?? ?? ?? ?? 74 05 0F B6 44 4A 29 88 84 11 C0 03 00 00";
// aimelib 5.00.3（2.55）在发往 AimeDB 前新增了 card_kind != 0 拦截，非 0/3 开头卡号
// 在 MIFARE 读块兜底分支被置为 0 后会直接报错；将其改为 1（Aime）即可放行并跳过哈希校验
const MIFARE_ANY_PREFIX_255_OFF: &str = "44 88 AF 98 A4 00 00 EB 08 48 8B 75 C7 4C 8B 75 CF";
const MIFARE_ANY_PREFIX_255_ON: &str = "C6 87 98 A4 00 00 01 EB 08 48 8B 75 C7 4C 8B 75 CF";
const MIFARE_ANY_PREFIX_250_OFF: &str = "40 88 B3 90 A3 00 00 EB 04 48 8B 75 DF 41 39 75 00";
const MIFARE_ANY_PREFIX_250_ON: &str = "C6 83 90 A3 00 00 01 EB 04 48 8B 75 DF 41 39 75 00";
const MIFARE_ANY_PREFIX_255_EXPECTED: &[u8] = &[0x44, 0x88, 0xAF, 0x98, 0xA4, 0x00, 0x00];
const MIFARE_ANY_PREFIX_255_PATCH: &[u8] = &[0xC6, 0x87, 0x98, 0xA4, 0x00, 0x00, 0x01];
const MIFARE_ANY_PREFIX_250_EXPECTED: &[u8] = &[0x40, 0x88, 0xB3, 0x90, 0xA3, 0x00, 0x00];
const MIFARE_ANY_PREFIX_250_PATCH: &[u8] = &[0xC6, 0x83, 0x90, 0xA3, 0x00, 0x00, 0x01];
// 文本读卡（aime.txt）不含 Banapass Block 1 密文；将首位 3 的比较改为永不命中，
// 使其落入已修补为 card_kind = 1（Aime）的兜底分支，同时保留真实读卡器与外部 AimeIO 的校验
const MIFARE_BANAPASS_AS_AIME_OFF: &str = "C0 F8 04 24 0F 3C 03 0F 85 ?? ?? 00 00 33 C0 4C 8D";
const MIFARE_BANAPASS_AS_AIME_ON: &str = "C0 F8 04 24 0F 3C FF 0F 85 ?? ?? 00 00 33 C0 4C 8D";
const MIFARE_BANAPASS_AS_AIME_OFFSET: isize = 5;
const MIFARE_BANAPASS_AS_AIME_EXPECTED: &[u8] = &[0x3C, 0x03];
const MIFARE_BANAPASS_AS_AIME_PATCH: &[u8] = &[0x3C, 0xFF];

pub(crate) fn apply_pre_tls() {
    let base_dir = crate::startup::executable_base_dir();
    let config = Config::global(&base_dir);
    if !config.is_valid() {
        return;
    }
    let Some(api) = Api::standalone(crate::console::standalone_logger) else {
        return;
    };
    if config.requires_localhost_patch() {
        apply_localhost(&api);
    }
    if config.gameplay.credit_freeze {
        apply_credit_freeze(&api);
    }
    apply_mifare_any_prefix(&api);
    if should_treat_banapass_as_aime(config) {
        apply_mifare_banapass_as_aime(&api);
    }
}

fn should_treat_banapass_as_aime(config: &Config) -> bool {
    matches!(config.cabinet.aime, AimeMode::File(_))
}

fn apply_localhost(api: &Api) {
    apply_patch(
        api,
        &VersionedPatch {
            name: "AM Daemon localhost network server",
            variants: &[
                PatchVariant {
                    pattern: Some(LOCALHOST_TEXT_ON),
                    pattern_offset: 4,
                    known_offsets: &[0x732714, 0x69042C, 0x6E28A4],
                    expected: &[0x30, 0x2F, 0x38, 0x00],
                    patch: &[0x30, 0x2F, 0x38, 0x00],
                },
                PatchVariant {
                    pattern: Some(LOCALHOST_TEXT_OFF),
                    pattern_offset: 0,
                    known_offsets: &[0x732714, 0x69042C, 0x6E28A4],
                    expected: &[0x31, 0x32, 0x37, 0x2F],
                    patch: &[0x30, 0x2F, 0x38, 0x00],
                },
            ],
        },
    );
    apply_localhost_validation(api);
}

fn apply_localhost_validation(api: &Api) {
    let offsets = [0x3F6124, 0x411A34, 0x53853, 0x539F6, 0x3C94C4];
    for offset in offsets {
        let addr = applechu::util::memory::file_offset_to_va(api, offset);
        if patch_localhost_validation(api, addr) {
            api.log_info("Patch applied: AM Daemon localhost validation");
            return;
        }
    }
    for (pattern, offset) in [
        (LOCALHOST_STUB_V2, LOCALHOST_STUB_V2_OFFSET),
        (LOCALHOST_STUB, 0),
    ] {
        let Some((bytes, mask)) = parse_pattern(pattern) else {
            continue;
        };
        let found = api.aob_scan(api.game_base(), api.game_size(), &bytes, &mask);
        if found != 0 && patch_localhost_validation(api, found.wrapping_add(offset)) {
            api.log_info("Patch applied: AM Daemon localhost validation");
            return;
        }
    }
    api.log_warn("Patch signature mismatch: AM Daemon localhost validation");
}

fn is_valid_localhost_stub(current: &[u8; 13]) -> bool {
    current[0] == 0xFF
        && current[1] == 0x15
        && (current[6..] == [0x8B, 0xC0, 0x48, 0x83, 0xC4, 0x28, 0xC3]
            || current[6..] == [0x8B, 0xC8, 0x3D, 0xFF, 0xFF, 0xFF, 0x00])
}

fn patch_localhost_validation(api: &Api, addr: usize) -> bool {
    if addr == 0 {
        return false;
    }
    let mut current = [0; 13];
    if !api.mem_read(addr, &mut current) {
        return false;
    }
    if current[..LOCALHOST_STUB_ON.len()] == *LOCALHOST_STUB_ON {
        return true;
    }
    if !is_valid_localhost_stub(&current) {
        return false;
    }
    api.mem_write(addr, LOCALHOST_STUB_ON)
}

fn parse_pattern(pattern: &str) -> Option<(Vec<u8>, String)> {
    let mut bytes = Vec::new();
    let mut mask = String::new();
    for token in pattern.split_whitespace() {
        if token == "??" {
            bytes.push(0);
            mask.push('?');
        } else {
            bytes.push(u8::from_str_radix(token, 16).ok()?);
            mask.push('x');
        }
    }
    (!bytes.is_empty()).then_some((bytes, mask))
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{
        apply_mifare_any_prefix, apply_mifare_banapass_as_aime, is_valid_localhost_stub,
        parse_pattern, should_treat_banapass_as_aime, CREDIT_FIELD, LOCALHOST_STUB_V2,
        LOCALHOST_STUB_V2_OFFSET, MIFARE_ANY_PREFIX_250_PATCH, MIFARE_ANY_PREFIX_255_PATCH,
        MIFARE_BANAPASS_AS_AIME_PATCH,
    };
    use applechu::config::Config;
    use applechu::util::memory::{PatchMemory, PatchResult};

    struct MockMemory {
        base: usize,
        bytes: RefCell<Vec<u8>>,
    }

    impl MockMemory {
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                base: 0x1000,
                bytes: RefCell::new(bytes),
            }
        }

        fn snapshot(&self) -> Vec<u8> {
            self.bytes.borrow().clone()
        }
    }

    impl PatchMemory for MockMemory {
        fn game_base(&self) -> usize {
            self.base
        }

        fn game_size(&self) -> u32 {
            self.bytes.borrow().len() as u32
        }

        fn aob_scan(&self, start: usize, size: u32, pattern: &[u8], mask: &str) -> usize {
            let bytes = self.bytes.borrow();
            let Some(offset) = start.checked_sub(self.base) else {
                return 0;
            };
            let end = offset.saturating_add(size as usize).min(bytes.len());
            if offset >= end || pattern.is_empty() || pattern.len() != mask.len() {
                return 0;
            }
            let mask_bytes = mask.as_bytes();
            let slice = &bytes[offset..end];
            if slice.len() < pattern.len() {
                return 0;
            }
            for i in 0..=slice.len() - pattern.len() {
                let matched = pattern
                    .iter()
                    .zip(mask_bytes.iter())
                    .enumerate()
                    .all(|(j, (&b, &m))| m == b'?' || slice[i + j] == b);
                if matched {
                    return start + i;
                }
            }
            0
        }

        fn mem_read(&self, addr: usize, buf: &mut [u8]) -> bool {
            let bytes = self.bytes.borrow();
            let Some(offset) = addr.checked_sub(self.base) else {
                return false;
            };
            let Some(src) = bytes.get(offset..offset + buf.len()) else {
                return false;
            };
            buf.copy_from_slice(src);
            true
        }

        fn mem_write(&self, addr: usize, data: &[u8]) -> bool {
            let mut bytes = self.bytes.borrow_mut();
            let Some(offset) = addr.checked_sub(self.base) else {
                return false;
            };
            let Some(dst) = bytes.get_mut(offset..offset + data.len()) else {
                return false;
            };
            dst.copy_from_slice(data);
            true
        }

        fn log_info(&self, _message: &str) {}
        fn log_warn(&self, _message: &str) {}
    }

    #[test]
    fn credit_signature_targets_field_byte() {
        let (bytes, mask) = parse_pattern(CREDIT_FIELD).expect("签名必须有效");
        assert_eq!(bytes[0], 0x28);
        assert_eq!(&mask[16..17], "x");
        assert_eq!(bytes.len(), mask.len());
    }

    #[test]
    fn wildcard_signature_keeps_call_displacement_unchecked() {
        let (bytes, mask) =
            parse_pattern("FF 15 ?? ?? ?? ?? 8B C0 48 83 C4 28 C3").expect("签名必须有效");
        assert_eq!(bytes[0..2], [0xFF, 0x15]);
        assert_eq!(&mask[2..6], "????");
        assert_eq!(bytes[6..], [0x8B, 0xC0, 0x48, 0x83, 0xC4, 0x28, 0xC3]);
    }

    #[test]
    fn localhost_stub_v2_parses_and_validates_target_slice() {
        let (bytes, mask) = parse_pattern(LOCALHOST_STUB_V2).expect("签名必须有效");
        assert_eq!(bytes.len(), 29);
        assert_eq!(mask.len(), 29);
        // 2.55 rva 0x412630 真实序列
        let fn_255: [u8; 29] = [
            0x48, 0x83, 0xEC, 0x28, 0xFF, 0x15, 0xA6, 0x00, 0x33, 0x00, 0x8B, 0xC8, 0x3D, 0xFF,
            0xFF, 0xFF, 0x00, 0x77, 0x0A, 0xB8, 0x01, 0x00, 0x00, 0x00, 0x48, 0x83, 0xC4, 0x28,
            0xC3,
        ];
        let stub: [u8; 13] = fn_255[LOCALHOST_STUB_V2_OFFSET..LOCALHOST_STUB_V2_OFFSET + 13]
            .try_into()
            .unwrap();
        assert!(is_valid_localhost_stub(&stub));
    }

    #[test]
    fn mifare_any_prefix_patches_255_and_is_idempotent() {
        // 2.55 VA 0x140363a64 真实字节序列（含前后保护字节）
        let mut image = vec![0x90, 0x90];
        let target_offset = image.len();
        image.extend_from_slice(&[
            0x44, 0x88, 0xAF, 0x98, 0xA4, 0x00, 0x00, 0xEB, 0x08, 0x48, 0x8B, 0x75, 0xC7, 0x4C,
            0x8B, 0x75, 0xCF, 0xCC,
        ]);
        let mem = MockMemory::new(image.clone());

        assert_eq!(apply_mifare_any_prefix(&mem), PatchResult::Applied);
        let after = mem.snapshot();
        assert_eq!(&after[..target_offset], &image[..target_offset]);
        assert_eq!(
            &after[target_offset..target_offset + 7],
            MIFARE_ANY_PREFIX_255_PATCH
        );
        assert_eq!(&after[target_offset + 7..], &image[target_offset + 7..]);
        assert_eq!(apply_mifare_any_prefix(&mem), PatchResult::AlreadyPatched);
    }

    #[test]
    fn mifare_any_prefix_patches_250_and_is_idempotent() {
        // 2.45/2.50 VA 0x14034c04c 真实字节序列（含前后保护字节）
        let mut image = vec![0x90, 0x90];
        let target_offset = image.len();
        image.extend_from_slice(&[
            0x40, 0x88, 0xB3, 0x90, 0xA3, 0x00, 0x00, 0xEB, 0x04, 0x48, 0x8B, 0x75, 0xDF, 0x41,
            0x39, 0x75, 0x00, 0xCC,
        ]);
        let mem = MockMemory::new(image.clone());

        assert_eq!(apply_mifare_any_prefix(&mem), PatchResult::Applied);
        let after = mem.snapshot();
        assert_eq!(&after[..target_offset], &image[..target_offset]);
        assert_eq!(
            &after[target_offset..target_offset + 7],
            MIFARE_ANY_PREFIX_250_PATCH
        );
        assert_eq!(&after[target_offset + 7..], &image[target_offset + 7..]);
        assert_eq!(apply_mifare_any_prefix(&mem), PatchResult::AlreadyPatched);
    }

    #[test]
    fn mifare_banapass_as_aime_patches_255_and_is_idempotent() {
        // 2.55 VA 0x1403636b6 真实字节序列（含前后保护字节）
        let mut image = vec![0x90, 0x90];
        let target_offset = image.len() + 5;
        image.extend_from_slice(&[
            0xC0, 0xF8, 0x04, 0x24, 0x0F, 0x3C, 0x03, 0x0F, 0x85, 0x41, 0x01, 0x00, 0x00, 0x33,
            0xC0, 0x4C, 0x8D, 0xCC,
        ]);
        let mem = MockMemory::new(image.clone());

        assert_eq!(apply_mifare_banapass_as_aime(&mem), PatchResult::Applied);
        let after = mem.snapshot();
        assert_eq!(&after[..target_offset], &image[..target_offset]);
        assert_eq!(
            &after[target_offset..target_offset + 2],
            MIFARE_BANAPASS_AS_AIME_PATCH
        );
        assert_eq!(&after[target_offset + 2..], &image[target_offset + 2..]);
        assert_eq!(
            apply_mifare_banapass_as_aime(&mem),
            PatchResult::AlreadyPatched
        );
    }

    #[test]
    fn mifare_banapass_as_aime_patches_250_and_is_idempotent() {
        // 2.45/2.50 VA 0x14034bcba 真实字节序列（含前后保护字节）
        let mut image = vec![0x90, 0x90];
        let target_offset = image.len() + 5;
        image.extend_from_slice(&[
            0xC0, 0xF8, 0x04, 0x24, 0x0F, 0x3C, 0x03, 0x0F, 0x85, 0x92, 0x01, 0x00, 0x00, 0x33,
            0xC0, 0x4C, 0x8D, 0xCC,
        ]);
        let mem = MockMemory::new(image.clone());

        assert_eq!(apply_mifare_banapass_as_aime(&mem), PatchResult::Applied);
        let after = mem.snapshot();
        assert_eq!(&after[..target_offset], &image[..target_offset]);
        assert_eq!(
            &after[target_offset..target_offset + 2],
            MIFARE_BANAPASS_AS_AIME_PATCH
        );
        assert_eq!(&after[target_offset + 2..], &image[target_offset + 2..]);
        assert_eq!(
            apply_mifare_banapass_as_aime(&mem),
            PatchResult::AlreadyPatched
        );
    }

    #[test]
    fn banapass_as_aime_only_enables_for_file_mode() {
        let parse = |aime_value: &str| {
            let src = format!(
                "ConfigVersion = 2\n[Server]\nDefault = \"localhost\"\n[Cabinet]\nAime = {aime_value}\n"
            );
            Config::parse(".", &src).expect("测试配置必须有效")
        };

        assert!(should_treat_banapass_as_aime(&parse("\"file\"")));
        assert!(should_treat_banapass_as_aime(&parse(
            "\"DEVICE\\\\custom_aime.txt\""
        )));
        assert!(!should_treat_banapass_as_aime(&parse("\"com\"")));
        assert!(!should_treat_banapass_as_aime(&parse("\"COM5\"")));
        assert!(!should_treat_banapass_as_aime(&parse("\"aimeio.dll\"")));
    }
}

fn apply_mifare_banapass_as_aime<M: PatchMemory>(api: &M) -> PatchResult {
    apply_patch(
        api,
        &VersionedPatch {
            name: "AM Daemon MIFARE Banapass as Aime (file mode)",
            variants: &[
                PatchVariant {
                    pattern: Some(MIFARE_BANAPASS_AS_AIME_OFF),
                    pattern_offset: MIFARE_BANAPASS_AS_AIME_OFFSET,
                    known_offsets: &[0x362ABB, 0x34B0BF],
                    expected: MIFARE_BANAPASS_AS_AIME_EXPECTED,
                    patch: MIFARE_BANAPASS_AS_AIME_PATCH,
                },
                PatchVariant {
                    pattern: Some(MIFARE_BANAPASS_AS_AIME_ON),
                    pattern_offset: MIFARE_BANAPASS_AS_AIME_OFFSET,
                    known_offsets: &[0x362ABB, 0x34B0BF],
                    expected: MIFARE_BANAPASS_AS_AIME_PATCH,
                    patch: MIFARE_BANAPASS_AS_AIME_PATCH,
                },
            ],
        },
    )
}

fn apply_mifare_any_prefix<M: PatchMemory>(api: &M) -> PatchResult {
    apply_patch(
        api,
        &VersionedPatch {
            name: "AM Daemon MIFARE any-prefix card",
            variants: &[
                PatchVariant {
                    pattern: Some(MIFARE_ANY_PREFIX_255_OFF),
                    pattern_offset: 0,
                    known_offsets: &[0x362E64],
                    expected: MIFARE_ANY_PREFIX_255_EXPECTED,
                    patch: MIFARE_ANY_PREFIX_255_PATCH,
                },
                PatchVariant {
                    pattern: Some(MIFARE_ANY_PREFIX_255_ON),
                    pattern_offset: 0,
                    known_offsets: &[0x362E64],
                    expected: MIFARE_ANY_PREFIX_255_PATCH,
                    patch: MIFARE_ANY_PREFIX_255_PATCH,
                },
                PatchVariant {
                    pattern: Some(MIFARE_ANY_PREFIX_250_OFF),
                    pattern_offset: 0,
                    known_offsets: &[0x34B44C],
                    expected: MIFARE_ANY_PREFIX_250_EXPECTED,
                    patch: MIFARE_ANY_PREFIX_250_PATCH,
                },
                PatchVariant {
                    pattern: Some(MIFARE_ANY_PREFIX_250_ON),
                    pattern_offset: 0,
                    known_offsets: &[0x34B44C],
                    expected: MIFARE_ANY_PREFIX_250_PATCH,
                    patch: MIFARE_ANY_PREFIX_250_PATCH,
                },
            ],
        },
    )
}

fn apply_credit_freeze(api: &Api) {
    apply_patch(
        api,
        &VersionedPatch {
            name: "AM Daemon credit freeze",
            variants: &[
                PatchVariant {
                    pattern: Some(CREDIT_FIELD),
                    pattern_offset: 0,
                    known_offsets: &[0x2DD8F8, 0x2AB4E8, 0x2BBBC8],
                    expected: &[0x28],
                    patch: &[0x08],
                },
                PatchVariant {
                    pattern: Some(CREDIT_FIELD_ON),
                    pattern_offset: 0,
                    known_offsets: &[0x2DD8F8, 0x2AB4E8, 0x2BBBC8],
                    expected: &[0x08],
                    patch: &[0x08],
                },
            ],
        },
    );
}
