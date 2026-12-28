//! MSVC RTTI 与 `earth::StateMachineParam` 状态表通用解析

use std::collections::{BTreeMap, HashSet};

use crate::util::api::Api;

const MAX_CHAIN_HOPS: usize = 64;
const MAX_INLINE_SCAN: usize = 0x160;
const MAX_STATE_INIT_SLICE: usize = 0x200;
const MAX_STATE_DISP: i32 = 0x400;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StateEntry {
    pub index: usize,
    pub enter: usize,
    pub update: usize,
    pub leave: usize,
}

/// 游戏主模块镜像的只读内存快照，供 RTTI 与状态机解析一次性复用
pub(crate) struct GameImage {
    image: Vec<u8>,
    game_base: usize,
    text_base: usize,
    text_off: usize,
    text_size: usize,
}

impl GameImage {
    pub(crate) fn read(api: &Api) -> Result<Self, String> {
        let game_base = api.game_base();
        let game_size = api.game_size() as usize;
        let text_base = api.text_base();
        let text_size = api.text_size() as usize;
        if game_base == 0 || game_size == 0 || text_base == 0 || text_size == 0 {
            return Err("invalid game module info".to_owned());
        }

        let mut image = vec![0u8; game_size];
        if !api.mem_read(game_base, &mut image) {
            return Err("failed to read game image memory".to_owned());
        }
        let text_off = text_base
            .checked_sub(game_base)
            .ok_or_else(|| "text_base below game_base".to_owned())?;
        let text_end = text_off
            .checked_add(text_size)
            .filter(|end| *end <= image.len())
            .ok_or_else(|| "text section out of image bounds".to_owned())?;
        let _ = text_end;

        Ok(Self {
            image,
            game_base,
            text_base,
            text_off,
            text_size,
        })
    }

    #[cfg(test)]
    pub(crate) fn from_parts(
        image: Vec<u8>,
        game_base: usize,
        text_base: usize,
        text_size: usize,
    ) -> Self {
        let text_off = text_base
            .checked_sub(game_base)
            .expect("text_base must be >= game_base");
        assert!(
            text_off
                .checked_add(text_size)
                .is_some_and(|end| end <= image.len()),
            "text section out of bounds"
        );
        Self {
            image,
            game_base,
            text_base,
            text_off,
            text_size,
        }
    }

    pub(crate) fn image(&self) -> &[u8] {
        &self.image
    }

    pub(crate) fn text(&self) -> &[u8] {
        &self.image[self.text_off..self.text_off + self.text_size]
    }

    pub(crate) fn game_base(&self) -> usize {
        self.game_base
    }

    pub(crate) fn text_base(&self) -> usize {
        self.text_base
    }

    pub(crate) fn text_end(&self) -> usize {
        self.text_base + self.text_size
    }

    pub(crate) fn contains_text(&self, addr: usize) -> bool {
        (self.text_base..self.text_end()).contains(&addr)
    }

    pub(crate) fn resolve_thunk(&self, addr: usize) -> usize {
        let text = self.text();
        if let Some(off) = addr.checked_sub(self.text_base) {
            if off + 5 <= text.len() && text[off] == 0xE9 {
                if let Some(rel) = read_i32_le(text, off + 1) {
                    let dst = addr.wrapping_add(5).wrapping_add_signed(rel as isize);
                    if self.contains_text(dst) {
                        return dst;
                    }
                }
            }
        }
        addr
    }

    pub(crate) fn func_slice(&self, va: usize, max_len: usize) -> Option<&[u8]> {
        let off = va.checked_sub(self.text_base)?;
        let text = self.text();
        if off >= text.len() {
            return None;
        }
        let limit = off.saturating_add(max_len).min(text.len());
        let region = &text[off..limit];
        let end = find_bytes(region, &[0xCC, 0xCC, 0xCC]).unwrap_or(region.len());
        Some(&region[..end])
    }

