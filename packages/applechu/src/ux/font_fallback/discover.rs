use crate::gameplay::state_machine::{read_u32_le, GameImage};
use crate::util::memory::PatchMemory;
use crate::util::pattern;

use super::abi::FontFallbackSymbols;

pub(super) const INVALID_SLOT_STR: &[u8] = b"[teaFontRenderer] fontSlotID is invalid.\0";

// fennel::FontManager::getGlyph 入口特征 (兼容 VERSE/X-VERSE-X 与 SUN/LMN 寄存器分配)
// 元组为 (特征串, push <str_va> 立即数在特征内的偏移)
const GET_GLYPH_PATTERNS: &[(&str, usize)] = &[
    (
        "55 8B EC 56 66 8B 75 08 B8 AB AA AA 2A 57 8B 79 04 8B 4F 30 2B 4F 2C F7 E9 D1 FA 8B C2 C1 E8 1F 03 C2 66 3B F0 72 15 68 ?? ?? ?? ?? E8 ?? ?? ?? ?? 83 C4 04 5F 33 C0 5E 5D C2 08 00",
        40,
    ),
    (
        "55 8B EC 8B 41 04 56 8B 48 30 66 8B 75 08 57 8B 78 2C 2B CF B8 AB AA AA 2A F7 E9 D1 FA 8B C2 C1 E8 1F 03 C2 66 3B F0 72 15 68 ?? ?? ?? ?? E8 ?? ?? ?? ?? 83 C4 04 5F 33 C0 5E 5D C2 08 00",
        42,
    ),
];

// FontDriverFiT::Impl::allocAtlasPages 中的 A4R4G4B4 清零与解锁/采样器配置序列 (全版本一致)
// E8 调用偏移: +22 tex_unlock / +30 sampler_set_tex / +39 +48 +57 sampler_set_param1..3
const ATLAS_CLEAR_PATTERN: &str = "8B 10 85 FF 74 0E 8B CF B8 FF 0F FF 0F 8B FA F3 AB 8B 7D F0 8B CE E8 ?? ?? ?? ?? 56 8B CB E8 ?? ?? ?? ?? 6A 01 8B CB E8 ?? ?? ?? ?? 6A 01 8B CB E8 ?? ?? ?? ?? 6A 01 8B CB E8 ?? ?? ?? ??";

// 紧邻 ATLAS_CLEAR_PATTERN 之前的 tex_allocate 与 tex_lock 调用 (兼容 VERSE+ 与 SUN/LMN)
// 元组为 (特征串, tex_allocate E8 偏移, tex_lock E8 偏移)
const ATLAS_ALLOC_LOCK_PATTERNS: &[(&str, usize, usize)] = &[
    (
        "6A 00 6A 04 6A 01 8B 40 04 50 50 E8 ?? ?? ?? ?? 6A 00 8D 45 E8 8B CE 50 E8 ?? ?? ?? ??",
        11,
        24,
    ),
    (
        "6A 00 8B 40 04 6A 04 6A 01 50 50 8B CE E8 ?? ?? ?? ?? 6A 00 8D 45 E8 50 8B CE E8 ?? ?? ?? ??",
        13,
        26,
    ),
];

// allocAtlasPages 中 tex_create 与 sampler_create 创建调用 (E8 偏移: +0 与 +10)
const ATLAS_CREATE_PATTERN: &str = "E8 ?? ?? ?? ?? 8B F0 89 75 CC E8 ?? ?? ?? ??";

type AtlasApiTuple = (
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
    usize,
);

pub(super) fn discover_symbols_in_memory<M: PatchMemory>(
    mem: &M,
    game: &GameImage,
) -> Result<FontFallbackSymbols, String> {
    let get_glyph_fn = discover_get_glyph(mem, game)?;
    let (
        tex_create_fn,
        sampler_create_fn,
        tex_allocate_fn,
        tex_lock_fn,
        tex_unlock_fn,
        sampler_set_tex_fn,
        sampler_set_param1_fn,
        sampler_set_param2_fn,
        sampler_set_param3_fn,
    ) = discover_atlas_api(mem, game)?;

    Ok(FontFallbackSymbols {
        get_glyph_fn,
        tex_create_fn,
        sampler_create_fn,
        tex_allocate_fn,
        tex_lock_fn,
        tex_unlock_fn,
        sampler_set_tex_fn,
        sampler_set_param1_fn,
        sampler_set_param2_fn,
        sampler_set_param3_fn,
    })
}

