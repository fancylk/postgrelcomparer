use std::collections::{BTreeMap, BTreeSet};

use anyhow::{anyhow, Context, Result};
use tokio::fs;

use crate::cli::ResolvedArgs;
use crate::conn::connect;
use crate::data_diff::{append_full_table_copy, diff_table_data, DataDiffResult};
use crate::introspect::{
    fetch_server_info, fetch_table_schema, list_user_base_tables, TableId, TableSchema,
};
use crate::relation_objects::{fetch_relation_objects, RelationObjects};
use crate::schema_diff::diff_schemas;
use crate::summary::build_summary;

fn filter_lines(title: &str, f: &crate::table_filter::TableFilter) -> Vec<String> {
    let mut v = Vec::new();
    match &f.include {
        None => v.push(format!("  {}：范围=全部用户基表", title)),
        Some(s) if s.is_empty() => v.push(format!("  {}：范围=（空，不对比）", title)),
        Some(s) => {
            let names: Vec<_> = s.iter().map(|t| t.qualified()).collect();
            v.push(format!("  {}：仅包含 {}", title, names.join(", ")));
        }
    }
    if !f.exclude.is_empty() {
        let names: Vec<_> = f.exclude.iter().map(|t| t.qualified()).collect();
        v.push(format!("  {}：排除 {}", title, names.join(", ")));
    }
    v
}

pub async fn run(args: ResolvedArgs) -> Result<()> {
    fs::create_dir_all(&args.output_dir)
        .await
        .with_context(|| format!("创建输出目录失败: {:?}", args.output_dir))?;

    let source = connect(&args.source_url).await?;
    let target = connect(&args.target_url).await?;

    let src_info = fetch_server_info(&source).await?;
    let tgt_info = fetch_server_info(&target).await?;

    if src_info.version_num != tgt_info.version_num {
        return Err(anyhow!(
            "当前版本要求源库与目标库的 server_version_num 一致（第一步里程碑）。\n源: {}\n目标: {}",
            src_info.version_num,
            tgt_info.version_num
        ));
    }

    let source_ids: BTreeSet<TableId> = list_user_base_tables(&source).await?.into_iter().collect();
    let target_ids: BTreeSet<TableId> = list_user_base_tables(&target).await?.into_iter().collect();

    let schema_set = args.schema_filter.apply(&source_ids)?;
    let data_set = args.data_filter.apply(&source_ids)?;

    if schema_set.is_empty() && data_set.is_empty() {
        return Err(anyhow!(
            "结构对比与数据对比的表集合均为空，请检查 include / exclude / --tables 配置"
        ));
    }

    let load_ids: BTreeSet<TableId> = schema_set.union(&data_set).cloned().collect();

    let source_tables_for_schema = schema_set.clone();
    let target_tables_for_schema: BTreeSet<TableId> = schema_set
        .iter()
        .filter(|id| target_ids.contains(*id))
        .cloned()
        .collect();

    let mut source_schemas: BTreeMap<TableId, TableSchema> = BTreeMap::new();
    let mut target_schemas: BTreeMap<TableId, TableSchema> = BTreeMap::new();

    for id in &load_ids {
        source_schemas.insert(id.clone(), fetch_table_schema(&source, id).await?);
        if target_ids.contains(id) {
            target_schemas.insert(id.clone(), fetch_table_schema(&target, id).await?);
        }
    }

    let mut source_objs: BTreeMap<TableId, RelationObjects> = BTreeMap::new();
    let mut target_objs: BTreeMap<TableId, RelationObjects> = BTreeMap::new();
    for id in &schema_set {
        source_objs.insert(id.clone(), fetch_relation_objects(&source, id).await?);
        if target_ids.contains(id) {
            target_objs.insert(id.clone(), fetch_relation_objects(&target, id).await?);
        }
    }

    let schema = diff_schemas(
        &source_tables_for_schema,
        &target_tables_for_schema,
        &source_schemas,
        &target_schemas,
        &source_objs,
        &target_objs,
    )?;

    let mut data_out = DataDiffResult::default();

    for id in &data_set {
        let s = source_schemas
            .get(id)
            .ok_or_else(|| anyhow!("内部错误：缺少源表结构 {}", id.qualified()))?;
        if !target_ids.contains(id) {
            append_full_table_copy(&source, s, &mut data_out).await?;
            continue;
        }
        let t = target_schemas
            .get(id)
            .ok_or_else(|| anyhow!("内部错误：缺少目标表结构 {}", id.qualified()))?;
        let mut part = diff_table_data(&source, &target, s, t).await?;
        data_out.dml.append(&mut part.dml);
        for (k, v) in part.per_table {
            data_out.per_table.insert(k, v);
        }
    }

    let mut extra_summary: Vec<String> = Vec::new();
    extra_summary.push("结构对比表筛选:".to_string());
    extra_summary.extend(filter_lines("结构", &args.schema_filter));
    extra_summary.push("数据对比表筛选:".to_string());
    extra_summary.extend(filter_lines("数据", &args.data_filter));

    let summary = build_summary(
        &src_info,
        &tgt_info,
        &schema.table_descriptions,
        &data_out.per_table,
        &extra_summary,
    );

    let ddl_path = args.output_dir.join("incremental.ddl");
    let dml_path = args.output_dir.join("incremental.dml");
    let sum_path = args.output_dir.join("summary.txt");

    fs::write(
        &ddl_path,
        format!(
            "-- 由 postgrelcomparer 生成；请在目标库审阅后执行。\n-- 源与目标 PostgreSQL server_version_num 已校验一致: {}\n\n{}",
            src_info.version_num,
            schema.ddl.join("\n\n")
        ),
    )
    .await
    .with_context(|| format!("写入 {:?}", ddl_path))?;

    fs::write(
        &dml_path,
        format!(
            "-- 由 postgrelcomparer 生成；请在执行完 incremental.ddl 后在目标库审阅执行。\n\n{}",
            data_out.dml.join("\n")
        ),
    )
    .await
    .with_context(|| format!("写入 {:?}", dml_path))?;

    fs::write(&sum_path, &summary)
        .await
        .with_context(|| format!("写入 {:?}", sum_path))?;

    println!(
        "完成。输出:\n- {:?}\n- {:?}\n- {:?}",
        ddl_path, dml_path, sum_path
    );

    Ok(())
}
