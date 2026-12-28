//! 平台能力封装：串口与显示器枚举、目录扫描、文件对话框、默认打开、卡号文件读写与路径规整。

use std::fs;
use std::path::{Path, PathBuf};

use applechu_config_gui::{ComPortInfo, MonitorInfo};

/// 扫描目录下可用作 ChuniIO / AimeIO 的 DLL，排除代理本体与系统运行库。
pub fn scan_local_dlls(dir: &Path) -> Vec<String> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut dlls = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        if !lower.ends_with(".dll") {
            continue;
        }
        if matches!(
            lower.as_str(),
            "winhttp.dll"
                | "winmm.dll"
                | "dbghelp.dll"
                | "aime_rw_adaptermd.dll"
                | "cg.dll"
                | "cgd3d9.dll"
                | "emotedriver.dll"
                | "thincahttpclient.dll"
                | "thincapayment.dll"
                | "thincapayment2.dll"
                | "thincatcapclient.dll"
                | "ucrtbase.dll"
        ) || lower.starts_with("d3dcompiler_")
            || lower.starts_with("msvcp")
            || lower.starts_with("msvcr")
            || lower.starts_with("vcruntime")
            || lower.starts_with("api-ms-win-")
        {
            continue;
        }
        dlls.push(name.to_owned());
    }
    dlls.sort_by_key(|name| name.to_ascii_lowercase());
    dlls
}

/// 若文件位于游戏目录内，转换为相对路径；否则保留原绝对路径。
pub fn to_relative_if_inside(base_dir: &Path, picked: &Path) -> String {
    let base = fs::canonicalize(base_dir).unwrap_or_else(|_| base_dir.to_path_buf());
    let file = fs::canonicalize(picked).unwrap_or_else(|_| picked.to_path_buf());
    if let Ok(rel) = file.strip_prefix(&base) {
        let text = rel.to_string_lossy().to_string();
        #[cfg(windows)]
        return text.replace('/', "\\");
        #[cfg(not(windows))]
        return text;
    }
    if let Ok(rel) = picked.strip_prefix(base_dir) {
        let text = rel.to_string_lossy().to_string();
        #[cfg(windows)]
        return text.replace('/', "\\");
        #[cfg(not(windows))]
        return text;
    }
    picked.to_string_lossy().to_string()
}

pub fn pick_folder(title: &str, start: Option<&Path>) -> Option<PathBuf> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut dialog = rfd::FileDialog::new().set_title(title);
        if let Some(dir) = start {
            if dir.is_dir() {
                dialog = dialog.set_directory(dir);
            }
        }
        dialog.pick_folder()
    }));
    result.ok().flatten()
}

pub fn pick_file(
    title: &str,
    start: Option<&Path>,
    filter_name: &str,
    extensions: &[&str],
) -> Option<PathBuf> {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut dialog = rfd::FileDialog::new()
            .set_title(title)
            .add_filter(filter_name, extensions);
        if let Some(dir) = start {
            if dir.is_dir() {
                dialog = dialog.set_directory(dir);
            }
        }
        dialog.pick_file()
    }));
    result.ok().flatten()
}

pub fn read_aime_card(path: &Path) -> String {
    fs::read(path)
        .ok()
        .and_then(|bytes| applechu_config::find_aime_card(&bytes).map(|card| card.text))
        .unwrap_or_default()
}

pub fn write_aime_card(path: &Path, card: &str) -> Result<(), std::io::Error> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    if let Ok(existing) = fs::read(path) {
        if let Some(updated) = applechu_config::replace_aime_card(&existing, card) {
            return fs::write(path, updated);
        }
    }
    fs::write(path, format!("{card}\r\n"))
}

/// 原子替换写入二进制 DLL；遇到占用或拒绝访问时提示用户先关闭游戏进程。
pub fn write_binary_replacing(target: &Path, bytes: &[u8]) -> Result<(), String> {
    if let Some(parent) = target.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent).map_err(|err| format!("创建目录失败：{err}"))?;
        }
    }
    let name = target
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("文件");
    let temp = target.with_extension(format!("dll.{}.tmp", std::process::id()));
    if let Err(err) = fs::write(&temp, bytes) {
        let _ = fs::remove_file(&temp);
        return Err(format_write_error(name, &err));
    }
    if let Err(err) = move_file_replacing(&temp, target) {
        let _ = fs::remove_file(&temp);
        return Err(format_write_error(name, &err));
    }
    Ok(())
}

fn format_write_error(name: &str, err: &std::io::Error) -> String {
    let raw = err.raw_os_error();
    let busy =
        err.kind() == std::io::ErrorKind::PermissionDenied || matches!(raw, Some(5 | 32 | 33));
    if busy {
        format!(
            "写入 {name} 失败：文件正被占用或无写入权限，请先关闭 chusanApp.exe 和 amdaemon.exe"
        )
    } else {
        format!("写入 {name} 失败：{err}")
    }
}

