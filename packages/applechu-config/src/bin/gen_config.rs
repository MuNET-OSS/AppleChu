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
    Ok(())
}
