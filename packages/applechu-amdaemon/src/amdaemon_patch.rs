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
// sbga程序员坏坏
// alwAuthPhaseDnsLan 在域名解析成功后仍硬编码等待 20000 ms (0x4E20) 才推进状态
// 通过域名字符串交叉引用与 .pdata 边界定位函数体，避免依赖固定寄存器分配与跳转距离
const DNS_LAN_TENPO_HOST: &[u8] = b"tenporouter.loc\0";
const DNS_LAN_MOBI_HOST: &[u8] = b"mobirouter.loc\0";
const DNS_LAN_DWELL_MS_BYTES: [u8; 4] = 20_000_u32.to_le_bytes();
const IMAGE_DOS_MAGIC: u16 = 0x5A4D;
const IMAGE_NT_MAGIC: u32 = 0x0000_4550;
const IMAGE_OPT_PE64_MAGIC: u16 = 0x020B;
const IMAGE_SCN_MEM_EXECUTE: u32 = 0x2000_0000;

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
    if config.advanced.skip_dns_lan_dwell {
        apply_dns_lan_fast_pass(&api);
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct DnsLanPatchSite {
    offset: usize,
    len: usize,
    patch: [u8; 6],
    already_patched: bool,
}

struct Pe64Layout {
    pdata_rva: u32,
    pdata_size: u32,
    exec_sections: Vec<(u32, u32)>,
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Option<u16> {
    let slice = bytes.get(offset..offset + 2)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Option<u32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_i32_le(bytes: &[u8], offset: usize) -> Option<i32> {
    let slice = bytes.get(offset..offset + 4)?;
    Some(i32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn parse_pe64_layout<M: PatchMemory>(api: &M) -> Option<Pe64Layout> {
    let base = api.game_base();
    if base == 0 {
        return None;
    }

    let mut dos = [0_u8; 64];
    if !api.mem_read(base, &mut dos) || read_u16_le(&dos, 0)? != IMAGE_DOS_MAGIC {
        return None;
    }
    let lfanew = usize::try_from(read_i32_le(&dos, 0x3C)?).ok()?;

    let mut nt_head = [0_u8; 24];
    if !api.mem_read(base.checked_add(lfanew)?, &mut nt_head)
        || read_u32_le(&nt_head, 0)? != IMAGE_NT_MAGIC
    {
        return None;
    }
    let num_sections = usize::from(read_u16_le(&nt_head, 6)?);
    let opt_size = usize::from(read_u16_le(&nt_head, 20)?);
    if opt_size < 144 {
        return None;
    }

    let opt_addr = base.checked_add(lfanew)?.checked_add(24)?;
    let mut opt = vec![0_u8; opt_size];
    if !api.mem_read(opt_addr, &mut opt) || read_u16_le(&opt, 0)? != IMAGE_OPT_PE64_MAGIC {
        return None;
    }
    let num_dirs = read_u32_le(&opt, 108)?;
    if num_dirs <= 3 {
        return None;
    }
    // DataDirectory[3] 为 x64 PE 异常表 (.pdata)
    let pdata_rva = read_u32_le(&opt, 112 + 3 * 8)?;
    let pdata_size = read_u32_le(&opt, 112 + 3 * 8 + 4)?;
    if pdata_rva == 0 || pdata_size < 12 {
        return None;
    }

    let sec_addr = opt_addr.checked_add(opt_size)?;
    let mut sec_buf = vec![0_u8; num_sections.checked_mul(40)?];
    if !api.mem_read(sec_addr, &mut sec_buf) {
        return None;
    }

    let mut exec_sections = Vec::new();
    for idx in 0..num_sections {
        let off = idx * 40;
        let vsize = read_u32_le(&sec_buf, off + 8)?;
        let rva = read_u32_le(&sec_buf, off + 12)?;
        let raw_size = read_u32_le(&sec_buf, off + 16)?;
        let chars = read_u32_le(&sec_buf, off + 36)?;
        let size = vsize.max(raw_size);
        if (chars & IMAGE_SCN_MEM_EXECUTE) != 0 && rva != 0 && size != 0 {
            exec_sections.push((rva, size));
        }
    }

    Some(Pe64Layout {
        pdata_rva,
        pdata_size,
        exec_sections,
    })
}

fn find_rip_lea_xrefs(code: &[u8], code_rva: u32, target_rva: u32) -> Vec<u32> {
    let mut hits = Vec::new();
    if code.len() < 7 {
        return hits;
    }
    for i in 3..code.len() - 3 {
        // 匹配 REX.W (48/4C) + LEA (8D) + RIP 相对寻址 ModRM (mod=00, rm=101)
        if !matches!(code[i - 3], 0x48 | 0x4C)
            || code[i - 2] != 0x8D
            || (code[i - 1] & 0xC7) != 0x05
        {
            continue;
        }
        let disp = i32::from_le_bytes([code[i], code[i + 1], code[i + 2], code[i + 3]]);
        let next_rva = i64::from(code_rva) + i as i64 + 4;
        if next_rva + i64::from(disp) == i64::from(target_rva) {
            hits.push(code_rva + (i - 3) as u32);
        }
    }
    hits
}

fn find_pdata_function(pdata: &[u8], rva: u32) -> Option<(u32, u32)> {
    for entry in pdata.as_chunks::<12>().0 {
        let begin = u32::from_le_bytes([entry[0], entry[1], entry[2], entry[3]]);
        let end = u32::from_le_bytes([entry[4], entry[5], entry[6], entry[7]]);
        if begin == 0 && end == 0 {
            break;
        }
        if begin <= rva && rva < end {
            return Some((begin, end));
        }
    }
    None
}

fn has_preceding_elapsed_calc(func: &[u8], cmp_start: usize) -> bool {
    let win_start = cmp_start.saturating_sub(20);
    let prefix = &func[win_start..cmp_start];
    for (idx, &byte) in prefix.iter().enumerate() {
        // call rel32 (E8) 之后必须紧跟减法指令 (sub: 2B/29) 计算 now - start
        if byte == 0xE8 && idx + 5 < prefix.len() {
            let after_call = &prefix[idx + 5..];
            if after_call.contains(&0x2B) || after_call.contains(&0x29) {
                return true;
            }
        }
    }
    false
}

fn find_dns_lan_dwell_patches(func: &[u8]) -> Option<Vec<DnsLanPatchSite>> {
    let mut sites = Vec::new();
    if func.len() < 8 {
        return None;
    }

    for i in 1..=func.len() - 4 {
        if func[i..i + 4] != DNS_LAN_DWELL_MS_BYTES {
            continue;
        }
        let cmp_start = if i >= 3
            && func[i - 3] == 0x41
            && func[i - 2] == 0x81
            && (0xF8..=0xFF).contains(&func[i - 1])
        {
            i - 3
        } else if i >= 2 && func[i - 2] == 0x81 && (0xF8..=0xFF).contains(&func[i - 1]) {
            i - 2
        } else if func[i - 1] == 0x3D {
            i - 1
        } else {
            continue;
        };

        if !has_preceding_elapsed_calc(func, cmp_start) {
            continue;
        }

        let branch = i + 4;
        let rest = &func[branch..];
        let site = if rest.len() >= 2 && rest[0] == 0x76 {
            // jbe rel8 -> nop; nop
            DnsLanPatchSite {
                offset: branch,
                len: 2,
                patch: [0x90, 0x90, 0, 0, 0, 0],
                already_patched: false,
            }
        } else if rest.len() >= 6 && rest[0] == 0x0F && rest[1] == 0x86 {
            // jbe rel32 -> 6x nop
            DnsLanPatchSite {
                offset: branch,
                len: 6,
                patch: [0x90; 6],
                already_patched: false,
            }
        } else if rest.len() >= 2 && rest[0] == 0x77 {
            // ja rel8 -> jmp rel8
            DnsLanPatchSite {
                offset: branch,
                len: 2,
                patch: [0xEB, rest[1], 0, 0, 0, 0],
                already_patched: false,
            }
        } else if rest.len() >= 6 && rest[0] == 0x0F && rest[1] == 0x87 {
            // ja rel32 -> nop; jmp rel32
            DnsLanPatchSite {
                offset: branch,
                len: 6,
                patch: [0x90, 0xE9, rest[2], rest[3], rest[4], rest[5]],
                already_patched: false,
            }
        } else if rest.len() >= 2 && rest[0] == 0x90 && rest[1] == 0x90 {
            DnsLanPatchSite {
                offset: branch,
                len: 2,
                patch: [0x90, 0x90, 0, 0, 0, 0],
                already_patched: true,
            }
        } else if rest.len() >= 2 && rest[0] == 0xEB {
            DnsLanPatchSite {
                offset: branch,
                len: 2,
                patch: [0xEB, rest[1], 0, 0, 0, 0],
                already_patched: true,
            }
        } else if rest.len() >= 6 && rest[0] == 0x90 && rest[1] == 0xE9 {
            DnsLanPatchSite {
                offset: branch,
                len: 6,
                patch: [0x90, 0xE9, rest[2], rest[3], rest[4], rest[5]],
                already_patched: true,
            }
        } else {
            continue;
        };

        sites.push(site);
    }

    // 仅当函数体内恰好存在两处 20000 ms 等待分支时才放行，避免误改其他定时逻辑
    (sites.len() == 2).then_some(sites)
}

fn locate_dns_lan_function<M: PatchMemory>(api: &M) -> Option<(u32, u32)> {
    let base = api.game_base();
    let size = api.game_size();
    let layout = parse_pe64_layout(api)?;

    let tenpo_mask = "x".repeat(DNS_LAN_TENPO_HOST.len());
    let mobi_mask = "x".repeat(DNS_LAN_MOBI_HOST.len());
    let tenpo_addr = api.aob_scan(base, size, DNS_LAN_TENPO_HOST, &tenpo_mask);
    let mobi_addr = api.aob_scan(base, size, DNS_LAN_MOBI_HOST, &mobi_mask);
    if tenpo_addr == 0 || mobi_addr == 0 {
        return None;
    }
    let tenpo_rva = u32::try_from(tenpo_addr.checked_sub(base)?).ok()?;
    let mobi_rva = u32::try_from(mobi_addr.checked_sub(base)?).ok()?;

    let mut pdata = vec![0_u8; layout.pdata_size as usize];
    if !api.mem_read(base.checked_add(layout.pdata_rva as usize)?, &mut pdata) {
        return None;
    }

    for (sec_rva, sec_size) in layout.exec_sections {
        let mut code = vec![0_u8; sec_size as usize];
        if !api.mem_read(base.checked_add(sec_rva as usize)?, &mut code) {
            continue;
        }
        let tenpo_xrefs = find_rip_lea_xrefs(&code, sec_rva, tenpo_rva);
        if tenpo_xrefs.is_empty() {
            continue;
        }
        let mobi_xrefs = find_rip_lea_xrefs(&code, sec_rva, mobi_rva);
        for xref in tenpo_xrefs {
            if let Some((begin, end)) = find_pdata_function(&pdata, xref) {
                if mobi_xrefs.iter().any(|&m| begin <= m && m < end) {
                    return Some((begin, end));
                }
            }
        }
    }

    None
}

fn apply_dns_lan_fast_pass<M: PatchMemory>(api: &M) -> PatchResult {
    let Some((begin, end)) = locate_dns_lan_function(api) else {
        api.log_warn("Patch signature mismatch: AM Daemon DNS(LAN) skip 20s dwell");
        return PatchResult::Mismatch;
    };
    let func_len = end.saturating_sub(begin) as usize;
    let Some(func_addr) = api.game_base().checked_add(begin as usize) else {
        return PatchResult::Mismatch;
    };
    let mut func_bytes = vec![0_u8; func_len];
    if !api.mem_read(func_addr, &mut func_bytes) {
        api.log_warn("Patch signature mismatch: AM Daemon DNS(LAN) skip 20s dwell");
        return PatchResult::Mismatch;
    }

    let Some(sites) = find_dns_lan_dwell_patches(&func_bytes) else {
        api.log_warn("Patch signature mismatch: AM Daemon DNS(LAN) skip 20s dwell");
        return PatchResult::Mismatch;
    };

    if sites.iter().all(|site| site.already_patched) {
        return PatchResult::AlreadyPatched;
    }

    for site in &sites {
        if site.already_patched {
            continue;
        }
        let Some(addr) = func_addr.checked_add(site.offset) else {
            return PatchResult::Mismatch;
        };
        if !api.mem_write(addr, &site.patch[..site.len]) {
            api.log_warn("Patch write failed: AM Daemon DNS(LAN) skip 20s dwell");
            return PatchResult::Mismatch;
        }
    }

    api.log_info("Patch applied: AM Daemon DNS(LAN) skip 20s dwell");
    PatchResult::Applied
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::{
        apply_dns_lan_fast_pass, apply_mifare_any_prefix, apply_mifare_banapass_as_aime,
        find_dns_lan_dwell_patches, is_valid_localhost_stub, parse_pattern,
        should_treat_banapass_as_aime, CREDIT_FIELD, LOCALHOST_STUB_V2, LOCALHOST_STUB_V2_OFFSET,
        MIFARE_ANY_PREFIX_250_PATCH, MIFARE_ANY_PREFIX_255_PATCH, MIFARE_BANAPASS_AS_AIME_PATCH,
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

    #[test]
    fn dns_lan_dwell_scanner_handles_varied_registers_and_branches() {
        let mut func = vec![0x90; 8];
        // sub eax, [rsi+disp32] + cmp eax, 20000 + jbe rel8
        func.extend_from_slice(&[
            0xE8, 0x15, 0x01, 0xFF, 0xFF, 0x2B, 0x86, 0x7C, 0x81, 0x06, 0x00, 0x3D, 0x20, 0x4E,
            0x00, 0x00, 0x76, 0x0A, 0xBB, 0x07, 0x00, 0x00, 0x00,
        ]);
        // sub eax, [rbp+disp32] + cmp r8d, 20000 + jbe rel32
        func.extend_from_slice(&[
            0xE8, 0x3F, 0xFD, 0xFE, 0xFF, 0x2B, 0x85, 0x7C, 0x81, 0x06, 0x00, 0x41, 0x81, 0xF8,
            0x20, 0x4E, 0x00, 0x00, 0x0F, 0x86, 0x10, 0x00, 0x00, 0x00,
        ]);

        let sites = find_dns_lan_dwell_patches(&func).expect("应匹配两处 20000ms 等待");
        assert_eq!(sites.len(), 2);
        assert_eq!(sites[0].len, 2);
        assert_eq!(&sites[0].patch[..2], &[0x90, 0x90]);
        assert_eq!(sites[1].len, 6);
        assert_eq!(&sites[1].patch[..6], &[0x90; 6]);
    }

    #[test]
    fn dns_lan_fast_pass_locates_via_pe_pdata_and_is_idempotent() {
        // 构造最小 PE64 镜像：.text (0x1000) / .rdata (0x2000) / .pdata (0x3000)
        let mut image = vec![0_u8; 0x3100];
        image[0..2].copy_from_slice(&0x5A4D_u16.to_le_bytes());
        image[0x3C..0x40].copy_from_slice(&0x80_u32.to_le_bytes());
        image[0x80..0x84].copy_from_slice(&0x0000_4550_u32.to_le_bytes());
        // NumberOfSections = 3, SizeOfOptionalHeader = 0xF0
        image[0x86..0x88].copy_from_slice(&3_u16.to_le_bytes());
        image[0x94..0x96].copy_from_slice(&0xF0_u16.to_le_bytes());
        let opt = 0x98;
        image[opt..opt + 2].copy_from_slice(&0x020B_u16.to_le_bytes());
        image[opt + 108..opt + 112].copy_from_slice(&16_u32.to_le_bytes());
        // Exception DataDirectory[3] -> RVA 0x3000, size 24
        image[opt + 136..opt + 140].copy_from_slice(&0x3000_u32.to_le_bytes());
        image[opt + 140..opt + 144].copy_from_slice(&24_u32.to_le_bytes());

        let secs = opt + 0xF0;
        let write_sec = |buf: &mut [u8], idx: usize, vsize: u32, rva: u32, chars: u32| {
            let off = secs + idx * 40;
            buf[off + 8..off + 12].copy_from_slice(&vsize.to_le_bytes());
            buf[off + 12..off + 16].copy_from_slice(&rva.to_le_bytes());
            buf[off + 16..off + 20].copy_from_slice(&vsize.to_le_bytes());
            buf[off + 36..off + 40].copy_from_slice(&chars.to_le_bytes());
        };
        write_sec(&mut image, 0, 0x200, 0x1000, 0x6000_0020);
        write_sec(&mut image, 1, 0x100, 0x2000, 0x4000_0040);
        write_sec(&mut image, 2, 0x100, 0x3000, 0x4000_0040);

        // .rdata 写入域名字符串
        image[0x2000..0x2010].copy_from_slice(b"tenporouter.loc\0");
        image[0x2020..0x202F].copy_from_slice(b"mobirouter.loc\0");

        // .text 构造目标函数 (0x1010..0x1090)
        let mut cursor = 0x1010_usize;
        // lea rdx, [rip + disp] -> 0x2000
        let disp_tenpo = (0x2000_i64 - (cursor as i64 + 7)) as i32;
        image[cursor..cursor + 3].copy_from_slice(&[0x48, 0x8D, 0x15]);
        image[cursor + 3..cursor + 7].copy_from_slice(&disp_tenpo.to_le_bytes());
        cursor += 7;
        // lea rdx, [rip + disp] -> 0x2020
        let disp_mobi = (0x2020_i64 - (cursor as i64 + 7)) as i32;
        image[cursor..cursor + 3].copy_from_slice(&[0x48, 0x8D, 0x15]);
        image[cursor + 3..cursor + 7].copy_from_slice(&disp_mobi.to_le_bytes());
        cursor += 7;

        let branch1 = cursor + 16;
        image[cursor..cursor + 23].copy_from_slice(&[
            0xE8, 0x10, 0x00, 0x00, 0x00, 0x2B, 0x86, 0x7C, 0x81, 0x06, 0x00, 0x3D, 0x20, 0x4E,
            0x00, 0x00, 0x76, 0x0A, 0xBB, 0x07, 0x00, 0x00, 0x00,
        ]);
        cursor += 23;

        let branch2 = cursor + 16;
        image[cursor..cursor + 23].copy_from_slice(&[
            0xE8, 0x20, 0x00, 0x00, 0x00, 0x2B, 0x85, 0x7C, 0x81, 0x06, 0x00, 0x3D, 0x20, 0x4E,
            0x00, 0x00, 0x77, 0x0A, 0xBB, 0x0E, 0x00, 0x00, 0x00,
        ]);

        // .pdata 注册该函数区间 [0x1010, 0x1090)
        image[0x3000..0x3004].copy_from_slice(&0x1010_u32.to_le_bytes());
        image[0x3004..0x3008].copy_from_slice(&0x1090_u32.to_le_bytes());

        let mem = MockMemory::new(image);
        assert_eq!(apply_dns_lan_fast_pass(&mem), PatchResult::Applied);
        let after = mem.snapshot();
        assert_eq!(&after[branch1..branch1 + 2], &[0x90, 0x90]);
        assert_eq!(&after[branch2..branch2 + 2], &[0xEB, 0x0A]);
        assert_eq!(apply_dns_lan_fast_pass(&mem), PatchResult::AlreadyPatched);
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
