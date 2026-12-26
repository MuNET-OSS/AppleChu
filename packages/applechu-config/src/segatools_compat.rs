//! 外部 IO DLL 的精简 `segatools.ini` 兼容同步与 `nicochuniio.dll` 静态识别。
//!
//! 仅同步外部 DLL 需要读取的键位与第三方专属段落，剔除所有由 AppleChu 接管的网络、
//! Keychip 与平台模拟配置，避免用户误改 `segatools.ini` 产生困惑。

use std::collections::HashSet;
use std::fs;
use std::path::Path;

use crate::schema::{Config, ExplicitFlags};
use crate::segatools::SEGATOOLS_FILENAME;
use crate::types::{AimeMode, ControllerMode, VirtualKey};
use crate::LoadedConfig;

const MAX_DLL_SCAN_BYTES: u64 = 16 * 1024 * 1024;
const NICO_IR_IO4_MODE: u8 = 0xAA;

const COMPAT_HEADER: &str = "\
; 此文件由 AppleChu 自动同步，供外部 IO DLL 读取键位与控制器专属参数。
; 游戏服务器、Keychip、显示与玩法设置请在 AppleChu.toml 中修改，写在这里不会生效。
; [io3] / [ir] / [slider] 键位会在配置工具保存时自动更新；其他第三方段落（如 [nico]）会被保留。";

const DEFAULT_NICO_SECTION: &str = "\
[nico]
baudRate=115200
port=COM1
vid=VID_1B4F
pid=PID_8D21
autoReconnect=1
reconnectInterval=800
screenshot=0x78";

// AppleChu 接管的段落一律剔除，防止用户误以为在 segatools.ini 里修改能生效
// [led] 与 [aime] 改为按键位细粒度过滤，保留外部 DLL 仍会读取的专属项
const MANAGED_SECTIONS: &[&str] = &[
    "dns", "keychip", "netenv", "vfs", "system", "gpio", "pcbid", "amvideo", "dvd", "epay",
    "clock", "misc", "openssl", "chuniio", "aimeio", "io4", "led15093", "vfd", "gfx",
];

const MANAGED_LED_KEYS: &[&str] = &[
    "enable",
    "cabledoutputpipe",
    "cabledoutputserial",
    "controllerledoutputpipe",
    "controllerledoutputserial",
    "controllerledoutputopenithm",
    "serialport",
    "serialbaud",
];

const MANAGED_AIME_KEYS: &[&str] = &[
    "enable",
    "highbaud",
    "highbaudrate",
    "gen",
    "port",
    "portno",
    "portno1",
    "aimegen",
    "authdatapath",
];

const NICO_UNIQUE_EXPORTS: &[&str] = &[
    "io4_JVS_FSM",
    "io4_switches_to_beams",
    "process_io4_data",
    "GetHidDevicePathByVidPid",
    "f_slider_led_report",
    "AIR_status",
];

const IMAGE_DOS_SIGNATURE: u16 = 0x5A4D;
const IMAGE_NT_SIGNATURE: u32 = 0x0000_4550;
const IMAGE_NT_OPTIONAL_HDR32_MAGIC: u16 = 0x010B;
const IMAGE_NT_OPTIONAL_HDR64_MAGIC: u16 = 0x020B;

#[derive(Debug, Default)]
struct PreservedSection {
    name: String,
    lines: Vec<String>,
}

/// 纯静态检测指定路径是否为 `nicochuniio.dll`（不调用 `LoadLibrary`，不依赖文件名）。
pub fn is_nico_chuniio_dll(path: &Path) -> bool {
    let Ok(meta) = fs::metadata(path) else {
        return false;
    };
    if !meta.is_file() || meta.len() > MAX_DLL_SCAN_BYTES {
        return false;
    }
    let Ok(bytes) = fs::read(path) else {
        return false;
    };
    is_nico_chuniio_bytes(&bytes)
}

/// 基于 PE 导出表与 `.rdata` 字符串兜底识别 `nicochuniio.dll`。
pub fn is_nico_chuniio_bytes(bytes: &[u8]) -> bool {
    if check_nico_exports(bytes) {
        return true;
    }
    check_nico_strings(bytes)
}

pub fn uses_external_controller_dll(config: &Config) -> bool {
    matches!(
        config.cabinet.controller,
        ControllerMode::Dll(_) | ControllerMode::Split
    )
}

