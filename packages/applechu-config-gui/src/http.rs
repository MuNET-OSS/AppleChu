//! 轻量 HTTP 客户端：Windows 通过 `LOAD_LIBRARY_SEARCH_SYSTEM32` 动态加载系统 `winhttp.dll`，
//! 避免与同目录 32 位代理 `winhttp.dll` 冲突导致 `0xc000007b` 无法启动。

use std::path::Path;
use std::sync::atomic::AtomicBool;

pub struct DownloadResult {
    pub bytes_written: u64,
    pub sha256: String,
}

pub fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut out, "{b:02x}");
    }
    out
}

pub const CANCELLED_ERROR: &str = "__APPLECHU_CANCELLED__";
const MAX_TEXT_BYTES: usize = 2 * 1024 * 1024;

pub fn is_cancelled_error(err: &str) -> bool {
    err == CANCELLED_ERROR
}

#[cfg(windows)]
pub use windows_http::{download_to_file, get_text};

#[cfg(not(windows))]
pub use fallback_http::{download_to_file, get_text};

#[cfg(windows)]
mod windows_http {
    use super::*;
    use std::ffi::c_void;
    use std::fs::File;
    use std::io::Write;
    use std::ptr;
    use std::sync::atomic::Ordering;
    use std::sync::OnceLock;

    use sha2::{Digest, Sha256};
    use windows_sys::core::{PCWSTR, PWSTR};
    use windows_sys::Win32::Foundation::{GetLastError, BOOL};
    use windows_sys::Win32::Networking::WinHttp::{
        URL_COMPONENTS, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
        WINHTTP_ACCESS_TYPE_NO_PROXY, WINHTTP_FLAG_SECURE, WINHTTP_INTERNET_SCHEME_HTTP,
        WINHTTP_INTERNET_SCHEME_HTTPS, WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_REDIRECT_POLICY,
        WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS, WINHTTP_QUERY_CONTENT_LENGTH,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32,
    };

    const USER_AGENT: &str = concat!("AppleChuConfig/", env!("CARGO_PKG_VERSION"));
    const CHECK_TIMEOUT_MS: i32 = 15_000;
    const DOWNLOAD_POLL_TIMEOUT_MS: i32 = 5_000;
    const DOWNLOAD_MAX_IDLE_POLLS: u32 = 12;
    const ERROR_WINHTTP_TIMEOUT: u32 = 12_002;
    const READ_CHUNK_SIZE: usize = 32 * 1024;

    type FnWinHttpOpen = unsafe extern "system" fn(PCWSTR, u32, PCWSTR, PCWSTR, u32) -> *mut c_void;
    type FnWinHttpCloseHandle = unsafe extern "system" fn(*mut c_void) -> BOOL;
    type FnWinHttpSetTimeouts = unsafe extern "system" fn(*mut c_void, i32, i32, i32, i32) -> BOOL;
    type FnWinHttpSetOption =
        unsafe extern "system" fn(*const c_void, u32, *const c_void, u32) -> BOOL;
    type FnWinHttpCrackUrl =
        unsafe extern "system" fn(PCWSTR, u32, u32, *mut URL_COMPONENTS) -> BOOL;
    type FnWinHttpConnect = unsafe extern "system" fn(*mut c_void, PCWSTR, u16, u32) -> *mut c_void;
    type FnWinHttpOpenRequest = unsafe extern "system" fn(
        *mut c_void,
        PCWSTR,
        PCWSTR,
        PCWSTR,
        PCWSTR,
        *const PCWSTR,
        WINHTTP_OPEN_REQUEST_FLAGS,
    ) -> *mut c_void;
    type FnWinHttpSendRequest =
        unsafe extern "system" fn(*mut c_void, PCWSTR, u32, *const c_void, u32, u32, usize) -> BOOL;
    type FnWinHttpReceiveResponse = unsafe extern "system" fn(*mut c_void, *mut c_void) -> BOOL;
    type FnWinHttpQueryHeaders = unsafe extern "system" fn(
        *mut c_void,
        u32,
        PCWSTR,
        *mut c_void,
        *mut u32,
        *mut u32,
    ) -> BOOL;
    type FnWinHttpQueryDataAvailable = unsafe extern "system" fn(*mut c_void, *mut u32) -> BOOL;
    type FnWinHttpReadData =
        unsafe extern "system" fn(*mut c_void, *mut c_void, u32, *mut u32) -> BOOL;

