//! 外部 IO DLL 的 PE 架构检测与配置槽位位数校验（供配置工具、游戏 DLL 与 AM Daemon 共用）。

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use crate::schema::Config;
use crate::types::{AimeMode, ControllerMode};

const IMAGE_DOS_SIGNATURE: u16 = 0x5A4D;
const IMAGE_NT_SIGNATURE: u32 = 0x0000_4550;
const IMAGE_FILE_MACHINE_I386: u16 = 0x014C;
const IMAGE_FILE_MACHINE_AMD64: u16 = 0x8664;
const IMAGE_FILE_MACHINE_ARM64: u16 = 0xAA64;
const DOS_HEADER_SIZE: usize = 64;
const PE_OFFSET_FIELD: usize = 0x3C;

/// PE 文件头中的目标处理器架构。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DllArch {
    X86,
    X64,
    Arm64,
    Other(u16),
}

impl DllArch {
    pub fn from_machine(machine: u16) -> Self {
        match machine {
            IMAGE_FILE_MACHINE_I386 => Self::X86,
            IMAGE_FILE_MACHINE_AMD64 => Self::X64,
            IMAGE_FILE_MACHINE_ARM64 => Self::Arm64,
            other => Self::Other(other),
        }
    }

    pub fn label(self) -> String {
        match self {
            Self::X86 => "32 位 (x86)".to_owned(),
            Self::X64 => "64 位 (x64)".to_owned(),
            Self::Arm64 => "ARM64".to_owned(),
            Self::Other(machine) => format!("未知架构 (0x{machine:04X})"),
        }
    }
}

/// 单个文件的 PE 架构检测结果。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PeArchInspection {
    Arch(DllArch),
    NotPe,
    Missing,
    IoError,
}

/// 外部 IO DLL 对应的配置槽位。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IoDllSlot {
    Aime,
    ControllerSingle,
    ChuniIo32,
    ChuniIo64,
}

impl IoDllSlot {
    pub fn expected_arch(self) -> DllArch {
        match self {
            // AimeIO 运行在 64 位 amdaemon.exe 中，分离模式的 64 位侧同样如此
            Self::Aime | Self::ChuniIo64 => DllArch::X64,
            // 单 DLL 模式由 32 位 chusanApp.exe 加载并通过 chu2to3 转发 JVS
            Self::ControllerSingle | Self::ChuniIo32 => DllArch::X86,
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            Self::Aime => "外部 AimeIO DLL",
            Self::ControllerSingle => "外部 ChuniIO DLL",
            Self::ChuniIo32 => "32 位 ChuniIO DLL",
            Self::ChuniIo64 => "64 位 ChuniIO DLL",
        }
    }
}

/// 外部 IO DLL 静态检测发现的问题类型。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IoDllIssueKind {
    WrongArch { expected: DllArch, actual: DllArch },
    InvalidPe,
}

/// 单条外部 IO DLL 架构/格式异常记录。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct IoDllIssue {
    pub slot: IoDllSlot,
    pub configured_path: String,
    pub resolved_path: PathBuf,
    pub kind: IoDllIssueKind,
}

impl IoDllIssue {
    pub fn message(&self) -> String {
        match self.kind {
            IoDllIssueKind::WrongArch { expected, actual } => {
                if self.slot == IoDllSlot::ChuniIo64 && actual == DllArch::X86 {
                    format!(
                        "{}（{}）为 {}，需要 {} DLL；若只有一个 32 位 DLL，请改用「外部 ChuniIO DLL」模式",
                        self.slot.display_name(),
                        self.configured_path,
                        actual.label(),
                        expected.label()
                    )
                } else {
                    format!(
                        "{}（{}）为 {}，需要 {} DLL",
                        self.slot.display_name(),
                        self.configured_path,
                        actual.label(),
                        expected.label()
                    )
                }
            }
            IoDllIssueKind::InvalidPe => format!(
                "{}（{}）不是有效的 Windows DLL 文件",
                self.slot.display_name(),
                self.configured_path
            ),
        }
    }

    pub fn inline_message(&self) -> String {
        match self.kind {
            IoDllIssueKind::WrongArch { expected, actual } => {
                if self.slot == IoDllSlot::ChuniIo64 && actual == DllArch::X86 {
                    format!(
                        "当前文件为 {}，需要 {} DLL；若只有一个 32 位 DLL，请改用「外部 ChuniIO DLL」模式",
                        actual.label(),
                        expected.label()
                    )
                } else {
                    format!(
                        "当前文件为 {}，需要 {} DLL",
                        actual.label(),
                        expected.label()
                    )
                }
            }
            IoDllIssueKind::InvalidPe => "该文件不是有效的 Windows DLL".to_owned(),
        }
    }
}

