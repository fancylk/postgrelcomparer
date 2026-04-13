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

    let compare_set: BTreeSet<TableId> = if let Some(specs) = &args.tables {
        let mut set = BTreeSet::new();
        for sp in specs {
            let id = TableId::parse(sp, "public")?;
            if !source_ids.contains(&id) {
                return Err(anyhow!(
                    "指定的表在源库中不存在或不是用户基表: {}",
                    id.qualified()
                ));
            }
            set.insert(id);
        }
        set
    } else {
        source_ids.clone()
    };

    let source_tables_for_schema = compare_set.clone();
    let target_tables_for_schema: BTreeSet<TableId> = compare_set
        .iter()
        .filter(|id| target_ids.contains(*id))
        .cloned()
        .collect();

    let mut source_schemas: BTreeMap<TableId, TableSchema> = BTreeMap::new();
    let mut target_schemas: BTreeMap<TableId, TableSchema> = BTreeMap::new();

    for id in &compare_set {
        source_schemas.insert(id.clone(), fetch_table_schema(&source, id).await?);
        if target_ids.contains(id) {
            target_schemas.insert(id.clone(), fetch_table_schema(&target, id).await?);
        }
    }

    let mut source_objs: BTreeMap<TableId, RelationObjects> = BTreeMap::new();
    let mut target_objs: BTreeMap<TableId, RelationObjects> = BTreeMap::new();
    for id in &compare_set {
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

    for id in &compare_set {
        let s = source_schemas.get(id).unwrap();
        if !target_ids.contains(id) {
            append_full_table_copy(&source, s, &mut data_out).await?;
            continue;
        }
        let t = target_schemas.get(id).unwrap();
        let mut part = diff_table_data(&source, &target, s, t).await?;
        data_out.dml.append(&mut part.dml);
        for (k, v) in part.per_table {
            data_out.per_table.insert(k, v);
        }
    }

    let summary = build_summary(
        &src_info,
        &tgt_info,
        &schema.table_descriptions,
        &data_out.per_table,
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
