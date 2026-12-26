use std::ffi::{c_char, c_void, CStr};

use windows_sys::Win32::System::Memory::{
    VirtualProtect, VirtualQuery, MEMORY_BASIC_INFORMATION, MEM_COMMIT, PAGE_EXECUTE_READ,
    PAGE_EXECUTE_READWRITE, PAGE_EXECUTE_WRITECOPY, PAGE_GUARD, PAGE_NOACCESS, PAGE_READONLY,
    PAGE_READWRITE, PAGE_WRITECOPY,
};

fn is_page_readable(protect: u32) -> bool {
    if protect & PAGE_GUARD != 0 {
        return false;
    }
    matches!(
        protect & 0xFF,
        PAGE_READONLY
            | PAGE_READWRITE
            | PAGE_WRITECOPY
            | PAGE_EXECUTE_READ
            | PAGE_EXECUTE_READWRITE
            | PAGE_EXECUTE_WRITECOPY
    )
}

pub unsafe extern "C" fn api_aob_scan(
    start: usize,
    size: u32,
    pat: *const u8,
    mask: *const c_char,
) -> usize {
    if mask.is_null() || pat.is_null() {
        return 0;
    }
    let mask_str = CStr::from_ptr(mask);
    let mask_bytes = mask_str.to_bytes();
    let len = mask_bytes.len();
    if (size as usize) < len {
        return 0;
    }
    for i in 0..=(size as usize - len) {
        let mem = start + i;
        let mut ok = true;
        for (j, &m) in mask_bytes.iter().enumerate() {
            if m == b'x' && *((mem + j) as *const u8) != *pat.add(j) {
                ok = false;
                break;
            }
        }
        if ok {
            return mem;
        }
    }
    0
}

pub unsafe extern "C" fn api_mem_read(addr: usize, buf: *mut c_void, size: u32) -> i32 {
    if size == 0 {
        return 0;
    }
    if buf.is_null() {
        return -1;
    }

    // 跨段读取时不能对整段调用单次 VirtualProtect，否则恢复时旧首页属性会覆盖整个镜像
    let mut cur = addr;
    let mut dst = buf as *mut u8;
    let mut remaining = size as usize;
    while remaining > 0 {
        let mut mbi = std::mem::zeroed::<MEMORY_BASIC_INFORMATION>();
        let queried = VirtualQuery(
            cur as *const c_void,
            &mut mbi,
            std::mem::size_of::<MEMORY_BASIC_INFORMATION>(),
        );
        if queried == 0
            || mbi.State != MEM_COMMIT
            || mbi.Protect & PAGE_GUARD != 0
            || mbi.Protect & 0xFF == PAGE_NOACCESS
        {
            return -1;
        }
        let region_end = (mbi.BaseAddress as usize).saturating_add(mbi.RegionSize);
        if region_end <= cur {
            return -1;
        }
        let chunk_len = (region_end - cur).min(remaining);

        if is_page_readable(mbi.Protect) {
            std::ptr::copy_nonoverlapping(cur as *const u8, dst, chunk_len);
        } else {
            let mut old_protect = 0u32;
            if VirtualProtect(
                cur as *const c_void,
                chunk_len,
                PAGE_EXECUTE_READ,
                &mut old_protect,
            ) == 0
            {
                return -1;
            }
            std::ptr::copy_nonoverlapping(cur as *const u8, dst, chunk_len);
            let mut ignored = 0u32;
            let _ = VirtualProtect(cur as *const c_void, chunk_len, old_protect, &mut ignored);
        }

        cur = cur.saturating_add(chunk_len);
        dst = dst.add(chunk_len);
        remaining -= chunk_len;
    }
    0
}

pub unsafe extern "C" fn api_mem_write(addr: usize, buf: *const c_void, size: u32) -> i32 {
    let mut old_protect = 0u32;
    if VirtualProtect(
        addr as *const c_void,
        size as usize,
        PAGE_EXECUTE_READWRITE,
        &mut old_protect,
    ) == 0
    {
        return -1;
    }
    std::ptr::copy_nonoverlapping(buf as *const u8, addr as *mut u8, size as usize);
    VirtualProtect(
        addr as *const c_void,
        size as usize,
        old_protect,
        &mut old_protect,
    );
    0
}

pub unsafe extern "C" fn api_mem_fill(addr: usize, value: u8, size: u32) -> i32 {
    let mut old_protect = 0u32;
    if VirtualProtect(
        addr as *const c_void,
        size as usize,
        PAGE_EXECUTE_READWRITE,
        &mut old_protect,
    ) == 0
    {
        return -1;
    }
    std::ptr::write_bytes(addr as *mut u8, value, size as usize);
    VirtualProtect(
        addr as *const c_void,
        size as usize,
        old_protect,
        &mut old_protect,
    );
    0
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::Memory::PAGE_EXECUTE;

    #[test]
    fn is_page_readable_checks_protect_and_guard_bits() {
        assert!(is_page_readable(PAGE_READONLY));
        assert!(is_page_readable(PAGE_READWRITE));
        assert!(is_page_readable(PAGE_WRITECOPY));
        assert!(is_page_readable(PAGE_EXECUTE_READ));
        assert!(is_page_readable(PAGE_EXECUTE_READWRITE));
        assert!(is_page_readable(PAGE_EXECUTE_WRITECOPY));
        assert!(!is_page_readable(PAGE_NOACCESS));
        assert!(!is_page_readable(PAGE_EXECUTE));
        assert!(!is_page_readable(PAGE_READONLY | PAGE_GUARD));
    }
}
