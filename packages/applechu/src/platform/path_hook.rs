use std::collections::{HashMap, VecDeque};
use std::ffi::{c_char, c_void, CStr};
use std::ptr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Mutex;

use crate::iohook::hook_table::{hook_table_apply, null_module, HookSymbol};
use crate::platform::{vfs, winapi};
use windows_sys::Win32::Foundation::{SetLastError, ERROR_NO_MORE_FILES, FILETIME, HMODULE};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_DIRECTORY, WIN32_FIND_DATAA, WIN32_FIND_DATAW,
};

const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const INVALID_HANDLE_VALUE: usize = usize::MAX;
const KERNEL32_DLL: &str = "kernel32.dll";
const SHLWAPI_DLL: &str = "shlwapi.dll";
// 虚拟目录项固定时间戳，避免调用方把零时间戳视为无效目录
const VIRTUAL_DIR_FILETIME: FILETIME = FILETIME {
    dwLowDateTime: 0xD53E_8000,
    dwHighDateTime: 0x01DB_5D00,
};

struct VirtualFindState {
    is_synthetic: bool,
    pending: VecDeque<String>,
}

type PathTransform = fn(&str) -> Option<String>;

type CreateFileAFn =
    unsafe extern "system" fn(*const c_char, u32, u32, *const c_void, u32, u32, usize) -> usize;
type CreateFileWFn =
    unsafe extern "system" fn(*const u16, u32, u32, *const c_void, u32, u32, usize) -> usize;
type GetFileAttributesAFn = unsafe extern "system" fn(*const c_char) -> u32;
type GetFileAttributesWFn = unsafe extern "system" fn(*const u16) -> u32;
type GetFileAttributesExAFn = unsafe extern "system" fn(*const c_char, u32, *mut c_void) -> i32;
type GetFileAttributesExWFn = unsafe extern "system" fn(*const u16, u32, *mut c_void) -> i32;
type FindFirstFileAFn = unsafe extern "system" fn(*const c_char, *mut c_void) -> usize;
type FindFirstFileWFn = unsafe extern "system" fn(*const u16, *mut c_void) -> usize;
type FindFirstFileExAFn =
    unsafe extern "system" fn(*const c_char, u32, *mut c_void, u32, *mut c_void, u32) -> usize;
type FindFirstFileExWFn =
    unsafe extern "system" fn(*const u16, u32, *mut c_void, u32, *mut c_void, u32) -> usize;
type FindNextFileAFn = unsafe extern "system" fn(usize, *mut c_void) -> i32;
type FindNextFileWFn = unsafe extern "system" fn(usize, *mut c_void) -> i32;
type FindCloseFn = unsafe extern "system" fn(usize) -> i32;
type PathFileExistsAFn = unsafe extern "system" fn(*const c_char) -> i32;
type PathFileExistsWFn = unsafe extern "system" fn(*const u16) -> i32;
type CreateDirectoryAFn = unsafe extern "system" fn(*const c_char, *const c_void) -> i32;
type CreateDirectoryWFn = unsafe extern "system" fn(*const u16, *const c_void) -> i32;
type CreateDirectoryExAFn =
    unsafe extern "system" fn(*const c_char, *const c_char, *const c_void) -> i32;
type CreateDirectoryExWFn = unsafe extern "system" fn(*const u16, *const u16, *const c_void) -> i32;
type SinglePathAFn = unsafe extern "system" fn(*const c_char) -> i32;
type SinglePathWFn = unsafe extern "system" fn(*const u16) -> i32;
type TwoPathAFn = unsafe extern "system" fn(*const c_char, *const c_char) -> i32;
type TwoPathWFn = unsafe extern "system" fn(*const u16, *const u16) -> i32;
type CopyFileAFn = unsafe extern "system" fn(*const c_char, *const c_char, i32) -> i32;
type CopyFileWFn = unsafe extern "system" fn(*const u16, *const u16, i32) -> i32;
type MoveFileExAFn = unsafe extern "system" fn(*const c_char, *const c_char, u32) -> i32;
type MoveFileExWFn = unsafe extern "system" fn(*const u16, *const u16, u32) -> i32;
type CopyFileExAFn = unsafe extern "system" fn(
    *const c_char,
    *const c_char,
    *const c_void,
    *mut c_void,
    *mut i32,
    u32,
) -> i32;
type CopyFileExWFn = unsafe extern "system" fn(
    *const u16,
    *const u16,
    *const c_void,
    *mut c_void,
    *mut i32,
    u32,
) -> i32;
type ReplaceFileAFn = unsafe extern "system" fn(
    *const c_char,
    *const c_char,
    *const c_char,
    u32,
    *mut c_void,
    *mut c_void,
) -> i32;
type ReplaceFileWFn = unsafe extern "system" fn(
    *const u16,
    *const u16,
    *const u16,
    u32,
    *mut c_void,
    *mut c_void,
) -> i32;
type GetDriveTypeAFn = unsafe extern "system" fn(*const c_char) -> u32;
type GetDriveTypeWFn = unsafe extern "system" fn(*const u16) -> u32;
type DeleteFileAFn = unsafe extern "system" fn(*const c_char) -> i32;
type DeleteFileWFn = unsafe extern "system" fn(*const u16) -> i32;
type GetPrivateProfileStringAFn = unsafe extern "system" fn(
    *const c_char,
    *const c_char,
    *const c_char,
    *mut c_char,
    u32,
    *const c_char,
) -> u32;
type GetPrivateProfileStringWFn =
    unsafe extern "system" fn(*const u16, *const u16, *const u16, *mut u16, u32, *const u16) -> u32;
type GetPrivateProfileSectionWFn =
    unsafe extern "system" fn(*const u16, *mut u16, u32, *const u16) -> u32;

