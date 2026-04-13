use std::path::PathBuf;

use clap::Parser;

/// 对比两个 PostgreSQL 数据库的结构与数据，生成可在目标库执行的增量 DDL/DML 与汇总报告。
#[derive(Debug, Parser)]
#[command(name = "postgrelcomparer")]
#[command(version)]
pub struct Args {
    /// TOML 配置文件路径；省略时若当前目录存在 `postgrelcomparer.toml` 则自动加载
    #[arg(long, short = 'c', value_name = "PATH")]
    pub config: Option<PathBuf>,

    /// 源库连接串，例如 postgres://user:pass@host:5432/dbname（优先于配置文件）
    #[arg(long, env = "SOURCE_URL")]
    pub source_url: Option<String>,

    /// 目标库连接串（优先于配置文件）
    #[arg(long, env = "TARGET_URL")]
    pub target_url: Option<String>,

    /// 输出目录（优先于配置文件；将写入 incremental.ddl、incremental.dml、summary.txt）
    #[arg(long, env = "OUTPUT_DIR")]
    pub output_dir: Option<PathBuf>,

    /// 仅对比这些表（逗号分隔 schema.table 或仅 table，默认 public）。不传则对比全部用户基表；优先于配置文件中的 tables
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub tables: Option<Vec<String>>,
}

/// 合并 CLI / 环境变量与配置文件后的最终参数。
#[derive(Debug, Clone)]
pub struct ResolvedArgs {
    pub source_url: String,
    pub target_url: String,
    pub output_dir: PathBuf,
    pub tables: Option<Vec<String>>,
}
