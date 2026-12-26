use std::borrow::Cow;
use std::collections::VecDeque;
use std::fmt::Write;
use std::sync::Mutex;
use std::time::{Duration, Instant};

#[repr(u8)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Info => "INFO",
            Self::Warn => "WARN",
            Self::Error => "ERROR",
        }
    }

    pub const fn ansi(self) -> &'static str {
        match self {
            Self::Info => ANSI_GRAY,
            Self::Warn => ANSI_YELLOW,
            Self::Error => ANSI_RED,
        }
    }

    const fn wire_code(self) -> char {
        match self {
            Self::Info => 'I',
            Self::Warn => 'W',
            Self::Error => 'E',
        }
    }

    fn from_wire_code(code: &str) -> Option<Self> {
        match code {
            "I" => Some(Self::Info),
            "W" => Some(Self::Warn),
            "E" => Some(Self::Error),
            _ => None,
        }
    }
}

/// 管道传输的正文配色提示，仅用于保持 banner 等特殊输出与本地一致。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BodyColor {
    Default,
    Cyan,
    Gray,
}

impl BodyColor {
    pub fn from_ansi(body: Option<&str>) -> Self {
        match body {
            Some(ANSI_CYAN) => Self::Cyan,
            Some(ANSI_GRAY) => Self::Gray,
            _ => Self::Default,
        }
    }

    pub const fn to_ansi(self) -> Option<&'static str> {
        match self {
            Self::Default => None,
            Self::Cyan => Some(ANSI_CYAN),
            Self::Gray => Some(ANSI_GRAY),
        }
    }

    const fn wire_code(self) -> char {
        match self {
            Self::Default => '-',
            Self::Cyan => 'C',
            Self::Gray => 'G',
        }
    }

    fn from_wire_code(code: &str) -> Option<Self> {
        match code {
            "-" => Some(Self::Default),
            "C" => Some(Self::Cyan),
            "G" => Some(Self::Gray),
            _ => None,
        }
    }
}

pub const TAG_APPLECHU: &str = "AppleChu";
pub const TAG_APPLECHU_AMDAEMON: &str = "AppleChu AMDaemon";
pub const TAG_AMDAEMON: &str = "AMDaemon";
pub const TAG_CHUSAN: &str = "Chusan";
pub const TAG_CHUNIIO: &str = "ChuniIO";
pub const TAG_AIMEIO: &str = "AimeIO";
pub const MAX_PIPE_LINE_BYTES: usize = 16 * 1024;

/// 清理动态标签中的换行与控制字符，避免破坏日志行格式或注入终端控制序列。
pub fn sanitize_tag(tag: &str) -> Cow<'_, str> {
    if !tag.chars().any(char::is_control) {
        return Cow::Borrowed(tag);
    }
    let mut cleaned = String::with_capacity(tag.len());
    for ch in tag.chars() {
        match ch {
            '\t' | '\r' | '\n' => cleaned.push(' '),
            c if c.is_control() => {}
            other => cleaned.push(other),
        }
    }
    Cow::Owned(cleaned)
}

const ANSI_RESET: &str = "\x1b[0m";
const ANSI_TIME: &str = "\x1b[92m";
pub const ANSI_CYAN: &str = "\x1b[96m";
pub const ANSI_BLUE: &str = "\x1b[94m";
pub const ANSI_WHITE: &str = "\x1b[97m";
pub const ANSI_MAGENTA: &str = "\x1b[95m";
pub const ANSI_MOD: &str = "\x1b[36m";
pub const ANSI_GRAY: &str = "\x1b[37m";
const ANSI_YELLOW: &str = "\x1b[93m";
const ANSI_RED: &str = "\x1b[91m";

pub fn tag_ansi(tag: &str) -> &'static str {
    match tag {
        TAG_APPLECHU => ANSI_CYAN,
        TAG_APPLECHU_AMDAEMON => ANSI_BLUE,
        TAG_AMDAEMON | TAG_CHUSAN => ANSI_WHITE,
        TAG_CHUNIIO | TAG_AIMEIO => ANSI_MAGENTA,
        _ => ANSI_MOD,
    }
}

pub fn format_lines(hour: u16, minute: u16, second: u16, level: LogLevel, message: &str) -> String {
    format_lines_with_tag(hour, minute, second, level, TAG_APPLECHU, message)
}

pub fn format_lines_with_tag(
    hour: u16,
    minute: u16,
    second: u16,
    level: LogLevel,
    tag: &str,
    message: &str,
) -> String {
    let tag = sanitize_tag(tag);
    let mut output = String::new();
    if message.is_empty() {
        let _ = writeln!(
            output,
            "[{hour:02}:{minute:02}:{second:02}] [{}] [{tag}] ",
            level.label()
        );
        return output;
    }
    for line in message.lines() {
        let _ = writeln!(
            output,
            "[{hour:02}:{minute:02}:{second:02}] [{}] [{tag}] {line}",
            level.label()
        );
    }
    output
}