static CALLBACKS: Mutex<Vec<PathTransform>> = Mutex::new(Vec::new());
static INIT_LOCK: Mutex<bool> = Mutex::new(false);
static VIRTUAL_FIND_STATES: once_cell::sync::Lazy<Mutex<HashMap<usize, VirtualFindState>>> =
    once_cell::sync::Lazy::new(|| Mutex::new(HashMap::new()));
static SYNTHETIC_FIND_SEQ: AtomicUsize = AtomicUsize::new(0);

static mut NEXT_CREATE_FILE_A: *const () = ptr::null();
static mut NEXT_CREATE_FILE_W: *const () = ptr::null();
static mut NEXT_GET_FILE_ATTRIBUTES_A: *const () = ptr::null();
static mut NEXT_GET_FILE_ATTRIBUTES_W: *const () = ptr::null();
static mut NEXT_GET_FILE_ATTRIBUTES_EX_A: *const () = ptr::null();
static mut NEXT_GET_FILE_ATTRIBUTES_EX_W: *const () = ptr::null();
static mut NEXT_FIND_FIRST_FILE_A: *const () = ptr::null();
static mut NEXT_FIND_FIRST_FILE_W: *const () = ptr::null();
static mut NEXT_FIND_FIRST_FILE_EX_A: *const () = ptr::null();
static mut NEXT_FIND_FIRST_FILE_EX_W: *const () = ptr::null();
static mut NEXT_FIND_NEXT_FILE_A: *const () = ptr::null();
static mut NEXT_FIND_NEXT_FILE_W: *const () = ptr::null();
static mut NEXT_FIND_CLOSE: *const () = ptr::null();
static mut NEXT_PATH_FILE_EXISTS_A: *const () = ptr::null();
static mut NEXT_PATH_FILE_EXISTS_W: *const () = ptr::null();
static mut NEXT_CREATE_DIRECTORY_A: *const () = ptr::null();
static mut NEXT_CREATE_DIRECTORY_W: *const () = ptr::null();
static mut NEXT_CREATE_DIRECTORY_EX_A: *const () = ptr::null();
static mut NEXT_CREATE_DIRECTORY_EX_W: *const () = ptr::null();
static mut NEXT_REMOVE_DIRECTORY_A: *const () = ptr::null();
static mut NEXT_REMOVE_DIRECTORY_W: *const () = ptr::null();
static mut NEXT_MOVE_FILE_A: *const () = ptr::null();
static mut NEXT_MOVE_FILE_W: *const () = ptr::null();
static mut NEXT_COPY_FILE_A: *const () = ptr::null();
static mut NEXT_COPY_FILE_W: *const () = ptr::null();
static mut NEXT_MOVE_FILE_EX_A: *const () = ptr::null();
static mut NEXT_MOVE_FILE_EX_W: *const () = ptr::null();
static mut NEXT_COPY_FILE_EX_A: *const () = ptr::null();
static mut NEXT_COPY_FILE_EX_W: *const () = ptr::null();
static mut NEXT_REPLACE_FILE_A: *const () = ptr::null();
static mut NEXT_REPLACE_FILE_W: *const () = ptr::null();
static mut NEXT_GET_DRIVE_TYPE_A: *const () = ptr::null();
static mut NEXT_GET_DRIVE_TYPE_W: *const () = ptr::null();
static mut NEXT_DELETE_FILE_A: *const () = ptr::null();
static mut NEXT_DELETE_FILE_W: *const () = ptr::null();
static mut NEXT_GET_PRIVATE_PROFILE_STRING_A: *const () = ptr::null();
static mut NEXT_GET_PRIVATE_PROFILE_STRING_W: *const () = ptr::null();
static mut NEXT_GET_PRIVATE_PROFILE_SECTION_W: *const () = ptr::null();

pub fn push(callback: PathTransform) {
    init();
    if let Ok(mut callbacks) = CALLBACKS.lock() {
        callbacks.push(callback);
    }
}

pub fn init() {
    let Ok(mut initialized) = INIT_LOCK.lock() else {
        return;
    };
    if *initialized {
        return;
    }

    unsafe {
        let symbols = kernel_symbols();
        hook_table_apply(null_module(), KERNEL32_DLL, &symbols);
        let shlwapi_symbols = shlwapi_symbols();
        hook_table_apply(null_module(), SHLWAPI_DLL, &shlwapi_symbols);
        if let Some(api) = crate::util::api::API.get() {
            api.log_info("Path compatibility ready");
        }
    }

    *initialized = true;
}

/// 对后加载的 Thinca DLL 补装路径 Hook
pub unsafe fn apply_hooks(module: HMODULE) -> usize {
    init();
    let mut patched = 0;
    let symbols = kernel_symbols();
    patched += hook_table_apply(module, KERNEL32_DLL, &symbols);
    let symbols = shlwapi_symbols();
    patched += hook_table_apply(module, SHLWAPI_DLL, &symbols);
    patched
}

