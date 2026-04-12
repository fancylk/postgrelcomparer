use std::path::Path;

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use postgrelcomparer::cli::{Args, ResolvedArgs};
use postgrelcomparer::config_file::load_file_config;
use postgrelcomparer::run::run;

fn resolve_args(args: Args) -> Result<ResolvedArgs> {
    let config_path = args.config.clone().or_else(|| {
        let p = Path::new("postgrelcomparer.toml");
        if p.is_file() {
            Some(p.to_path_buf())
        } else {
            None
        }
    });

    let file = if let Some(ref p) = config_path {
        Some(load_file_config(p).with_context(|| format!("加载配置 {:?}", p))?)
    } else {
        None
    };

    let source_url = args
        .source_url
        .or_else(|| file.as_ref().and_then(|f| f.source_url.clone()))
        .ok_or_else(|| {
            anyhow!(
                "缺少 source_url：请在命令行、环境变量 SOURCE_URL 或配置文件中提供（可用 --config 或当前目录下的 postgrelcomparer.toml）"
            )
        })?;

    let target_url = args
        .target_url
        .or_else(|| file.as_ref().and_then(|f| f.target_url.clone()))
        .ok_or_else(|| {
            anyhow!(
                "缺少 target_url：请在命令行、环境变量 TARGET_URL 或配置文件中提供（可用 --config 或当前目录下的 postgrelcomparer.toml）"
            )
        })?;

    let output_dir = args
        .output_dir
        .or_else(|| file.as_ref().and_then(|f| f.output_dir.clone()))
        .unwrap_or_else(|| Path::new("./out").to_path_buf());

    let tables = args
        .tables
        .or_else(|| file.as_ref().and_then(|f| f.tables.clone()));

    Ok(ResolvedArgs {
        source_url,
        target_url,
        output_dir,
        tables,
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let resolved = resolve_args(args)?;
    run(resolved).await
}