/// 从内存字节解析 PE 文件的目标架构，无效或截断时返回 `None`。
pub fn inspect_pe_arch_bytes(bytes: &[u8]) -> Option<DllArch> {
    if bytes.len() < DOS_HEADER_SIZE {
        return None;
    }
    if u16::from_le_bytes([bytes[0], bytes[1]]) != IMAGE_DOS_SIGNATURE {
        return None;
    }
    let pe_offset = usize::try_from(u32::from_le_bytes([
        bytes[PE_OFFSET_FIELD],
        bytes[PE_OFFSET_FIELD + 1],
        bytes[PE_OFFSET_FIELD + 2],
        bytes[PE_OFFSET_FIELD + 3],
    ]))
    .ok()?;
    let header_end = pe_offset.checked_add(6)?;
    let header = bytes.get(pe_offset..header_end)?;
    if u32::from_le_bytes([header[0], header[1], header[2], header[3]]) != IMAGE_NT_SIGNATURE {
        return None;
    }
    let machine = u16::from_le_bytes([header[4], header[5]]);
    Some(DllArch::from_machine(machine))
}

/// 仅读取 PE DOS 头与 COFF Machine 字段来判断文件架构，避免把整个 DLL 读入内存。
pub fn inspect_pe_arch_file(path: &Path) -> PeArchInspection {
    let mut file = match File::open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return PeArchInspection::Missing;
        }
        Err(_) => return PeArchInspection::IoError,
    };

    let mut dos = [0u8; DOS_HEADER_SIZE];
    if let Err(err) = file.read_exact(&mut dos) {
        return if err.kind() == std::io::ErrorKind::UnexpectedEof {
            PeArchInspection::NotPe
        } else {
            PeArchInspection::IoError
        };
    }
    if u16::from_le_bytes([dos[0], dos[1]]) != IMAGE_DOS_SIGNATURE {
        return PeArchInspection::NotPe;
    }

    let pe_offset = u32::from_le_bytes([
        dos[PE_OFFSET_FIELD],
        dos[PE_OFFSET_FIELD + 1],
        dos[PE_OFFSET_FIELD + 2],
        dos[PE_OFFSET_FIELD + 3],
    ]);
    if file.seek(SeekFrom::Start(u64::from(pe_offset))).is_err() {
        return PeArchInspection::NotPe;
    }

    let mut nt_prefix = [0u8; 6];
    if let Err(err) = file.read_exact(&mut nt_prefix) {
        return if err.kind() == std::io::ErrorKind::UnexpectedEof {
            PeArchInspection::NotPe
        } else {
            PeArchInspection::IoError
        };
    }
    if u32::from_le_bytes([nt_prefix[0], nt_prefix[1], nt_prefix[2], nt_prefix[3]])
        != IMAGE_NT_SIGNATURE
    {
        return PeArchInspection::NotPe;
    }
    let machine = u16::from_le_bytes([nt_prefix[4], nt_prefix[5]]);
    PeArchInspection::Arch(DllArch::from_machine(machine))
}

/// 将配置中填写的外部 IO DLL 路径解析为文件系统路径。
pub fn resolve_io_dll_path(base_dir: &Path, raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    #[cfg(not(windows))]
    let normalized = trimmed.replace('\\', "/");
    #[cfg(not(windows))]
    let candidate = Path::new(&normalized);
    #[cfg(windows)]
    let candidate = Path::new(trimmed);

    if candidate.is_absolute() {
        candidate.to_path_buf()
    } else {
        base_dir.join(candidate)
    }
}