pub fn format_ansi_lines(
    hour: u16,
    minute: u16,
    second: u16,
    level: LogLevel,
    message: &str,
) -> String {
    format_ansi_lines_with_tag_and_body(
        hour,
        minute,
        second,
        level,
        TAG_APPLECHU,
        message,
        level.ansi(),
    )
}

pub fn format_ansi_lines_with_body(
    hour: u16,
    minute: u16,
    second: u16,
    level: LogLevel,
    message: &str,
    body: &str,
) -> String {
    format_ansi_lines_with_tag_and_body(hour, minute, second, level, TAG_APPLECHU, message, body)
}

pub fn format_ansi_lines_with_tag(
    hour: u16,
    minute: u16,
    second: u16,
    level: LogLevel,
    tag: &str,
    message: &str,
) -> String {
    format_ansi_lines_with_tag_and_body(hour, minute, second, level, tag, message, level.ansi())
}

pub fn format_ansi_lines_with_tag_and_body(
    hour: u16,
    minute: u16,
    second: u16,
    level: LogLevel,
    tag: &str,
    message: &str,
    body: &str,
) -> String {
    let tag = sanitize_tag(tag);
    let mut output = String::new();
    let tag_color = tag_ansi(&tag);
    let mut write_line = |line: &str| {
        let _ = writeln!(
            output,
            "{ANSI_TIME}[{hour:02}:{minute:02}:{second:02}]{ANSI_RESET} {body}[{}]{ANSI_RESET} {tag_color}[{tag}]{ANSI_RESET} {body}{line}{ANSI_RESET}",
            level.label()
        );
    };
    if message.is_empty() {
        write_line("");
    } else {
        for line in message.lines() {
            write_line(line);
        }
    }
    output
}

/// 将管道/调试输出的一行原始字节解码为 UTF-8 字符串，非法 UTF-8 在 Windows 上按 ACP 回退。
pub fn decode_pipe_line(bytes: &[u8]) -> String {
    let mut end = bytes.len();
    while end > 0 && (bytes[end - 1] == b'\n' || bytes[end - 1] == b'\r') {
        end -= 1;
    }
    let trimmed = &bytes[..end];
    if let Ok(text) = std::str::from_utf8(trimmed) {
        return text.to_owned();
    }
    #[cfg(windows)]
    {
        if let Some(decoded) = decode_acp(trimmed) {
            return decoded;
        }
    }
    String::from_utf8_lossy(trimmed).into_owned()
}

#[cfg(windows)]
fn decode_acp(bytes: &[u8]) -> Option<String> {
    #[link(name = "kernel32")]
    extern "system" {
        fn MultiByteToWideChar(
            code_page: u32,
            flags: u32,
            multi_byte_str: *const u8,
            cb_multi_byte: i32,
            wide_char_str: *mut u16,
            cch_wide_char: i32,
        ) -> i32;
    }

    const CP_ACP: u32 = 0;
    let src_len = i32::try_from(bytes.len()).ok()?;
    if src_len == 0 {
        return Some(String::new());
    }
    // SAFETY: src_len 与 bytes 切片长度一致，先查询所需 UTF-16 长度再写入对应容量缓冲区
    let needed =
        unsafe { MultiByteToWideChar(CP_ACP, 0, bytes.as_ptr(), src_len, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return None;
    }
    let mut wide = vec![0u16; needed as usize];
    let written = unsafe {
        MultiByteToWideChar(
            CP_ACP,
            0,
            bytes.as_ptr(),
            src_len,
            wide.as_mut_ptr(),
            needed,
        )
    };
    if written <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&wide[..written as usize]))
}

/// 编码为单块结构化日志行，便于托管管道通过单次 WriteFile 原子发送。
pub fn encode_pipe_records(level: LogLevel, body: BodyColor, tag: &str, message: &str) -> String {
    let clean_tag = sanitize_tag(tag);
    let mut out = String::new();
    let level_code = level.wire_code();
    let body_code = body.wire_code();
    if message.is_empty() {
        let _ = writeln!(out, "{level_code}\t{body_code}\t{clean_tag}\t");
        return out;
    }
    for line in message.lines() {
        let line = line.trim_end_matches('\r');
        let _ = writeln!(out, "{level_code}\t{body_code}\t{clean_tag}\t{line}");
    }
    out
}