/// 移动并覆盖目标文件。Windows 使用 MoveFileExW，支持同卷移动正在运行的 exe。
pub fn move_file_replacing(src: &Path, dst: &Path) -> Result<(), std::io::Error> {
    if let Some(parent) = dst.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)?;
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        const MOVEFILE_REPLACE_EXISTING: u32 = 0x1;
        const MOVEFILE_WRITE_THROUGH: u32 = 0x8;
        const MOVEFILE_COPY_ALLOWED: u32 = 0x2;
        extern "system" {
            fn MoveFileExW(existing: *const u16, new: *const u16, flags: u32) -> i32;
        }
        let src_wide: Vec<u16> = src.as_os_str().encode_wide().chain(Some(0)).collect();
        let dst_wide: Vec<u16> = dst.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: src_wide 与 dst_wide 均以 NUL 结尾且在调用期间有效
        let ok = unsafe {
            MoveFileExW(
                src_wide.as_ptr(),
                dst_wide.as_ptr(),
                MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH | MOVEFILE_COPY_ALLOWED,
            )
        };
        if ok == 0 {
            return Err(std::io::Error::last_os_error());
        }
        Ok(())
    }
    #[cfg(not(windows))]
    {
        match fs::rename(src, dst) {
            Ok(()) => Ok(()),
            Err(_) => {
                fs::copy(src, dst)?;
                fs::remove_file(src)?;
                Ok(())
            }
        }
    }
}

#[cfg(windows)]
pub use windows_impl::*;

#[cfg(not(windows))]
pub use fallback::*;

#[cfg(not(windows))]
mod fallback {
    use super::*;

    pub fn enumerate_com_ports() -> Vec<ComPortInfo> {
        Vec::new()
    }

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        vec![MonitorInfo {
            index: 0,
            label: "0（主显示器）".to_owned(),
        }]
    }

    pub fn open_file_default(path: &Path) -> Result<(), String> {
        std::process::Command::new("xdg-open")
            .arg(path)
            .spawn()
            .map(|_| ())
            .map_err(|err| format!("打开文件失败：{err}"))
    }

    pub fn show_error_dialog(_title: &str, message: &str) {
        eprintln!("{message}");
    }

    pub fn harden_dll_search_path() {}

    pub enum HostWindowCommand {
        Undock,
        Dock(usize),
        ForceClose,
    }

    pub fn set_host_command_handler(_handler: Box<dyn Fn(HostWindowCommand) + Send + Sync>) {}

    pub fn install_window_subclass(_embed_parent: Option<usize>) -> bool {
        false
    }

    pub fn detach_to_standalone() {}

    pub fn place_undocked_window(_scale_factor: f64) {}

    pub fn prepare_for_dock() {}

    pub fn dock_window(_parent_raw: usize) -> bool {
        false
    }

    pub fn request_host_reembed() -> bool {
        false
    }
}

