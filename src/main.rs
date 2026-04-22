use std::path::{Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use clap::Parser;
use postgrelcomparer::cli::{Args, CompareContent, ResolvedArgs, SqlOutputMode};
use postgrelcomparer::config_file::load_file_config;
use postgrelcomparer::run::run;
use postgrelcomparer::table_filter::{parse_table_specs, TableFilter};

fn merge_specs_to_filter(
    cli_include: Option<Vec<String>>,
    cli_exclude: Option<Vec<String>>,
    file_include: Option<Vec<String>>,
    file_exclude: Option<Vec<String>>,
    legacy_tables: Option<Vec<String>>,
    file_legacy_tables: Option<Vec<String>>,
) -> Result<TableFilter> {
    // 若配置文件已为该维度指定 include，则不再把顶层 `tables` 当作该维度的 include
    let legacy_for_include = if file_include.is_some() {
        None
    } else {
        legacy_tables
    };
    let file_legacy_for_include = if file_include.is_some() {
        None
    } else {
        file_legacy_tables
    };

    let include_specs = cli_include
        .or(file_include)
        .or(legacy_for_include)
        .or(file_legacy_for_include);

    let include = if let Some(v) = include_specs {
        if v.is_empty() {
            None
        } else {
            Some(parse_table_specs(&v, "public")?)
        }
    } else {
        None
    };

    let mut exclude = parse_table_specs(&[], "public")?;
    if let Some(v) = file_exclude {
        exclude.extend(parse_table_specs(&v, "public")?);
    }
    if let Some(v) = cli_exclude {
        exclude.extend(parse_table_specs(&v, "public")?);
    }

    Ok(TableFilter { include, exclude })
}

fn absolutize_path(path: PathBuf, base_dir: &Path, field_name: &str) -> Result<PathBuf> {
    if path.is_absolute() {
        return Ok(path);
    }
    let candidate = base_dir.join(path);
    std::path::absolute(&candidate)
        .with_context(|| format!("解析 {field_name} 绝对路径失败: {:?}", candidate))
}

fn resolve_args(args: Args) -> Result<ResolvedArgs> {
    let current_dir = std::env::current_dir().context("获取当前工作目录失败")?;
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

    let config_base_dir = if let Some(ref p) = config_path {
        let absolute_config = if p.is_absolute() {
            p.clone()
        } else {
            current_dir.join(p)
        };
        absolute_config
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| current_dir.clone())
    } else {
        current_dir.clone()
    };

    let source_url = args
        .source_url
        .or_else(|| file.as_ref().and_then(|f| f.source_url.clone()))
        .ok_or_else(|| {
            anyhow!(
                "缺少 source_url（待迁移库）：请在命令行、环境变量 SOURCE_URL 或配置文件中提供（可用 --config 或当前目录下的 postgrelcomparer.toml）"
            )
        })?;

    let target_url = args
        .target_url
        .or_else(|| file.as_ref().and_then(|f| f.target_url.clone()))
        .ok_or_else(|| {
            anyhow!(
                "缺少 target_url（目标状态库）：请在命令行、环境变量 TARGET_URL 或配置文件中提供（可用 --config 或当前目录下的 postgrelcomparer.toml）"
            )
        })?;

    let output_dir = absolutize_path(
        args.output_dir
            .or_else(|| file.as_ref().and_then(|f| f.output_dir.clone()))
            .unwrap_or_else(|| Path::new("./out").to_path_buf()),
        &config_base_dir,
        "output_dir",
    )?;

    let legacy = args.tables.clone();
    let file_tables = file.as_ref().and_then(|f| f.tables.clone());

    let schema_filter = merge_specs_to_filter(
        args.schema_tables.clone(),
        args.schema_exclude_tables.clone(),
        file.as_ref()
            .and_then(|f| f.schema.as_ref())
            .and_then(|s| s.include.clone()),
        file.as_ref()
            .and_then(|f| f.schema.as_ref())
            .and_then(|s| s.exclude.clone()),
        legacy.clone(),
        file_tables.clone(),
    )?;

    let data_filter = merge_specs_to_filter(
        args.data_tables.clone(),
        args.data_exclude_tables.clone(),
        file.as_ref()
            .and_then(|f| f.data.as_ref())
            .and_then(|d| d.include.clone()),
        file.as_ref()
            .and_then(|f| f.data.as_ref())
            .and_then(|d| d.exclude.clone()),
        legacy,
        file_tables,
    )?;

    let compare_content = args
        .compare_content
        .or_else(|| file.as_ref().and_then(|f| f.compare_content))
        .unwrap_or(CompareContent::Both);
    let sql_output_mode = args
        .sql_output_mode
        .or_else(|| file.as_ref().and_then(|f| f.sql_output_mode))
        .unwrap_or(SqlOutputMode::Split);
    let output_prefix = args
        .output_prefix
        .or_else(|| file.as_ref().and_then(|f| f.output_prefix.clone()))
        .unwrap_or_else(|| "incremental".to_string());
    let migration_naming = if args.migration_naming {
        true
    } else {
        file.as_ref()
            .and_then(|f| f.migration_naming)
            .unwrap_or(false)
    };
    let migration_root_dir = args
        .migration_root_dir
        .or_else(|| file.as_ref().and_then(|f| f.migration_root_dir.clone()))
        .map(|p| absolutize_path(p, &config_base_dir, "migration_root_dir"))
        .transpose()?;
    let migration_suffix = args
        .migration_suffix
        .or_else(|| file.as_ref().and_then(|f| f.migration_suffix.clone()))
        .unwrap_or_else(|| "__upgradesql.sql".to_string());
    let migration_repeatable = args
        .migration_repeatable
        .or_else(|| file.as_ref().and_then(|f| f.migration_repeatable))
        .unwrap_or(false);
    let migration_repeatable_name = args
        .migration_repeatable_name
        .or_else(|| {
            file.as_ref()
                .and_then(|f| f.migration_repeatable_name.clone())
        })
        .unwrap_or_else(|| "feature_override".to_string());
    let migration_repeatable_suffix = args
        .migration_repeatable_suffix
        .or_else(|| {
            file.as_ref()
                .and_then(|f| f.migration_repeatable_suffix.clone())
        })
        .unwrap_or_else(|| "deploysql".to_string());
    let migration_repeatable_dir = args
        .migration_repeatable_dir
        .or_else(|| file.as_ref().and_then(|f| f.migration_repeatable_dir.clone()));
    let idempotent = args
        .idempotent
        .or_else(|| file.as_ref().and_then(|f| f.idempotent))
        .unwrap_or(true);
    let drop_extra_source_tables = args
        .drop_extra_source_tables
        .or_else(|| file.as_ref().and_then(|f| f.drop_extra_source_tables))
        .unwrap_or(true);

    Ok(ResolvedArgs {
        source_url,
        target_url,
        output_dir,
        schema_filter,
        data_filter,
        compare_content,
        sql_output_mode,
        output_prefix,
        migration_naming,
        migration_root_dir,
        migration_suffix,
        migration_repeatable,
        migration_repeatable_name,
        migration_repeatable_suffix,
        migration_repeatable_dir,
        idempotent,
        drop_extra_source_tables,
    })
}

#[tokio::main]
async fn main() -> Result<()> {
    let args = Args::parse();
    let resolved = resolve_args(args)?;
    run(resolved).await
}
