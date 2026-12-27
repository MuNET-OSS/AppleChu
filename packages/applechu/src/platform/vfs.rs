use std::ffi::{c_char, c_void, CString};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

use once_cell::sync::OnceCell;

use applechu_config::{resolve_option_dir, OptionDirResolution};

use crate::config::{Config, ConfigDiagnostic};
use crate::iohook::proc_addr;
use crate::platform::reg_hook::{self, RegValue, HKEY_LOCAL_MACHINE};
use crate::platform::{path_hook, winapi};
use crate::util::api::Api;

static CONFIG: OnceCell<VfsConfig> = OnceCell::new();
static OPTION_API_LOGGED: AtomicBool = AtomicBool::new(false);
static OPTION_PATH_LOGGED: AtomicBool = AtomicBool::new(false);
static HAS_VIRTUAL_OPTION_PACKS: AtomicBool = AtomicBool::new(false);
static VIRTUAL_OPTION_PACKS: Mutex<Vec<VirtualOptionPack>> = Mutex::new(Vec::new());

const VFS_NTHOME: &str = "c:\\documents and settings\\appuser";
const VFS_W10HOME: &str = "c:\\users\\appuser";
const VFS_OPTION: &str = "c:\\mount\\option";
const VFS_APM: &str = "c:\\mount\\apm";
const VFS_TMP_ICF: &str = "e:\\tmpicf.icf";
const MOUNT_OPTION_PACK_SERVICE: &str = "applechu.vfs.mount_option_pack";

#[derive(Clone)]
struct VirtualOptionPack {
    // 保留原始大小写供 FindFirstFile / FindNextFile 回填给游戏
    name: String,
    name_lower: String,
    real_dir: String,
}

#[derive(Clone)]
struct VfsConfig {
    amfs: String,
    option: String,
    option_lower_no_slash: String,
    appdata: String,
    nthome: String,
    allow_amfs_downloads: bool,
}

pub fn init(api: &Api, config: &Config) {
    let amfs = winapi::fixup_path(&winapi::absolutize(
        config.base_dir(),
        config.advanced.effective_amfs(),
    ));
    let appdata = winapi::fixup_path(&winapi::absolutize(
        config.base_dir(),
        config.advanced.effective_appdata(),
    ));
    let option = match resolve_option_dir(config.base_dir(), config.advanced.option.as_deref()) {
        OptionDirResolution::Configured { resolved, .. }
        | OptionDirResolution::AutoDetected { resolved, .. }
        | OptionDirResolution::AutoFallback { resolved, .. } => winapi::fixup_path(&resolved),
        conflict @ OptionDirResolution::Conflict { .. } => {
            let message = conflict
                .conflict_message()
                .unwrap_or_else(|| "检测到多个非空 Option 目录，禁止启动。".to_owned());
            api.log_error(&message);
            crate::util::fatal::show_config_error_and_exit(
                "AppleChu - Option 目录冲突",
                &config.config_path(),
                &[ConfigDiagnostic::error(message)],
            );
        }
    };
    let nthome = winapi::fixup_path(std::path::Path::new(&winapi::userprofile()));

    winapi::mkdir_rec(&amfs);
    winapi::mkdir_rec(&appdata);
    winapi::mkdir_rec(&format!("{nthome}temp"));

    let option_lower_no_slash = winapi::normalize_path(&option)
        .trim_end_matches('\\')
        .to_owned();

    let _ = CONFIG.set(VfsConfig {
        amfs,
        option,
        option_lower_no_slash,
        appdata,
        nthome,
        allow_amfs_downloads: config.advanced.platform.allow_amfs_downloads,
    });
    path_hook::push(vfs_path_transform);
    push_registry_key();

    proc_addr::push_get_proc_override("amdaemon_api.dll", option_proc_override);
    // 暴露虚拟 option 包挂载服务，让外部 mod 不触碰磁盘 option 目录即可注册自定义资源包
    api.register_service(
        MOUNT_OPTION_PACK_SERVICE,
        service_mount_option_pack as *const () as *mut c_void,
    );

    if let Some(config) = CONFIG.get() {
        api.log_info(&format!(
            "Virtual file system ready: option={}",
            config.option
        ));
    }
}