#[cfg(windows)]
mod windows_impl {
    use super::*;
    use std::collections::BTreeMap;
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::ptr;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::Foundation::{
        FreeLibrary, SetLastError, BOOL, HWND, LPARAM, LRESULT, RECT, TRUE, WPARAM,
    };
    use windows_sys::Win32::Graphics::Gdi::{
        EnumDisplayMonitors, GetMonitorInfoW, InvalidateRect, MonitorFromWindow, HDC, HMONITOR,
        MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, SetDefaultDllDirectories, SetDllDirectoryW,
        LOAD_LIBRARY_SEARCH_SYSTEM32,
    };
    use windows_sys::Win32::System::Registry::{
        RegCloseKey, RegEnumValueW, RegOpenKeyExW, RegQueryValueExW, HKEY, HKEY_LOCAL_MACHINE,
        KEY_READ, REG_SZ,
    };
    use windows_sys::Win32::System::Threading::GetCurrentThreadId;
    use windows_sys::Win32::UI::Shell::ShellExecuteW;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        CallWindowProcW, DefWindowProcW, EnumThreadWindows, GetClassNameW, GetClientRect,
        GetWindowLongPtrW, GetWindowRect, GetWindowTextLengthW, IsIconic, IsWindow, IsZoomed,
        MessageBoxW, PostMessageW, SetForegroundWindow, SetParent, SetWindowLongPtrW, SetWindowPos,
        ShowWindow, GWLP_WNDPROC, GWL_EXSTYLE, GWL_STYLE, MB_ICONERROR, MB_OK, STYLESTRUCT,
        SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOZORDER, SWP_SHOWWINDOW, SW_RESTORE, SW_SHOWNORMAL,
        WINDOWPOS, WM_ERASEBKGND, WM_NCACTIVATE, WM_NCCALCSIZE, WM_NCPAINT, WM_STYLECHANGING,
        WM_WINDOWPOSCHANGING, WS_BORDER, WS_CAPTION, WS_CHILD, WS_CLIPCHILDREN, WS_CLIPSIBLINGS,
        WS_DLGFRAME, WS_EX_APPWINDOW, WS_EX_CLIENTEDGE, WS_EX_DLGMODALFRAME, WS_EX_STATICEDGE,
        WS_EX_TOOLWINDOW, WS_EX_WINDOWEDGE, WS_MAXIMIZE, WS_MAXIMIZEBOX, WS_MINIMIZE,
        WS_MINIMIZEBOX, WS_OVERLAPPEDWINDOW, WS_POPUP, WS_SYSMENU, WS_THICKFRAME, WS_VISIBLE,
    };

    const MONITORINFOF_PRIMARY: u32 = 1;
    const DIGCF_PRESENT: u32 = 0x02;
    const DIGCF_DEVICEINTERFACE: u32 = 0x10;
    const DICS_FLAG_GLOBAL: u32 = 0x0000_0001;
    const DIREG_DEV: u32 = 0x0000_0001;
    const SPDRP_FRIENDLYNAME: u32 = 0x0000_000C;
    const DEVPROP_TYPE_STRING: u32 = 0x0000_0012;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;
    const ERROR_MORE_DATA: u32 = 234;
    const INVALID_HANDLE_VALUE: *mut c_void = -1isize as *mut c_void;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct SpDevInfoData {
        cb_size: u32,
        class_guid: Guid,
        dev_inst: u32,
        reserved: usize,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct DevPropKey {
        fmtid: Guid,
        pid: u32,
    }

    const GUID_DEVINTERFACE_COMPORT: Guid = Guid {
        data1: 0x86E0_D1E0,
        data2: 0x8089,
        data3: 0x11D0,
        data4: [0x9C, 0xE4, 0x08, 0x00, 0x3E, 0x30, 0x1F, 0x73],
    };

    // DEVPKEY_Device_BusReportedDeviceDesc：USB 描述符上报的设备/接口名称（优先于 FriendlyName）
    const DEVPKEY_BUS_REPORTED_DEVICE_DESC: DevPropKey = DevPropKey {
        fmtid: Guid {
            data1: 0x540B_947E,
            data2: 0x8B40,
            data3: 0x45BC,
            data4: [0xA8, 0xA2, 0x6A, 0x0B, 0x89, 0x4C, 0xBD, 0xA2],
        },
        pid: 4,
    };

    #[link(name = "setupapi")]
    extern "system" {
        fn SetupDiGetClassDevsW(
            class_guid: *const Guid,
            enumerator: *const u16,
            hwnd_parent: *mut c_void,
            flags: u32,
        ) -> *mut c_void;
        fn SetupDiEnumDeviceInfo(
            device_info_set: *mut c_void,
            member_index: u32,
            device_info_data: *mut SpDevInfoData,
        ) -> BOOL;
        fn SetupDiGetDeviceRegistryPropertyW(
            device_info_set: *mut c_void,
            device_info_data: *const SpDevInfoData,
            property: u32,
            property_reg_data_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: u32,
            required_size: *mut u32,
        ) -> BOOL;
        fn SetupDiGetDevicePropertyW(
            device_info_set: *mut c_void,
            device_info_data: *const SpDevInfoData,
            property_key: *const DevPropKey,
            property_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: u32,
            required_size: *mut u32,
            flags: u32,
        ) -> BOOL;
        fn SetupDiOpenDevRegKey(
            device_info_set: *mut c_void,
            device_info_data: *const SpDevInfoData,
            scope: u32,
            hw_profile: u32,
            key_type: u32,
            sam_desired: u32,
        ) -> HKEY;
        fn SetupDiDestroyDeviceInfoList(device_info_set: *mut c_void) -> BOOL;
        fn GetLastError() -> u32;
    }

    pub fn enumerate_com_ports() -> Vec<ComPortInfo> {
        let mut by_port: BTreeMap<u32, Option<String>> = BTreeMap::new();
        enumerate_com_ports_setupapi(&mut by_port);
        enumerate_com_ports_registry(&mut by_port);
        by_port
            .into_iter()
            .map(|(port, name)| ComPortInfo { port, name })
            .collect()
    }

    fn parse_com_port_number(raw: &str) -> Option<u32> {
        let trimmed = raw.trim_end_matches('\0').trim();
        let num_str = trimmed
            .strip_prefix("COM")
            .or_else(|| trimmed.strip_prefix("com"))?;
        let port = num_str.parse::<u32>().ok()?;
        (1..=255).contains(&port).then_some(port)
    }

    fn utf16_bytes_to_string(bytes: &[u8]) -> String {
        let wide: Vec<u16> = bytes
            .as_chunks::<2>()
            .0
            .iter()
            .map(|pair| u16::from_le_bytes(*pair))
            .collect();
        String::from_utf16_lossy(&wide)
            .trim_end_matches('\0')
            .trim()
            .to_owned()
    }

    fn enumerate_com_ports_setupapi(by_port: &mut BTreeMap<u32, Option<String>>) {
        // SAFETY: GUID 常量与空指针参数均符合 SetupDiGetClassDevsW 约定
        let set = unsafe {
            SetupDiGetClassDevsW(
                &GUID_DEVINTERFACE_COMPORT,
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_DEVICEINTERFACE,
            )
        };
        if set.is_null() || set == INVALID_HANDLE_VALUE {
            return;
        }

        let mut index = 0u32;
        loop {
            let mut info = SpDevInfoData {
                cb_size: std::mem::size_of::<SpDevInfoData>() as u32,
                class_guid: Guid {
                    data1: 0,
                    data2: 0,
                    data3: 0,
                    data4: [0; 8],
                },
                dev_inst: 0,
                reserved: 0,
            };
            // SAFETY: set 有效且 info.cb_size 已正确设置
            if unsafe { SetupDiEnumDeviceInfo(set, index, &mut info) } == 0 {
                break;
            }
            index += 1;

            let Some(port) = read_dev_port_number(set, &info) else {
                continue;
            };
            let bus_desc =
                read_device_property_string(set, &info, &DEVPKEY_BUS_REPORTED_DEVICE_DESC);
            let friendly = read_registry_property_string(set, &info, SPDRP_FRIENDLYNAME);
            let chosen = bus_desc.or(friendly);
            by_port.insert(port, chosen);
        }

        // SAFETY: set 由 SetupDiGetClassDevsW 成功创建
        unsafe {
            SetupDiDestroyDeviceInfoList(set);
        }
    }

    fn read_dev_port_number(set: *mut c_void, info: &SpDevInfoData) -> Option<u32> {
        // SAFETY: set 与 info 有效
        let hkey =
            unsafe { SetupDiOpenDevRegKey(set, info, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_READ) };
        if hkey.is_null() || ptr::eq(hkey, INVALID_HANDLE_VALUE) {
            return None;
        }
        let value_name: Vec<u16> = "PortName\0".encode_utf16().collect();
        let mut buf = vec![0u8; 256];
        let mut size = buf.len() as u32;
        let mut value_type = 0u32;
        // SAFETY: 缓冲区及输出指针均有效
        let mut rc = unsafe {
            RegQueryValueExW(
                hkey,
                value_name.as_ptr(),
                ptr::null_mut(),
                &mut value_type,
                buf.as_mut_ptr(),
                &mut size,
            )
        };
        if rc == ERROR_MORE_DATA && size > buf.len() as u32 {
            buf.resize(size as usize, 0);
            rc = unsafe {
                RegQueryValueExW(
                    hkey,
                    value_name.as_ptr(),
                    ptr::null_mut(),
                    &mut value_type,
                    buf.as_mut_ptr(),
                    &mut size,
                )
            };
        }
        // SAFETY: hkey 由 SetupDiOpenDevRegKey 成功打开
        unsafe { RegCloseKey(hkey) };
        if rc != 0 || value_type != REG_SZ || size < 2 {
            return None;
        }
        let text = utf16_bytes_to_string(&buf[..size as usize]);
        parse_com_port_number(&text)
    }

    fn read_device_property_string(
        set: *mut c_void,
        info: &SpDevInfoData,
        key: &DevPropKey,
    ) -> Option<String> {
        let mut buf = vec![0u8; 1024];
        for _ in 0..2 {
            let mut prop_type = 0u32;
            let mut required = 0u32;
            // SAFETY: set、info、key 与缓冲区在调用期间有效
            let ok = unsafe {
                SetupDiGetDevicePropertyW(
                    set,
                    info,
                    key,
                    &mut prop_type,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut required,
                    0,
                )
            };
            if ok != 0 {
                if prop_type != DEVPROP_TYPE_STRING || required < 2 {
                    return None;
                }
                let text = utf16_bytes_to_string(&buf[..(required as usize).min(buf.len())]);
                return (!text.is_empty()).then_some(text);
            }
            if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
                || required as usize <= buf.len()
            {
                return None;
            }
            buf.resize(required as usize, 0);
        }
        None
    }

    fn read_registry_property_string(
        set: *mut c_void,
        info: &SpDevInfoData,
        property: u32,
    ) -> Option<String> {
        let mut buf = vec![0u8; 1024];
        for _ in 0..2 {
            let mut reg_type = 0u32;
            let mut required = 0u32;
            // SAFETY: set、info 与缓冲区在调用期间有效
            let ok = unsafe {
                SetupDiGetDeviceRegistryPropertyW(
                    set,
                    info,
                    property,
                    &mut reg_type,
                    buf.as_mut_ptr(),
                    buf.len() as u32,
                    &mut required,
                )
            };
            if ok != 0 {
                if reg_type != REG_SZ || required < 2 {
                    return None;
                }
                let text = utf16_bytes_to_string(&buf[..(required as usize).min(buf.len())]);
                return (!text.is_empty()).then_some(text);
            }
            if unsafe { GetLastError() } != ERROR_INSUFFICIENT_BUFFER
                || required as usize <= buf.len()
            {
                return None;
            }
            buf.resize(required as usize, 0);
        }
        None
    }

    fn enumerate_com_ports_registry(by_port: &mut BTreeMap<u32, Option<String>>) {
        let subkey: Vec<u16> = "HARDWARE\\DEVICEMAP\\SERIALCOMM\0".encode_utf16().collect();
        let mut hkey: HKEY = ptr::null_mut();
        // SAFETY: subkey 以 NUL 结尾且 hkey 为栈上输出指针
        let status =
            unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, subkey.as_ptr(), 0, KEY_READ, &mut hkey) };
        if status != 0 || hkey.is_null() {
            return;
        }

        let mut index = 0u32;
        loop {
            let mut name_buf = [0u16; 256];
            let mut name_len = name_buf.len() as u32;
            let mut data_buf = [0u8; 256];
            let mut data_len = data_buf.len() as u32;
            let mut value_type = 0u32;
            // SAFETY: 所有缓冲区及长度指针在调用期间有效
            let ret = unsafe {
                RegEnumValueW(
                    hkey,
                    index,
                    name_buf.as_mut_ptr(),
                    &mut name_len,
                    ptr::null_mut(),
                    &mut value_type,
                    data_buf.as_mut_ptr(),
                    &mut data_len,
                )
            };
            if ret != 0 {
                break;
            }
            index += 1;
            if value_type != REG_SZ || data_len < 2 {
                continue;
            }
            let text = utf16_bytes_to_string(&data_buf[..data_len as usize]);
            if let Some(port) = parse_com_port_number(&text) {
                by_port.entry(port).or_insert(None);
            }
        }
        // SAFETY: hkey 由 RegOpenKeyExW 成功打开
        unsafe { RegCloseKey(hkey) };
    }

    pub fn enumerate_monitors() -> Vec<MonitorInfo> {
        // 优先使用 D3D9 adapter ordinal 枚举，保证与游戏侧 CreateDevice(adapter) 序号一致
        if let Some(d3d_monitors) = enumerate_monitors_d3d9() {
            return d3d_monitors;
        }

        let mut raw: Vec<(i32, i32, bool)> = Vec::new();
        unsafe extern "system" fn callback(
            hmonitor: HMONITOR,
            _hdc: HDC,
            _rect: *mut RECT,
            lparam: LPARAM,
        ) -> BOOL {
            let list = &mut *(lparam as *mut Vec<(i32, i32, bool)>);
            let mut info: MONITORINFO = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if GetMonitorInfoW(hmonitor, &mut info) != 0 {
                let width = info.rcMonitor.right - info.rcMonitor.left;
                let height = info.rcMonitor.bottom - info.rcMonitor.top;
                let primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;
                list.push((width, height, primary));
            }
            TRUE
        }
        // SAFETY: raw 存活于 EnumDisplayMonitors 同步回调期间
        unsafe {
            EnumDisplayMonitors(
                ptr::null_mut(),
                ptr::null(),
                Some(callback),
                (&mut raw as *mut Vec<(i32, i32, bool)>) as LPARAM,
            );
        }
        if raw.is_empty() {
            return vec![MonitorInfo {
                index: 0,
                label: "0（主显示器）".to_owned(),
            }];
        }
        // 回退路径按主显示器优先排序，尽量贴近 D3D9 序号
        raw.sort_by_key(|(_, _, primary)| !*primary);
        raw.into_iter()
            .enumerate()
            .map(|(index, (w, h, primary))| {
                let label = if primary {
                    format!("{index}: {w}×{h}（主显示器）")
                } else {
                    format!("{index}: {w}×{h}")
                };
                MonitorInfo {
                    index: index as i32,
                    label,
                }
            })
            .collect()
    }

    fn enumerate_monitors_d3d9() -> Option<Vec<MonitorInfo>> {
        const D3D_SDK_VERSION: u32 = 32;
        type Direct3DCreate9Fn = unsafe extern "system" fn(u32) -> *mut c_void;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
        type GetAdapterCountFn = unsafe extern "system" fn(*mut c_void) -> u32;
        type GetAdapterMonitorFn = unsafe extern "system" fn(*mut c_void, u32) -> HMONITOR;

        let dll_name: Vec<u16> = "d3d9.dll\0".encode_utf16().collect();
        // SAFETY: dll_name 以 NUL 结尾，仅从 System32 加载避免误命中游戏目录中的第三方 d3d9.dll
        let module = unsafe {
            LoadLibraryExW(
                dll_name.as_ptr(),
                ptr::null_mut(),
                LOAD_LIBRARY_SEARCH_SYSTEM32,
            )
        };
        if module.is_null() {
            return None;
        }
        // SAFETY: 导出名以 NUL 结尾且 module 有效
        let create_ptr = unsafe { GetProcAddress(module, c"Direct3DCreate9".as_ptr().cast()) };
        let Some(create_fn) = create_ptr else {
            unsafe { FreeLibrary(module) };
            return None;
        };
        // SAFETY: Direct3DCreate9 符合标准 Windows stdcall 签名
        let d3d_create: Direct3DCreate9Fn = unsafe { std::mem::transmute(create_fn) };
        let d3d = unsafe { d3d_create(D3D_SDK_VERSION) };
        if d3d.is_null() {
            unsafe { FreeLibrary(module) };
            return None;
        }

        // SAFETY: IDirect3D9 首个字段为 vtable 指针，槽位 2=Release、4=GetAdapterCount、15=GetAdapterMonitor
        let vtable = unsafe { *(d3d as *const *const *const c_void) };
        let release: ReleaseFn = unsafe { std::mem::transmute(*vtable.add(2)) };
        let get_adapter_count: GetAdapterCountFn = unsafe { std::mem::transmute(*vtable.add(4)) };
        let get_adapter_monitor: GetAdapterMonitorFn =
            unsafe { std::mem::transmute(*vtable.add(15)) };

        let count = unsafe { get_adapter_count(d3d) };
        let mut monitors = Vec::new();
        for adapter in 0..count {
            let hmonitor = unsafe { get_adapter_monitor(d3d, adapter) };
            if hmonitor.is_null() {
                continue;
            }
            let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            let label = if unsafe { GetMonitorInfoW(hmonitor, &mut info) } != 0 {
                let width = info.rcMonitor.right - info.rcMonitor.left;
                let height = info.rcMonitor.bottom - info.rcMonitor.top;
                let primary = (info.dwFlags & MONITORINFOF_PRIMARY) != 0;
                if primary {
                    format!("{adapter}: {width}×{height}（主显示器）")
                } else {
                    format!("{adapter}: {width}×{height}")
                }
            } else {
                format!("{adapter}")
            };
            monitors.push(MonitorInfo {
                index: adapter as i32,
                label,
            });
        }

        unsafe {
            release(d3d);
            FreeLibrary(module);
        }
        (!monitors.is_empty()).then_some(monitors)
    }

    pub fn open_file_default(path: &Path) -> Result<(), String> {
        let verb: Vec<u16> = "open\0".encode_utf16().collect();
        let file: Vec<u16> = path.as_os_str().encode_wide().chain(Some(0)).collect();
        // SAFETY: 字符串均以 NUL 结尾且调用期间有效
        let result = unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            )
        } as isize;
        if result <= 32 {
            Err(format!("无法用默认程序打开文件（错误码 {result}）"))
        } else {
            Ok(())
        }
    }

    pub fn show_error_dialog(title: &str, message: &str) {
        let title_w: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
        let msg_w: Vec<u16> = message.encode_utf16().chain(Some(0)).collect();
        // SAFETY: 仅在主界面启动失败时调用，不在 DllMain / loader lock 中
        unsafe {
            MessageBoxW(
                ptr::null_mut(),
                msg_w.as_ptr(),
                title_w.as_ptr(),
                MB_OK | MB_ICONERROR,
            );
        }
    }

    /// 锁定进程默认 DLL 搜索目录为 System32 并预驻留系统 winmm/winhttp，
    /// 防止显卡驱动、COM 或 Shell 后续动态加载时误命中游戏 bin 目录中的代理 DLL。
    pub fn harden_dll_search_path() {
        let empty: [u16; 1] = [0];
        // SAFETY: 在 main 首行单线程阶段调用；句柄特意不释放以驻留系统模块
        unsafe {
            let _ = SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32);
            let _ = SetDllDirectoryW(empty.as_ptr());
            for name in ["winmm.dll\0", "winhttp.dll\0"] {
                let wide: Vec<u16> = name.encode_utf16().collect();
                let _ =
                    LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
            }
        }
    }

    pub enum HostWindowCommand {
        Undock,
        Dock(usize),
        ForceClose,
    }

    // WM_APP + 0x41..0x44 宿主热切换消息号
    const WM_APP_UNDOCK: u32 = 0x8041;
    const WM_APP_DOCK: u32 = 0x8042;
    const WM_APP_REEMBED_REQUEST: u32 = 0x8043;
    const WM_APP_FORCE_CLOSE: u32 = 0x8044;

    static ORIG_WNDPROC: AtomicIsize = AtomicIsize::new(0);
    static MAIN_HWND: AtomicIsize = AtomicIsize::new(0);
    static EMBED_PARENT: AtomicIsize = AtomicIsize::new(0);
    static HOST_HWND: AtomicIsize = AtomicIsize::new(0);
    static HOST_CMD_HANDLER: OnceLock<Box<dyn Fn(HostWindowCommand) + Send + Sync>> =
        OnceLock::new();
    static LAST_UNDOCK_RECT: Mutex<Option<RECT>> = Mutex::new(None);

    pub fn set_host_command_handler(handler: Box<dyn Fn(HostWindowCommand) + Send + Sync>) {
        let _ = HOST_CMD_HANDLER.set(handler);
    }

    const EMBED_STRIP_STYLE: u32 = WS_CAPTION
        | WS_THICKFRAME
        | WS_MINIMIZEBOX
        | WS_MAXIMIZEBOX
        | WS_SYSMENU
        | WS_POPUP
        | WS_BORDER
        | WS_DLGFRAME;

    const EMBED_STRIP_EXSTYLE: u32 = WS_EX_DLGMODALFRAME
        | WS_EX_TOOLWINDOW
        | WS_EX_WINDOWEDGE
        | WS_EX_CLIENTEDGE
        | WS_EX_STATICEDGE
        | WS_EX_APPWINDOW;

    pub fn install_window_subclass(embed_parent: Option<usize>) -> bool {
        unsafe {
            let mut found: HWND = ptr::null_mut();
            let thread_id = GetCurrentThreadId();
            EnumThreadWindows(
                thread_id,
                Some(find_thread_main_window),
                (&mut found as *mut HWND) as LPARAM,
            );
            if found.is_null() {
                return false;
            }
            MAIN_HWND.store(found as isize, Ordering::Release);

            // 先装钩子拦截后续 SetParent 触发的非客户区消息
            if ORIG_WNDPROC.load(Ordering::Acquire) == 0 {
                let prev =
                    SetWindowLongPtrW(found, GWLP_WNDPROC, subclass_wndproc as *const () as isize);
                if prev != 0 {
                    ORIG_WNDPROC.store(prev, Ordering::Release);
                }
            }

            let Some(parent_raw) = embed_parent else {
                HOST_HWND.store(0, Ordering::Release);
                EMBED_PARENT.store(0, Ordering::Release);
                let style = GetWindowLongPtrW(found, GWL_STYLE) as u32;
                let next = style | WS_CLIPCHILDREN | WS_CLIPSIBLINGS;
                if next != style {
                    SetWindowLongPtrW(found, GWL_STYLE, next as isize);
                }
                return true;
            };

            dock_window(parent_raw)
        }
    }

    pub fn detach_to_standalone() {
        let hwnd = MAIN_HWND.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() {
            return;
        }
        unsafe {
            EMBED_PARENT.store(0, Ordering::Release);
            let _ = SetParent(hwnd, ptr::null_mut());
            let next_style =
                (WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN | WS_CLIPSIBLINGS | WS_VISIBLE) & !WS_CHILD;
            SetWindowLongPtrW(hwnd, GWL_STYLE, next_style as isize);
            let next_ex = WS_EX_APPWINDOW | WS_EX_WINDOWEDGE;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as isize);
        }
    }

    pub fn place_undocked_window(scale_factor: f64) {
        let hwnd = MAIN_HWND.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() {
            return;
        }
        unsafe {
            let saved = LAST_UNDOCK_RECT.lock().ok().and_then(|guard| *guard);
            let (x, y, w, h) = if let Some(r) = saved {
                let rw = (r.right - r.left).max(660);
                let rh = (r.bottom - r.top).max(480);
                (r.left, r.top, rw, rh)
            } else {
                let scale = scale_factor.clamp(1.0, 3.0);
                let default_w = (960.0 * scale).round() as i32;
                let default_h = (680.0 * scale).round() as i32;

                let host = HOST_HWND.load(Ordering::Acquire) as HWND;
                let anchor_hwnd = if !host.is_null() && IsWindow(host) != 0 {
                    host
                } else {
                    hwnd
                };

                let mut anchor_rect = RECT {
                    left: 120,
                    top: 120,
                    right: 120 + default_w,
                    bottom: 120 + default_h,
                };
                let _ = GetWindowRect(anchor_hwnd, &mut anchor_rect);

                let mut x =
                    anchor_rect.left + ((anchor_rect.right - anchor_rect.left) - default_w) / 2;
                let mut y =
                    anchor_rect.top + ((anchor_rect.bottom - anchor_rect.top) - default_h) / 2;

                let mon = MonitorFromWindow(anchor_hwnd, MONITOR_DEFAULTTONEAREST);
                if !mon.is_null() {
                    let mut info: MONITORINFO = std::mem::zeroed();
                    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
                    if GetMonitorInfoW(mon, &mut info) != 0 {
                        let work = info.rcWork;
                        let max_x = (work.right - default_w).max(work.left);
                        let max_y = (work.bottom - default_h).max(work.top);
                        x = x.clamp(work.left, max_x);
                        y = y.clamp(work.top, max_y);
                    }
                }
                (x, y, default_w, default_h)
            };

            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                x,
                y,
                w,
                h,
                SWP_FRAMECHANGED | SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(hwnd);
            let _ = InvalidateRect(hwnd, ptr::null(), 0);
        }
    }

    pub fn prepare_for_dock() {
        let hwnd = MAIN_HWND.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() {
            return;
        }
        unsafe {
            if EMBED_PARENT.load(Ordering::Acquire) == 0 {
                let iconic = IsIconic(hwnd) != 0;
                let zoomed = IsZoomed(hwnd) != 0;
                if !iconic && !zoomed {
                    let mut rect: RECT = std::mem::zeroed();
                    if GetWindowRect(hwnd, &mut rect) != 0
                        && (rect.right - rect.left) >= 400
                        && (rect.bottom - rect.top) >= 300
                    {
                        if let Ok(mut guard) = LAST_UNDOCK_RECT.lock() {
                            *guard = Some(rect);
                        }
                    }
                }
                if iconic || zoomed {
                    let _ = ShowWindow(hwnd, SW_RESTORE);
                }
            }
        }
    }

    pub fn dock_window(parent_raw: usize) -> bool {
        let hwnd = MAIN_HWND.load(Ordering::Acquire) as HWND;
        if hwnd.is_null() || parent_raw == 0 {
            return false;
        }
        let parent = parent_raw as HWND;
        unsafe {
            if IsWindow(parent) == 0 {
                return false;
            }
            let prev_style = GetWindowLongPtrW(hwnd, GWL_STYLE) as u32;
            let prev_ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as u32;

            HOST_HWND.store(parent as isize, Ordering::Release);
            EMBED_PARENT.store(parent as isize, Ordering::Release);

            let next_style = (prev_style & !(EMBED_STRIP_STYLE | WS_MAXIMIZE | WS_MINIMIZE))
                | WS_CHILD
                | WS_CLIPSIBLINGS
                | WS_CLIPCHILDREN
                | WS_VISIBLE;
            SetWindowLongPtrW(hwnd, GWL_STYLE, next_style as isize);

            let next_ex = prev_ex_style & !EMBED_STRIP_EXSTYLE;
            SetWindowLongPtrW(hwnd, GWL_EXSTYLE, next_ex as isize);

            // SetParent 顶层窗口原父为 NULL 需结合 GetLastError 区分成功与失败
            SetLastError(0);
            if SetParent(hwnd, parent).is_null() && GetLastError() != 0 {
                EMBED_PARENT.store(0, Ordering::Release);
                SetWindowLongPtrW(hwnd, GWL_STYLE, prev_style as isize);
                SetWindowLongPtrW(hwnd, GWL_EXSTYLE, prev_ex_style as isize);
                return false;
            }

            let mut rect = RECT {
                left: 0,
                top: 0,
                right: 760,
                bottom: 560,
            };
            let _ = GetClientRect(parent, &mut rect);
            let width = (rect.right - rect.left).max(1);
            let height = (rect.bottom - rect.top).max(1);
            SetWindowPos(
                hwnd,
                ptr::null_mut(),
                0,
                0,
                width,
                height,
                SWP_FRAMECHANGED | SWP_NOZORDER | SWP_NOACTIVATE | SWP_SHOWWINDOW,
            );
            let _ = InvalidateRect(hwnd, ptr::null(), 0);
            true
        }
    }

    pub fn request_host_reembed() -> bool {
        let host = HOST_HWND.load(Ordering::Acquire) as HWND;
        if host.is_null() {
            return false;
        }
        unsafe {
            if IsWindow(host) == 0 {
                return false;
            }
            PostMessageW(host, WM_APP_REEMBED_REQUEST, 0, 0) != 0
        }
    }

    unsafe extern "system" fn subclass_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            // 全区域软渲染无需 GDI 擦背景
            WM_ERASEBKGND => return 1,
            WM_APP_UNDOCK => {
                if let Some(handler) = HOST_CMD_HANDLER.get() {
                    handler(HostWindowCommand::Undock);
                    return 1;
                }
                return 0;
            }
            WM_APP_DOCK => {
                if let Some(handler) = HOST_CMD_HANDLER.get() {
                    handler(HostWindowCommand::Dock(wparam));
                    return 1;
                }
                return 0;
            }
            WM_APP_FORCE_CLOSE => {
                if let Some(handler) = HOST_CMD_HANDLER.get() {
                    handler(HostWindowCommand::ForceClose);
                    return 1;
                }
                return 0;
            }
            _ => {}
        }

        let parent = EMBED_PARENT.load(Ordering::Acquire) as HWND;
        if !parent.is_null() {
            match msg {
                WM_STYLECHANGING => {
                    if lparam != 0 {
                        let st = &mut *(lparam as *mut STYLESTRUCT);
                        if (wparam as i32) == GWL_STYLE {
                            st.styleNew = (st.styleNew & !EMBED_STRIP_STYLE)
                                | WS_CHILD
                                | WS_CLIPSIBLINGS
                                | WS_CLIPCHILDREN;
                        } else if (wparam as i32) == GWL_EXSTYLE {
                            st.styleNew &= !EMBED_STRIP_EXSTYLE;
                        }
                    }
                    return 0;
                }
                WM_NCCALCSIZE | WM_NCPAINT => {
                    return 0;
                }
                WM_NCACTIVATE => {
                    return 1;
                }
                WM_WINDOWPOSCHANGING if lparam != 0 && IsWindow(parent) != 0 => {
                    let wp = &mut *(lparam as *mut WINDOWPOS);
                    let mut rect = RECT {
                        left: 0,
                        top: 0,
                        right: 0,
                        bottom: 0,
                    };
                    if GetClientRect(parent, &mut rect) != 0 {
                        let pw = rect.right - rect.left;
                        let ph = rect.bottom - rect.top;
                        if pw > 0 && ph > 0 {
                            wp.x = 0;
                            wp.y = 0;
                            wp.cx = pw;
                            wp.cy = ph;
                        }
                    }
                }
                _ => {}
            }
        }

        let orig = ORIG_WNDPROC.load(Ordering::Acquire);
        if orig != 0 {
            let orig_fn: unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT =
                std::mem::transmute(orig);
            CallWindowProcW(Some(orig_fn), hwnd, msg, wparam, lparam)
        } else {
            DefWindowProcW(hwnd, msg, wparam, lparam)
        }
    }

    unsafe extern "system" fn find_thread_main_window(hwnd: HWND, lparam: LPARAM) -> BOOL {
        if GetWindowTextLengthW(hwnd) <= 0 {
            return TRUE;
        }
        let mut class_buf = [0u16; 64];
        let len = GetClassNameW(hwnd, class_buf.as_mut_ptr(), class_buf.len() as i32);
        if len > 0 {
            let cls = String::from_utf16_lossy(&class_buf[..len as usize]);
            if matches!(
                cls.as_str(),
                "Winit Thread Event Target" | "NVOpenGLPbuffer" | "IME" | "MSCTFIME UI"
            ) {
                return TRUE;
            }
        }
        let out = lparam as *mut HWND;
        *out = hwnd;
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relative_path_inside_and_outside_base_dir() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-rel-{}", std::process::id()));
        let sub = dir.join("DEVICE");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&sub).unwrap();
        let inner = sub.join("aime.txt");
        fs::write(&inner, "01234567890123456789").unwrap();

        let rel = to_relative_if_inside(&dir, &inner);
        assert!(rel == "DEVICE/aime.txt" || rel == "DEVICE\\aime.txt");

        let outside = PathBuf::from("/some/external/path.dll");
        assert_eq!(
            to_relative_if_inside(&dir, &outside),
            "/some/external/path.dll"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scan_local_dlls_excludes_game_and_runtime_dlls() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-dlls-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        for name in [
            "winhttp.dll",
            "winmm.dll",
            "dbghelp.dll",
            "D3DCompiler_43.dll",
            "aime_rw_adapterMD.dll",
            "cg.dll",
            "cgD3D9.dll",
            "emotedriver.dll",
            "msvcp110.dll",
            "msvcr110.dll",
            "vcruntime140.dll",
            "thincahttpclient.dll",
            "thincapayment.dll",
            "thincapayment2.dll",
            "thincatcapclient.dll",
            "ucrtbase.dll",
            "api-ms-win-crt-runtime-l1-1-0.dll",
            "chuniio.dll",
            "aimeio.dll",
        ] {
            fs::write(dir.join(name), b"").unwrap();
        }

        let found = scan_local_dlls(&dir);
        assert_eq!(found, vec!["aimeio.dll", "chuniio.dll"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_and_write_aime_card_preserve_comments_and_backup_lines() {
        let dir = std::env::temp_dir().join(format!("applechu-gui-card-rw-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("aime.txt");

        let initial =
            "\u{feff}# 备注\r\n01234567890123456789 # 主卡\r\n98765432109876543210 # 副卡\r\n";
        fs::write(&path, initial).unwrap();
        assert_eq!(read_aime_card(&path), "01234567890123456789");

        write_aime_card(&path, "11112222333344445555").unwrap();
        let after = fs::read_to_string(&path).unwrap();
        assert_eq!(
            after,
            "\u{feff}# 备注\r\n11112222333344445555 # 主卡\r\n98765432109876543210 # 副卡\r\n"
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
