use std::path::PathBuf;

use clap::Parser;
use clap::ValueEnum;
use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CompareContent {
    Schema,
    Data,
    Both,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SqlOutputMode {
    Split,
    Merged,
}

/// 对比两个 PostgreSQL 数据库的结构与数据，生成可在源库执行、使其对齐目标库状态的增量 SQL 与汇总报告。
#[derive(Debug, Parser)]
#[command(name = "postgrelcomparer")]
#[command(version)]
pub struct Args {
    /// TOML 配置文件路径；省略时若当前目录存在 `postgrelcomparer.toml` 则自动加载
    #[arg(long, short = 'c', value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// 源库连接串（待迁移库，最终将在该库执行生成 SQL），例如 postgres://user:pass@host:5432/dbname（优先于配置文件）
    #[arg(long, env = "SOURCE_URL")]
    pub source_url: Option<String>,

    /// 目标库连接串（目标状态库，作为对齐基准；优先于配置文件）
    #[arg(long, env = "TARGET_URL")]
    pub target_url: Option<String>,

    /// 输出目录（优先于配置文件；默认写入 `summary.txt` 与若干 `.sql`，见 README）
    #[arg(long, env = "OUTPUT_DIR")]
    pub output_dir: Option<PathBuf>,

    /// 仅对比这些表（逗号分隔 schema.table 或 table，默认 public）。不传则对比全部用户基表；**结构**与**数据**均生效，除非另设 `--schema-tables` / `--data-tables`
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub tables: Option<Vec<String>>,

    /// 结构对比仅包含这些表（逗号分隔）；与 `--tables` 二选一逻辑：本项优先于 `--tables` 作用于结构；未设且未设 `--tables` 则结构对比全部用户基表
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub schema_tables: Option<Vec<String>>,

    /// 结构对比排除这些表（逗号分隔）；在「全部或 include 结果」上再减去
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub schema_exclude_tables: Option<Vec<String>>,

    /// 数据对比仅包含这些表（逗号分隔）；未设且未设 `--tables` 则数据对比全部用户基表
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub data_tables: Option<Vec<String>>,

    /// 数据对比排除这些表（逗号分隔）
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub data_exclude_tables: Option<Vec<String>>,

    /// 对比内容：schema（仅结构）/data（仅数据）/both（结构+数据）
    #[arg(long, value_enum, env = "COMPARE_CONTENT")]
    pub compare_content: Option<CompareContent>,

    /// 当 compare_content=both 时，SQL 输出模式：split（分两个 .sql）/merged（合并一个 .sql）
    #[arg(long, value_enum, env = "SQL_OUTPUT_MODE")]
    pub sql_output_mode: Option<SqlOutputMode>,

    /// SQL 输出文件前缀（后缀固定 .sql）
    #[arg(long, env = "OUTPUT_PREFIX")]
    pub output_prefix: Option<String>,

    /// 启用迁移目录命名机制（按根目录中最新版本文件所在目录与版本号生成新文件名）
    #[arg(long)]
    pub migration_naming: bool,

    /// 迁移目录根路径（启用 --migration-naming 时生效；省略则使用 output_dir）
    #[arg(long)]
    pub migration_root_dir: Option<PathBuf>,

    /// 迁移文件后缀（启用 --migration-naming 时生效），默认 __upgradesql.sql
    #[arg(long)]
    pub migration_suffix: Option<String>,

    /// 启用 Flyway 可重复迁移输出（R__NNN_<name>_<suffix>.sql；NNN 从 001 递增）
    #[arg(long, env = "MIGRATION_REPEATABLE")]
    pub migration_repeatable: Option<bool>,

    /// 可重复迁移文件名描述（不含前缀/后缀），例如 dqa -> R__001_dqa_deploysql.sql
    #[arg(long, env = "MIGRATION_REPEATABLE_NAME")]
    pub migration_repeatable_name: Option<String>,

    /// 可重复迁移文件名后缀（不含 .sql），例如 deploysql -> R__001_<name>_deploysql.sql（默认 deploysql）
    #[arg(long, env = "MIGRATION_REPEATABLE_SUFFIX")]
    pub migration_repeatable_suffix: Option<String>,

    /// 可重复迁移输出目录；未设置时使用 $flyway根目录/migration/projectupdates
    #[arg(long, env = "MIGRATION_REPEATABLE_DIR")]
    pub migration_repeatable_dir: Option<PathBuf>,

    /// 是否生成幂等 SQL（默认 true）
    #[arg(long, env = "IDEMPOTENT")]
    pub idempotent: Option<bool>,

    /// 对齐目标库时，删除源库中目标侧不存在的多余用户基表（DROP TABLE IF EXISTS … CASCADE，可重复执行）
    #[arg(long, env = "DROP_EXTRA_SOURCE_TABLES")]
    pub drop_extra_source_tables: Option<bool>,
}

/// 合并 CLI / 环境变量与配置文件后的最终参数。
#[derive(Debug, Clone)]
pub struct ResolvedArgs {
    pub source_url: String,
    pub target_url: String,
    pub output_dir: PathBuf,
    pub schema_filter: crate::table_filter::TableFilter,
    pub data_filter: crate::table_filter::TableFilter,
    pub compare_content: CompareContent,
    pub sql_output_mode: SqlOutputMode,
    pub output_prefix: String,
    pub migration_naming: bool,
    pub migration_root_dir: Option<PathBuf>,
    pub migration_suffix: String,
    pub migration_repeatable: bool,
    pub migration_repeatable_name: String,
    pub migration_repeatable_suffix: String,
    pub migration_repeatable_dir: Option<PathBuf>,
    pub idempotent: bool,
    /// 为 true 时在结构 SQL 开头生成 DROP，去掉「仅源存在」的基表。
    pub drop_extra_source_tables: bool,
}