unsafe fn kernel_symbols() -> [HookSymbol; 36] {
    [
        HookSymbol {
            name: "CreateFileA",
            patch: hooked_create_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_CREATE_FILE_A),
        },
        HookSymbol {
            name: "CreateFileW",
            patch: hooked_create_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_CREATE_FILE_W),
        },
        HookSymbol {
            name: "GetFileAttributesA",
            patch: hooked_get_file_attributes_a as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_FILE_ATTRIBUTES_A),
        },
        HookSymbol {
            name: "GetFileAttributesW",
            patch: hooked_get_file_attributes_w as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_FILE_ATTRIBUTES_W),
        },
        HookSymbol {
            name: "GetFileAttributesExA",
            patch: hooked_get_file_attributes_ex_a as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_FILE_ATTRIBUTES_EX_A),
        },
        HookSymbol {
            name: "GetFileAttributesExW",
            patch: hooked_get_file_attributes_ex_w as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_FILE_ATTRIBUTES_EX_W),
        },
        HookSymbol {
            name: "FindFirstFileA",
            patch: hooked_find_first_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_FIRST_FILE_A),
        },
        HookSymbol {
            name: "FindFirstFileW",
            patch: hooked_find_first_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_FIRST_FILE_W),
        },
        HookSymbol {
            name: "FindFirstFileExA",
            patch: hooked_find_first_file_ex_a as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_FIRST_FILE_EX_A),
        },
        HookSymbol {
            name: "FindFirstFileExW",
            patch: hooked_find_first_file_ex_w as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_FIRST_FILE_EX_W),
        },
        HookSymbol {
            name: "FindNextFileA",
            patch: hooked_find_next_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_NEXT_FILE_A),
        },
        HookSymbol {
            name: "FindNextFileW",
            patch: hooked_find_next_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_NEXT_FILE_W),
        },
        HookSymbol {
            name: "FindClose",
            patch: hooked_find_close as *const (),
            original: ptr::addr_of_mut!(NEXT_FIND_CLOSE),
        },
        HookSymbol {
            name: "CreateDirectoryA",
            patch: hooked_create_directory_a as *const (),
            original: ptr::addr_of_mut!(NEXT_CREATE_DIRECTORY_A),
        },
        HookSymbol {
            name: "CreateDirectoryW",
            patch: hooked_create_directory_w as *const (),
            original: ptr::addr_of_mut!(NEXT_CREATE_DIRECTORY_W),
        },
        HookSymbol {
            name: "CreateDirectoryExA",
            patch: hooked_create_directory_ex_a as *const (),
            original: ptr::addr_of_mut!(NEXT_CREATE_DIRECTORY_EX_A),
        },
        HookSymbol {
            name: "CreateDirectoryExW",
            patch: hooked_create_directory_ex_w as *const (),
            original: ptr::addr_of_mut!(NEXT_CREATE_DIRECTORY_EX_W),
        },
        HookSymbol {
            name: "RemoveDirectoryA",
            patch: hooked_remove_directory_a as *const (),
            original: ptr::addr_of_mut!(NEXT_REMOVE_DIRECTORY_A),
        },
        HookSymbol {
            name: "RemoveDirectoryW",
            patch: hooked_remove_directory_w as *const (),
            original: ptr::addr_of_mut!(NEXT_REMOVE_DIRECTORY_W),
        },
        HookSymbol {
            name: "MoveFileA",
            patch: hooked_move_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_MOVE_FILE_A),
        },
        HookSymbol {
            name: "MoveFileW",
            patch: hooked_move_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_MOVE_FILE_W),
        },
        HookSymbol {
            name: "CopyFileA",
            patch: hooked_copy_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_COPY_FILE_A),
        },
        HookSymbol {
            name: "CopyFileW",
            patch: hooked_copy_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_COPY_FILE_W),
        },
        HookSymbol {
            name: "MoveFileExA",
            patch: hooked_move_file_ex_a as *const (),
            original: ptr::addr_of_mut!(NEXT_MOVE_FILE_EX_A),
        },
        HookSymbol {
            name: "MoveFileExW",
            patch: hooked_move_file_ex_w as *const (),
            original: ptr::addr_of_mut!(NEXT_MOVE_FILE_EX_W),
        },
        HookSymbol {
            name: "CopyFileExA",
            patch: hooked_copy_file_ex_a as *const (),
            original: ptr::addr_of_mut!(NEXT_COPY_FILE_EX_A),
        },
        HookSymbol {
            name: "CopyFileExW",
            patch: hooked_copy_file_ex_w as *const (),
            original: ptr::addr_of_mut!(NEXT_COPY_FILE_EX_W),
        },
        HookSymbol {
            name: "ReplaceFileA",
            patch: hooked_replace_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_REPLACE_FILE_A),
        },
        HookSymbol {
            name: "ReplaceFileW",
            patch: hooked_replace_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_REPLACE_FILE_W),
        },
        HookSymbol {
            name: "GetDriveTypeA",
            patch: hooked_get_drive_type_a as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_DRIVE_TYPE_A),
        },
        HookSymbol {
            name: "GetDriveTypeW",
            patch: hooked_get_drive_type_w as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_DRIVE_TYPE_W),
        },
        HookSymbol {
            name: "DeleteFileA",
            patch: hooked_delete_file_a as *const (),
            original: ptr::addr_of_mut!(NEXT_DELETE_FILE_A),
        },
        HookSymbol {
            name: "DeleteFileW",
            patch: hooked_delete_file_w as *const (),
            original: ptr::addr_of_mut!(NEXT_DELETE_FILE_W),
        },
        HookSymbol {
            name: "GetPrivateProfileStringA",
            patch: hooked_get_private_profile_string_a as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_PRIVATE_PROFILE_STRING_A),
        },
        HookSymbol {
            name: "GetPrivateProfileStringW",
            patch: hooked_get_private_profile_string_w as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_PRIVATE_PROFILE_STRING_W),
        },
        HookSymbol {
            name: "GetPrivateProfileSectionW",
            patch: hooked_get_private_profile_section_w as *const (),
            original: ptr::addr_of_mut!(NEXT_GET_PRIVATE_PROFILE_SECTION_W),
        },
    ]
}

unsafe fn shlwapi_symbols() -> [HookSymbol; 2] {
    [
        HookSymbol {
            name: "PathFileExistsA",
            patch: hooked_path_file_exists_a as *const (),
            original: ptr::addr_of_mut!(NEXT_PATH_FILE_EXISTS_A),
        },
        HookSymbol {
            name: "PathFileExistsW",
            patch: hooked_path_file_exists_w as *const (),
            original: ptr::addr_of_mut!(NEXT_PATH_FILE_EXISTS_W),
        },
    ]
}