pub fn uses_external_io_dll(config: &Config) -> bool {
    uses_external_controller_dll(config) || matches!(config.cabinet.aime, AimeMode::Dll(_))
}

pub fn config_uses_nico_chuniio(base_dir: &Path, config: &Config) -> bool {
    let mut candidates = Vec::new();
    match &config.cabinet.controller {
        ControllerMode::Dll(path) if !path.trim().is_empty() => {
            candidates.push(path.as_str());
        }
        ControllerMode::Split => {
            if let Some(p) = config
                .cabinet
                .chuniio32
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                candidates.push(p);
            }
            if let Some(p) = config
                .cabinet
                .chuniio64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
            {
                candidates.push(p);
            }
        }
        _ => {}
    }

    candidates.into_iter().any(|raw| {
        let p = Path::new(raw);
        let full = if p.is_absolute() {
            p.to_path_buf()
        } else {
            base_dir.join(p)
        };
        is_nico_chuniio_dll(&full)
    })
}

/// 渲染精简兼容 `segatools.ini`；当无需外部控制器段且无保留的第三方段时返回 `None`。
pub fn render_compat_segatools_ini(
    config: &Config,
    explicit: &ExplicitFlags,
    existing_ini: Option<&str>,
    is_nico: bool,
) -> Option<String> {
    let mut io3_extra = Vec::new();
    let mut ir_extra = Vec::new();
    let mut slider_extra = Vec::new();
    let mut led_extra = Vec::new();
    let mut aime_extra = Vec::new();
    let mut third_party_sections: Vec<PreservedSection> = Vec::new();

    if let Some(source) = existing_ini {
        extract_preserved(
            source,
            &mut io3_extra,
            &mut ir_extra,
            &mut slider_extra,
            &mut led_extra,
            &mut aime_extra,
            &mut third_party_sections,
        );
    }

    let has_controller = uses_external_controller_dll(config);
    let has_external_aime = matches!(config.cabinet.aime, AimeMode::Dll(_));
    let write_led = has_controller && !led_extra.is_empty();
    let write_aime = has_external_aime && !aime_extra.is_empty();
    let has_third_party =
        write_led || write_aime || third_party_sections.iter().any(|s| !s.lines.is_empty());
    if !has_controller && !has_third_party && !is_nico {
        return None;
    }

    let mut out = String::new();
    out.push_str(COMPAT_HEADER);
    out.push('\n');

    if has_controller {
        out.push_str("\n[io3]\n");
        out.push_str(&format!("test=0x{:02X}\n", config.cabinet.test_key.raw()));
        out.push_str(&format!(
            "service=0x{:02X}\n",
            config.cabinet.service_key.raw()
        ));
        out.push_str(&format!("coin=0x{:02X}\n", config.cabinet.coin_key.raw()));
        let ir_raw = if is_nico
            && !explicit.has("Advanced.Keys.Ir")
            && config.advanced.keys.ir == VirtualKey::new(0x20)
        {
            NICO_IR_IO4_MODE
        } else {
            config.advanced.keys.ir.raw()
        };
        out.push_str(&format!("ir=0x{ir_raw:02X}\n"));
        for line in &io3_extra {
            out.push_str(line);
            out.push('\n');
        }

        out.push_str("\n[ir]\n");
        for (idx, key) in config.advanced.keys.air.iter().enumerate() {
            out.push_str(&format!("ir{}=0x{:02X}\n", idx + 1, key.raw()));
        }
        for line in &ir_extra {
            out.push_str(line);
            out.push('\n');
        }

        out.push_str("\n[slider]\n");
        for (idx, key) in config.advanced.keys.cells.iter().enumerate() {
            out.push_str(&format!("cell{}=0x{:02X}\n", idx + 1, key.raw()));
        }
        for line in &slider_extra {
            out.push_str(line);
            out.push('\n');
        }
    }

    if write_led {
        out.push_str("\n[led]\n");
        for line in &led_extra {
            out.push_str(line);
            out.push('\n');
        }
    }

    if write_aime {
        out.push_str("\n[aime]\n");
        for line in &aime_extra {
            out.push_str(line);
            out.push('\n');
        }
    }

    let mut has_nico_section = false;
    for section in third_party_sections {
        if section.lines.is_empty() {
            continue;
        }
        if section.name.eq_ignore_ascii_case("nico") {
            has_nico_section = true;
        }
        out.push('\n');
        out.push('[');
        out.push_str(&section.name);
        out.push_str("]\n");
        for line in section.lines {
            out.push_str(&line);
            out.push('\n');
        }
    }

    if is_nico && !has_nico_section {
        out.push('\n');
        out.push_str(DEFAULT_NICO_SECTION);
        out.push('\n');
    }

    Some(out)
}

