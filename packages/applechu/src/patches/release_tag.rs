use crate::util::memory::PatchMemory;
use crate::util::pattern;

// 通配内置版本上限与无效槽位，兼容 2.51 (0x15/0x17) 与 2.55 (0x16/0x18) 等版本
const ACTIVE_RELEASE_TAG_PATTERN: &str = concat!(
    "E8 ?? ?? ?? ?? 8B 00 83 F8 ?? 77 08 8B 04 85 ",
    "?? ?? ?? ?? C3 B8 ?? 00 00 00 C3 CC CC CC CC CC"
);
// SBGA 程序员真是坏
const ACTIVE_PREFIX_LEN: usize = 7;
const BUCKET_PREFIX_LEN: usize = 4;
const ACTIVE_HEADER_LEN: usize = ACTIVE_PREFIX_LEN + 24;
const ACTIVE_MAX_ID_OFFSET: usize = 9;
const ACTIVE_TABLE_OFFSET: usize = 15;
const ACTIVE_INVALID_SLOT_OFFSET: usize = 21;
const BUCKET_TABLE_OFFSET: usize = 12;

fn patch_mapper<M: PatchMemory>(
    api: &M,
    signature: usize,
    prefix_len: usize,
    table_offset: usize,
    max_id: u8,
    invalid_slot: u8,
) -> bool {
    let Some(next_limit) = max_id.checked_add(1).filter(|&limit| limit < 0x80) else {
        return false;
    };
    if invalid_slot >= 0x80 {
        return false;
    }

    let patch_len = prefix_len + 24;
    let mut original = vec![0_u8; patch_len];
    if !api.mem_read(signature, &mut original) {
        return false;
    }

    let mut patch = Vec::with_capacity(patch_len);
    patch.extend_from_slice(&original[..prefix_len]);
    // 内置 ID 查表，自定义 ID 共用槽位 0，负数保留无效槽位
    patch.extend_from_slice(&[
        0x85, 0xC0, 0x78, 0x10, 0x83, 0xF8, next_limit, 0x72, 0x03, 0x33, 0xC0, 0xC3, 0x8B, 0x04,
        0x85,
    ]);
    patch.extend_from_slice(&original[table_offset..table_offset + 4]);
    patch.extend_from_slice(&[0xC3, 0x6A, invalid_slot, 0x58, 0xC3]);

    patch.len() == patch_len && api.mem_write(signature, &patch)
}

pub(crate) fn apply_early<M: PatchMemory>(api: &M) {
    let active_tag = pattern::scan(api, ACTIVE_RELEASE_TAG_PATTERN);
    if active_tag == 0 {
        api.log_warn("custom release tag compatibility: target code not found");
        return;
    }

    let mut active_bytes = [0_u8; ACTIVE_HEADER_LEN];
    if !api.mem_read(active_tag, &mut active_bytes) {
        api.log_warn("custom release tag compatibility: target code mismatch");
        return;
    }

    let max_id = active_bytes[ACTIVE_MAX_ID_OFFSET];
    let invalid_slot = active_bytes[ACTIVE_INVALID_SLOT_OFFSET];
    let table = &active_bytes[ACTIVE_TABLE_OFFSET..ACTIVE_TABLE_OFFSET + 4];
    // 2.55 存在其他同构小表映射函数，绑定同张查表地址以精确匹配对应 bucket 函数
    let bucket_pattern = format!(
        "8B 44 24 04 83 F8 {:02X} 77 08 8B 04 85 {:02X} {:02X} {:02X} {:02X} C3 B8 {:02X} 00 00 00 C3 CC CC CC CC CC",
        max_id, table[0], table[1], table[2], table[3], invalid_slot
    );
    let bucket_map = pattern::scan(api, &bucket_pattern);
    if bucket_map == 0 {
        api.log_warn("custom release tag compatibility: target code not found");
        return;
    }

    let active_patched = patch_mapper(
        api,
        active_tag,
        ACTIVE_PREFIX_LEN,
        ACTIVE_TABLE_OFFSET,
        max_id,
        invalid_slot,
    );
    let bucket_patched = patch_mapper(
        api,
        bucket_map,
        BUCKET_PREFIX_LEN,
        BUCKET_TABLE_OFFSET,
        max_id,
        invalid_slot,
    );
    if active_patched && bucket_patched {
        api.log_info("Patch applied: custom release tag compatibility");
    } else {
        api.log_warn("custom release tag compatibility: target code mismatch");
    }
}