/// 解析托管日志管道的一行记录，保留正文里原本包含的 Tab 字符。
pub fn decode_pipe_record(line: &str) -> Option<(LogLevel, BodyColor, &str, &str)> {
    let line = line.trim_end_matches(['\r', '\n']);
    let mut parts = line.splitn(4, '\t');
    let level = LogLevel::from_wire_code(parts.next()?)?;
    let body = BodyColor::from_wire_code(parts.next()?)?;
    let tag = parts.next()?;
    let msg = parts.next()?;
    Some((level, body, tag, msg))
}

pub fn is_external_io_tag(tag: &str) -> bool {
    matches!(tag, TAG_AIMEIO | TAG_CHUNIIO)
}

struct DeduperState {
    entries: VecDeque<(String, Instant)>,
    last_io: Option<Instant>,
}

/// 短窗口多集合去重器：抑制同时输出到 OutputDebugString 与 stdio 的外部 IO 重复行。
pub struct StdioDeduper {
    state: Mutex<DeduperState>,
}

impl StdioDeduper {
    const TTL: Duration = Duration::from_millis(500);
    const MAX_ENTRIES: usize = 64;
    const RACE_WAIT: Duration = Duration::from_millis(15);
    const RECENT_IO_WINDOW: Duration = Duration::from_secs(2);

    pub const fn new() -> Self {
        Self {
            state: Mutex::new(DeduperState {
                entries: VecDeque::new(),
                last_io: None,
            }),
        }
    }

    pub fn record_io(&self, message: &str) {
        self.record_at(message, Instant::now());
    }

    pub fn should_suppress_stdio(&self, line: &str) -> bool {
        let now = Instant::now();
        if self.try_consume_at(line, now) {
            return true;
        }
        // 仅在近期确实收到过外部 IO 日志时短等兜底竞态，避免无 IO 时阻塞普通 AMDaemon 输出
        if !self.has_recent_io_at(now) {
            return false;
        }
        std::thread::sleep(Self::RACE_WAIT);
        self.try_consume_at(line, Instant::now())
    }

    fn has_recent_io_at(&self, now: Instant) -> bool {
        let state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state
            .last_io
            .is_some_and(|ts| now.saturating_duration_since(ts) <= Self::RECENT_IO_WINDOW)
    }

    fn record_at(&self, message: &str, now: Instant) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        state.last_io = Some(now);
        Self::prune(&mut state.entries, now);
        for line in message.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if state.entries.len() >= Self::MAX_ENTRIES {
                state.entries.pop_front();
            }
            state.entries.push_back((trimmed.to_owned(), now));
        }
    }

    fn try_consume_at(&self, line: &str, now: Instant) -> bool {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            return false;
        }
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Self::prune(&mut state.entries, now);
        if let Some(pos) = state.entries.iter().position(|(text, _)| text == trimmed) {
            state.entries.remove(pos);
            return true;
        }
        false
    }

    fn prune(entries: &mut VecDeque<(String, Instant)>, now: Instant) {
        while let Some((_, timestamp)) = entries.front() {
            if now.saturating_duration_since(*timestamp) > Self::TTL {
                entries.pop_front();
            } else {
                break;
            }
        }
    }
}

impl Default for StdioDeduper {
    fn default() -> Self {
        Self::new()
    }
}