/// 同步写出精简兼容 `segatools.ini`；内容无变化或无需生成时跳过写盘。
pub fn sync_compat_segatools_ini(
    base_dir: &Path,
    loaded: &LoadedConfig,
    seed_ini: Option<&str>,
) -> std::io::Result<bool> {
    if !uses_external_io_dll(&loaded.config) {
        return Ok(false);
    }
    let is_nico = config_uses_nico_chuniio(base_dir, &loaded.config);
    let target = base_dir.join(SEGATOOLS_FILENAME);
    let existing_disk = read_text_lossy_if_exists(&target);
    let existing = seed_ini.or(existing_disk.as_deref());

    let Some(rendered) =
        render_compat_segatools_ini(&loaded.config, &loaded.explicit, existing, is_nico)
    else {
        return Ok(false);
    };

    if existing_disk.as_deref() == Some(rendered.as_str()) {
        return Ok(false);
    }

    crate::write_atomic(&target, &rendered)?;
    Ok(true)
}

/// 游戏运行时兜底：若目标目录缺少 `segatools.ini` 且检测到 `nicochuniio.dll`，自动补一份兼容配置。
pub fn ensure_compat_segatools_ini_if_missing(
    base_dir: &Path,
    loaded: &LoadedConfig,
) -> std::io::Result<bool> {
    if find_child_ci_exists(base_dir, SEGATOOLS_FILENAME) {
        return Ok(false);
    }
    if !config_uses_nico_chuniio(base_dir, &loaded.config) {
        return Ok(false);
    }
    sync_compat_segatools_ini(base_dir, loaded, None)
}

fn find_child_ci_exists(dir: &Path, target_name: &str) -> bool {
    if dir.join(target_name).exists() {
        return true;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|entry| {
        entry
            .file_name()
            .to_str()
            .is_some_and(|name| name.eq_ignore_ascii_case(target_name))
    })
}

fn read_text_lossy_if_exists(path: &Path) -> Option<String> {
    let bytes = fs::read(path).ok()?;
    Some(match String::from_utf8(bytes) {
        Ok(s) => s,
        Err(err) => String::from_utf8_lossy(err.as_bytes()).into_owned(),
    })
}