fn option_proc_override(_module: usize, name: &str) -> Option<*const ()> {
    match name {
        "System_getAppRootPath" => Some(hooked_get_app_root_path as *const ()),
        "AppImage_getOptionMountRootPath" => Some(hooked_get_option_mount_root_path as *const ()),
        _ => None,
    }
}

unsafe extern "system" fn hooked_get_app_root_path() -> *mut u16 {
    let Some(config) = CONFIG.get() else {
        return std::ptr::null_mut();
    };
    owned_wide_path(&format!("{}SDHD\\", config.appdata))
}

unsafe extern "system" fn hooked_get_option_mount_root_path() -> *mut u16 {
    CONFIG.get().map_or(std::ptr::null_mut(), |config| {
        if !OPTION_API_LOGGED.swap(true, Ordering::AcqRel) {
            log_info(&format!("Option mount requested: {}", config.option));
        }
        owned_wide_path(&config.option)
    })
}

fn owned_wide_path(path: &str) -> *mut u16 {
    // amdaemon_api 要求返回可写路径指针，因此让每次响应存活到进程结束，
    // 避免把 Rust 临时缓冲区交给原生代码
    Box::leak(
        path.encode_utf16()
            .chain(std::iter::once(0))
            .collect::<Vec<_>>()
            .into_boxed_slice(),
    )
    .as_mut_ptr()
}

pub fn resolve_path(path: &str) -> Option<PathBuf> {
    let config = CONFIG.get()?;
    let normalized = winapi::normalize_path(path);

    if normalized == VFS_TMP_ICF && !config.allow_amfs_downloads {
        return Some(PathBuf::from(&config.appdata).join("tmpIcf.icf"));
    }
    if let Some(tail) = strip_drive(&normalized, 'e') {
        return Some(join_root(&config.amfs, tail));
    }
    if let Some(tail) = strip_drive(&normalized, 'y') {
        return Some(join_root(&config.appdata, tail));
    }
    if let Some(tail) = strip_prefix_dir(&normalized, VFS_NTHOME) {
        return Some(join_root(&config.nthome, tail));
    }
    if let Some(tail) = strip_prefix_dir(&normalized, VFS_W10HOME) {
        return Some(join_root(&config.nthome, tail));
    }
    if let Some(tail) = strip_prefix_dir(&normalized, VFS_OPTION) {
        if let Some(virtual_path) = resolve_virtual_option_tail(tail) {
            return Some(virtual_path);
        }
        return Some(join_root(&config.option, tail));
    }
    if let Some(tail) = strip_prefix_dir(&normalized, VFS_APM) {
        if let Some(virtual_path) = resolve_virtual_option_tail(tail) {
            return Some(virtual_path);
        }
        return Some(join_root(&config.option, tail));
    }
    // 游戏通过 AppImage_getOptionMountRootPath 拿到真实 option 路径后再拼接包名时，
    // 同样把命中的虚拟包重定向到 mod 内部目录
    if HAS_VIRTUAL_OPTION_PACKS.load(Ordering::Acquire) {
        if let Some(tail) = strip_prefix_dir(&normalized, &config.option_lower_no_slash) {
            if let Some(virtual_path) = resolve_virtual_option_tail(tail) {
                return Some(virtual_path);
            }
        }
    }
    None
}

unsafe extern "C" fn service_mount_option_pack(
    pack_name: *const c_char,
    real_dir: *const c_char,
) -> i32 {
    let Some(pack_name) = winapi::cstr_to_string(pack_name) else {
        return -1;
    };
    let Some(real_dir) = winapi::cstr_to_string(real_dir) else {
        return -1;
    };
    if register_virtual_option_pack(&pack_name, Path::new(&real_dir)) {
        0
    } else {
        -1
    }
}

