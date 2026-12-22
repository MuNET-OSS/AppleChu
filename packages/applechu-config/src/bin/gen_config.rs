//! 从单一真相源 `applechu-config` 生成 `AppleChu.example.toml` 与 `AppleChu.full.toml`。

use std::env;
use std::fs;
use std::path::PathBuf;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let output_dir = env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("用法: applechu-config-gen <输出目录>")?;
    fs::create_dir_all(&output_dir)?;
    fs::write(
        output_dir.join("AppleChu.example.toml"),
        applechu_config::render_example_toml(),
    )?;
    fs::write(
        output_dir.join("AppleChu.full.toml"),
        applechu_config::render_full_toml(),
    )?;
    // 导出编译期嵌入的版本元数据，供 CI 直接使用单一来源发布 update feed
    let meta = format!(
        "{{\n  \"version\": \"{}\",\n  \"semver\": \"{}\",\n  \"channel\": \"{}\",\n  \"timestamp\": {}\n}}\n",
        json_escape(applechu_config::VERSION),
        json_escape(applechu_config::SEMVER),
        json_escape(applechu_config::CHANNEL_STR),
        applechu_config::build_timestamp(),
    );
    fs::write(output_dir.join("build-meta.json"), meta)?;
    Ok(())
}

fn json_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out
}
