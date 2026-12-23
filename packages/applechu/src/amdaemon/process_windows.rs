use super::process_args::{wide_command_line, wide_environment, wide_path};
use crate::util::logging::{
    decode_pipe_line, decode_pipe_record, format_lines_with_tag, is_external_io_tag, LogLevel,
    StdioDeduper, MAX_PIPE_LINE_BYTES, TAG_AMDAEMON, TAG_APPLECHU_AMDAEMON,
};
use crate::util::win32::handle_from_value;
use std::ffi::c_void;
use std::fs::File;
use std::io::Write;
use std::ptr::{null, null_mut};
use std::sync::{Arc, Mutex};
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, SetHandleInformation, HANDLE, HANDLE_FLAG_INHERIT, WAIT_OBJECT_0,
    WAIT_TIMEOUT,
};
use windows_sys::Win32::Security::SECURITY_ATTRIBUTES;
use windows_sys::Win32::Storage::FileSystem::ReadFile;
use windows_sys::Win32::System::JobObjects::{
    AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
    SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
    JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
};
use windows_sys::Win32::System::Pipes::CreatePipe;
use windows_sys::Win32::System::Threading::{
    CreateProcessW, DeleteProcThreadAttributeList, GetExitCodeProcess,
    InitializeProcThreadAttributeList, ResumeThread, TerminateProcess, UpdateProcThreadAttribute,
    WaitForSingleObject, CREATE_SUSPENDED, CREATE_UNICODE_ENVIRONMENT,
    EXTENDED_STARTUPINFO_PRESENT, LPPROC_THREAD_ATTRIBUTE_LIST, PROCESS_INFORMATION,
    PROC_THREAD_ATTRIBUTE_HANDLE_LIST, STARTF_USESTDHANDLES, STARTUPINFOEXW, STARTUPINFOW,
};

extern "system" {
    fn GetLocalTime(system_time: *mut SystemTime);
}

#[repr(C)]
struct SystemTime {
    year: u16,
    month: u16,
    day_of_week: u16,
    day: u16,
    hour: u16,
    minute: u16,
    second: u16,
    milliseconds: u16,
}

struct PipePair {
    read: HANDLE,
    write: HANDLE,
}

impl PipePair {
    fn new_inheritable_write() -> Result<Self, String> {
        let sa = SECURITY_ATTRIBUTES {
            nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32,
            lpSecurityDescriptor: null_mut(),
            bInheritHandle: 1,
        };
        let mut read: HANDLE = null_mut();
        let mut write: HANDLE = null_mut();
        if unsafe { CreatePipe(&mut read, &mut write, &sa, 0) } == 0 {
            return Err(format!("CreatePipe failed ({})", unsafe { GetLastError() }));
        }
        // 只允许子进程继承写端，避免读端泄漏到子进程导致 EOF 永远无法到达
        if unsafe { SetHandleInformation(read, HANDLE_FLAG_INHERIT, 0) } == 0 {
            let error = unsafe { GetLastError() };
            unsafe {
                let _ = CloseHandle(read);
                let _ = CloseHandle(write);
            }
            return Err(format!("SetHandleInformation failed ({error})"));
        }
        Ok(Self { read, write })
    }

    fn close_write(&mut self) {
        if !self.write.is_null() {
            unsafe {
                let _ = CloseHandle(self.write);
            }
            self.write = null_mut();
        }
    }

    fn take_read(&mut self) -> usize {
        let value = self.read as usize;
        self.read = null_mut();
        value
    }
}

impl Drop for PipePair {
    fn drop(&mut self) {
        unsafe {
            if !self.read.is_null() {
                let _ = CloseHandle(self.read);
            }
            if !self.write.is_null() {
                let _ = CloseHandle(self.write);
            }
        }
    }
}

pub(super) struct AutoStartedChild {
    process: usize,
    job: usize,
}

impl AutoStartedChild {
    fn process_handle(&self) -> HANDLE {
        self.process as HANDLE
    }