    pub(crate) fn resolve_rel32_call_in(
        &self,
        func_va: usize,
        body: &[u8],
        rel_off: usize,
    ) -> Option<usize> {
        let rel = read_i32_le(body, rel_off)?;
        let next = func_va.checked_add(rel_off)?.checked_add(4)?;
        let target = next.checked_add_signed(rel as isize)?;
        self.contains_text(target)
            .then(|| self.resolve_thunk(target))
    }

    pub(crate) fn find_rtti_vtable_exact(&self, type_name: &[u8]) -> Option<usize> {
        let name_off = find_bytes(&self.image, type_name)?;
        self.rtti_vtable_from_type_name_offset(name_off)
    }

    pub(crate) fn find_rtti_vtable_prefix(&self, prefix: &[u8]) -> Option<usize> {
        let name_off = find_bytes(&self.image, prefix)?;
        self.rtti_vtable_from_type_name_offset(name_off)
    }

    fn rtti_vtable_from_type_name_offset(&self, name_off: usize) -> Option<usize> {
        let td_va = self.game_base.checked_add(name_off.checked_sub(8)?)?;
        let td_pat = (td_va as u32).to_le_bytes();
        let mut search_from = 0usize;
        while let Some(rel) = find_bytes(&self.image[search_from..], &td_pat) {
            let ref_off = search_from + rel;
            search_from = ref_off + 1;
            let Some(col_off) = ref_off.checked_sub(12) else {
                continue;
            };
            // 仅接受主基类 CompleteObjectLocator（signature/offset/cdOffset 均为 0）
            if read_u32_le(&self.image, col_off) != Some(0)
                || read_u32_le(&self.image, col_off + 4) != Some(0)
                || read_u32_le(&self.image, col_off + 8) != Some(0)
            {
                continue;
            }
            let col_va = self.game_base + col_off;
            let col_pat = (col_va as u32).to_le_bytes();
            let mut vt_search = 0usize;
            while let Some(vt_rel) = find_bytes(&self.image[vt_search..], &col_pat) {
                let vt_col_off = vt_search + vt_rel;
                vt_search = vt_col_off + 4;
                let Some(first_entry) = read_u32_le(&self.image, vt_col_off + 4) else {
                    continue;
                };
                if self.contains_text(first_entry as usize) {
                    return Some(self.game_base + vt_col_off + 4);
                }
            }
        }
        None
    }

    /// 解析 `earth::StateMachineParam<T, N>` 注册的所有状态回调（enter/update/leave）
    pub(crate) fn discover_state_machine_states(
        &self,
        rtti_prefix: &[u8],
    ) -> Option<Vec<StateEntry>> {
        let vt = self.find_rtti_vtable_prefix(rtti_prefix)?;
        let text = self.text();
        let ref_off = find_bytes(text, &(vt as u32).to_le_bytes())?;

        let base_reg = if ref_off >= 2
            && text[ref_off - 2] == 0xC7
            && (text[ref_off - 1] & 0xF8) == 0x00
            && !matches!(text[ref_off - 1] & 7, 4 | 5)
        {
            Some(text[ref_off - 1] & 7)
        } else {
            None
        };

        let scan_start = ref_off.saturating_add(4);
        let max_end = scan_start.saturating_add(MAX_INLINE_SCAN).min(text.len());
        let inline_end = find_bytes(&text[scan_start..max_end], &[0xC3])
            .map(|rel| scan_start + rel)
            .unwrap_or(max_end);
        let window = &text[scan_start..inline_end];

        let mut slots: BTreeMap<usize, usize> = BTreeMap::new();

        // 2.45 的 PlayMusicResultAllObject 同时存在内联赋值和尾调用链，两步必须都执行
        self.collect_mov_mem_imm32(window, base_reg, &mut slots);

        let mut seen = HashSet::new();
        let mut init_candidates = Vec::new();
        let mut k = 0usize;
        while k + 5 <= window.len() {
            if window[k] == 0xE8 {
                if let Some(target) =
                    self.resolve_rel32_call_in(self.text_base + scan_start, window, k + 1)
                {
                    if let Some(head) = self.func_slice(target, 0x100) {
                        let mut probe = BTreeMap::new();
                        self.collect_mov_mem_imm32(head, Some(1), &mut probe);
                        if !probe.is_empty() {
                            init_candidates.push(target);
                        }
                    }
                }
            }
            k += 1;
        }

        for start in init_candidates {
            let mut cur = Some(start);
            while let Some(func_va) = cur {
                if seen.len() >= MAX_CHAIN_HOPS || !seen.insert(func_va) {
                    break;
                }
                let Some(body) = self.func_slice(func_va, MAX_STATE_INIT_SLICE) else {
                    break;
                };
                self.collect_mov_mem_imm32(body, Some(1), &mut slots);

                cur = if body.len() >= 5 {
                    let tail_limit = body.len() - 5;
                    let tail_start = body.len().saturating_sub(10);
                    (tail_start..=tail_limit)
                        .rev()
                        .find(|&jmp_pos| {
                            body[jmp_pos] == 0xE9
                                && body[jmp_pos + 5..].iter().all(|&b| b == 0xCC || b == 0x90)
                        })
                        .and_then(|jmp_pos| self.resolve_rel32_call_in(func_va, body, jmp_pos + 1))
                } else {
                    None
                };
            }
        }

        if slots.is_empty() {
            return None;
        }

        let mut by_idx: BTreeMap<usize, [usize; 3]> = BTreeMap::new();
        for (disp, raw_va) in slots {
            let idx = (disp - 4) / 12;
            let kind = ((disp - 4) % 12) / 4;
            let entry = by_idx.entry(idx).or_insert([0, 0, 0]);
            entry[kind] = self.resolve_thunk(raw_va);
        }

        Some(
            by_idx
                .into_iter()
                .map(|(index, [enter, update, leave])| StateEntry {
                    index,
                    enter,
                    update,
                    leave,
                })
                .collect(),
        )
    }