pub fn os_version() -> String {
    #[repr(C)]
    struct OsVersionInfoW {
        size: u32,
        major: u32,
        minor: u32,
        build: u32,
        platform: u32,
        service_pack: [u16; 128],
    }

    #[link(name = "ntdll")]
    extern "system" {
        fn RtlGetVersion(info: *mut OsVersionInfoW) -> i32;
    }

    unsafe {
        let mut info: OsVersionInfoW = std::mem::zeroed();
        info.size = std::mem::size_of::<OsVersionInfoW>() as u32;
        if RtlGetVersion(&mut info) != 0 {
            return "Windows (unknown)".to_owned();
        }
        let name = if info.major == 10 && info.build >= 22000 {
            "Windows 11"
        } else if info.major == 10 {
            "Windows 10"
        } else {
            "Windows"
        };
        format!("{name} (build {})", info.build)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn log_format_has_no_milliseconds() {
        assert_eq!(
            format_lines(1, 2, 3, LogLevel::Info, "ready"),
            "[01:02:03] [INFO] [AppleChu] ready\n"
        );
    }

    #[test]
    fn every_message_line_has_a_prefix() {
        assert_eq!(
            format_lines(12, 34, 56, LogLevel::Warn, "first\nsecond"),
            concat!(
                "[12:34:56] [WARN] [AppleChu] first\n",
                "[12:34:56] [WARN] [AppleChu] second\n"
            )
        );
    }

    #[test]
    fn ansi_log_uses_the_shared_console_palette() {
        assert_eq!(
            format_ansi_lines(1, 2, 3, LogLevel::Warn, "ready"),
            "\x1b[92m[01:02:03]\x1b[0m \x1b[93m[WARN]\x1b[0m \x1b[96m[AppleChu]\x1b[0m \x1b[93mready\x1b[0m\n"
        );
    }

    #[test]
    fn tag_palette_distinguishes_modules_and_external_mods() {
        assert_eq!(tag_ansi(TAG_APPLECHU), ANSI_CYAN);
        assert_eq!(tag_ansi(TAG_APPLECHU_AMDAEMON), ANSI_BLUE);
        assert_eq!(tag_ansi(TAG_AMDAEMON), ANSI_WHITE);
        assert_eq!(tag_ansi(TAG_CHUSAN), ANSI_WHITE);
        assert_eq!(tag_ansi(TAG_CHUNIIO), ANSI_MAGENTA);
        assert_eq!(tag_ansi(TAG_AIMEIO), ANSI_MAGENTA);
        assert_eq!(tag_ansi("SomeExternalMod"), ANSI_MOD);

        assert_eq!(
            format_lines_with_tag(9, 8, 7, LogLevel::Error, TAG_AMDAEMON, "boom"),
            "[09:08:07] [ERROR] [AMDaemon] boom\n"
        );
        assert_eq!(
            format_ansi_lines_with_tag(9, 8, 7, LogLevel::Info, TAG_APPLECHU_AMDAEMON, "ok"),
            "\x1b[92m[09:08:07]\x1b[0m \x1b[37m[INFO]\x1b[0m \x1b[94m[AppleChu AMDaemon]\x1b[0m \x1b[37mok\x1b[0m\n"
        );
    }

    #[test]
    fn pipe_record_round_trips_multiline_and_tabs() {
        let encoded = encode_pipe_records(
            LogLevel::Warn,
            BodyColor::Cyan,
            TAG_APPLECHU_AMDAEMON,
            "first\tcol\r\nsecond",
        );
        let mut lines = encoded.lines();
        assert_eq!(
            decode_pipe_record(lines.next().expect("应有第一行")),
            Some((
                LogLevel::Warn,
                BodyColor::Cyan,
                TAG_APPLECHU_AMDAEMON,
                "first\tcol"
            ))
        );
        assert_eq!(
            decode_pipe_record(lines.next().expect("应有第二行")),
            Some((
                LogLevel::Warn,
                BodyColor::Cyan,
                TAG_APPLECHU_AMDAEMON,
                "second"
            ))
        );
        assert!(lines.next().is_none());
    }

    #[test]
    fn pipe_line_trims_crlf_and_decodes_utf8() {
        assert_eq!(decode_pipe_line("你好\r\n".as_bytes()), "你好");
        assert_eq!(decode_pipe_line(b"plain\n"), "plain");
        assert_eq!(decode_pipe_line(b""), "");
    }

    #[test]
    fn stdio_deduper_supports_multiset_and_ttl() {
        let deduper = StdioDeduper::new();
        let t0 = Instant::now();

        deduper.record_at("  HINATA: INFO -> Backend loaded: TxtFile  \n", t0);
        assert!(deduper.try_consume_at("HINATA: INFO -> Backend loaded: TxtFile", t0));
        assert!(!deduper.try_consume_at("HINATA: INFO -> Backend loaded: TxtFile", t0));

        // 两条相同 IO 日志仅抑制两条相同 AMDaemon 日志，第三条放行
        deduper.record_at("dup line\ndup line", t0);
        assert!(deduper.try_consume_at("dup line", t0));
        assert!(deduper.try_consume_at("dup line", t0));
        assert!(!deduper.try_consume_at("dup line", t0));

        // 超过 500ms TTL 后不再抑制
        deduper.record_at("stale", t0);
        assert!(!deduper.try_consume_at("stale", t0 + Duration::from_millis(501)));
    }

    #[test]
    fn sanitize_tag_strips_control_chars_and_newlines() {
        assert_eq!(sanitize_tag("AppleChu"), "AppleChu");
        assert_eq!(sanitize_tag("Mod\r\n\t\x1bName"), "Mod   Name");
        assert_eq!(
            format_lines_with_tag(1, 2, 3, LogLevel::Info, "A\nB\x1b", "msg"),
            "[01:02:03] [INFO] [A B] msg\n"
        );
    }

    #[test]
    fn stdio_deduper_skips_wait_without_recent_io() {
        let deduper = StdioDeduper::new();
        let t0 = Instant::now();
        assert!(!deduper.has_recent_io_at(t0));
        deduper.record_at("io line", t0);
        assert!(deduper.has_recent_io_at(t0 + Duration::from_secs(1)));
        assert!(!deduper.has_recent_io_at(t0 + Duration::from_secs(3)));
    }
}
