//! `aime.txt` / `felica.txt` 卡号文件的行解析与原地替换，供运行时与配置工具共用。

use std::ops::Range;

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";
const FULLWIDTH_SPACE: &[u8] = "\u{3000}".as_bytes();

/// 从原始文件字节中提取到的首条有效卡号及其在原字节切片中的范围。
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParsedCard {
    /// 规范化后的连续数字文本（FeliCa 统一为大写）。
    pub text: String,
    /// 该卡号在原始文件字节切片中的 `[start..end)` 范围，便于原地替换时保留周围内容。
    pub span: Range<usize>,
}

/// 查找第一行有效的 20 位 Aime 十进制卡号。
pub fn find_aime_card(bytes: &[u8]) -> Option<ParsedCard> {
    find_card(bytes, 20, false)
}

/// 解析第一行有效的 Aime 卡号并打包为 10 字节 BCD。
pub fn parse_aime_id(bytes: &[u8]) -> Option<[u8; 10]> {
    let card = find_aime_card(bytes)?;
    let digits = card.text.as_bytes();
    let mut id = [0u8; 10];
    for (idx, byte) in id.iter_mut().enumerate() {
        *byte = ((digits[idx * 2] - b'0') << 4) | (digits[idx * 2 + 1] - b'0');
    }
    Some(id)
}

/// 查找第一行有效的 16 位 FeliCa 十六进制卡号。
pub fn find_felica_card(bytes: &[u8]) -> Option<ParsedCard> {
    find_card(bytes, 16, true)
}

/// 解析第一行有效的 FeliCa 卡号并打包为 8 字节大端 IDm。
pub fn parse_felica_id(bytes: &[u8]) -> Option<[u8; 8]> {
    let card = find_felica_card(bytes)?;
    let digits = card.text.as_bytes();
    let mut id = [0u8; 8];
    for (idx, byte) in id.iter_mut().enumerate() {
        *byte = (hex_nibble(digits[idx * 2]) << 4) | hex_nibble(digits[idx * 2 + 1]);
    }
    Some(id)
}

/// 原地替换文件中的第一条有效 Aime 卡号，保留 BOM、行尾、注释、非 UTF-8 字节及其他备用卡号行。
pub fn replace_aime_card(existing: &[u8], new_card: &str) -> Option<Vec<u8>> {
    let card = find_aime_card(existing)?;
    let mut out =
        Vec::with_capacity(existing.len() - card.span.len() + new_card.len());
    out.extend_from_slice(&existing[..card.span.start]);
    out.extend_from_slice(new_card.as_bytes());
    out.extend_from_slice(&existing[card.span.end..]);
    Some(out)
}

/// 判断字节切片是否仅包含可选 UTF-8 BOM 和空白字符（空文件可安全自动生成卡号）。
pub fn is_blank_card_file(bytes: &[u8]) -> bool {
    let mut rest = bytes.strip_prefix(UTF8_BOM).unwrap_or(bytes);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix(FULLWIDTH_SPACE) {
            rest = after;
        } else if rest[0].is_ascii_whitespace() {
            rest = &rest[1..];
        } else {
            return false;
        }
    }
    true
}

fn find_card(bytes: &[u8], digit_count: usize, allow_hex: bool) -> Option<ParsedCard> {
    // 直接按字节扫描，兼容 Windows 常见的 GBK/Shift-JIS 注释而不破坏替换偏移；
    // 涉及的 ASCII 标记字节（# ; / - 空格 制表符）均 < 0x40，不会命中多字节尾字节。
    let mut offset = if bytes.starts_with(UTF8_BOM) {
        UTF8_BOM.len()
    } else {
        0
    };

    while offset < bytes.len() {
        let rel_end = bytes[offset..]
            .iter()
            .position(|&b| b == b'\n')
            .unwrap_or(bytes.len() - offset);
        let mut line = &bytes[offset..offset + rel_end];
        if line.ends_with(b"\r") {
            line = &line[..line.len() - 1];
        }
        if let Some(parsed) = parse_line(line, offset, digit_count, allow_hex) {
            return Some(parsed);
        }
        offset += rel_end + 1;
    }
    None
}