pub fn register_virtual_option_pack(pack_name: &str, real_dir: &Path) -> bool {
    let trimmed = pack_name.trim();
    if !is_valid_pack_name(trimmed) {
        return false;
    }

    let name_lower = trimmed.to_ascii_lowercase();
    // 严禁覆盖游戏本体/官方基础更新包，防止虚拟包破坏核心数据
    if is_protected_option_pack(&name_lower) {
        log_warn(&format!(
            "Refused to mount protected virtual option pack: {trimmed}"
        ));
        return false;
    }

    // 磁盘 option 目录已有同名真实包时拒绝挂载，防止静默遮蔽本地已有资源包
    if let Some(config) = CONFIG.get() {
        if Path::new(&config.option).join(trimmed).exists() {
            log_warn(&format!(
                "Refused to shadow existing real option pack: {trimmed}"
            ));
            return false;
        }
    }

    let real_dir_fixed = winapi::fixup_path(real_dir);
    let Ok(mut packs) = VIRTUAL_OPTION_PACKS.lock() else {
        return false;
    };

    if let Some(existing) = packs.iter_mut().find(|pack| pack.name_lower == name_lower) {
        existing.name = trimmed.to_owned();
        existing.real_dir = real_dir_fixed.clone();
    } else {
        packs.push(VirtualOptionPack {
            name: trimmed.to_owned(),
            name_lower,
            real_dir: real_dir_fixed.clone(),
        });
    }
    HAS_VIRTUAL_OPTION_PACKS.store(true, Ordering::Release);
    drop(packs);

    log_info(&format!(
        "Virtual option pack mounted: {trimmed} -> {real_dir_fixed}"
    ));
    true
}

pub fn has_virtual_option_packs() -> bool {
    HAS_VIRTUAL_OPTION_PACKS.load(Ordering::Acquire)
}

/// 当 FindFirstFile 扫描 option 根目录时返回匹配的虚拟包列表及是否为精确包名查询
pub fn option_root_virtual_matches(path: &str) -> Option<(Vec<String>, bool)> {
    if !HAS_VIRTUAL_OPTION_PACKS.load(Ordering::Acquire) {
        return None;
    }
    let config = CONFIG.get()?;
    let normalized = winapi::normalize_path(path);
    let tail = strip_prefix_dir(&normalized, VFS_OPTION)
        .or_else(|| strip_prefix_dir(&normalized, VFS_APM))
        .or_else(|| strip_prefix_dir(&normalized, &config.option_lower_no_slash))?;
    if tail.is_empty() || tail.contains('\\') {
        return None;
    }

    let packs = VIRTUAL_OPTION_PACKS.lock().ok()?;
    let has_wildcard = tail.contains('*') || tail.contains('?');
    if has_wildcard {
        let matched: Vec<String> = packs
            .iter()
            .filter(|pack| wildcard_match(tail, &pack.name_lower))
            .map(|pack| pack.name.clone())
            .collect();
        (!matched.is_empty()).then_some((matched, false))
    } else {
        // 精确查单个虚拟包时直接合成目录项，避免真目录名（如 .pack）泄漏成 cFileName
        let matched: Vec<String> = packs
            .iter()
            .filter(|pack| pack.name_lower == tail)
            .map(|pack| pack.name.clone())
            .collect();
        (!matched.is_empty()).then_some((matched, true))
    }
}

fn resolve_virtual_option_tail(tail: &str) -> Option<PathBuf> {
    if !HAS_VIRTUAL_OPTION_PACKS.load(Ordering::Acquire) {
        return None;
    }
    let (first, rest) = split_first_component(tail);
    if first.is_empty() {
        return None;
    }
    let packs = VIRTUAL_OPTION_PACKS.lock().ok()?;
    let pack = packs.iter().find(|pack| pack.name_lower == first)?;
    if rest.is_empty() {
        Some(PathBuf::from(pack.real_dir.trim_end_matches('\\')))
    } else {
        Some(join_root(&pack.real_dir, rest))
    }
}

fn split_first_component(tail: &str) -> (&str, &str) {
    match tail.find('\\') {
        Some(idx) => (&tail[..idx], tail[idx + 1..].trim_start_matches('\\')),
        None => (tail, ""),
    }
}

