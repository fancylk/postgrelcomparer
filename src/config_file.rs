use std::path::Path;

use anyhow::{Context, Result};
use serde::Deserialize;

/// 配置文件中单维度（结构或数据）的 include / exclude 表名列表。
#[derive(Debug, Default, Deserialize)]
pub struct DimensionTables {
    /// 仅这些表参与该维度；省略表示「全部用户基表」（再应用 exclude）
    pub include: Option<Vec<String>>,
    /// 从该维度中排除的表
    pub exclude: Option<Vec<String>>,
}

/// TOML 配置文件中的可选字段（与 CLI 合并：CLI / 环境变量优先）。
#[derive(Debug, Default, Deserialize)]
pub struct FileConfig {
    pub source_url: Option<String>,
    pub target_url: Option<String>,
    pub output_dir: Option<std::path::PathBuf>,
    /// 与 `--tables` 相同：同时作用于结构与数据（若未单独配置 `[schema]` / `[data]` 的 include）
    pub tables: Option<Vec<String>>,

    #[serde(default)]
    pub schema: Option<DimensionTables>,
    #[serde(default)]
    pub data: Option<DimensionTables>,
    pub compare_content: Option<crate::cli::CompareContent>,
    pub sql_output_mode: Option<crate::cli::SqlOutputMode>,
    pub output_prefix: Option<String>,
    pub migration_naming: Option<bool>,
    pub migration_root_dir: Option<std::path::PathBuf>,
    pub migration_suffix: Option<String>,
    pub migration_repeatable: Option<bool>,
    pub migration_repeatable_name: Option<String>,
    pub migration_repeatable_suffix: Option<String>,
    pub migration_repeatable_dir: Option<std::path::PathBuf>,
    pub idempotent: Option<bool>,
    /// 删除源库中目标不存在的多余用户基表（默认 true，与 CLI / 环境变量合并）
    pub drop_extra_source_tables: Option<bool>,
}

pub fn load_file_config(path: &Path) -> Result<FileConfig> {
    let raw = std::fs::read_to_string(path)
        .with_context(|| format!("读取配置文件失败: {}", path.display()))?;
    let cfg: FileConfig =
        toml::from_str(&raw).with_context(|| format!("解析 TOML 失败: {}", path.display()))?;
    Ok(cfg)
}
