use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use crate::util::api::Api;
use crate::util::memory::PatchMemory;
use crate::util::pattern;

// projSys::VersionNo::CheckResultID 枚举值
const CHECK_RESULT_SAME: i32 = 0;
const CHECK_RESULT_NEW: i32 = 1;

// projGame::Entry::updateFunc<State_CheckNewUser> 中的断言字符串
const ASSERT_SAME_STR: &[u8] = b"projSys::VersionNo::CheckResultID_Same == result\0";
// call UserPreviewInfo::checkVersion; cmp eax, 2
const CALL_AND_CMP_OLD_PATTERN: &str = "E8 ?? ?? ?? ?? 83 F8 02";
const DIRECT_CALL_PATTERN: &str = "E8 ?? ?? ?? ??";
const ENTRY_BACK_SCAN_LEN: usize = 0xD0;
const WRAPPER_SCAN_LEN: u32 = 0x24;

type CheckVersionFn =
    unsafe extern "C" fn(*const c_void, *const c_void, *const c_void, *mut u8) -> i32;

static API: OnceLock<Api> = OnceLock::new();
static TARGET_ADDR: AtomicUsize = AtomicUsize::new(0);
static ORIG_FN: AtomicUsize = AtomicUsize::new(0);

pub fn init(api: &Api) -> Result<(), String> {
    let _ = API.set(*api);

    let text_base = api.text_base();
    let text_size = api.text_size();
    if text_base == 0 || text_size == 0 || api.game_base() == 0 || api.game_size() == 0 {
        return Err("invalid game module info".to_owned());
    }

    let target = discover_check_version_impl(api, text_base, text_size)
        .ok_or_else(|| "checkVersion implementation not found".to_owned())?;

    let Some(trampoline) = api.hook_create(target, hooked_check_version as *const () as usize)
    else {
        return Err(format!(
            "checkVersion hook could not be created @ 0x{target:08X}"
        ));
    };
    ORIG_FN.store(trampoline, Ordering::Release);
    TARGET_ADDR.store(target, Ordering::Release);

    if !api.hook_enable(target) {
        api.hook_remove(target);
        TARGET_ADDR.store(0, Ordering::Release);
        ORIG_FN.store(0, Ordering::Release);
        return Err(format!(
            "checkVersion hook could not be enabled @ 0x{target:08X}"
        ));
    }

    api.log_info(&format!(
        "SkipVersionCheck enabled: checkVersion @ 0x{target:08X}"
    ));
    Ok(())
}

pub fn shutdown() {
    if let Some(api) = API.get() {
        let target = TARGET_ADDR.swap(0, Ordering::AcqRel);
        if target != 0 {
            api.hook_disable(target);
            api.hook_remove(target);
        }
    }
    ORIG_FN.store(0, Ordering::Release);
}

unsafe extern "C" fn hooked_check_version(
    game_id: *const c_void,
    rom_ver: *const c_void,
    data_ver: *const c_void,
    out_need_confirm: *mut u8,
) -> i32 {
    let orig_addr = ORIG_FN.load(Ordering::Acquire);
    if orig_addr == 0 {
        return CHECK_RESULT_SAME;
    }
    let orig: CheckVersionFn = std::mem::transmute(orig_addr);
    let result = orig(game_id, rom_ver, data_ver, out_need_confirm);
    // 仅拦截服务器账号版本高于本地游戏的情况，保留低升高的正常迁移流程
    if result == CHECK_RESULT_NEW {
        if !out_need_confirm.is_null() {
            *out_need_confirm = 0;
        }
        if let Some(api) = API.get() {
            api.log_info(
                "SkipVersionCheck: bypassed newer server account version check (New -> Same)",
            );
        }
        return CHECK_RESULT_SAME;
    }
    result
}

fn discover_check_version_impl<M: PatchMemory>(
    api: &M,
    text_base: usize,
    text_size: u32,
) -> Option<usize> {
    let str_va = pattern::scan_bytes(api, ASSERT_SAME_STR);
    if str_va == 0 {
        return None;
    }

    let mut push_pat = [0u8; 5];
    push_pat[0] = 0x68;
    push_pat[1..5].copy_from_slice(&(str_va as u32).to_le_bytes());
    let push_va = api.aob_scan(text_base, text_size, &push_pat, "xxxxx");
    if push_va == 0 {
        return None;
    }

    let win_start = push_va.saturating_sub(ENTRY_BACK_SCAN_LEN).max(text_base);
    let win_len = push_va.checked_sub(win_start)? as u32;
    let call_site = pattern::scan_range(api, win_start, win_len, CALL_AND_CMP_OLD_PATTERN);
    if call_site == 0 {
        return None;
    }

    let text_end = text_base.saturating_add(text_size as usize);
    let wrapper = resolve_call_target(api, call_site, text_base, text_end)?;

    let inner_call_site = pattern::scan_range(api, wrapper, WRAPPER_SCAN_LEN, DIRECT_CALL_PATTERN);
    if inner_call_site == 0 {
        return None;
    }

    resolve_call_target(api, inner_call_site, text_base, text_end)
}