fn transform_path(path: &str) -> Option<String> {
    let Ok(callbacks) = CALLBACKS.lock() else {
        return None;
    };
    callbacks.iter().find_map(|callback| callback(path))
}

unsafe fn transform_path_a(path: *const c_char) -> Option<String> {
    if path.is_null() {
        return None;
    }
    let path = CStr::from_ptr(path).to_string_lossy();
    transform_path(&path)
}

unsafe fn transform_path_w(path: *const u16) -> Option<String> {
    winapi::wide_to_string(path).and_then(|path| transform_path(&path))
}

unsafe extern "system" fn hooked_create_file_a(
    path: *const c_char,
    access: u32,
    share: u32,
    security: *const c_void,
    creation: u32,
    flags: u32,
    template: usize,
) -> usize {
    let Some(next) = cast_next::<CreateFileAFn>(NEXT_CREATE_FILE_A) else {
        return INVALID_HANDLE_VALUE;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(
            path.as_ptr(),
            access,
            share,
            security,
            creation,
            flags,
            template,
        );
    }
    next(path, access, share, security, creation, flags, template)
}

unsafe extern "system" fn hooked_create_file_w(
    path: *const u16,
    access: u32,
    share: u32,
    security: *const c_void,
    creation: u32,
    flags: u32,
    template: usize,
) -> usize {
    let Some(next) = cast_next::<CreateFileWFn>(NEXT_CREATE_FILE_W) else {
        return INVALID_HANDLE_VALUE;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(
            path.as_ptr(),
            access,
            share,
            security,
            creation,
            flags,
            template,
        );
    }
    next(path, access, share, security, creation, flags, template)
}