    fn collect_mov_mem_imm32(
        &self,
        body: &[u8],
        reg_filter: Option<u8>,
        out: &mut BTreeMap<usize, usize>,
    ) {
        let mut i = 0usize;
        while i < body.len() {
            if body[i] == 0xC7 && i + 2 < body.len() {
                let modrm = body[i + 1];
                let reg = modrm & 7;
                let mode = modrm >> 6;
                let mid = (modrm >> 3) & 7;
                let reg_ok = reg != 4 && reg_filter.is_none_or(|wanted| reg == wanted);
                if mid == 0 && reg_ok {
                    if mode == 1 && i + 7 <= body.len() {
                        let disp = body[i + 2] as i8 as i32;
                        if let Some(val) = read_u32_le(body, i + 3) {
                            if (4..MAX_STATE_DISP).contains(&disp)
                                && (disp - 4) % 4 == 0
                                && self.contains_text(val as usize)
                            {
                                out.entry(disp as usize).or_insert(val as usize);
                            }
                        }
                        i += 7;
                        continue;
                    } else if mode == 2 && i + 10 <= body.len() {
                        if let (Some(disp), Some(val)) =
                            (read_i32_le(body, i + 2), read_u32_le(body, i + 6))
                        {
                            if (4..MAX_STATE_DISP).contains(&disp)
                                && (disp - 4) % 4 == 0
                                && self.contains_text(val as usize)
                            {
                                out.entry(disp as usize).or_insert(val as usize);
                            }
                        }
                        i += 10;
                        continue;
                    }
                }
            }
            i += 1;
        }
    }
}

pub(crate) fn find_bytes(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > haystack.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

pub(crate) fn read_u32_le(buf: &[u8], offset: usize) -> Option<u32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(u32::from_le_bytes(bytes))
}