fn extract_preserved(
    source: &str,
    io3_extra: &mut Vec<String>,
    ir_extra: &mut Vec<String>,
    slider_extra: &mut Vec<String>,
    led_extra: &mut Vec<String>,
    aime_extra: &mut Vec<String>,
    third_party_sections: &mut Vec<PreservedSection>,
) {
    let cleaned = source.strip_prefix('\u{feff}').unwrap_or(source);
    enum Current {
        None,
        Managed,
        Io3,
        Ir,
        Slider,
        Led,
        Aime,
        ThirdParty(usize),
    }

    let mut current = Current::None;

    for raw_line in cleaned.lines() {
        let trimmed = raw_line.trim();
        if let Some(rest) = trimmed.strip_prefix('[') {
            if let Some(end) = rest.find(']') {
                let raw_name = rest[..end].trim();
                let lower = raw_name.to_ascii_lowercase();
                if lower.is_empty() {
                    current = Current::None;
                } else if MANAGED_SECTIONS.contains(&lower.as_str()) {
                    current = Current::Managed;
                } else if lower == "io3" {
                    current = Current::Io3;
                } else if lower == "ir" {
                    current = Current::Ir;
                } else if lower == "slider" {
                    current = Current::Slider;
                } else if lower == "led" {
                    current = Current::Led;
                } else if lower == "aime" {
                    current = Current::Aime;
                } else if let Some(idx) = third_party_sections
                    .iter()
                    .position(|s| s.name.eq_ignore_ascii_case(raw_name))
                {
                    current = Current::ThirdParty(idx);
                } else {
                    third_party_sections.push(PreservedSection {
                        name: raw_name.to_owned(),
                        lines: Vec::new(),
                    });
                    current = Current::ThirdParty(third_party_sections.len() - 1);
                }
                continue;
            }
        }

        if trimmed.is_empty() {
            continue;
        }

        match current {
            Current::None | Current::Managed => {}
            Current::Io3 => {
                if let Some((key, _)) = trimmed.split_once('=') {
                    let lower = key.trim().to_ascii_lowercase();
                    if !matches!(
                        lower.as_str(),
                        "test"
                            | "service"
                            | "coin"
                            | "ir"
                            | "enable"
                            | "path"
                            | "path32"
                            | "path64"
                    ) {
                        io3_extra.push(trimmed.to_owned());
                    }
                }
            }
            Current::Ir => {
                if let Some((key, _)) = trimmed.split_once('=') {
                    let lower = key.trim().to_ascii_lowercase();
                    if !is_indexed_key(&lower, "ir", 1..=6)
                        && !matches!(lower.as_str(), "enable" | "path" | "path32" | "path64")
                    {
                        ir_extra.push(trimmed.to_owned());
                    }
                }
            }
            Current::Slider => {
                if let Some((key, _)) = trimmed.split_once('=') {
                    let lower = key.trim().to_ascii_lowercase();
                    if !is_indexed_key(&lower, "cell", 1..=32)
                        && !matches!(lower.as_str(), "enable" | "path" | "path32" | "path64")
                    {
                        slider_extra.push(trimmed.to_owned());
                    }
                }
            }
            Current::Led => {
                if let Some((key, _)) = trimmed.split_once('=') {
                    let lower = key.trim().to_ascii_lowercase();
                    if !MANAGED_LED_KEYS.contains(&lower.as_str()) {
                        led_extra.push(trimmed.to_owned());
                    }
                }
            }
            Current::Aime => {
                if let Some((key, _)) = trimmed.split_once('=') {
                    let lower = key.trim().to_ascii_lowercase();
                    if !MANAGED_AIME_KEYS.contains(&lower.as_str()) {
                        aime_extra.push(trimmed.to_owned());
                    }
                }
            }
            Current::ThirdParty(idx) => {
                third_party_sections[idx]
                    .lines
                    .push(raw_line.trim_end().to_owned());
            }
        }
    }
}

fn is_indexed_key(lower: &str, prefix: &str, range: std::ops::RangeInclusive<u32>) -> bool {
    lower
        .strip_prefix(prefix)
        .and_then(|rest| rest.parse::<u32>().ok())
        .is_some_and(|n| range.contains(&n))
}