unsafe extern "system" fn hooked_get_file_attributes_a(path: *const c_char) -> u32 {
    let Some(next) = cast_next::<GetFileAttributesAFn>(NEXT_GET_FILE_ATTRIBUTES_A) else {
        return INVALID_FILE_ATTRIBUTES;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_get_file_attributes_w(path: *const u16) -> u32 {
    let Some(next) = cast_next::<GetFileAttributesWFn>(NEXT_GET_FILE_ATTRIBUTES_W) else {
        return INVALID_FILE_ATTRIBUTES;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_get_file_attributes_ex_a(
    path: *const c_char,
    level: u32,
    data: *mut c_void,
) -> i32 {
    let Some(next) = cast_next::<GetFileAttributesExAFn>(NEXT_GET_FILE_ATTRIBUTES_EX_A) else {
        return 0;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(path.as_ptr(), level, data);
    }
    next(path, level, data)
}

unsafe extern "system" fn hooked_get_file_attributes_ex_w(
    path: *const u16,
    level: u32,
    data: *mut c_void,
) -> i32 {
    let Some(next) = cast_next::<GetFileAttributesExWFn>(NEXT_GET_FILE_ATTRIBUTES_EX_W) else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(path.as_ptr(), level, data);
    }
    next(path, level, data)
}

unsafe extern "system" fn hooked_find_first_file_a(
    path: *const c_char,
    data: *mut c_void,
) -> usize {
    let Some(next) = cast_next::<FindFirstFileAFn>(NEXT_FIND_FIRST_FILE_A) else {
        return INVALID_HANDLE_VALUE;
    };
    let orig = winapi::cstr_to_string(path);
    let virtual_match = orig.as_deref().and_then(vfs::option_root_virtual_matches);
    if let Some((packs, true)) = virtual_match {
        return start_synthetic_find_a(packs, data);
    }

    let handle = if let Some(transformed) = orig.as_deref().and_then(transform_path) {
        let path = winapi::to_cstring_lossy(&transformed);
        next(path.as_ptr(), data)
    } else {
        next(path, data)
    };

    if let Some((packs, false)) = virtual_match {
        return attach_virtual_find_a(handle, packs, data);
    }
    handle
}

unsafe extern "system" fn hooked_find_first_file_w(path: *const u16, data: *mut c_void) -> usize {
    let Some(next) = cast_next::<FindFirstFileWFn>(NEXT_FIND_FIRST_FILE_W) else {
        return INVALID_HANDLE_VALUE;
    };
    let orig = winapi::wide_to_string(path);
    let virtual_match = orig.as_deref().and_then(vfs::option_root_virtual_matches);
    if let Some((packs, true)) = virtual_match {
        return start_synthetic_find_w(packs, data);
    }

    let handle = if let Some(transformed) = orig.as_deref().and_then(transform_path) {
        let path = winapi::string_to_wide(&transformed);
        next(path.as_ptr(), data)
    } else {
        next(path, data)
    };

    if let Some((packs, false)) = virtual_match {
        return attach_virtual_find_w(handle, packs, data);
    }
    handle
}

unsafe extern "system" fn hooked_find_first_file_ex_a(
    path: *const c_char,
    info_level: u32,
    found: *mut c_void,
    search_op: u32,
    filter: *mut c_void,
    flags: u32,
) -> usize {
    let Some(next) = cast_next::<FindFirstFileExAFn>(NEXT_FIND_FIRST_FILE_EX_A) else {
        return INVALID_HANDLE_VALUE;
    };
    let orig = winapi::cstr_to_string(path);
    let virtual_match = orig.as_deref().and_then(vfs::option_root_virtual_matches);
    if let Some((packs, true)) = virtual_match {
        return start_synthetic_find_a(packs, found);
    }

    let handle = if let Some(transformed) = orig.as_deref().and_then(transform_path) {
        let path = winapi::to_cstring_lossy(&transformed);
        next(path.as_ptr(), info_level, found, search_op, filter, flags)
    } else {
        next(path, info_level, found, search_op, filter, flags)
    };

    if let Some((packs, false)) = virtual_match {
        return attach_virtual_find_a(handle, packs, found);
    }
    handle
}

unsafe extern "system" fn hooked_find_first_file_ex_w(
    path: *const u16,
    info_level: u32,
    found: *mut c_void,
    search_op: u32,
    filter: *mut c_void,
    flags: u32,
) -> usize {
    let Some(next) = cast_next::<FindFirstFileExWFn>(NEXT_FIND_FIRST_FILE_EX_W) else {
        return INVALID_HANDLE_VALUE;
    };
    let orig = winapi::wide_to_string(path);
    let virtual_match = orig.as_deref().and_then(vfs::option_root_virtual_matches);
    if let Some((packs, true)) = virtual_match {
        return start_synthetic_find_w(packs, found);
    }

    let handle = if let Some(transformed) = orig.as_deref().and_then(transform_path) {
        let path = winapi::string_to_wide(&transformed);
        next(path.as_ptr(), info_level, found, search_op, filter, flags)
    } else {
        next(path, info_level, found, search_op, filter, flags)
    };

    if let Some((packs, false)) = virtual_match {
        return attach_virtual_find_w(handle, packs, found);
    }
    handle
}

unsafe extern "system" fn hooked_find_next_file_a(handle: usize, data: *mut c_void) -> i32 {
    let Some(next) = cast_next::<FindNextFileAFn>(NEXT_FIND_NEXT_FILE_A) else {
        return 0;
    };
    if !vfs::has_virtual_option_packs() {
        return next(handle, data);
    }

    if let Some(is_synthetic) = lookup_virtual_find_synthetic(handle) {
        if is_synthetic {
            return yield_virtual_find_a(handle, data);
        }
        let result = next(handle, data);
        if result != 0 {
            if let Some(real_name) = read_find_name_a(data) {
                remove_pending_virtual(handle, &real_name);
            }
            return result;
        }
        return yield_virtual_find_a(handle, data);
    }
    next(handle, data)
}

unsafe extern "system" fn hooked_find_next_file_w(handle: usize, data: *mut c_void) -> i32 {
    let Some(next) = cast_next::<FindNextFileWFn>(NEXT_FIND_NEXT_FILE_W) else {
        return 0;
    };
    if !vfs::has_virtual_option_packs() {
        return next(handle, data);
    }

    if let Some(is_synthetic) = lookup_virtual_find_synthetic(handle) {
        if is_synthetic {
            return yield_virtual_find_w(handle, data);
        }
        let result = next(handle, data);
        if result != 0 {
            if let Some(real_name) = read_find_name_w(data) {
                remove_pending_virtual(handle, &real_name);
            }
            return result;
        }
        return yield_virtual_find_w(handle, data);
    }
    next(handle, data)
}

unsafe extern "system" fn hooked_find_close(handle: usize) -> i32 {
    if vfs::has_virtual_option_packs() {
        let is_synthetic = VIRTUAL_FIND_STATES
            .lock()
            .ok()
            .and_then(|mut states| states.remove(&handle))
            .is_some_and(|state| state.is_synthetic);
        if is_synthetic {
            return 1;
        }
    }
    let Some(next) = cast_next::<FindCloseFn>(NEXT_FIND_CLOSE) else {
        return 0;
    };
    next(handle)
}

fn allocate_synthetic_find_handle() -> usize {
    // 落在 Windows 顶端 64KB 保留保护区且为奇数，不会与真实堆句柄或 INVALID_HANDLE_VALUE 冲突
    let seq = SYNTHETIC_FIND_SEQ.fetch_add(1, Ordering::Relaxed) % 0x7FFF;
    0xFFFF_0001usize | (seq << 1)
}

unsafe fn start_synthetic_find_a(packs: Vec<String>, data: *mut c_void) -> usize {
    let mut pending: VecDeque<String> = packs.into();
    let Some(first) = pending.pop_front() else {
        return INVALID_HANDLE_VALUE;
    };
    write_virtual_dir_data_a(data, &first);
    let handle = allocate_synthetic_find_handle();
    if let Ok(mut states) = VIRTUAL_FIND_STATES.lock() {
        states.insert(
            handle,
            VirtualFindState {
                is_synthetic: true,
                pending,
            },
        );
    }
    SetLastError(0);
    handle
}

unsafe fn start_synthetic_find_w(packs: Vec<String>, data: *mut c_void) -> usize {
    let mut pending: VecDeque<String> = packs.into();
    let Some(first) = pending.pop_front() else {
        return INVALID_HANDLE_VALUE;
    };
    write_virtual_dir_data_w(data, &first);
    let handle = allocate_synthetic_find_handle();
    if let Ok(mut states) = VIRTUAL_FIND_STATES.lock() {
        states.insert(
            handle,
            VirtualFindState {
                is_synthetic: true,
                pending,
            },
        );
    }
    SetLastError(0);
    handle
}

unsafe fn attach_virtual_find_a(handle: usize, packs: Vec<String>, data: *mut c_void) -> usize {
    if handle == INVALID_HANDLE_VALUE {
        return start_synthetic_find_a(packs, data);
    }
    let mut pending: VecDeque<String> = packs.into();
    if let Some(real_name) = read_find_name_a(data) {
        pending.retain(|item| !item.eq_ignore_ascii_case(&real_name));
    }
    if !pending.is_empty() {
        if let Ok(mut states) = VIRTUAL_FIND_STATES.lock() {
            states.insert(
                handle,
                VirtualFindState {
                    is_synthetic: false,
                    pending,
                },
            );
        }
    }
    handle
}

unsafe fn attach_virtual_find_w(handle: usize, packs: Vec<String>, data: *mut c_void) -> usize {
    if handle == INVALID_HANDLE_VALUE {
        return start_synthetic_find_w(packs, data);
    }
    let mut pending: VecDeque<String> = packs.into();
    if let Some(real_name) = read_find_name_w(data) {
        pending.retain(|item| !item.eq_ignore_ascii_case(&real_name));
    }
    if !pending.is_empty() {
        if let Ok(mut states) = VIRTUAL_FIND_STATES.lock() {
            states.insert(
                handle,
                VirtualFindState {
                    is_synthetic: false,
                    pending,
                },
            );
        }
    }
    handle
}

fn lookup_virtual_find_synthetic(handle: usize) -> Option<bool> {
    VIRTUAL_FIND_STATES
        .lock()
        .ok()?
        .get(&handle)
        .map(|state| state.is_synthetic)
}

fn remove_pending_virtual(handle: usize, real_name: &str) {
    if let Ok(mut states) = VIRTUAL_FIND_STATES.lock() {
        if let Some(state) = states.get_mut(&handle) {
            state
                .pending
                .retain(|item| !item.eq_ignore_ascii_case(real_name));
        }
    }
}

fn pop_pending_virtual(handle: usize) -> Option<String> {
    VIRTUAL_FIND_STATES
        .lock()
        .ok()?
        .get_mut(&handle)?
        .pending
        .pop_front()
}

unsafe fn yield_virtual_find_a(handle: usize, data: *mut c_void) -> i32 {
    if let Some(name) = pop_pending_virtual(handle) {
        write_virtual_dir_data_a(data, &name);
        SetLastError(0);
        return 1;
    }
    SetLastError(ERROR_NO_MORE_FILES);
    0
}

unsafe fn yield_virtual_find_w(handle: usize, data: *mut c_void) -> i32 {
    if let Some(name) = pop_pending_virtual(handle) {
        write_virtual_dir_data_w(data, &name);
        SetLastError(0);
        return 1;
    }
    SetLastError(ERROR_NO_MORE_FILES);
    0
}

unsafe fn write_virtual_dir_data_a(data: *mut c_void, name: &str) {
    if data.is_null() {
        return;
    }
    let out = data.cast::<WIN32_FIND_DATAA>();
    ptr::write_bytes(out, 0, 1);
    let record = &mut *out;
    record.dwFileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    record.ftCreationTime = VIRTUAL_DIR_FILETIME;
    record.ftLastAccessTime = VIRTUAL_DIR_FILETIME;
    record.ftLastWriteTime = VIRTUAL_DIR_FILETIME;

    let bytes = name.as_bytes();
    let max_len = record.cFileName.len().saturating_sub(1);
    let copy_len = bytes.len().min(max_len);
    for (dst, src) in record.cFileName[..copy_len]
        .iter_mut()
        .zip(&bytes[..copy_len])
    {
        *dst = *src as i8;
    }
    record.cFileName[copy_len] = 0;

    if bytes.len() <= 12 {
        for (dst, src) in record.cAlternateFileName[..bytes.len()]
            .iter_mut()
            .zip(bytes)
        {
            *dst = *src as i8;
        }
        record.cAlternateFileName[bytes.len()] = 0;
    }
}

unsafe fn write_virtual_dir_data_w(data: *mut c_void, name: &str) {
    if data.is_null() {
        return;
    }
    let out = data.cast::<WIN32_FIND_DATAW>();
    ptr::write_bytes(out, 0, 1);
    let record = &mut *out;
    record.dwFileAttributes = FILE_ATTRIBUTE_DIRECTORY;
    record.ftCreationTime = VIRTUAL_DIR_FILETIME;
    record.ftLastAccessTime = VIRTUAL_DIR_FILETIME;
    record.ftLastWriteTime = VIRTUAL_DIR_FILETIME;

    let wide: Vec<u16> = name.encode_utf16().collect();
    let max_len = record.cFileName.len().saturating_sub(1);
    let copy_len = wide.len().min(max_len);
    record.cFileName[..copy_len].copy_from_slice(&wide[..copy_len]);
    record.cFileName[copy_len] = 0;

    if wide.len() <= 12 {
        record.cAlternateFileName[..wide.len()].copy_from_slice(&wide);
        record.cAlternateFileName[wide.len()] = 0;
    }
}

unsafe fn read_find_name_a(data: *const c_void) -> Option<String> {
    if data.is_null() {
        return None;
    }
    let record = &*data.cast::<WIN32_FIND_DATAA>();
    winapi::cstr_to_string(record.cFileName.as_ptr().cast())
}

unsafe fn read_find_name_w(data: *const c_void) -> Option<String> {
    if data.is_null() {
        return None;
    }
    let record = &*data.cast::<WIN32_FIND_DATAW>();
    winapi::wide_to_string(record.cFileName.as_ptr())
}

unsafe extern "system" fn hooked_path_file_exists_a(path: *const c_char) -> i32 {
    let Some(next) = cast_next::<PathFileExistsAFn>(NEXT_PATH_FILE_EXISTS_A) else {
        return 0;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_path_file_exists_w(path: *const u16) -> i32 {
    let Some(next) = cast_next::<PathFileExistsWFn>(NEXT_PATH_FILE_EXISTS_W) else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_create_directory_a(
    path: *const c_char,
    security: *const c_void,
) -> i32 {
    let Some(next) = cast_next::<CreateDirectoryAFn>(NEXT_CREATE_DIRECTORY_A) else {
        return 0;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(path.as_ptr(), security);
    }
    next(path, security)
}

unsafe extern "system" fn hooked_create_directory_w(
    path: *const u16,
    security: *const c_void,
) -> i32 {
    let Some(next) = cast_next::<CreateDirectoryWFn>(NEXT_CREATE_DIRECTORY_W) else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(path.as_ptr(), security);
    }
    next(path, security)
}

unsafe extern "system" fn hooked_create_directory_ex_a(
    template: *const c_char,
    path: *const c_char,
    security: *const c_void,
) -> i32 {
    let Some(next) = cast_next::<CreateDirectoryExAFn>(NEXT_CREATE_DIRECTORY_EX_A) else {
        return 0;
    };
    let template_value = transform_path_a(template).map(|value| winapi::to_cstring_lossy(&value));
    let path_value = transform_path_a(path).map(|value| winapi::to_cstring_lossy(&value));
    next(
        template_value
            .as_ref()
            .map_or(template, |value| value.as_ptr()),
        path_value.as_ref().map_or(path, |value| value.as_ptr()),
        security,
    )
}

unsafe extern "system" fn hooked_create_directory_ex_w(
    template: *const u16,
    path: *const u16,
    security: *const c_void,
) -> i32 {
    let Some(next) = cast_next::<CreateDirectoryExWFn>(NEXT_CREATE_DIRECTORY_EX_W) else {
        return 0;
    };
    let template_value = transform_path_w(template).map(|value| winapi::string_to_wide(&value));
    let path_value = transform_path_w(path).map(|value| winapi::string_to_wide(&value));
    next(
        template_value
            .as_ref()
            .map_or(template, |value| value.as_ptr()),
        path_value.as_ref().map_or(path, |value| value.as_ptr()),
        security,
    )
}

unsafe extern "system" fn hooked_remove_directory_a(path: *const c_char) -> i32 {
    call_single_path_a(NEXT_REMOVE_DIRECTORY_A, path)
}

unsafe extern "system" fn hooked_remove_directory_w(path: *const u16) -> i32 {
    call_single_path_w(NEXT_REMOVE_DIRECTORY_W, path)
}

unsafe extern "system" fn hooked_move_file_a(
    source: *const c_char,
    destination: *const c_char,
) -> i32 {
    call_two_paths_a(NEXT_MOVE_FILE_A, source, destination)
}

unsafe extern "system" fn hooked_move_file_w(source: *const u16, destination: *const u16) -> i32 {
    call_two_paths_w(NEXT_MOVE_FILE_W, source, destination)
}

unsafe extern "system" fn hooked_copy_file_a(
    source: *const c_char,
    destination: *const c_char,
    fail_if_exists: i32,
) -> i32 {
    let Some(next) = cast_next::<CopyFileAFn>(NEXT_COPY_FILE_A) else {
        return 0;
    };
    let source_value = transform_path_a(source).map(|value| winapi::to_cstring_lossy(&value));
    let destination_value =
        transform_path_a(destination).map(|value| winapi::to_cstring_lossy(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
        fail_if_exists,
    )
}

unsafe extern "system" fn hooked_copy_file_w(
    source: *const u16,
    destination: *const u16,
    fail_if_exists: i32,
) -> i32 {
    let Some(next) = cast_next::<CopyFileWFn>(NEXT_COPY_FILE_W) else {
        return 0;
    };
    let source_value = transform_path_w(source).map(|value| winapi::string_to_wide(&value));
    let destination_value =
        transform_path_w(destination).map(|value| winapi::string_to_wide(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
        fail_if_exists,
    )
}

unsafe extern "system" fn hooked_move_file_ex_a(
    source: *const c_char,
    destination: *const c_char,
    flags: u32,
) -> i32 {
    let Some(next) = cast_next::<MoveFileExAFn>(NEXT_MOVE_FILE_EX_A) else {
        return 0;
    };
    let source_value = transform_path_a(source).map(|value| winapi::to_cstring_lossy(&value));
    let destination_value =
        transform_path_a(destination).map(|value| winapi::to_cstring_lossy(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
        flags,
    )
}

unsafe extern "system" fn hooked_move_file_ex_w(
    source: *const u16,
    destination: *const u16,
    flags: u32,
) -> i32 {
    let Some(next) = cast_next::<MoveFileExWFn>(NEXT_MOVE_FILE_EX_W) else {
        return 0;
    };
    let source_value = transform_path_w(source).map(|value| winapi::string_to_wide(&value));
    let destination_value =
        transform_path_w(destination).map(|value| winapi::string_to_wide(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
        flags,
    )
}

unsafe extern "system" fn hooked_copy_file_ex_a(
    source: *const c_char,
    destination: *const c_char,
    progress: *const c_void,
    data: *mut c_void,
    cancel: *mut i32,
    flags: u32,
) -> i32 {
    let Some(next) = cast_next::<CopyFileExAFn>(NEXT_COPY_FILE_EX_A) else {
        return 0;
    };
    let source_value = transform_path_a(source).map(|value| winapi::to_cstring_lossy(&value));
    let destination_value =
        transform_path_a(destination).map(|value| winapi::to_cstring_lossy(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
        progress,
        data,
        cancel,
        flags,
    )
}

unsafe extern "system" fn hooked_copy_file_ex_w(
    source: *const u16,
    destination: *const u16,
    progress: *const c_void,
    data: *mut c_void,
    cancel: *mut i32,
    flags: u32,
) -> i32 {
    let Some(next) = cast_next::<CopyFileExWFn>(NEXT_COPY_FILE_EX_W) else {
        return 0;
    };
    let source_value = transform_path_w(source).map(|value| winapi::string_to_wide(&value));
    let destination_value =
        transform_path_w(destination).map(|value| winapi::string_to_wide(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
        progress,
        data,
        cancel,
        flags,
    )
}

unsafe extern "system" fn hooked_replace_file_a(
    replaced: *const c_char,
    replacement: *const c_char,
    backup: *const c_char,
    flags: u32,
    exclude: *mut c_void,
    reserved: *mut c_void,
) -> i32 {
    let Some(next) = cast_next::<ReplaceFileAFn>(NEXT_REPLACE_FILE_A) else {
        return 0;
    };
    let replaced_value = transform_path_a(replaced).map(|value| winapi::to_cstring_lossy(&value));
    let replacement_value =
        transform_path_a(replacement).map(|value| winapi::to_cstring_lossy(&value));
    let backup_value = transform_path_a(backup).map(|value| winapi::to_cstring_lossy(&value));
    next(
        replaced_value
            .as_ref()
            .map_or(replaced, |value| value.as_ptr()),
        replacement_value
            .as_ref()
            .map_or(replacement, |value| value.as_ptr()),
        backup_value.as_ref().map_or(backup, |value| value.as_ptr()),
        flags,
        exclude,
        reserved,
    )
}

unsafe extern "system" fn hooked_replace_file_w(
    replaced: *const u16,
    replacement: *const u16,
    backup: *const u16,
    flags: u32,
    exclude: *mut c_void,
    reserved: *mut c_void,
) -> i32 {
    let Some(next) = cast_next::<ReplaceFileWFn>(NEXT_REPLACE_FILE_W) else {
        return 0;
    };
    let replaced_value = transform_path_w(replaced).map(|value| winapi::string_to_wide(&value));
    let replacement_value =
        transform_path_w(replacement).map(|value| winapi::string_to_wide(&value));
    let backup_value = transform_path_w(backup).map(|value| winapi::string_to_wide(&value));
    next(
        replaced_value
            .as_ref()
            .map_or(replaced, |value| value.as_ptr()),
        replacement_value
            .as_ref()
            .map_or(replacement, |value| value.as_ptr()),
        backup_value.as_ref().map_or(backup, |value| value.as_ptr()),
        flags,
        exclude,
        reserved,
    )
}

unsafe fn call_single_path_a(next: *const (), path: *const c_char) -> i32 {
    let Some(next) = cast_next::<SinglePathAFn>(next) else {
        return 0;
    };
    let value = transform_path_a(path).map(|value| winapi::to_cstring_lossy(&value));
    next(value.as_ref().map_or(path, |value| value.as_ptr()))
}

unsafe fn call_single_path_w(next: *const (), path: *const u16) -> i32 {
    let Some(next) = cast_next::<SinglePathWFn>(next) else {
        return 0;
    };
    let value = transform_path_w(path).map(|value| winapi::string_to_wide(&value));
    next(value.as_ref().map_or(path, |value| value.as_ptr()))
}

unsafe fn call_two_paths_a(
    next: *const (),
    source: *const c_char,
    destination: *const c_char,
) -> i32 {
    let Some(next) = cast_next::<TwoPathAFn>(next) else {
        return 0;
    };
    let source_value = transform_path_a(source).map(|value| winapi::to_cstring_lossy(&value));
    let destination_value =
        transform_path_a(destination).map(|value| winapi::to_cstring_lossy(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
    )
}

unsafe fn call_two_paths_w(next: *const (), source: *const u16, destination: *const u16) -> i32 {
    let Some(next) = cast_next::<TwoPathWFn>(next) else {
        return 0;
    };
    let source_value = transform_path_w(source).map(|value| winapi::string_to_wide(&value));
    let destination_value =
        transform_path_w(destination).map(|value| winapi::string_to_wide(&value));
    next(
        source_value.as_ref().map_or(source, |value| value.as_ptr()),
        destination_value
            .as_ref()
            .map_or(destination, |value| value.as_ptr()),
    )
}

unsafe extern "system" fn hooked_get_drive_type_a(path: *const c_char) -> u32 {
    let Some(next) = cast_next::<GetDriveTypeAFn>(NEXT_GET_DRIVE_TYPE_A) else {
        return 0;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_get_drive_type_w(path: *const u16) -> u32 {
    let Some(next) = cast_next::<GetDriveTypeWFn>(NEXT_GET_DRIVE_TYPE_W) else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_delete_file_a(path: *const c_char) -> i32 {
    let Some(next) = cast_next::<DeleteFileAFn>(NEXT_DELETE_FILE_A) else {
        return 0;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_delete_file_w(path: *const u16) -> i32 {
    let Some(next) = cast_next::<DeleteFileWFn>(NEXT_DELETE_FILE_W) else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(path.as_ptr());
    }
    next(path)
}

unsafe extern "system" fn hooked_get_private_profile_string_a(
    app: *const c_char,
    key: *const c_char,
    default: *const c_char,
    out: *mut c_char,
    size: u32,
    path: *const c_char,
) -> u32 {
    let Some(next) = cast_next::<GetPrivateProfileStringAFn>(NEXT_GET_PRIVATE_PROFILE_STRING_A)
    else {
        return 0;
    };
    if let Some(transformed) = transform_path_a(path) {
        let path = winapi::to_cstring_lossy(&transformed);
        return next(app, key, default, out, size, path.as_ptr());
    }
    next(app, key, default, out, size, path)
}

unsafe extern "system" fn hooked_get_private_profile_string_w(
    app: *const u16,
    key: *const u16,
    default: *const u16,
    out: *mut u16,
    size: u32,
    path: *const u16,
) -> u32 {
    let Some(next) = cast_next::<GetPrivateProfileStringWFn>(NEXT_GET_PRIVATE_PROFILE_STRING_W)
    else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(app, key, default, out, size, path.as_ptr());
    }
    next(app, key, default, out, size, path)
}

unsafe extern "system" fn hooked_get_private_profile_section_w(
    app: *const u16,
    out: *mut u16,
    size: u32,
    path: *const u16,
) -> u32 {
    let Some(next) = cast_next::<GetPrivateProfileSectionWFn>(NEXT_GET_PRIVATE_PROFILE_SECTION_W)
    else {
        return 0;
    };
    if let Some(transformed) = transform_path_w(path) {
        let path = winapi::string_to_wide(&transformed);
        return next(app, out, size, path.as_ptr());
    }
    next(app, out, size, path)
}

unsafe fn cast_next<T>(next: *const ()) -> Option<T> {
    (!next.is_null()).then(|| std::mem::transmute_copy(&next))
}