pub(crate) fn read_i32_le(buf: &[u8], offset: usize) -> Option<i32> {
    let bytes: [u8; 4] = buf.get(offset..offset.checked_add(4)?)?.try_into().ok()?;
    Some(i32::from_le_bytes(bytes))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const TEST_GAME_BASE: usize = 0x0040_0000;
    const TEST_TEXT_OFF: usize = 0x1000;
    const TEST_TEXT_SIZE: usize = 0x1000;
    const TEST_RDATA_OFF: usize = 0x2000;

    fn write_u32(buf: &mut [u8], off: usize, val: u32) {
        buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
    }

    fn write_rel(buf: &mut [u8], opcode_off: usize, target_off: usize) {
        let rel = (target_off as isize - (opcode_off + 5) as isize) as i32;
        buf[opcode_off + 1..opcode_off + 5].copy_from_slice(&rel.to_le_bytes());
    }

    /// 在合成镜像中布置一份带可选干扰基类 COL 的 MSVC RTTI，返回 vtable VA
    fn build_rtti(
        image: &mut [u8],
        name: &[u8],
        name_off: usize,
        bad_col_off: Option<usize>,
        col_off: usize,
        vt_off: usize,
        first_fn_va: u32,
    ) -> u32 {
        image[name_off..name_off + name.len()].copy_from_slice(name);
        let td_va = (TEST_GAME_BASE + name_off - 8) as u32;
        if let Some(bad) = bad_col_off {
            write_u32(image, bad, 0);
            // 非零 offset，模拟多重继承副基类 COL，应当被过滤
            write_u32(image, bad + 4, 4);
            write_u32(image, bad + 8, 0);
            write_u32(image, bad + 12, td_va);
            write_u32(image, bad + 0x20, (TEST_GAME_BASE + bad) as u32);
            write_u32(image, bad + 0x24, first_fn_va);
        }
        write_u32(image, col_off, 0);
        write_u32(image, col_off + 4, 0);
        write_u32(image, col_off + 8, 0);
        write_u32(image, col_off + 12, td_va);
        write_u32(image, vt_off - 4, (TEST_GAME_BASE + col_off) as u32);
        write_u32(image, vt_off, first_fn_va);
        (TEST_GAME_BASE + vt_off) as u32
    }

    #[test]
    fn rtti_filters_non_primary_col_and_parses_inline_and_chained_states() {
        let mut image = vec![0xCCu8; 0x3000];
        let text_base = TEST_GAME_BASE + TEST_TEXT_OFF;
        let first_fn_va = (text_base + 0x10) as u32;

        // 放置目标状态实现函数占位
        let s0_enter = text_base + 0x500;
        let s0_update = text_base + 0x520;
        let s1_update_thunk = text_base + 0x540;
        let s1_update_real = text_base + 0x560;
        let s2_enter = text_base + 0x580;
        let rel_thunk = (s1_update_real as isize - (s1_update_thunk + 5) as isize) as i32;
        image[TEST_TEXT_OFF + 0x540] = 0xE9;
        write_u32(&mut image, TEST_TEXT_OFF + 0x541, rel_thunk as u32);

        let prefix = b".?AV?$StateMachineParam@VMock@projGame@@";
        let vt_va = build_rtti(
            &mut image,
            b".?AV?$StateMachineParam@VMock@projGame@@$02@earth@@\0",
            TEST_RDATA_OFF + 0x20,
            Some(TEST_RDATA_OFF + 0x80),
            TEST_RDATA_OFF + 0xC0,
            TEST_RDATA_OFF + 0x100,
            first_fn_va,
        );

        // 构造体同时包含：内联设置 state 0，以及调用尾调用链设置 state 1 -> state 2
        let ctor = TEST_TEXT_OFF + 0x100;
        let mut p = ctor;
        // mov dword ptr [edx], vt_va
        image[p] = 0xC7;
        image[p + 1] = 0x02;
        write_u32(&mut image, p + 2, vt_va);
        p += 6;
        // mov dword ptr [edx + 4], s0_enter
        image[p..p + 3].copy_from_slice(&[0xC7, 0x42, 0x04]);
        write_u32(&mut image, p + 3, s0_enter as u32);
        p += 7;
        // mov dword ptr [edx + 8], s0_update
        image[p..p + 3].copy_from_slice(&[0xC7, 0x42, 0x08]);
        write_u32(&mut image, p + 3, s0_update as u32);
        p += 7;
        // call chain1
        let chain1 = TEST_TEXT_OFF + 0x200;
        let chain2 = TEST_TEXT_OFF + 0x280;
        image[p] = 0xE8;
        write_rel(&mut image, p, chain1);
        p += 5;
        image[p] = 0xC3;

        // chain1: mov [ecx + 0x14], s1_update_thunk; jmp chain2
        let mut c1 = chain1;
        image[c1..c1 + 3].copy_from_slice(&[0xC7, 0x41, 0x14]);
        write_u32(&mut image, c1 + 3, s1_update_thunk as u32);
        c1 += 7;
        image[c1] = 0xE9;
        write_rel(&mut image, c1, chain2);

        // chain2: mov [ecx + 0x1C], s2_enter; ret
        let mut c2 = chain2;
        image[c2..c2 + 3].copy_from_slice(&[0xC7, 0x41, 0x1C]);
        write_u32(&mut image, c2 + 3, s2_enter as u32);
        c2 += 7;
        image[c2] = 0xC3;

        let game = GameImage::from_parts(image, TEST_GAME_BASE, text_base, TEST_TEXT_SIZE);
        assert_eq!(game.find_rtti_vtable_prefix(prefix), Some(vt_va as usize));

        let states = game
            .discover_state_machine_states(prefix)
            .expect("should discover mixed inline+chained states");
        assert_eq!(states.len(), 3);
        assert_eq!(states[0].enter, s0_enter);
        assert_eq!(states[0].update, s0_update);
        assert_eq!(states[1].update, s1_update_real);
        assert_eq!(states[2].enter, s2_enter);
    }

    #[test]
    fn mixed_inline_and_chained_state_init_merges_all_slots() {
        let mut image = vec![0xCCu8; 0x3000];
        let text_base = TEST_GAME_BASE + TEST_TEXT_OFF;
        let vt_va = build_rtti(
            &mut image,
            b".?AV?$StateMachineParam@VMixed@projView@@$0CE@@earth@@\0",
            TEST_RDATA_OFF + 0x20,
            None,
            TEST_RDATA_OFF + 0x80,
            TEST_RDATA_OFF + 0xC0,
            (text_base + 0x10) as u32,
        );

        let s2_enter = text_base + 0x600;
        let s36_enter = text_base + 0x640;
        let ctor = TEST_TEXT_OFF + 0x100;
        let chain = TEST_TEXT_OFF + 0x200;

        // 内联写入 state 36 (disp = 4 + 36*12 = 0x1B4)
        let mut p = ctor;
        image[p] = 0xC7;
        image[p + 1] = 0x06; // [esi]
        write_u32(&mut image, p + 2, vt_va);
        p += 6;
        image[p..p + 2].copy_from_slice(&[0xC7, 0x86]);
        write_u32(&mut image, p + 2, 0x1B4);
        write_u32(&mut image, p + 6, s36_enter as u32);
        p += 10;
        image[p] = 0xE8;
        write_rel(&mut image, p, chain);
        p += 5;
        image[p] = 0xC3;

        // 链式写入 state 2 (disp = 4 + 2*12 = 0x1C)
        image[chain..chain + 3].copy_from_slice(&[0xC7, 0x41, 0x1C]);
        write_u32(&mut image, chain + 3, s2_enter as u32);
        image[chain + 7] = 0xC3;

        let game = GameImage::from_parts(image, TEST_GAME_BASE, text_base, TEST_TEXT_SIZE);
        let states = game
            .discover_state_machine_states(b".?AV?$StateMachineParam@VMixed@projView@@")
            .expect("should merge inline and chained slots");
        assert_eq!(
            states.iter().find(|s| s.index == 2).unwrap().enter,
            s2_enter
        );
        assert_eq!(
            states.iter().find(|s| s.index == 36).unwrap().enter,
            s36_enter
        );
    }

    #[test]
    fn tail_jmp_containing_e9_in_rel32_displacement_is_still_followed() {
        let mut image = vec![0xCCu8; 0x3000];
        let text_base = TEST_GAME_BASE + TEST_TEXT_OFF;
        let vt_va = build_rtti(
            &mut image,
            b".?AV?$StateMachineParam@VE9Disp@projGame@@$04@earth@@\0",
            TEST_RDATA_OFF + 0x20,
            None,
            TEST_RDATA_OFF + 0x80,
            TEST_RDATA_OFF + 0xC0,
            (text_base + 0x10) as u32,
        );

        let s0_enter = text_base + 0x600;
        let s1_enter = text_base + 0x620;
        let ctor = TEST_TEXT_OFF + 0x100;
        let chain1 = TEST_TEXT_OFF + 0x200;
        // rel32 = (chain2 - (chain1 + 7 + 5)) = 0xE9 使位移字节含 0xE9
        let chain2 = chain1 + 7 + 5 + 0xE9;

        let mut p = ctor;
        image[p] = 0xC7;
        image[p + 1] = 0x06;
        write_u32(&mut image, p + 2, vt_va);
        p += 6;
        image[p] = 0xE8;
        write_rel(&mut image, p, chain1);
        image[p + 5] = 0xC3;

        image[chain1..chain1 + 3].copy_from_slice(&[0xC7, 0x41, 0x10]);
        write_u32(&mut image, chain1 + 3, s1_enter as u32);
        image[chain1 + 7] = 0xE9;
        write_rel(&mut image, chain1 + 7, chain2);
        assert_eq!(image[chain1 + 8], 0xE9);

        image[chain2..chain2 + 3].copy_from_slice(&[0xC7, 0x41, 0x04]);
        write_u32(&mut image, chain2 + 3, s0_enter as u32);
        image[chain2 + 7] = 0xC3;

        let game = GameImage::from_parts(image, TEST_GAME_BASE, text_base, TEST_TEXT_SIZE);
        let states = game
            .discover_state_machine_states(b".?AV?$StateMachineParam@VE9Disp@projGame@@")
            .expect("should follow tail jmp even when rel32 contains 0xE9");
        assert_eq!(
            states.iter().find(|s| s.index == 0).unwrap().enter,
            s0_enter
        );
        assert_eq!(
            states.iter().find(|s| s.index == 1).unwrap().enter,
            s1_enter
        );
    }

    /// 本地真实 PE 镜像解析辅助，供多版本回归测试共用
    pub(crate) fn load_pe_image(path: &str) -> Option<GameImage> {
        let raw = std::fs::read(path).ok()?;
        let e_lfanew = read_u32_le(&raw, 0x3C)? as usize;
        let num_sec =
            u16::from_le_bytes(raw.get(e_lfanew + 6..e_lfanew + 8)?.try_into().ok()?) as usize;
        let opt_size =
            u16::from_le_bytes(raw.get(e_lfanew + 20..e_lfanew + 22)?.try_into().ok()?) as usize;
        let opt_off = e_lfanew + 24;
        let image_base = read_u32_le(&raw, opt_off + 28)? as usize;
        let size_of_image = read_u32_le(&raw, opt_off + 56)? as usize;
        let size_of_headers = read_u32_le(&raw, opt_off + 60)? as usize;
        let mut image = vec![0u8; size_of_image];
        image[..size_of_headers].copy_from_slice(&raw[..size_of_headers]);
        let sec_off = opt_off + opt_size;
        let mut text_base = 0usize;
        let mut text_size = 0usize;
        for i in 0..num_sec {
            let off = sec_off + i * 40;
            let name = &raw[off..off + 8];
            let vsize = read_u32_le(&raw, off + 8)? as usize;
            let va = read_u32_le(&raw, off + 12)? as usize;
            let rsize = read_u32_le(&raw, off + 16)? as usize;
            let rptr = read_u32_le(&raw, off + 20)? as usize;
            let copy_len = rsize.min(size_of_image.saturating_sub(va));
            image[va..va + copy_len].copy_from_slice(&raw[rptr..rptr + copy_len]);
            if name.starts_with(b".text\0") {
                text_base = image_base + va;
                text_size = vsize;
            }
        }
        Some(GameImage::from_parts(
            image, image_base, text_base, text_size,
        ))
    }
}
