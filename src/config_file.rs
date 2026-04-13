use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

/// TOML 配置文件中的可选字段（与 CLI 合并：CLI / 环境变量优先）。
#[derive(Debug, Default, Deserialize)]
pub struct FileConfig {
    pub source_url: Option<String>,
    pub target_url: Option<String>,
    pub output_dir: Option<std::path::PathBuf>,
    /// 与 `--tables` 相同：schema.table 或表名（默认 public）
    pub tables: Option<Vec<String>>,
}

pub fn load_file_config(path: &Path) -> Result<FileConfig> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("读取配置文件失败: {}", path.display()))?;
    let cfg: FileConfig =
        toml::from_str(&raw).with_context(|| format!("解析 TOML 失败: {}", path.display()))?;
    Ok(cfg)
}