fn discover_get_glyph<M: PatchMemory>(mem: &M, game: &GameImage) -> Result<usize, String> {
    let text_base = game.text_base();
    let text_len = game.text().len();
    let mut matched = Vec::new();

    for &(pat, str_imm_off) in GET_GLYPH_PATTERNS {
        let mut cursor = text_base;
        let text_end = text_base + text_len;
        while cursor < text_end {
            let hit = pattern::scan_range(mem, cursor, (text_end - cursor) as u32, pat);
            if hit == 0 {
                break;
            }
            cursor = hit + 1;
            if points_to_invalid_slot_str(game, hit + str_imm_off) && !matched.contains(&hit) {
                matched.push(hit);
            }
        }
    }

    if matched.len() != 1 {
        return Err(format!(
            "fennel::FontManager::getGlyph matched {} candidates",
            matched.len()
        ));
    }
    Ok(matched[0])
}

fn discover_atlas_api<M: PatchMemory>(mem: &M, game: &GameImage) -> Result<AtlasApiTuple, String> {
    let text_base = game.text_base();
    let text_end = text_base + game.text().len();
    let mut matched = Vec::new();
    let mut cursor = text_base;

    while cursor < text_end {
        let clear_va =
            pattern::scan_range(mem, cursor, (text_end - cursor) as u32, ATLAS_CLEAR_PATTERN);
        if clear_va == 0 {
            break;
        }
        cursor = clear_va + 1;

        let alloc_start = clear_va.saturating_sub(0x40).max(text_base);
        let Some((alloc_va, alloc_call_off, lock_call_off)) =
            ATLAS_ALLOC_LOCK_PATTERNS.iter().find_map(|&(pat, a, l)| {
                let hit =
                    pattern::scan_range(mem, alloc_start, (clear_va - alloc_start) as u32, pat);
                (hit != 0).then_some((hit, a, l))
            })
        else {
            continue;
        };

        let create_start = alloc_va.saturating_sub(0x50).max(text_base);
        let create_va = pattern::scan_range(
            mem,
            create_start,
            (alloc_va - create_start) as u32,
            ATLAS_CREATE_PATTERN,
        );
        if create_va == 0 {
            continue;
        }

        let (
            Some(tex_create_fn),
            Some(sampler_create_fn),
            Some(tex_allocate_fn),
            Some(tex_lock_fn),
            Some(tex_unlock_fn),
            Some(sampler_set_tex_fn),
            Some(sampler_set_param1_fn),
            Some(sampler_set_param2_fn),
            Some(sampler_set_param3_fn),
        ) = (
            resolve_call_at(game, create_va),
            resolve_call_at(game, create_va + 10),
            resolve_call_at(game, alloc_va + alloc_call_off),
            resolve_call_at(game, alloc_va + lock_call_off),
            resolve_call_at(game, clear_va + 22),
            resolve_call_at(game, clear_va + 30),
            resolve_call_at(game, clear_va + 39),
            resolve_call_at(game, clear_va + 48),
            resolve_call_at(game, clear_va + 57),
        )
        else {
            continue;
        };

        matched.push((
            tex_create_fn,
            sampler_create_fn,
            tex_allocate_fn,
            tex_lock_fn,
            tex_unlock_fn,
            sampler_set_tex_fn,
            sampler_set_param1_fn,
            sampler_set_param2_fn,
            sampler_set_param3_fn,
        ));
    }

    if matched.len() != 1 {
        return Err(format!(
            "FontDriverFiT atlas texture API matched {} candidates",
            matched.len()
        ));
    }
    Ok(matched[0])
}

fn points_to_invalid_slot_str(game: &GameImage, imm_va: usize) -> bool {
    let Some(imm_off) = imm_va.checked_sub(game.game_base()) else {
        return false;
    };
    let Some(str_va) = read_u32_le(game.image(), imm_off).map(|v| v as usize) else {
        return false;
    };
    let Some(str_off) = str_va.checked_sub(game.game_base()) else {
        return false;
    };
    game.image()
        .get(str_off..str_off + INVALID_SLOT_STR.len())
        .is_some_and(|slice| slice == INVALID_SLOT_STR)
}

fn resolve_call_at(game: &GameImage, call_va: usize) -> Option<usize> {
    let off = call_va.checked_sub(game.text_base())?;
    let text = game.text();
    if text.get(off) != Some(&0xE8) {
        return None;
    }
    game.resolve_rel32_call_in(call_va, text.get(off..off + 5)?, 1)
}