fn parse_line(
    line: &[u8],
    line_start: usize,
    digit_count: usize,
    allow_hex: bool,
) -> Option<ParsedCard> {
    let active = strip_inline_comment(line);
    let lead = skip_leading_space(active);
    let content = &active[lead..];
    if content.is_empty() {
        return None;
    }

    let is_digit = |b: u8| {
        if allow_hex {
            b.is_ascii_hexdigit()
        } else {
            b.is_ascii_digit()
        }
    };

    // 首字符必须是合法数字，直接跳过无符号说明行或前导负号等无效前缀
    if !is_digit(content[0]) {
        return None;
    }

    let mut digits = String::with_capacity(digit_count);
    let mut pos = 0;
    while pos < content.len() {
        let b = content[pos];
        if is_digit(b) {
            digits.push(b.to_ascii_uppercase() as char);
            pos += 1;
            if digits.len() == digit_count {
                let tail = &content[pos..];
                // 仅当末尾为空或紧跟空白时认定命中，避免将 21 位笔误或粘连文本静默截断
                if tail.is_empty() || starts_with_space(tail) {
                    return Some(ParsedCard {
                        text: digits,
                        span: (line_start + lead)..(line_start + lead + pos),
                    });
                }
                return None;
            }
        } else if matches!(b, b' ' | b'\t' | b'-') {
            pos += 1;
        } else {
            return None;
        }
    }
    None
}

fn strip_inline_comment(line: &[u8]) -> &[u8] {
    let mut i = 0;
    while i < line.len() {
        match line[i] {
            b'#' | b';' => return &line[..i],
            b'/' if line.get(i + 1) == Some(&b'/') => return &line[..i],
            b'-' if line.get(i + 1) == Some(&b'-') => return &line[..i],
            _ => i += 1,
        }
    }
    line
}

fn skip_leading_space(mut slice: &[u8]) -> usize {
    let start_len = slice.len();
    while !slice.is_empty() {
        if matches!(slice[0], b' ' | b'\t') {
            slice = &slice[1..];
        } else if let Some(after) = slice.strip_prefix(FULLWIDTH_SPACE) {
            slice = after;
        } else {
            break;
        }
    }
    start_len - slice.len()
}

fn starts_with_space(slice: &[u8]) -> bool {
    matches!(slice.first(), Some(b' ' | b'\t')) || slice.starts_with(FULLWIDTH_SPACE)
}