fn resolve_call_target<M: PatchMemory>(
    api: &M,
    site: usize,
    text_base: usize,
    text_end: usize,
) -> Option<usize> {
    let mut insn = [0u8; 5];
    if !api.mem_read(site, &mut insn) || insn[0] != 0xE8 {
        return None;
    }
    let rel = i32::from_le_bytes(insn[1..5].try_into().ok()?);
    let dst = site.wrapping_add(5).wrapping_add_signed(rel as isize);
    if !(text_base..text_end).contains(&dst) {
        return None;
    }

    // 跟进 ILT E9 跳板，拿到真实函数体地址
    let mut head = [0u8; 5];
    if api.mem_read(dst, &mut head) && head[0] == 0xE9 {
        let jrel = i32::from_le_bytes(head[1..5].try_into().ok()?);
        let resolved = dst.wrapping_add(5).wrapping_add_signed(jrel as isize);
        if (text_base..text_end).contains(&resolved) {
            return Some(resolved);
        }
    }
    Some(dst)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FakeImage {
        base: usize,
        buf: Vec<u8>,
    }

    impl FakeImage {
        fn new(base: usize, size: usize) -> Self {
            Self {
                base,
                buf: vec![0x90u8; size],
            }
        }

        fn write(&mut self, va: usize, bytes: &[u8]) {
            let off = va - self.base;
            self.buf[off..off + bytes.len()].copy_from_slice(bytes);
        }

        fn write_rel32(&mut self, site: usize, opcode: u8, target: usize) {
            let rel = (target as isize - (site + 5) as isize) as i32;
            let mut insn = [0u8; 5];
            insn[0] = opcode;
            insn[1..5].copy_from_slice(&rel.to_le_bytes());
            self.write(site, &insn);
        }
    }

    impl PatchMemory for FakeImage {
        fn game_base(&self) -> usize {
            self.base
        }

        fn game_size(&self) -> u32 {
            self.buf.len() as u32
        }

        fn aob_scan(&self, start: usize, size: u32, pat: &[u8], mask: &str) -> usize {
            let Some(off) = start.checked_sub(self.base) else {
                return 0;
            };
            let end = off.saturating_add(size as usize).min(self.buf.len());
            if pat.is_empty() || pat.len() != mask.len() || end < off + pat.len() {
                return 0;
            }
            let slice = &self.buf[off..end];
            for i in 0..=slice.len() - pat.len() {
                let matched = pat
                    .iter()
                    .zip(mask.as_bytes())
                    .enumerate()
                    .all(|(j, (b, m))| *m == b'?' || slice[i + j] == *b);
                if matched {
                    return start + i;
                }
            }
            0
        }

        fn mem_read(&self, addr: usize, out: &mut [u8]) -> bool {
            let Some(off) = addr.checked_sub(self.base) else {
                return false;
            };
            let Some(src) = self.buf.get(off..off + out.len()) else {
                return false;
            };
            out.copy_from_slice(src);
            true
        }

        fn mem_write(&self, _addr: usize, _data: &[u8]) -> bool {
            false
        }

        fn log_info(&self, _message: &str) {}
        fn log_warn(&self, _message: &str) {}
    }

    #[test]
    fn discovers_check_version_impl_through_thunks_and_direct_calls() {
        let base = 0x0040_0000usize;
        let text_base = base + 0x1000;
        let text_size = 0x1000u32;

        // 场景 A: 经由 ILT E9 跳板（增量链接形态）
        let mut img = FakeImage::new(base, 0x3000);
        let str_va = base + 0x2200;
        img.write(str_va, ASSERT_SAME_STR);

        let thunk_wrap = text_base + 0x20;
        let thunk_impl = text_base + 0x30;
        let wrap_va = text_base + 0x200;
        let impl_va = text_base + 0x400;
        let entry_call = text_base + 0x800;
        let entry_push = entry_call + 0x97;

        img.write_rel32(thunk_wrap, 0xE9, wrap_va);
        img.write_rel32(thunk_impl, 0xE9, impl_va);

        img.write_rel32(entry_call, 0xE8, thunk_wrap);
        img.write(entry_call + 5, &[0x83, 0xF8, 0x02]);
        let mut push_insn = [0u8; 5];
        push_insn[0] = 0x68;
        push_insn[1..5].copy_from_slice(&(str_va as u32).to_le_bytes());
        img.write(entry_push, &push_insn);

        img.write(
            wrap_va,
            &[
                0x8B, 0x44, 0x24, 0x04, 0x50, 0xC6, 0x00, 0x00, 0x8D, 0x41, 0x38, 0x50, 0x8D, 0x41,
                0x20, 0x50, 0x8D, 0x41, 0x08, 0x50,
            ],
        );
        img.write_rel32(wrap_va + 20, 0xE8, thunk_impl);

        assert_eq!(
            discover_check_version_impl(&img, text_base, text_size),
            Some(impl_va)
        );

        // 场景 B: 无跳板直接 E8 调用（FPO 形态）
        let mut direct_img = FakeImage::new(base, 0x3000);
        direct_img.write(str_va, ASSERT_SAME_STR);
        direct_img.write_rel32(entry_call, 0xE8, wrap_va);
        direct_img.write(entry_call + 5, &[0x83, 0xF8, 0x02]);
        direct_img.write(entry_push, &push_insn);
        direct_img.write(
            wrap_va,
            &[
                0x8B, 0x44, 0x24, 0x04, 0x50, 0xC6, 0x00, 0x00, 0x8D, 0x41, 0x38, 0x50, 0x8D, 0x41,
                0x20, 0x50, 0x8D, 0x41, 0x08, 0x50,
            ],
        );
        direct_img.write_rel32(wrap_va + 20, 0xE8, impl_va);

        assert_eq!(
            discover_check_version_impl(&direct_img, text_base, text_size),
            Some(impl_va)
        );
    }
}