fn read_u16_le(bytes: &[u8], off: usize) -> Option<u16> {
    let slice = bytes.get(off..off.checked_add(2)?)?;
    Some(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Option<u32> {
    let slice = bytes.get(off..off.checked_add(4)?)?;
    Some(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn read_cstr(bytes: &[u8], off: usize) -> Option<&str> {
    let rest = bytes.get(off..)?;
    let end = rest.iter().position(|&b| b == 0)?;
    std::str::from_utf8(&rest[..end]).ok()
}

struct PeSection {
    virtual_address: u32,
    virtual_size: u32,
    raw_offset: u32,
    raw_size: u32,
}

fn rva_to_file_offset(rva: u32, sections: &[PeSection]) -> Option<usize> {
    for sec in sections {
        let span = sec.virtual_size.max(sec.raw_size);
        let end = sec.virtual_address.checked_add(span)?;
        if rva >= sec.virtual_address && rva < end {
            let delta = rva - sec.virtual_address;
            if delta < sec.raw_size {
                return usize::try_from(sec.raw_offset.checked_add(delta)?).ok();
            }
        }
    }
    None
}

fn check_nico_exports(bytes: &[u8]) -> bool {
    let Some(magic) = read_u16_le(bytes, 0) else {
        return false;
    };
    if magic != IMAGE_DOS_SIGNATURE {
        return false;
    }
    let Some(pe_off_u32) = read_u32_le(bytes, 0x3C) else {
        return false;
    };
    let Ok(pe_off) = usize::try_from(pe_off_u32) else {
        return false;
    };
    if read_u32_le(bytes, pe_off) != Some(IMAGE_NT_SIGNATURE) {
        return false;
    }

    let file_header = pe_off.checked_add(4);
    let Some(file_header) = file_header else {
        return false;
    };
    let (Some(num_sections), Some(opt_size)) = (
        read_u16_le(bytes, file_header + 2),
        read_u16_le(bytes, file_header + 16),
    ) else {
        return false;
    };
    let opt_off = file_header + 20;
    let Some(opt_magic) = read_u16_le(bytes, opt_off) else {
        return false;
    };
    let (num_rva_off, data_dir_off) = match opt_magic {
        IMAGE_NT_OPTIONAL_HDR32_MAGIC => (opt_off + 92, opt_off + 96),
        IMAGE_NT_OPTIONAL_HDR64_MAGIC => (opt_off + 108, opt_off + 112),
        _ => return false,
    };
    let Some(num_rvas) = read_u32_le(bytes, num_rva_off) else {
        return false;
    };
    if num_rvas == 0 {
        return false;
    }
    let Some(export_rva) = read_u32_le(bytes, data_dir_off) else {
        return false;
    };
    if export_rva == 0 {
        return false;
    }

    let Some(sec_table_off) = opt_off.checked_add(usize::from(opt_size)) else {
        return false;
    };
    let mut sections = Vec::with_capacity(usize::from(num_sections));
    for i in 0..usize::from(num_sections) {
        let Some(off) = sec_table_off.checked_add(i * 40) else {
            return false;
        };
        let (Some(virtual_size), Some(virtual_address), Some(raw_size), Some(raw_offset)) = (
            read_u32_le(bytes, off + 8),
            read_u32_le(bytes, off + 12),
            read_u32_le(bytes, off + 16),
            read_u32_le(bytes, off + 20),
        ) else {
            return false;
        };
        sections.push(PeSection {
            virtual_address,
            virtual_size,
            raw_offset,
            raw_size,
        });
    }

    let Some(export_off) = rva_to_file_offset(export_rva, &sections) else {
        return false;
    };
    if let Some(name_rva) = read_u32_le(bytes, export_off + 12) {
        if let Some(name_off) = rva_to_file_offset(name_rva, &sections) {
            if let Some(dll_name) = read_cstr(bytes, name_off) {
                if dll_name.eq_ignore_ascii_case("nicochuniio.dll") {
                    return true;
                }
            }
        }
    }

    let (Some(num_names), Some(names_rva)) = (
        read_u32_le(bytes, export_off + 24),
        read_u32_le(bytes, export_off + 32),
    ) else {
        return false;
    };
    let Some(names_off) = rva_to_file_offset(names_rva, &sections) else {
        return false;
    };

    let mut has_jvs_init = false;
    let mut hits = HashSet::new();
    let max_names = usize::try_from(num_names).unwrap_or(0).min(4096);
    for i in 0..max_names {
        let Some(entry_off) = names_off.checked_add(i * 4) else {
            break;
        };
        let Some(name_rva) = read_u32_le(bytes, entry_off) else {
            break;
        };
        let Some(name_off) = rva_to_file_offset(name_rva, &sections) else {
            continue;
        };
        let Some(name) = read_cstr(bytes, name_off) else {
            continue;
        };
        if name == "chuni_io_jvs_init" {
            has_jvs_init = true;
        } else if NICO_UNIQUE_EXPORTS.contains(&name) {
            hits.insert(name);
        }
        if has_jvs_init && hits.len() >= 2 {
            return true;
        }
    }
    false
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn to_utf16le(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() * 2);
    for unit in text.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

fn check_nico_strings(bytes: &[u8]) -> bool {
    contains_bytes(bytes, &to_utf16le(".\\segatools.ini"))
        && contains_bytes(bytes, &to_utf16le("baudRate"))
        && contains_bytes(bytes, &to_utf16le("autoReconnect"))
        && contains_bytes(bytes, b"VID_0CA3")
        && contains_bytes(bytes, b"PID_0021")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_fake_pe_with_exports(dll_name: &str, exports: &[&str]) -> Vec<u8> {
        let mut buf = vec![0u8; 0x800];
        // DOS header
        buf[0..2].copy_from_slice(&IMAGE_DOS_SIGNATURE.to_le_bytes());
        let pe_off = 0x80usize;
        buf[0x3C..0x40].copy_from_slice(&(pe_off as u32).to_le_bytes());
        // NT signature + FileHeader (1 section, opt header size 0xE0)
        buf[pe_off..pe_off + 4].copy_from_slice(&IMAGE_NT_SIGNATURE.to_le_bytes());
        let fh = pe_off + 4;
        buf[fh + 2..fh + 4].copy_from_slice(&1u16.to_le_bytes());
        buf[fh + 16..fh + 18].copy_from_slice(&0xE0u16.to_le_bytes());
        // OptionalHeader PE32
        let opt = fh + 20;
        buf[opt..opt + 2].copy_from_slice(&IMAGE_NT_OPTIONAL_HDR32_MAGIC.to_le_bytes());
        buf[opt + 92..opt + 96].copy_from_slice(&16u32.to_le_bytes());
        // Export data directory -> RVA 0x1000
        let export_rva = 0x1000u32;
        buf[opt + 96..opt + 100].copy_from_slice(&export_rva.to_le_bytes());
        buf[opt + 100..opt + 104].copy_from_slice(&0x400u32.to_le_bytes());
        // Section header #0: VA 0x1000, VSize 0x600, RawOff 0x200, RawSize 0x600
        let sec = opt + 0xE0;
        buf[sec + 8..sec + 12].copy_from_slice(&0x600u32.to_le_bytes());
        buf[sec + 12..sec + 16].copy_from_slice(&export_rva.to_le_bytes());
        buf[sec + 16..sec + 20].copy_from_slice(&0x600u32.to_le_bytes());
        buf[sec + 20..sec + 24].copy_from_slice(&0x200u32.to_le_bytes());

        // Export directory at file offset 0x200 (RVA 0x1000)
        let exp = 0x200usize;
        let names_table_off = exp + 0x40;
        let mut cursor = names_table_off + exports.len() * 4;

        let dll_name_rva = export_rva + (cursor - exp) as u32;
        buf[cursor..cursor + dll_name.len()].copy_from_slice(dll_name.as_bytes());
        cursor += dll_name.len() + 1;

        buf[exp + 12..exp + 16].copy_from_slice(&dll_name_rva.to_le_bytes());
        buf[exp + 24..exp + 28].copy_from_slice(&(exports.len() as u32).to_le_bytes());
        buf[exp + 32..exp + 36].copy_from_slice(&(export_rva + 0x40).to_le_bytes());

        for (idx, name) in exports.iter().enumerate() {
            let name_rva = export_rva + (cursor - exp) as u32;
            let entry_off = names_table_off + idx * 4;
            buf[entry_off..entry_off + 4].copy_from_slice(&name_rva.to_le_bytes());
            buf[cursor..cursor + name.len()].copy_from_slice(name.as_bytes());
            cursor += name.len() + 1;
        }
        buf
    }

    #[test]
    fn detects_nico_by_export_name_or_unique_symbols_or_strings() {
        let by_name = build_fake_pe_with_exports("nicochuniio.dll", &["chuni_io_jvs_init"]);
        assert!(is_nico_chuniio_bytes(&by_name));

        let by_symbols = build_fake_pe_with_exports(
            "renamed.dll",
            &["chuni_io_jvs_init", "io4_JVS_FSM", "io4_switches_to_beams"],
        );
        assert!(is_nico_chuniio_bytes(&by_symbols));

        let mut by_strings = Vec::new();
        by_strings.extend_from_slice(&to_utf16le(".\\segatools.ini"));
        by_strings.extend_from_slice(&to_utf16le("baudRate"));
        by_strings.extend_from_slice(&to_utf16le("autoReconnect"));
        by_strings.extend_from_slice(b"VID_0CA3 PID_0021");
        assert!(is_nico_chuniio_bytes(&by_strings));

        let unrelated = build_fake_pe_with_exports(
            "other_chuniio.dll",
            &["chuni_io_jvs_init", "chuni_io_jvs_poll"],
        );
        assert!(!is_nico_chuniio_bytes(&unrelated));
        assert!(!is_nico_chuniio_bytes(b"not a pe file"));
    }

    #[test]
    fn renders_compat_ini_strips_managed_and_syncs_keys() {
        let mut cfg = Config::default();
        cfg.cabinet.controller = ControllerMode::Dll("nico.dll".to_owned());
        cfg.cabinet.test_key = VirtualKey::new(0x74); // F5
        cfg.cabinet.service_key = VirtualKey::new(0x75); // F6
        cfg.cabinet.coin_key = VirtualKey::new(0x76); // F7
        let exp = ExplicitFlags::default();

        let existing = "\
[dns]
default=old.example.com
[keychip]
id=A69E-01A88888888
[netenv]
enable=1
[vfs]
amfs=amfs
[chuniio]
path=nico.dll
[aime]
enable=1
[gfx]
windowed=1
[io3]
test=0x70
customFlag=1
[nico]
port=COM7
baudRate=230400
[brokenithm]
; keep user comment
port=52468
";
        let rendered = render_compat_segatools_ini(&cfg, &exp, Some(existing), true).unwrap();
        assert!(rendered.starts_with("; 此文件由 AppleChu 自动同步"));
        for forbidden in [
            "[dns]",
            "[keychip]",
            "[netenv]",
            "[vfs]",
            "[chuniio]",
            "[aime]",
            "[gfx]",
        ] {
            assert!(!rendered.contains(forbidden), "不应包含 {forbidden}");
        }
        assert!(rendered.contains("test=0x74"));
        assert!(rendered.contains("service=0x75"));
        assert!(rendered.contains("coin=0x76"));
        // is_nico 且未显式配置 Ir 时自动保持 0xAA
        assert!(rendered.contains("ir=0xAA"));
        assert!(rendered.contains("customFlag=1"));
        // 保留已有 [nico] 而不是覆盖为默认值
        assert!(rendered.contains("[nico]\nport=COM7\nbaudRate=230400\n"));
        assert!(!rendered.contains("port=COM1"));
        assert!(rendered.contains("[brokenithm]\n; keep user comment\nport=52468\n"));
    }

    #[test]
    fn respects_explicit_ir_and_adds_default_nico_section_when_missing() {
        let mut cfg = Config::default();
        cfg.cabinet.controller = ControllerMode::Dll("nico.dll".to_owned());
        cfg.advanced.keys.ir = VirtualKey::new(0x00);
        let mut exp = ExplicitFlags::default();
        exp.mark("Advanced.Keys.Ir");

        let rendered = render_compat_segatools_ini(&cfg, &exp, None, true).unwrap();
        assert!(rendered.contains("ir=0x00"));
        assert!(rendered.contains("[nico]\nbaudRate=115200\nport=COM1\n"));
    }

    #[test]
    fn aime_only_skips_empty_ini_but_keeps_third_party_section() {
        let mut cfg = Config::default();
        cfg.cabinet.aime = AimeMode::Dll("hinata.dll".to_owned());
        let exp = ExplicitFlags::default();

        assert!(render_compat_segatools_ini(&cfg, &exp, None, false).is_none());

        let existing = "[dns]\ndefault=play.example.com\n[hinata]\nfoo=bar\n";
        let rendered = render_compat_segatools_ini(&cfg, &exp, Some(existing), false).unwrap();
        assert!(!rendered.contains("\n[dns]\n"));
        assert!(!rendered.contains("\n[io3]\n"));
        assert!(rendered.contains("[hinata]\nfoo=bar\n"));
    }

    #[test]
    fn preserves_unmanaged_led_and_aime_keys_selectively() {
        let mut cfg = Config::default();
        cfg.cabinet.controller = ControllerMode::Dll("brokenithm.dll".to_owned());
        let exp = ExplicitFlags::default();

        let existing = "\
[led]
enable=1
cabLedOutputPipe=1
serialPort=COM6
port=COM8
rate=115200
[aime]
enable=1
highBaud=1
aimePath=DEVICE\\custom.txt
scan=0x0D
";
        // 非外部 Aime DLL 时不输出 [aime]，但外部控制器保留 [led] 非托管键
        let rendered_no_aime =
            render_compat_segatools_ini(&cfg, &exp, Some(existing), false).unwrap();
        assert!(rendered_no_aime.contains("[led]\nport=COM8\nrate=115200\n"));
        assert!(!rendered_no_aime.contains("cabLedOutputPipe"));
        assert!(!rendered_no_aime.contains("serialPort"));
        assert!(!rendered_no_aime.contains("\n[aime]\n"));

        // 仅使用外部 Aime DLL 时保留 [aime] 非托管键并剔除 enable/highBaud
        let mut aime_cfg = Config::default();
        aime_cfg.cabinet.aime = AimeMode::Dll("aimeio.dll".to_owned());
        let rendered_aime =
            render_compat_segatools_ini(&aime_cfg, &exp, Some(existing), false).unwrap();
        assert!(rendered_aime.contains("[aime]\naimePath=DEVICE\\custom.txt\nscan=0x0D\n"));
        assert!(!rendered_aime.contains("highBaud"));
        assert!(!rendered_aime.contains("\n[led]\n"));
    }
}