/// 检查当前激活配置下所有外部 IO DLL 的 PE 架构是否与宿主进程匹配。
/// 文件不存在或读取失败（如权限错误）不在此处报错，交由后续加载阶段处理。
pub fn inspect_configured_io_dlls(base_dir: &Path, config: &Config) -> Vec<IoDllIssue> {
    let mut targets: Vec<(IoDllSlot, &str)> = Vec::new();
    if let AimeMode::Dll(path) = &config.cabinet.aime {
        targets.push((IoDllSlot::Aime, path.as_str()));
    }
    match &config.cabinet.controller {
        ControllerMode::Dll(path) => {
            targets.push((IoDllSlot::ControllerSingle, path.as_str()));
        }
        ControllerMode::Split => {
            if let Some(path) = config.cabinet.chuniio32.as_deref() {
                targets.push((IoDllSlot::ChuniIo32, path));
            }
            if let Some(path) = config.cabinet.chuniio64.as_deref() {
                targets.push((IoDllSlot::ChuniIo64, path));
            }
        }
        ControllerMode::Keyboard | ControllerMode::Native => {}
    }

    let mut issues = Vec::new();
    for (slot, raw) in targets {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let resolved_path = resolve_io_dll_path(base_dir, trimmed);
        match inspect_pe_arch_file(&resolved_path) {
            PeArchInspection::Arch(actual) => {
                let expected = slot.expected_arch();
                if actual != expected {
                    issues.push(IoDllIssue {
                        slot,
                        configured_path: trimmed.to_owned(),
                        resolved_path,
                        kind: IoDllIssueKind::WrongArch { expected, actual },
                    });
                }
            }
            PeArchInspection::NotPe => issues.push(IoDllIssue {
                slot,
                configured_path: trimmed.to_owned(),
                resolved_path,
                kind: IoDllIssueKind::InvalidPe,
            }),
            PeArchInspection::Missing | PeArchInspection::IoError => {}
        }
    }
    issues
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn fake_pe(machine: u16) -> Vec<u8> {
        let mut buf = vec![0u8; 0x100];
        buf[0..2].copy_from_slice(&IMAGE_DOS_SIGNATURE.to_le_bytes());
        let pe_off = 0x80u32;
        buf[PE_OFFSET_FIELD..PE_OFFSET_FIELD + 4].copy_from_slice(&pe_off.to_le_bytes());
        let off = pe_off as usize;
        buf[off..off + 4].copy_from_slice(&IMAGE_NT_SIGNATURE.to_le_bytes());
        buf[off + 4..off + 6].copy_from_slice(&machine.to_le_bytes());
        buf
    }

    fn temp_dir(case: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("系统时间必须有效")
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "applechu-dll-arch-{case}-{}-{nonce}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("必须能创建测试目录");
        dir
    }

    #[test]
    fn parses_known_and_unknown_pe_machines() {
        assert_eq!(
            inspect_pe_arch_bytes(&fake_pe(IMAGE_FILE_MACHINE_I386)),
            Some(DllArch::X86)
        );
        assert_eq!(
            inspect_pe_arch_bytes(&fake_pe(IMAGE_FILE_MACHINE_AMD64)),
            Some(DllArch::X64)
        );
        assert_eq!(
            inspect_pe_arch_bytes(&fake_pe(IMAGE_FILE_MACHINE_ARM64)),
            Some(DllArch::Arm64)
        );
        assert_eq!(
            inspect_pe_arch_bytes(&fake_pe(0x01C0)),
            Some(DllArch::Other(0x01C0))
        );
        assert_eq!(DllArch::X86.label(), "32 位 (x86)");
        assert_eq!(DllArch::X64.label(), "64 位 (x64)");
        assert_eq!(DllArch::Arm64.label(), "ARM64");
        assert_eq!(DllArch::Other(0x01C0).label(), "未知架构 (0x01C0)");
    }

    #[test]
    fn handles_non_pe_truncated_and_missing_files() {
        let dir = temp_dir("invalid");

        assert_eq!(inspect_pe_arch_bytes(b"MZ"), None);
        assert_eq!(inspect_pe_arch_bytes(b"not a pe file at all"), None);
        let mut bad_lfanew = vec![0u8; DOS_HEADER_SIZE];
        bad_lfanew[0..2].copy_from_slice(&IMAGE_DOS_SIGNATURE.to_le_bytes());
        bad_lfanew[PE_OFFSET_FIELD..PE_OFFSET_FIELD + 4].copy_from_slice(&0xFFFF_u32.to_le_bytes());
        assert_eq!(inspect_pe_arch_bytes(&bad_lfanew), None);

        let missing = dir.join("missing.dll");
        assert_eq!(inspect_pe_arch_file(&missing), PeArchInspection::Missing);

        let truncated = dir.join("truncated.dll");
        fs::write(&truncated, b"MZ").unwrap();
        assert_eq!(inspect_pe_arch_file(&truncated), PeArchInspection::NotPe);

        let bad_offset = dir.join("bad_offset.dll");
        fs::write(&bad_offset, &bad_lfanew).unwrap();
        assert_eq!(inspect_pe_arch_file(&bad_offset), PeArchInspection::NotPe);

        let text = dir.join("text.dll");
        fs::write(&text, b"hello world this is not a dll").unwrap();
        assert_eq!(inspect_pe_arch_file(&text), PeArchInspection::NotPe);

        let x86 = dir.join("io32.dll");
        fs::write(&x86, fake_pe(IMAGE_FILE_MACHINE_I386)).unwrap();
        assert_eq!(
            inspect_pe_arch_file(&x86),
            PeArchInspection::Arch(DllArch::X86)
        );

        let x64 = dir.join("io64.dll");
        fs::write(&x64, fake_pe(IMAGE_FILE_MACHINE_AMD64)).unwrap();
        assert_eq!(
            inspect_pe_arch_file(&x64),
            PeArchInspection::Arch(DllArch::X64)
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn validates_split_same_32bit_and_swapped_and_single_and_aime() {
        let dir = temp_dir("matrix");
        fs::write(dir.join("x86.dll"), fake_pe(IMAGE_FILE_MACHINE_I386)).unwrap();
        fs::write(dir.join("x64.dll"), fake_pe(IMAGE_FILE_MACHINE_AMD64)).unwrap();
        fs::write(dir.join("broken.dll"), b"not pe").unwrap();

        // 分离模式两边都选同一个 32 位 DLL
        let mut cfg = Config::default();
        cfg.cabinet.controller = ControllerMode::Split;
        cfg.cabinet.chuniio32 = Some("x86.dll".to_owned());
        cfg.cabinet.chuniio64 = Some("x86.dll".to_owned());
        let issues = inspect_configured_io_dlls(&dir, &cfg);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].slot, IoDllSlot::ChuniIo64);
        assert_eq!(
            issues[0].kind,
            IoDllIssueKind::WrongArch {
                expected: DllArch::X64,
                actual: DllArch::X86,
            }
        );
        assert!(issues[0].message().contains("改用「外部 ChuniIO DLL」模式"));
        assert!(issues[0]
            .inline_message()
            .contains("改用「外部 ChuniIO DLL」模式"));

        // 分离模式 32/64 互换
        cfg.cabinet.chuniio32 = Some("x64.dll".to_owned());
        cfg.cabinet.chuniio64 = Some("x86.dll".to_owned());
        let issues = inspect_configured_io_dlls(&dir, &cfg);
        assert_eq!(issues.len(), 2);
        assert_eq!(issues[0].slot, IoDllSlot::ChuniIo32);
        assert_eq!(issues[1].slot, IoDllSlot::ChuniIo64);

        // 分离模式正确配置
        cfg.cabinet.chuniio32 = Some("x86.dll".to_owned());
        cfg.cabinet.chuniio64 = Some("x64.dll".to_owned());
        assert!(inspect_configured_io_dlls(&dir, &cfg).is_empty());

        // 单 DLL 模式误填 64 位 DLL
        cfg.cabinet.controller = ControllerMode::Dll("x64.dll".to_owned());
        let issues = inspect_configured_io_dlls(&dir, &cfg);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].slot, IoDllSlot::ControllerSingle);
        assert_eq!(
            issues[0].kind,
            IoDllIssueKind::WrongArch {
                expected: DllArch::X86,
                actual: DllArch::X64,
            }
        );
        assert!(!issues[0].message().contains("改用「外部 ChuniIO DLL」模式"));

        // 非激活模式忽略残留的 chuniio32/chuniio64
        cfg.cabinet.controller = ControllerMode::Keyboard;
        cfg.cabinet.chuniio32 = Some("broken.dll".to_owned());
        cfg.cabinet.chuniio64 = Some("x86.dll".to_owned());
        assert!(inspect_configured_io_dlls(&dir, &cfg).is_empty());

        // AimeIO 误填 32 位 DLL
        cfg.cabinet.aime = AimeMode::Dll("x86.dll".to_owned());
        let issues = inspect_configured_io_dlls(&dir, &cfg);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].slot, IoDllSlot::Aime);

        // 无效 PE 文件报 InvalidPe
        cfg.cabinet.aime = AimeMode::Dll("broken.dll".to_owned());
        let issues = inspect_configured_io_dlls(&dir, &cfg);
        assert_eq!(issues.len(), 1);
        assert_eq!(issues[0].kind, IoDllIssueKind::InvalidPe);
        assert!(issues[0].message().contains("不是有效的 Windows DLL 文件"));
        assert_eq!(issues[0].inline_message(), "该文件不是有效的 Windows DLL");

        // 缺失文件忽略
        cfg.cabinet.aime = AimeMode::Dll("nonexistent.dll".to_owned());
        assert!(inspect_configured_io_dlls(&dir, &cfg).is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