    struct WinHttpApi {
        open: FnWinHttpOpen,
        close_handle: FnWinHttpCloseHandle,
        set_timeouts: FnWinHttpSetTimeouts,
        set_option: FnWinHttpSetOption,
        crack_url: FnWinHttpCrackUrl,
        connect: FnWinHttpConnect,
        open_request: FnWinHttpOpenRequest,
        send_request: FnWinHttpSendRequest,
        receive_response: FnWinHttpReceiveResponse,
        query_headers: FnWinHttpQueryHeaders,
        query_data_available: FnWinHttpQueryDataAvailable,
        read_data: FnWinHttpReadData,
    }

    static WINHTTP_API: OnceLock<Result<WinHttpApi, String>> = OnceLock::new();

    fn load_api() -> Result<&'static WinHttpApi, String> {
        WINHTTP_API
            .get_or_init(|| unsafe {
                let name = to_wide("winhttp.dll");
                // 强制仅从 System32 加载，绝不加载游戏 bin 目录中的 32 位代理 winhttp.dll
                let module =
                    LoadLibraryExW(name.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32);
                if module.is_null() {
                    return Err(format!(
                        "无法加载系统 winhttp.dll：{}",
                        std::io::Error::last_os_error()
                    ));
                }
                macro_rules! load_sym {
                    ($sym:literal, $ty:ty) => {{
                        let ptr = GetProcAddress(module, $sym.as_ptr().cast());
                        let Some(func) = ptr else {
                            return Err("系统 winhttp.dll 缺少导出函数".to_owned());
                        };
                        std::mem::transmute::<unsafe extern "system" fn() -> isize, $ty>(func)
                    }};
                }
                Ok(WinHttpApi {
                    open: load_sym!(c"WinHttpOpen", FnWinHttpOpen),
                    close_handle: load_sym!(c"WinHttpCloseHandle", FnWinHttpCloseHandle),
                    set_timeouts: load_sym!(c"WinHttpSetTimeouts", FnWinHttpSetTimeouts),
                    set_option: load_sym!(c"WinHttpSetOption", FnWinHttpSetOption),
                    crack_url: load_sym!(c"WinHttpCrackUrl", FnWinHttpCrackUrl),
                    connect: load_sym!(c"WinHttpConnect", FnWinHttpConnect),
                    open_request: load_sym!(c"WinHttpOpenRequest", FnWinHttpOpenRequest),
                    send_request: load_sym!(c"WinHttpSendRequest", FnWinHttpSendRequest),
                    receive_response: load_sym!(
                        c"WinHttpReceiveResponse",
                        FnWinHttpReceiveResponse
                    ),
                    query_headers: load_sym!(c"WinHttpQueryHeaders", FnWinHttpQueryHeaders),
                    query_data_available: load_sym!(
                        c"WinHttpQueryDataAvailable",
                        FnWinHttpQueryDataAvailable
                    ),
                    read_data: load_sym!(c"WinHttpReadData", FnWinHttpReadData),
                })
            })
            .as_ref()
            .map_err(Clone::clone)
    }

    struct InternetHandle<'a> {
        api: &'a WinHttpApi,
        raw: *mut c_void,
    }

    impl Drop for InternetHandle<'_> {
        fn drop(&mut self) {
            if !self.raw.is_null() {
                // SAFETY: raw 为 WinHttp* 成功返回且尚未关闭的句柄
                unsafe { (self.api.close_handle)(self.raw) };
            }
        }
    }

    struct ParsedUrl {
        host: String,
        port: u16,
        path_and_query: String,
        secure: bool,
    }

    fn crack_url(api: &WinHttpApi, url: &str) -> Result<ParsedUrl, String> {
        let wide = to_wide(url);
        let mut host_buf = vec![0u16; 256];
        let mut path_buf = vec![0u16; url.len().max(256) + 1];
        let mut extra_buf = vec![0u16; url.len().max(256) + 1];
        let mut components = URL_COMPONENTS {
            dwStructSize: std::mem::size_of::<URL_COMPONENTS>() as u32,
            lpszScheme: ptr::null_mut(),
            dwSchemeLength: 0,
            nScheme: 0,
            lpszHostName: host_buf.as_mut_ptr() as PWSTR,
            dwHostNameLength: host_buf.len() as u32,
            nPort: 0,
            lpszUserName: ptr::null_mut(),
            dwUserNameLength: 0,
            lpszPassword: ptr::null_mut(),
            dwPasswordLength: 0,
            lpszUrlPath: path_buf.as_mut_ptr() as PWSTR,
            dwUrlPathLength: path_buf.len() as u32,
            lpszExtraInfo: extra_buf.as_mut_ptr() as PWSTR,
            dwExtraInfoLength: extra_buf.len() as u32,
        };
        let len = (wide.len().saturating_sub(1)) as u32;
        // SAFETY: 所有缓冲区均有效且长度字段匹配
        let ok = unsafe { (api.crack_url)(wide.as_ptr(), len, 0, &mut components) };
        if ok == 0 {
            return Err(format!(
                "解析下载地址失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let secure = match components.nScheme {
            WINHTTP_INTERNET_SCHEME_HTTPS => true,
            WINHTTP_INTERNET_SCHEME_HTTP => false,
            _ => return Err("仅支持 HTTP / HTTPS 地址".to_owned()),
        };
        let host = String::from_utf16_lossy(&host_buf[..components.dwHostNameLength as usize]);
        let path = String::from_utf16_lossy(&path_buf[..components.dwUrlPathLength as usize]);
        let extra = String::from_utf16_lossy(&extra_buf[..components.dwExtraInfoLength as usize]);
        let mut path_and_query = if path.is_empty() {
            "/".to_owned()
        } else {
            path
        };
        path_and_query.push_str(&extra);

        Ok(ParsedUrl {
            host,
            port: components.nPort,
            path_and_query,
            secure,
        })
    }

    fn open_request<'a>(
        api: &'a WinHttpApi,
        url: &str,
        recv_timeout_ms: i32,
    ) -> Result<(InternetHandle<'a>, InternetHandle<'a>, InternetHandle<'a>), String> {
        let parsed = crack_url(api, url)?;
        let ua = to_wide(USER_AGENT);
        let mut session = ptr::null_mut();
        for access_type in [
            WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
            WINHTTP_ACCESS_TYPE_DEFAULT_PROXY,
            WINHTTP_ACCESS_TYPE_NO_PROXY,
        ] {
            // SAFETY: ua 以 NUL 结尾，代理参数为空
            session = unsafe { (api.open)(ua.as_ptr(), access_type, ptr::null(), ptr::null(), 0) };
            if !session.is_null() {
                break;
            }
        }
        if session.is_null() {
            return Err(format!(
                "初始化网络会话失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let session = InternetHandle { api, raw: session };
        unsafe {
            (api.set_timeouts)(
                session.raw,
                CHECK_TIMEOUT_MS,
                CHECK_TIMEOUT_MS,
                CHECK_TIMEOUT_MS,
                recv_timeout_ms,
            );
        }

        let host_w = to_wide(&parsed.host);
        let conn = unsafe { (api.connect)(session.raw, host_w.as_ptr(), parsed.port, 0) };
        if conn.is_null() {
            return Err(format!(
                "连接服务器失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        let conn = InternetHandle { api, raw: conn };

        let verb_w = to_wide("GET");
        let path_w = to_wide(&parsed.path_and_query);
        let flags = if parsed.secure {
            WINHTTP_FLAG_SECURE
        } else {
            0
        };
        let req = unsafe {
            (api.open_request)(
                conn.raw,
                verb_w.as_ptr(),
                path_w.as_ptr(),
                ptr::null(),
                ptr::null(),
                ptr::null(),
                flags,
            )
        };
        if req.is_null() {
            return Err(format!("创建请求失败：{}", std::io::Error::last_os_error()));
        }
        let req = InternetHandle { api, raw: req };

        let redirect_policy: u32 = WINHTTP_OPTION_REDIRECT_POLICY_ALWAYS;
        unsafe {
            (api.set_option)(
                req.raw,
                WINHTTP_OPTION_REDIRECT_POLICY,
                (&redirect_policy as *const u32).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }

        if unsafe { (api.send_request)(req.raw, ptr::null(), 0, ptr::null(), 0, 0, 0) } == 0 {
            return Err(format!("发送请求失败：{}", std::io::Error::last_os_error()));
        }
        if unsafe { (api.receive_response)(req.raw, ptr::null_mut()) } == 0 {
            return Err(format!("接收响应失败：{}", std::io::Error::last_os_error()));
        }

        let status = query_u32_header(api, req.raw, WINHTTP_QUERY_STATUS_CODE)?;
        if !(200..300).contains(&status) {
            return Err(format!("服务器返回 HTTP {status}"));
        }

        Ok((session, conn, req))
    }

    fn query_u32_header(api: &WinHttpApi, req: *mut c_void, level: u32) -> Result<u32, String> {
        let mut value: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut index = 0u32;
        let ok = unsafe {
            (api.query_headers)(
                req,
                level | WINHTTP_QUERY_FLAG_NUMBER,
                ptr::null(),
                (&mut value as *mut u32).cast(),
                &mut size,
                &mut index,
            )
        };
        if ok == 0 {
            return Err(format!(
                "读取响应头失败：{}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(value)
    }

    fn query_content_length(api: &WinHttpApi, req: *mut c_void) -> Option<u64> {
        query_u32_header(api, req, WINHTTP_QUERY_CONTENT_LENGTH)
            .ok()
            .filter(|&len| len > 0)
            .map(u64::from)
    }

    fn to_wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(Some(0)).collect()
    }

    pub fn get_text(url: &str, cancel: &AtomicBool) -> Result<String, String> {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED_ERROR.to_owned());
        }
        let api = load_api()?;
        let (_session, _conn, req) = open_request(api, url, CHECK_TIMEOUT_MS)?;

        let mut buf = Vec::new();
        let mut chunk = vec![0u8; 8192];
        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERROR.to_owned());
            }
            let mut avail = 0u32;
            if unsafe { (api.query_data_available)(req.raw, &mut avail) } == 0 {
                return Err(format!("读取响应失败：{}", std::io::Error::last_os_error()));
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(chunk.len()) as u32;
            let mut read = 0u32;
            if unsafe { (api.read_data)(req.raw, chunk.as_mut_ptr().cast(), to_read, &mut read) }
                == 0
            {
                return Err(format!("读取响应失败：{}", std::io::Error::last_os_error()));
            }
            if read == 0 {
                break;
            }
            if buf.len() + read as usize > MAX_TEXT_BYTES {
                return Err("更新清单响应过大".to_owned());
            }
            buf.extend_from_slice(&chunk[..read as usize]);
        }

        String::from_utf8(buf).map_err(|err| format!("更新清单不是合法 UTF-8：{err}"))
    }

    pub fn download_to_file(
        url: &str,
        target: &Path,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(u64, Option<u64>),
    ) -> Result<DownloadResult, String> {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED_ERROR.to_owned());
        }
        let api = load_api()?;
        let (_session, _conn, req) = open_request(api, url, DOWNLOAD_POLL_TIMEOUT_MS)?;
        let total = query_content_length(api, req.raw);

        let mut file =
            File::create(target).map_err(|err| format!("创建临时下载文件失败：{err}"))?;
        let mut hasher = Sha256::new();
        let mut chunk = vec![0u8; READ_CHUNK_SIZE];
        let mut done = 0u64;
        let mut idle_timeouts = 0u32;

        loop {
            if cancel.load(Ordering::SeqCst) {
                return Err(CANCELLED_ERROR.to_owned());
            }
            let mut avail = 0u32;
            if unsafe { (api.query_data_available)(req.raw, &mut avail) } == 0 {
                let code = unsafe { GetLastError() };
                if code == ERROR_WINHTTP_TIMEOUT {
                    idle_timeouts += 1;
                    if cancel.load(Ordering::SeqCst) {
                        return Err(CANCELLED_ERROR.to_owned());
                    }
                    if idle_timeouts < DOWNLOAD_MAX_IDLE_POLLS {
                        continue;
                    }
                }
                return Err(format!(
                    "下载失败：{}",
                    std::io::Error::from_raw_os_error(code as i32)
                ));
            }
            if avail == 0 {
                break;
            }
            let to_read = (avail as usize).min(chunk.len()) as u32;
            let mut read = 0u32;
            if unsafe { (api.read_data)(req.raw, chunk.as_mut_ptr().cast(), to_read, &mut read) }
                == 0
            {
                let code = unsafe { GetLastError() };
                if code == ERROR_WINHTTP_TIMEOUT {
                    idle_timeouts += 1;
                    if cancel.load(Ordering::SeqCst) {
                        return Err(CANCELLED_ERROR.to_owned());
                    }
                    if idle_timeouts < DOWNLOAD_MAX_IDLE_POLLS {
                        continue;
                    }
                }
                return Err(format!(
                    "下载失败：{}",
                    std::io::Error::from_raw_os_error(code as i32)
                ));
            }
            idle_timeouts = 0;
            if read == 0 {
                break;
            }
            let data = &chunk[..read as usize];
            file.write_all(data)
                .map_err(|err| format!("写入下载文件失败：{err}"))?;
            hasher.update(data);
            done += read as u64;
            on_progress(done, total);
        }

        file.flush()
            .map_err(|err| format!("刷新下载文件失败：{err}"))?;
        Ok(DownloadResult {
            bytes_written: done,
            sha256: hex_lower(&hasher.finalize()),
        })
    }
}

#[cfg(not(windows))]
mod fallback_http {
    use super::*;
    use std::fs::File;
    use std::io::{Read, Write};
    use std::process::{Command, Stdio};
    use std::sync::atomic::Ordering;

    use sha2::{Digest, Sha256};

    fn read_limited_utf8(reader: impl Read) -> Result<String, String> {
        let mut buf = Vec::new();
        reader
            .take((MAX_TEXT_BYTES + 1) as u64)
            .read_to_end(&mut buf)
            .map_err(|err| format!("读取更新源失败：{err}"))?;
        if buf.len() > MAX_TEXT_BYTES {
            return Err("更新清单响应过大".to_owned());
        }
        String::from_utf8(buf).map_err(|err| format!("更新源不是合法 UTF-8：{err}"))
    }

    pub fn get_text(url: &str, cancel: &AtomicBool) -> Result<String, String> {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED_ERROR.to_owned());
        }
        if let Some(path) = url.strip_prefix("file://") {
            let clean = path.split('?').next().unwrap_or(path);
            let file = File::open(clean).map_err(|err| format!("读取本地更新源失败：{err}"))?;
            return read_limited_utf8(file);
        }
        let mut child = Command::new("/usr/bin/curl")
            .args(["-X", "GET", "-fsSL", "--max-time", "15", url])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("请求更新源失败：{err}"))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法读取 curl 输出".to_owned())?;
        let text_res = read_limited_utf8(stdout);
        let status = match text_res {
            Ok(_) => child
                .wait()
                .map_err(|err| format!("等待 curl 失败：{err}"))?,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(err);
            }
        };
        if !status.success() {
            let mut err_buf = String::new();
            if let Some(mut stderr) = child.stderr.take() {
                let _ = stderr.read_to_string(&mut err_buf);
            }
            return Err(format!("请求更新源失败：{}", err_buf.trim()));
        }
        text_res
    }

    pub fn download_to_file(
        url: &str,
        target: &Path,
        cancel: &AtomicBool,
        mut on_progress: impl FnMut(u64, Option<u64>),
    ) -> Result<DownloadResult, String> {
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED_ERROR.to_owned());
        }
        if let Some(path) = url.strip_prefix("file://") {
            let clean = path.split('?').next().unwrap_or(path);
            let mut src = File::open(clean).map_err(|err| format!("打开本地更新包失败：{err}"))?;
            let total = src.metadata().ok().map(|m| m.len());
            let mut dst =
                File::create(target).map_err(|err| format!("创建临时下载文件失败：{err}"))?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 32 * 1024];
            let mut done = 0u64;
            loop {
                if cancel.load(Ordering::SeqCst) {
                    return Err(CANCELLED_ERROR.to_owned());
                }
                let n = src
                    .read(&mut buf)
                    .map_err(|err| format!("读取本地更新包失败：{err}"))?;
                if n == 0 {
                    break;
                }
                dst.write_all(&buf[..n])
                    .map_err(|err| format!("写入下载文件失败：{err}"))?;
                hasher.update(&buf[..n]);
                done += n as u64;
                on_progress(done, total);
            }
            dst.flush()
                .map_err(|err| format!("刷新下载文件失败：{err}"))?;
            return Ok(DownloadResult {
                bytes_written: done,
                sha256: hex_lower(&hasher.finalize()),
            });
        }

        let mut dst = File::create(target).map_err(|err| format!("创建临时下载文件失败：{err}"))?;
        let mut child = Command::new("/usr/bin/curl")
            .args([
                "-X",
                "GET",
                "-fsSL",
                "--connect-timeout",
                "15",
                "--max-time",
                "600",
                url,
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|err| format!("下载更新包失败：{err}"))?;
        let Some(mut stdout) = child.stdout.take() else {
            let _ = child.kill();
            let _ = child.wait();
            return Err("无法读取 curl 下载流".to_owned());
        };
        let mut hasher = Sha256::new();
        let mut buf = vec![0u8; 32 * 1024];
        let mut done = 0u64;

        loop {
            if cancel.load(Ordering::SeqCst) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(CANCELLED_ERROR.to_owned());
            }
            let n = match stdout.read(&mut buf) {
                Ok(n) => n,
                Err(err) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(format!("读取更新包失败：{err}"));
                }
            };
            if n == 0 {
                break;
            }
            if let Err(err) = dst.write_all(&buf[..n]) {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("写入下载文件失败：{err}"));
            }
            hasher.update(&buf[..n]);
            done += n as u64;
            on_progress(done, None);
        }

        let status = child
            .wait()
            .map_err(|err| format!("等待 curl 失败：{err}"))?;
        if cancel.load(Ordering::SeqCst) {
            return Err(CANCELLED_ERROR.to_owned());
        }
        if !status.success() {
            return Err("下载更新包失败".to_owned());
        }
        dst.flush()
            .map_err(|err| format!("刷新下载文件失败：{err}"))?;
        on_progress(done, Some(done));
        Ok(DownloadResult {
            bytes_written: done,
            sha256: hex_lower(&hasher.finalize()),
        })
    }
}