fn is_protected_option_pack(name_lower: &str) -> bool {
    matches!(name_lower, "a000" | "a001")
}

fn is_valid_pack_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && !name
            .chars()
            .any(|ch| matches!(ch, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
}

fn wildcard_match(pattern: &str, text: &str) -> bool {
    if wildcard_match_bytes(pattern.as_bytes(), text.as_bytes()) {
        return true;
    }
    // Win32 FindFirstFile 中 *.* 对无后缀目录名同样成立
    if !text.contains('.') {
        if let Some(stripped) = pattern.strip_suffix(".*") {
            return wildcard_match_bytes(stripped.as_bytes(), text.as_bytes());
        }
    }
    false
}

fn wildcard_match_bytes(pattern: &[u8], text: &[u8]) -> bool {
    let (mut pi, mut ti) = (0usize, 0usize);
    let (mut star_p, mut star_t) = (None, 0usize);
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == b'?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == b'*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == b'*' {
        pi += 1;
    }
    pi == pattern.len()
}

fn strip_drive(path: &str, drive: char) -> Option<&str> {
    let bytes = path.as_bytes();
    if bytes.len() < 2 || bytes[0] != drive as u8 || bytes[1] != b':' {
        return None;
    }
    Some(path.get(3..).unwrap_or(""))
}

fn strip_prefix_dir<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    let rest = path.strip_prefix(prefix)?;
    match rest.chars().next() {
        None => Some(""),
        Some('\\') => Some(&rest[1..]),
        Some(_) => None,
    }
}

fn join_root(root: &str, tail: &str) -> PathBuf {
    let base = PathBuf::from(root);
    if tail.is_empty() {
        base
    } else {
        winapi::clean_join(&base, tail)
    }
}

fn vfs_path_transform(path: &str) -> Option<String> {
    let resolved = resolve_path(path)?.to_string_lossy().into_owned();
    let normalized = winapi::normalize_path(path);
    if (normalized == VFS_OPTION
        || normalized.starts_with(&format!("{VFS_OPTION}\\"))
        || normalized == VFS_APM
        || normalized.starts_with(&format!("{VFS_APM}\\")))
        && !OPTION_PATH_LOGGED.swap(true, Ordering::AcqRel)
    {
        log_info(&format!("Option path redirected: {path} -> {resolved}"));
    }
    Some(resolved)
}

fn log_info(message: &str) {
    if let Some(api) = crate::util::api::API.get() {
        api.log_info(message);
    }
}

fn log_warn(message: &str) {
    if let Some(api) = crate::util::api::API.get() {
        api.log_warn(message);
    }
}

pub fn root_cstring(kind: &str) -> Option<CString> {
    let config = CONFIG.get()?;
    let path = match kind {
        "amfs" => &config.amfs,
        "option" => &config.option,
        "appdata" => &config.appdata,
        _ => return None,
    };
    Some(winapi::to_cstring_lossy(path))
}

pub fn amfs_path() -> Option<String> {
    CONFIG.get().map(|config| config.amfs.clone())
}

pub fn appdata_path() -> Option<String> {
    CONFIG.get().map(|config| config.appdata.clone())
}

fn push_registry_key() {
    reg_hook::push_key(
        HKEY_LOCAL_MACHINE,
        "SYSTEM\\SEGA\\SystemProperty\\mount",
        vec![
            RegValue::string("AMFS", "E:\\"),
            RegValue::string("APPDATA", "Y:\\"),
        ],
    );
}

/// 仅在 VFS 与平台模块启用时检查未指定 Option 路径的多目录冲突。
pub fn option_conflict_diagnostic(config: &Config) -> Option<ConfigDiagnostic> {
    if !(config.advanced.vfs
        && config.advanced.platform.hook_platform
        && config.advanced.platform.hook_platform_modules)
    {
        return None;
    }
    resolve_option_dir(config.base_dir(), config.advanced.option.as_deref())
        .conflict_message()
        .map(ConfigDiagnostic::error)
}

#[cfg(test)]
mod tests;
