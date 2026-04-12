use std::path::PathBuf;

use clap::Parser;

/// 对比两个 PostgreSQL 数据库的结构与数据，生成可在目标库执行的增量 DDL/DML 与汇总报告。
#[derive(Debug, Parser)]
#[command(name = "postgrelcomparer")]
#[command(version)]
pub struct Args {
    /// 源库连接串，例如 postgres://user:pass@host:5432/dbname
    #[arg(long, env = "SOURCE_URL")]
    pub source_url: String,

    /// 目标库连接串
    #[arg(long, env = "TARGET_URL")]
    pub target_url: String,

    /// 输出目录（将写入 incremental.ddl、incremental.dml、summary.txt）
    #[arg(long, default_value = "./out")]
    pub output_dir: PathBuf,

    /// 仅对比这些表（逗号分隔 schema.table 或仅 table，默认 public）。不传则对比全部用户基表。
    #[arg(long, value_delimiter = ',', num_args = 1..)]
    pub tables: Option<Vec<String>>,
}
