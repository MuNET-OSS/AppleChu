//! Windows 兼容性标记（`HKCU\Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers`）纯文本解析与更新逻辑。

pub const LAYERS_KEY_PATH: &str =
    r"Software\Microsoft\Windows NT\CurrentVersion\AppCompatFlags\Layers";

/// “禁用全屏优化”对应的兼容性标记。
pub const DISABLE_FULLSCREEN_OPTIMIZATIONS: &str = "DISABLEDXMAXIMIZEDWINDOWEDMODE";

fn parse_flags(raw: Option<&str>) -> Vec<&str> {
    raw.unwrap_or_default()
        .split([' ', '\t', '\r', '\n'])
        .filter(|item| !item.is_empty() && *item != "~")
        .collect()
}

/// 判断兼容性标记字符串中是否精确包含指定标记（不区分大小写）。
pub fn contains_flag(raw: Option<&str>, flag: &str) -> bool {
    parse_flags(raw)
        .into_iter()
        .any(|item| item.eq_ignore_ascii_case(flag))
}

/// 在原有兼容性标记中追加指定标记，保留其他标记与是否有 `~ ` 前缀的既有写法。
pub fn add_flag_to_value(raw: Option<&str>, flag: &str) -> String {
    if contains_flag(raw, flag) {
        return raw.unwrap_or_default().to_owned();
    }
    let mut flags = parse_flags(raw);
    flags.push(flag);
    // 手动写进注册表的值可能没有 "~" 前缀，保持它原来的写法
    let tilde = if raw.is_none_or(|value| value.contains('~')) {
        "~ "
    } else {
        ""
    };
    format!("{tilde}{}", flags.join(" "))
}

/// 从原有兼容性标记中移除指定标记（不区分大小写）；若无剩余标记则返回 `None` 表示应删除该注册表值。
pub fn remove_flag_from_value(raw: Option<&str>, flag: &str) -> Option<String> {
    let raw = raw?;
    let flags: Vec<&str> = parse_flags(Some(raw))
        .into_iter()
        .filter(|item| !item.eq_ignore_ascii_case(flag))
        .collect();
    if flags.is_empty() {
        return None;
    }
    let tilde = if raw.contains('~') { "~ " } else { "" };
    Some(format!("{tilde}{}", flags.join(" ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FLAG: &str = DISABLE_FULLSCREEN_OPTIMIZATIONS;

    #[test]
    fn contains_flag_matches_exact_token_case_insensitively() {
        assert!(!contains_flag(None, FLAG));
        assert!(!contains_flag(Some(""), FLAG));
        assert!(!contains_flag(Some("~"), FLAG));
        assert!(!contains_flag(
            Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE_EXTRA"),
            FLAG
        ));
        assert!(contains_flag(
            Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE"),
            FLAG
        ));
        assert!(contains_flag(Some("DISABLEDXMAXIMIZEDWINDOWEDMODE"), FLAG));
        assert!(contains_flag(
            Some("~ HIGHDPIAWARE disabledxmaximizedwindowedmode RUNASADMIN"),
            FLAG
        ));
    }

    #[test]
    fn add_flag_to_value_preserves_existing_flags_and_style() {
        assert_eq!(add_flag_to_value(None, FLAG), format!("~ {FLAG}"));
        assert_eq!(
            add_flag_to_value(Some("~ HIGHDPIAWARE"), FLAG),
            format!("~ HIGHDPIAWARE {FLAG}")
        );
        assert_eq!(
            add_flag_to_value(Some("HIGHDPIAWARE"), FLAG),
            format!("HIGHDPIAWARE {FLAG}")
        );
        let existing = format!("~ HIGHDPIAWARE {FLAG}");
        assert_eq!(add_flag_to_value(Some(&existing), FLAG), existing);
    }

    #[test]
    fn remove_flag_from_value_drops_empty_and_preserves_others() {
        assert_eq!(remove_flag_from_value(None, FLAG), None);
        assert_eq!(remove_flag_from_value(Some("~"), FLAG), None);
        assert_eq!(
            remove_flag_from_value(Some("~ DISABLEDXMAXIMIZEDWINDOWEDMODE"), FLAG),
            None
        );
        assert_eq!(
            remove_flag_from_value(
                Some("~ disabledxmaximizedwindowedmode DISABLEDXMAXIMIZEDWINDOWEDMODE"),
                FLAG
            ),
            None
        );
        assert_eq!(
            remove_flag_from_value(
                Some("~ HIGHDPIAWARE DISABLEDXMAXIMIZEDWINDOWEDMODE RUNASADMIN"),
                FLAG
            ),
            Some("~ HIGHDPIAWARE RUNASADMIN".to_owned())
        );
        assert_eq!(
            remove_flag_from_value(
                Some("HIGHDPIAWARE disabledxmaximizedwindowedmode RUNASADMIN"),
                FLAG
            ),
            Some("HIGHDPIAWARE RUNASADMIN".to_owned())
        );
        assert_eq!(
            remove_flag_from_value(Some("~ HIGHDPIAWARE"), FLAG),
            Some("~ HIGHDPIAWARE".to_owned())
        );
        assert_eq!(
            remove_flag_from_value(Some("HIGHDPIAWARE"), FLAG),
            Some("HIGHDPIAWARE".to_owned())
        );
    }
}