    fn job_handle(&self) -> HANDLE {
        self.job as HANDLE
    }

    pub(super) fn try_wait(&mut self) -> Option<u32> {
        let status = unsafe { WaitForSingleObject(self.process_handle(), 0) };
        if status == WAIT_TIMEOUT {
            return None;
        }
        let mut exit_code = 1;
        if status == WAIT_OBJECT_0 {
            let _ = unsafe { GetExitCodeProcess(self.process_handle(), &mut exit_code) };
        }
        Some(exit_code)
    }

    pub(super) fn stop(&mut self) {
        unsafe {
            if self.job != 0 {
                let _ = TerminateJobObject(self.job_handle(), 1);
                let _ = WaitForSingleObject(self.process_handle(), 5_000);
            } else {
                let _ = TerminateProcess(self.process_handle(), 1);
                let _ = WaitForSingleObject(self.process_handle(), 5_000);
            }
        }
    }
}

impl Drop for AutoStartedChild {
    fn drop(&mut self) {
        unsafe {
            let _ = CloseHandle(self.process_handle());
            if self.job != 0 {
                let _ = CloseHandle(self.job_handle());
            }
        }
    }
}

struct ProcThreadHandleList {
    buffer: Vec<u8>,
    _handles: Vec<HANDLE>,
}

impl ProcThreadHandleList {
    /// 构建显式句柄继承列表，防止无关可继承句柄泄漏到 AM Daemon 进程。
    fn new(handles: &[HANDLE]) -> Option<Self> {
        let mut size = 0usize;
        unsafe {
            InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        }
        if size == 0 {
            return None;
        }
        let mut buffer = vec![0u8; size];
        let attr_list = buffer.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
        if unsafe { InitializeProcThreadAttributeList(attr_list, 1, 0, &mut size) } == 0 {
            return None;
        }
        let mut owned_handles = handles.to_vec();
        let updated = unsafe {
            UpdateProcThreadAttribute(
                attr_list,
                0,
                PROC_THREAD_ATTRIBUTE_HANDLE_LIST as usize,
                owned_handles.as_mut_ptr().cast::<c_void>(),
                std::mem::size_of_val(owned_handles.as_slice()),
                null_mut(),
                null(),
            )
        };
        if updated == 0 {
            unsafe {
                DeleteProcThreadAttributeList(attr_list);
            }
            return None;
        }
        Some(Self {
            buffer,
            _handles: owned_handles,
        })
    }

    fn as_ptr(&mut self) -> LPPROC_THREAD_ATTRIBUTE_LIST {
        self.buffer.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST
    }
}

impl Drop for ProcThreadHandleList {
    fn drop(&mut self) {
        unsafe {
            DeleteProcThreadAttributeList(self.buffer.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST);
        }
    }
}