fn hex_nibble(b: u8) -> u8 {
    match b {
        b'0'..=b'9' => b - b'0',
        b'A'..=b'F' => b - b'A' + 10,
        _ => unreachable!("已校验为大写十六进制字符"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CARD1: &str = "01234567890123456789";
    const CARD2: &str = "98765432109876543210";

    #[test]
    fn parses_single_line_variants_and_bom() {
        for input in [
            CARD1.as_bytes().to_vec(),
            format!("{CARD1}\n").into_bytes(),
            format!("{CARD1}\r\n").into_bytes(),
            format!("\u{feff}{CARD1}\r\n").into_bytes(),
            format!("  \t\u{3000}{CARD1}  ").into_bytes(),
        ] {
            let parsed = find_aime_card(&input).unwrap();
            assert_eq!(parsed.text, CARD1);
            assert_eq!(&input[parsed.span], CARD1.as_bytes());
        }

        assert_eq!(
            parse_aime_id(CARD1.as_bytes()),
            Some([0x01, 0x23, 0x45, 0x67, 0x89, 0x01, 0x23, 0x45, 0x67, 0x89])
        );
    }

    #[test]
    fn reads_first_line_when_swapping_two_cards() {
        let a = format!("{CARD1}\n{CARD2}\n");
        let b = format!("{CARD2}\r\n{CARD1}\r\n");
        assert_eq!(find_aime_card(a.as_bytes()).unwrap().text, CARD1);
        assert_eq!(find_aime_card(b.as_bytes()).unwrap().text, CARD2);
    }

    #[test]
    fn supports_full_line_and_inline_comments() {
        let input = format!(
            "# {CARD1}\n// 主卡注释\n; {CARD1}\n-- {CARD1}\n   {CARD2}#紧贴注释\n"
        );
        assert_eq!(find_aime_card(input.as_bytes()).unwrap().text, CARD2);

        for marker in ["#", "//", ";", "--"] {
            let line = format!("{CARD1} {marker} 主卡");
            assert_eq!(find_aime_card(line.as_bytes()).unwrap().text, CARD1);
            let tight = format!("{CARD1}{marker}主卡");
            assert_eq!(find_aime_card(tight.as_bytes()).unwrap().text, CARD1);
        }
    }

    #[test]
    fn skips_blank_plain_text_gbk_and_bad_length_lines() {
        let mut input = Vec::new();
        input.extend_from_slice(b"\r\n");
        input.extend_from_slice("主卡说明\n".as_bytes());
        input.extend_from_slice(b"\xD6\xF7\xBF\xA8\r\n"); // GBK: 主卡
        input.extend_from_slice(format!("备用 {CARD1}\n").as_bytes());
        input.extend_from_slice(b"1234567890123456789\n"); // 19 位
        input.extend_from_slice(b"123456789012345678901\n"); // 21 位
        input.extend_from_slice(format!("-{CARD1}\n").as_bytes());
        input.extend_from_slice(b"0123456789012345678a\n"); // 含 hex
        input.extend_from_slice(format!("{CARD1}abc\n").as_bytes());
        input.extend_from_slice(format!("{CARD2}\n").as_bytes());

        assert_eq!(find_aime_card(&input).unwrap().text, CARD2);
    }

    #[test]
    fn supports_grouped_digits_and_trailing_notes() {
        assert_eq!(
            find_aime_card(b"0123 4567 8901 2345 6789").unwrap().text,
            CARD1
        );
        assert_eq!(
            find_aime_card("0123-4567-8901-2345-6789 主卡".as_bytes())
                .unwrap()
                .text,
            CARD1
        );
        assert_eq!(
            find_aime_card(format!("{CARD1}\u{3000}主卡").as_bytes())
                .unwrap()
                .text,
            CARD1
        );
        assert_eq!(
            find_aime_card(format!("{CARD1} {CARD2}").as_bytes())
                .unwrap()
                .text,
            CARD1
        );
        // 不允许末尾多出 -0 等粘连内容
        assert_eq!(find_aime_card(b"0123-4567-8901-2345-6789-0"), None);
    }

    #[test]
    fn parses_felica_hex_ids() {
        let input = b"# old\n0123-4567-89ab-cdef // main\nfeca-b987-6543-210f\n";
        let parsed = find_felica_card(input).unwrap();
        assert_eq!(parsed.text, "0123456789ABCDEF");
        assert_eq!(
            parse_felica_id(input),
            Some([0x01, 0x23, 0x45, 0x67, 0x89, 0xAB, 0xCD, 0xEF])
        );
        assert_eq!(find_felica_card(b"0123456789abcde"), None);
        assert_eq!(find_felica_card(b"0123456789abcdef0"), None);
    }

    #[test]
    fn replace_aime_card_preserves_comments_bom_crlf_gbk_and_other_lines() {
        let mut raw = Vec::new();
        raw.extend_from_slice(UTF8_BOM);
        raw.extend_from_slice(b"# \xD6\xF7\xBF\xA8\r\n"); // GBK 注释
        raw.extend_from_slice(b"0123-4567-8901-2345-6789 # active\r\n");
        raw.extend_from_slice(format!("{CARD2} # backup\r\n").as_bytes());

        let updated = replace_aime_card(&raw, "11112222333344445555").unwrap();
        let mut expected = Vec::new();
        expected.extend_from_slice(UTF8_BOM);
        expected.extend_from_slice(b"# \xD6\xF7\xBF\xA8\r\n");
        expected.extend_from_slice(b"11112222333344445555 # active\r\n");
        expected.extend_from_slice(format!("{CARD2} # backup\r\n").as_bytes());
        assert_eq!(updated, expected);
    }

    #[test]
    fn blank_file_detection_handles_bom_and_whitespace() {
        assert!(is_blank_card_file(b""));
        assert!(is_blank_card_file("\u{feff} \t\r\n\u{3000}".as_bytes()));
        assert!(!is_blank_card_file(b"# comment\n"));
        assert!(!is_blank_card_file(b"invalid"));
    }
}