pub(super) fn spawn_auto_started(
    executable: &std::path::Path,
    base_dir: &std::path::Path,
    config_files: &[String],
    terminate_on_exit: bool,
) -> Result<AutoStartedChild, String> {
    let mut stdout_pipe = PipePair::new_inheritable_write()?;
    let mut stderr_pipe = PipePair::new_inheritable_write()?;
    let mut log_pipe = PipePair::new_inheritable_write()?;

    let mut application = wide_path(executable);
    let mut command_line = wide_command_line(executable, config_files);
    let mut environment = wide_environment(log_pipe.write as usize);
    let current_directory = wide_path(base_dir);
    let mut startup_ex: STARTUPINFOEXW = unsafe { std::mem::zeroed() };
    startup_ex.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
    startup_ex.StartupInfo.hStdInput = null_mut();
    startup_ex.StartupInfo.hStdOutput = stdout_pipe.write;
    startup_ex.StartupInfo.hStdError = stderr_pipe.write;
    let mut handle_list =
        ProcThreadHandleList::new(&[stdout_pipe.write, stderr_pipe.write, log_pipe.write]);
    let (startup_ptr, creation_flags) = if let Some(list) = handle_list.as_mut() {
        startup_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOEXW>() as u32;
        startup_ex.lpAttributeList = list.as_ptr();
        (
            &startup_ex.StartupInfo as *const STARTUPINFOW,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
        )
    } else {
        startup_ex.StartupInfo.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        (
            &startup_ex.StartupInfo as *const STARTUPINFOW,
            CREATE_SUSPENDED | CREATE_UNICODE_ENVIRONMENT,
        )
    };
    let mut process_info: PROCESS_INFORMATION = unsafe { std::mem::zeroed() };

    let created = unsafe {
        CreateProcessW(
            application.as_mut_ptr(),
            command_line.as_mut_ptr(),
            null(),
            null(),
            1,
            creation_flags,
            environment.as_mut_ptr().cast(),
            current_directory.as_ptr(),
            startup_ptr,
            &mut process_info,
        )
    };
    // 无论创建成败都立即关闭父进程持有的写端，确保子进程退出时读端能收到 EOF
    stdout_pipe.close_write();
    stderr_pipe.close_write();
    log_pipe.close_write();
    if created == 0 {
        return Err(format!("CreateProcessW failed ({})", unsafe {
            GetLastError()
        }));
    }

    let job = if terminate_on_exit {
        let job = unsafe { CreateJobObjectW(null(), null()) };
        if job.is_null() {
            let error = unsafe { GetLastError() };
            unsafe {
                let _ = TerminateProcess(process_info.hProcess, 1);
                let _ = CloseHandle(process_info.hThread);
                let _ = CloseHandle(process_info.hProcess);
            }
            return Err(format!("CreateJobObjectW failed ({error})"));
        }

        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        let configured = unsafe {
            SetInformationJobObject(
                job,
                JobObjectExtendedLimitInformation,
                (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
                std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
            )
        } != 0;
        let assigned =
            configured && unsafe { AssignProcessToJobObject(job, process_info.hProcess) } != 0;
        if !assigned {
            let error = unsafe { GetLastError() };
            unsafe {
                let _ = TerminateProcess(process_info.hProcess, 1);
                let _ = CloseHandle(process_info.hThread);
                let _ = CloseHandle(process_info.hProcess);
                let _ = CloseHandle(job);
            }
            return Err(format!("AM Daemon job setup failed ({error})"));
        }
        job
    } else {
        null_mut()
    };

    // 托管模式下由游戏侧独占创建并写入 applechu-amdaemon.log，避免双进程并发写文件竞争
    let log_file = prepare_amdaemon_log_file(base_dir);
    let deduper = Arc::new(StdioDeduper::new());
    let stdout_read = stdout_pipe.take_read();
    let stderr_read = stderr_pipe.take_read();
    let log_read = log_pipe.take_read();
    spawn_stdio_reader(
        stdout_read,
        LogLevel::Info,
        Arc::clone(&log_file),
        Arc::clone(&deduper),
    );
    spawn_stdio_reader(
        stderr_read,
        LogLevel::Error,
        Arc::clone(&log_file),
        Arc::clone(&deduper),
    );
    spawn_structured_log_reader(log_read, log_file, deduper);

    if unsafe { ResumeThread(process_info.hThread) } == u32::MAX {
        let error = unsafe { GetLastError() };
        unsafe {
            if !job.is_null() {
                let _ = TerminateJobObject(job, 1);
            } else {
                let _ = TerminateProcess(process_info.hProcess, 1);
            }
            let _ = CloseHandle(process_info.hThread);
            let _ = CloseHandle(process_info.hProcess);
            if !job.is_null() {
                let _ = CloseHandle(job);
            }
        }
        return Err(format!("ResumeThread failed ({error})"));
    }

    unsafe {
        let _ = CloseHandle(process_info.hThread);
    }

    Ok(AutoStartedChild {
        process: process_info.hProcess as usize,
        job: job as usize,
    })
}

fn prepare_amdaemon_log_file(base_dir: &std::path::Path) -> Arc<Mutex<Option<File>>> {
    let log_path = base_dir.join("applechu-amdaemon.log");
    let _ = std::fs::write(base_dir.join("amdaemon.exe.log"), []);
    let _ = std::fs::remove_file(base_dir.join("hijack_diag.log"));
    let _ = std::fs::remove_file(base_dir.join("bootstrap_diag.log"));
    let file = match File::create(&log_path) {
        Ok(file) => Some(file),
        Err(error) => {
            if let Some(api) = crate::util::api::API.get() {
                api.log_warn(&format!(
                    "Failed to create AM Daemon log file {}: {error}",
                    log_path.display()
                ));
            }
            None
        }
    };
    Arc::new(Mutex::new(file))
}

fn spawn_stdio_reader(
    read_handle: usize,
    level: LogLevel,
    log_file: Arc<Mutex<Option<File>>>,
    deduper: Arc<StdioDeduper>,
) {
    std::thread::spawn(move || {
        read_pipe_lines(read_handle, |raw_line| {
            let line = decode_pipe_line(raw_line);
            if line.is_empty() || deduper.should_suppress_amdaemon(&line) {
                return;
            }
            write_amdaemon_log(&log_file, level, TAG_AMDAEMON, &line);
            forward_to_game_console(level, TAG_AMDAEMON, None, &line);
        });
    });
}

fn spawn_structured_log_reader(
    read_handle: usize,
    log_file: Arc<Mutex<Option<File>>>,
    deduper: Arc<StdioDeduper>,
) {
    std::thread::spawn(move || {
        read_pipe_lines(read_handle, |raw_line| {
            let decoded = decode_pipe_line(raw_line);
            if let Some((level, body, tag, msg)) = decode_pipe_record(&decoded) {
                if is_external_io_tag(tag) {
                    deduper.record_io(msg);
                }
                write_amdaemon_log(&log_file, level, tag, msg);
                forward_to_game_console(level, tag, body.to_ansi(), msg);
            } else if !decoded.is_empty() {
                write_amdaemon_log(&log_file, LogLevel::Info, TAG_APPLECHU_AMDAEMON, &decoded);
                forward_to_game_console(LogLevel::Info, TAG_APPLECHU_AMDAEMON, None, &decoded);
            }
        });
    });
}

fn read_pipe_lines(read_handle: usize, mut on_line: impl FnMut(&[u8])) {
    let handle = handle_from_value(read_handle);
    let mut chunk = [0u8; 4096];
    let mut pending = Vec::new();
    loop {
        let mut bytes_read = 0u32;
        let ok = unsafe {
            ReadFile(
                handle,
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                &mut bytes_read,
                null_mut(),
            )
        };
        if ok == 0 || bytes_read == 0 {
            break;
        }
        pending.extend_from_slice(&chunk[..bytes_read as usize]);
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            on_line(&pending[..pos]);
            pending.drain(..=pos);
        }
        // 限制无换行长流的内存累积，超限后按块刷出
        if pending.len() >= MAX_PIPE_LINE_BYTES {
            on_line(&pending);
            pending.clear();
        }
    }
    if !pending.is_empty() {
        on_line(&pending);
    }
    unsafe {
        let _ = CloseHandle(handle);
    }
}

fn write_amdaemon_log(
    log_file: &Arc<Mutex<Option<File>>>,
    level: LogLevel,
    tag: &str,
    message: &str,
) {
    let mut time: SystemTime = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut time) };
    let text = format_lines_with_tag(time.hour, time.minute, time.second, level, tag, message);
    if let Ok(mut guard) = log_file.lock() {
        if let Some(file) = guard.as_mut() {
            let _ = file.write_all(text.as_bytes());
            let _ = file.flush();
        }
    }
}

fn forward_to_game_console(level: LogLevel, tag: &str, body_ansi: Option<&str>, message: &str) {
    #[cfg(target_arch = "x86")]
    crate::proxy::loader::log::log_console_only(level, tag, body_ansi, message);
    #[cfg(not(target_arch = "x86"))]
    let _ = (level, tag, body_ansi, message);
}
