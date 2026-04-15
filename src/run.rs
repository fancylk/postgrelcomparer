use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{anyhow, Context, Result};
use tokio::fs;

use crate::cli::{CompareContent, ResolvedArgs, SqlOutputMode};
use crate::drop_extra::drop_source_only_table_block;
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

fn parse_version_4(s: &str) -> Option<[u32; 4]> {
    let parts: Vec<&str> = s.split('.').collect();
    match parts.len() {
        3 => Some([
            parts[0].parse().ok()?,
            parts[1].parse().ok()?,
            parts[2].parse().ok()?,
            0,
        ]),
        4 => Some([
            parts[0].parse().ok()?,
            parts[1].parse().ok()?,
            parts[2].parse().ok()?,
            parts[3].parse().ok()?,
        ]),
        _ => None,
    }
}

fn parse_version_from_file_name(name: &str) -> Option<[u32; 4]> {
    if !name.starts_with('V') {
        return None;
    }
    let body = &name[1..];
    let (v, rest) = body.split_once("__")?;
    if !rest.ends_with(".sql") {
        return None;
    }
    parse_version_4(v)
}

fn cmp_version(a: &[u32; 4], b: &[u32; 4]) -> std::cmp::Ordering {
    a.cmp(b)
}

fn walk_latest_sql_file(dir: &Path, best: &mut Option<(PathBuf, [u32; 4])>) -> Result<()> {
    for ent in std::fs::read_dir(dir).with_context(|| format!("读取目录失败: {:?}", dir))? {
        let ent = ent?;
        let p = ent.path();
        let ft = ent.file_type()?;
        if ft.is_dir() {
            walk_latest_sql_file(&p, best)?;
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        let Some(name) = p.file_name().and_then(|x| x.to_str()) else {
            continue;
        };
        let Some(v) = parse_version_from_file_name(name) else {
            continue;
        };
        match best {
            None => *best = Some((p.clone(), v)),
            Some((_, bv)) if cmp_version(&v, bv).is_gt() => *best = Some((p.clone(), v)),
            _ => {}
        }
    }
    Ok(())
}

fn resolve_migration_named_path(root: &Path, suffix: &str) -> Result<PathBuf> {
    if suffix.is_empty() {
        return Err(anyhow!("migration_suffix 不能为空"));
    }
    let mut best: Option<(PathBuf, [u32; 4])> = None;
    walk_latest_sql_file(root, &mut best)?;
    let (latest_path, latest_v) = best.ok_or_else(|| {
        anyhow!(
            "在迁移根目录 {:?} 下未发现符合 Vx.y.z[.w]__*.sql 的历史文件",
            root
        )
    })?;
    let next_v = [latest_v[0], latest_v[1], latest_v[2], latest_v[3] + 1];
    let file_name = format!(
        "V{}.{}.{}.{}{}",
        next_v[0], next_v[1], next_v[2], next_v[3], suffix
    );
    let parent = latest_path
        .parent()
        .ok_or_else(|| anyhow!("无法确定最新文件所在目录: {:?}", latest_path))?;
    Ok(parent.join(file_name))
}

fn normalize_repeatable_segment(value: &str, field_name: &str) -> Result<String> {
    let normalized = value.trim().replace(' ', "_");
    if normalized.is_empty() {
        return Err(anyhow!("{field_name} 不能为空"));
    }
    if normalized.contains('/') || normalized.contains('\\') {
        return Err(anyhow!(
            "{field_name} 不能包含路径分隔符: {}",
            value
        ));
    }
    Ok(normalized)
}

fn normalize_repeatable_name(name: &str) -> Result<String> {
    normalize_repeatable_segment(name, "migration_repeatable_name")
}

fn normalize_repeatable_suffix(suffix: &str) -> Result<String> {
    normalize_repeatable_segment(suffix, "migration_repeatable_suffix")
}

fn parse_repeatable_seq_from_file_name(name: &str) -> Option<u32> {
    if !name.ends_with(".sql") {
        return None;
    }
    if let Some(body) = name.strip_prefix("R__").and_then(|s| s.strip_suffix(".sql")) {
        let (seq_text, desc) = body.split_once('_')?;
        if seq_text.is_empty() || !seq_text.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if desc.is_empty() {
            return None;
        }
        return seq_text.parse::<u32>().ok();
    }
    if let Some(body) = name.strip_prefix('R').and_then(|s| s.strip_suffix(".sql")) {
        let (seq_text, desc) = body.split_once("__")?;
        if seq_text.is_empty() || !seq_text.chars().all(|c| c.is_ascii_digit()) {
            return None;
        }
        if desc.is_empty() {
            return None;
        }
        return seq_text.parse::<u32>().ok();
    }
    None
}

fn next_repeatable_seq(dir: &Path) -> Result<u32> {
    let mut max_seq: Option<u32> = None;
    for ent in std::fs::read_dir(dir).with_context(|| format!("读取目录失败: {:?}", dir))? {
        let ent = ent?;
        if !ent.file_type()?.is_file() {
            continue;
        }
        let Some(name) = ent.file_name().to_str().map(|s| s.to_string()) else {
            continue;
        };
        let Some(seq) = parse_repeatable_seq_from_file_name(&name) else {
            continue;
        };
        max_seq = Some(match max_seq {
            Some(v) => v.max(seq),
            None => seq,
        });
    }
    Ok(max_seq.map_or(1, |v| v.saturating_add(1)))
}

fn derive_flyway_root_from_migration_root(migration_root: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in migration_root.components() {
        match comp {
            Component::Normal(name) if name == "migration" => return out,
            _ => out.push(comp.as_os_str()),
        }
    }
    migration_root.to_path_buf()
}

fn resolve_repeatable_named_path(
    root: &Path,
    repeatable_dir: Option<&Path>,
    repeatable_name: &str,
    repeatable_suffix: &str,
) -> Result<PathBuf> {
    let mut best: Option<(PathBuf, [u32; 4])> = None;
    walk_latest_sql_file(root, &mut best)?;
    best.ok_or_else(|| {
        anyhow!(
            "在迁移根目录 {:?} 下未发现符合 Vx.y.z[.w]__*.sql 的历史文件",
            root
        )
    })?;

    let output_dir = if let Some(dir) = repeatable_dir {
        dir.to_path_buf()
    } else {
        let flyway_root = derive_flyway_root_from_migration_root(root);
        flyway_root.join("migration").join("projectupdates")
    };
    std::fs::create_dir_all(&output_dir)
        .with_context(|| format!("创建可重复迁移目录失败: {:?}", output_dir))?;

    let normalized = normalize_repeatable_name(repeatable_name)?;
    let normalized_suffix = normalize_repeatable_suffix(repeatable_suffix)?;
    let seq = next_repeatable_seq(&output_dir)?;
    Ok(output_dir.join(format!(
        "R__{:03}_{}_{}.sql",
        seq, normalized, normalized_suffix
    )))
}

pub async fn run(args: ResolvedArgs) -> Result<()> {
    fs::create_dir_all(&args.output_dir)
        .await
        .with_context(|| format!("创建输出目录失败: {:?}", args.output_dir))?;

    // 语义约定：
    // - source_url: 待迁移库（将执行生成 SQL）
    // - target_url: 目标状态库（作为对齐基准）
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

    // 表筛选集合以目标状态库为基准（即期望最终形态）
    let source_ids: BTreeSet<TableId> = list_user_base_tables(&source).await?.into_iter().collect();
    let target_ids: BTreeSet<TableId> = list_user_base_tables(&target).await?.into_iter().collect();

    let schema_set = if matches!(
        args.compare_content,
        CompareContent::Schema | CompareContent::Both
    ) {
        args.schema_filter
            .apply_schema_baseline(&target_ids, &source_ids)?
    } else {
        BTreeSet::new()
    };
    let data_set = if matches!(
        args.compare_content,
        CompareContent::Data | CompareContent::Both
    ) {
        args.data_filter.apply(&target_ids)?
    } else {
        BTreeSet::new()
    };

    let source_only: BTreeSet<TableId> = source_ids.difference(&target_ids).cloned().collect();
    let tables_to_drop = if args.drop_extra_source_tables
        && matches!(
            args.compare_content,
            CompareContent::Schema | CompareContent::Both
        )
    {
        args.schema_filter.source_only_tables_to_drop(&source_only)
    } else {
        BTreeSet::new()
    };

    if schema_set.is_empty() && data_set.is_empty() && tables_to_drop.is_empty() {
        let msg = match args.compare_content {
            CompareContent::Schema => {
                "结构对比的表集合为空，请检查 include / exclude / --schema-tables 配置"
            }
            CompareContent::Data => {
                "数据对比的表集合为空，请检查 include / exclude / --data-tables 配置"
            }
            CompareContent::Both => {
                "结构对比与数据对比的表集合均为空，请检查 include / exclude / --tables 配置"
            }
        };
        return Err(anyhow!(msg));
    }

    let load_ids: BTreeSet<TableId> = schema_set.union(&data_set).cloned().collect();

    let baseline_table_ids = schema_set.clone();
    let migration_existing_table_ids: BTreeSet<TableId> = schema_set
        .iter()
        .filter(|id| source_ids.contains(*id))
        .cloned()
        .collect();

    // 期望结构 / 对象：来自目标状态库（对齐基准）
    let mut desired_schemas: BTreeMap<TableId, TableSchema> = BTreeMap::new();
    // 待迁移库当前结构（仅对已存在的表拉取）
    let mut migration_schemas: BTreeMap<TableId, TableSchema> = BTreeMap::new();

    for id in &load_ids {
        desired_schemas.insert(id.clone(), fetch_table_schema(&target, id).await?);
        if source_ids.contains(id) {
            migration_schemas.insert(id.clone(), fetch_table_schema(&source, id).await?);
        }
    }

    let mut desired_objs: BTreeMap<TableId, RelationObjects> = BTreeMap::new();
    let mut migration_objs: BTreeMap<TableId, RelationObjects> = BTreeMap::new();
    for id in &schema_set {
        desired_objs.insert(id.clone(), fetch_relation_objects(&target, id).await?);
        if source_ids.contains(id) {
            migration_objs.insert(id.clone(), fetch_relation_objects(&source, id).await?);
        }
    }

    let mut schema = if !schema_set.is_empty() {
        diff_schemas(
            &baseline_table_ids,
            &migration_existing_table_ids,
            &desired_schemas,
            &migration_schemas,
            &desired_objs,
            &migration_objs,
            args.idempotent,
        )?
    } else {
        crate::schema_diff::SchemaDiff::default()
    };

    if let Some(drop_block) = drop_source_only_table_block(&tables_to_drop) {
        schema.ddl.insert(0, drop_block);
        for tid in tables_to_drop.iter().rev() {
            schema.table_descriptions.insert(
                0,
                format!(
                    "表 {}：仅存在于源库（已生成 DROP TABLE IF EXISTS … CASCADE）",
                    tid.qualified()
                ),
            );
        }
    }

    let mut data_out = DataDiffResult::default();

    for id in &data_set {
        let desired_schema = desired_schemas
            .get(id)
            .ok_or_else(|| anyhow!("内部错误：缺少目标表结构 {}", id.qualified()))?;
        if !source_ids.contains(id) {
            // 待迁移库缺表时，从目标状态库拉全量字面量插入到待迁移库
            append_full_table_copy(&target, desired_schema, args.idempotent, &mut data_out)
                .await?;
            continue;
        }
        let migration_schema = migration_schemas
            .get(id)
            .ok_or_else(|| anyhow!("内部错误：缺少源表结构 {}", id.qualified()))?;
        // 生成 DML 阶段尚未真正执行结构 SQL，不能假设列已经对齐到目标侧。
        // 否则在筛选场景中会访问尚不存在的列（例如新增列）。
        let assume_post_schema_alignment = false;
        let mut part = diff_table_data(
            &target,
            &source,
            migration_schema,
            desired_schema,
            assume_post_schema_alignment,
            args.idempotent,
        )
        .await?;
        data_out.dml.append(&mut part.dml);
        for (k, v) in part.per_table {
            data_out.per_table.insert(k, v);
        }
    }

    let mut extra_summary: Vec<String> = Vec::new();
    extra_summary.push(format!(
        "对比内容模式: {}",
        match args.compare_content {
            CompareContent::Schema => "仅结构",
            CompareContent::Data => "仅数据",
            CompareContent::Both => "结构+数据",
        }
    ));
    extra_summary.push(format!(
        "SQL 输出模式: {}",
        match args.sql_output_mode {
            SqlOutputMode::Split => "分文件",
            SqlOutputMode::Merged => "合并单文件",
        }
    ));
    extra_summary.push(format!("SQL 输出前缀: {}", args.output_prefix));
    extra_summary.push(format!(
        "迁移命名机制: {}",
        if args.migration_naming {
            "启用"
        } else {
            "关闭"
        }
    ));
    extra_summary.push(format!(
        "可重复迁移输出: {}",
        if args.migration_repeatable {
            "启用"
        } else {
            "关闭"
        }
    ));
    if args.migration_naming || args.migration_repeatable {
        extra_summary.push(format!(
            "迁移根目录: {}",
            args.migration_root_dir
                .clone()
                .unwrap_or_else(|| args.output_dir.clone())
                .display()
        ));
    }
    if args.migration_naming {
        extra_summary.push(format!("迁移文件后缀: {}", args.migration_suffix));
    }
    if args.migration_repeatable {
        let repeatable_root = args
            .migration_root_dir
            .clone()
            .unwrap_or_else(|| args.output_dir.clone());
        let repeatable_dir = args.migration_repeatable_dir.clone().unwrap_or_else(|| {
            derive_flyway_root_from_migration_root(&repeatable_root)
                .join("migration")
                .join("projectupdates")
        });
        let normalized_repeatable_name = normalize_repeatable_name(&args.migration_repeatable_name)?;
        let normalized_repeatable_suffix =
            normalize_repeatable_suffix(&args.migration_repeatable_suffix)?;
        extra_summary.push(format!("可重复迁移目录: {}", repeatable_dir.display()));
        extra_summary.push(format!("可重复迁移后缀: {}", normalized_repeatable_suffix));
        extra_summary.push(format!(
            "可重复迁移名: R__NNN_{}_{}.sql（NNN 从 001 递增）",
            normalized_repeatable_name, normalized_repeatable_suffix
        ));
    }
    extra_summary.push(format!(
        "幂等 SQL: {}",
        if args.idempotent { "启用" } else { "关闭" }
    ));
    extra_summary.push(format!(
        "删除源侧多余基表: {}",
        if args.drop_extra_source_tables {
            "启用"
        } else {
            "关闭"
        }
    ));
    extra_summary.push("执行方向: 在源库执行 SQL，使其对齐目标库状态".to_string());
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

    if !schema.post_dml_ddl.is_empty() && !data_set.is_empty() {
        data_out.dml.push(
            "\n-- 以下对象依赖数据已对齐，延后到 DML 末尾执行（例如 BEFORE UPDATE 触发器）"
                .to_string(),
        );
        data_out.dml.extend(schema.post_dml_ddl.clone());
    } else if !schema.post_dml_ddl.is_empty() {
        schema.ddl.push(
            "-- 以下对象在仅结构模式下直接追加到结构 SQL 末尾（例如 BEFORE UPDATE 触发器）"
                .to_string(),
        );
        schema.ddl.extend(schema.post_dml_ddl.clone());
    }

    let ddl_sql = format!(
        "-- 由 postgrelcomparer 生成；请在源库审阅后执行（使源库对齐目标库状态）。\n-- 源与目标 PostgreSQL server_version_num 已校验一致: {}\n\n{}",
        src_info.version_num,
        schema.ddl.join("\n\n")
    );
    let dml_sql = format!(
        "-- 由 postgrelcomparer 生成；请在源库审阅执行（使源库对齐目标库状态）。\n\n{}",
        data_out.dml.join("\n")
    );

    let sum_path = args.output_dir.join("summary.txt");
    let mut sql_output_paths = Vec::new();

    if args.migration_naming
        && matches!(args.compare_content, CompareContent::Both)
        && matches!(args.sql_output_mode, SqlOutputMode::Split)
    {
        return Err(anyhow!(
            "启用 migration_naming 时不支持 both+split（会产生两个 SQL 文件）。请改用 --sql-output-mode merged，或选择仅结构/仅数据模式。"
        ));
    }

    if args.migration_repeatable
        && matches!(args.compare_content, CompareContent::Both)
        && matches!(args.sql_output_mode, SqlOutputMode::Split)
    {
        return Err(anyhow!(
            "启用 migration_repeatable 时不支持 both+split（会产生两个 SQL 文件）。请改用 --sql-output-mode merged，或选择仅结构/仅数据模式。"
        ));
    }

    if args.migration_naming && args.migration_repeatable {
        return Err(anyhow!(
            "migration_naming 与 migration_repeatable 不能同时启用。请选择版本化输出（V__）或可重复输出（R__）其中一种。"
        ));
    }

    if args.migration_repeatable {
        let root = args
            .migration_root_dir
            .clone()
            .unwrap_or_else(|| args.output_dir.clone());
        let out_path = resolve_repeatable_named_path(
            &root,
            args.migration_repeatable_dir.as_deref(),
            &args.migration_repeatable_name,
            &args.migration_repeatable_suffix,
        )?;
        let header = format!(
            "-- {}\n-- ${{flyway:timestamp}}\n\n",
            out_path
                .file_name()
                .and_then(|x| x.to_str())
                .ok_or_else(|| anyhow!("无效的可重复迁移文件名: {:?}", out_path))?
        );
        let body = match args.compare_content {
            CompareContent::Schema => ddl_sql,
            CompareContent::Data => dml_sql,
            CompareContent::Both => format!("{ddl_sql}\n\n{dml_sql}\n"),
        };
        fs::write(&out_path, format!("{header}{body}"))
            .await
            .with_context(|| format!("写入 {:?}", out_path))?;
        sql_output_paths.push(out_path);
    } else if args.migration_naming {
        let root = args
            .migration_root_dir
            .clone()
            .unwrap_or_else(|| args.output_dir.clone());
        let out_path = resolve_migration_named_path(&root, &args.migration_suffix)?;
        let content = match args.compare_content {
            CompareContent::Schema => ddl_sql,
            CompareContent::Data => dml_sql,
            CompareContent::Both => format!("{ddl_sql}\n\n{dml_sql}\n"),
        };
        fs::write(&out_path, content)
            .await
            .with_context(|| format!("写入 {:?}", out_path))?;
        sql_output_paths.push(out_path);
    } else {
        match args.compare_content {
            CompareContent::Schema => {
                let path = args.output_dir.join(format!("{}.sql", args.output_prefix));
                fs::write(&path, ddl_sql)
                    .await
                    .with_context(|| format!("写入 {:?}", path))?;
                sql_output_paths.push(path);
            }
            CompareContent::Data => {
                let path = args.output_dir.join(format!("{}.sql", args.output_prefix));
                fs::write(&path, dml_sql)
                    .await
                    .with_context(|| format!("写入 {:?}", path))?;
                sql_output_paths.push(path);
            }
            CompareContent::Both => match args.sql_output_mode {
                SqlOutputMode::Split => {
                    let ddl_path = args
                        .output_dir
                        .join(format!("{}_schema.sql", args.output_prefix));
                    let dml_path = args
                        .output_dir
                        .join(format!("{}_data.sql", args.output_prefix));
                    fs::write(&ddl_path, ddl_sql)
                        .await
                        .with_context(|| format!("写入 {:?}", ddl_path))?;
                    fs::write(&dml_path, dml_sql)
                        .await
                        .with_context(|| format!("写入 {:?}", dml_path))?;
                    sql_output_paths.push(ddl_path);
                    sql_output_paths.push(dml_path);
                }
                SqlOutputMode::Merged => {
                    let merged = args.output_dir.join(format!("{}.sql", args.output_prefix));
                    fs::write(&merged, format!("{ddl_sql}\n\n{dml_sql}\n"))
                        .await
                        .with_context(|| format!("写入 {:?}", merged))?;
                    sql_output_paths.push(merged);
                }
            },
        };
    }

    fs::write(&sum_path, &summary)
        .await
        .with_context(|| format!("写入 {:?}", sum_path))?;

    println!("完成。输出:");
    for p in &sql_output_paths {
        println!("- {:?}", p);
    }
    println!("- {:?}", sum_path);

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn parse_version_name_supports_three_or_four_segments() {
        assert_eq!(
            parse_version_from_file_name("V3.0.3__upgradesql.sql"),
            Some([3, 0, 3, 0])
        );
        assert_eq!(
            parse_version_from_file_name("V3.0.3.1__upgradesql.sql"),
            Some([3, 0, 3, 1])
        );
        assert_eq!(parse_version_from_file_name("bad.sql"), None);
    }

    #[test]
    fn normalize_repeatable_name_replaces_spaces() {
        assert_eq!(
            normalize_repeatable_name("feature override").unwrap(),
            "feature_override"
        );
    }

    #[test]
    fn parse_repeatable_seq_from_name_supports_rnnn_format() {
        assert_eq!(
            parse_repeatable_seq_from_file_name("R__001_feature_override.sql"),
            Some(1)
        );
        assert_eq!(
            parse_repeatable_seq_from_file_name("R__012_feature_override.sql"),
            Some(12)
        );
        assert_eq!(
            parse_repeatable_seq_from_file_name("R__000_feature_override.sql"),
            Some(0)
        );
        assert_eq!(parse_repeatable_seq_from_file_name("R001__legacy.sql"), Some(1));
        assert_eq!(parse_repeatable_seq_from_file_name("R__legacy.sql"), None);
        assert_eq!(parse_repeatable_seq_from_file_name("R__bad.sql"), None);
        assert_eq!(parse_repeatable_seq_from_file_name("bad.sql"), None);
    }

    #[test]
    fn default_repeatable_output_dir_is_projectupdates_under_flyway_root() {
        let root =
            PathBuf::from("/tmp/demo/upgrade/src/main/resources/flyway/migration/versionupdates.v3.0");
        let derived = derive_flyway_root_from_migration_root(&root);
        assert_eq!(
            derived,
            PathBuf::from("/tmp/demo/upgrade/src/main/resources/flyway")
        );
    }

    #[test]
    fn next_repeatable_seq_uses_max_existing_plus_one() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("postgrelcomparer-r-seq-{nanos}"));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("R__001_old.sql"), "--").unwrap();
        std::fs::write(dir.join("R__007_old.sql"), "--").unwrap();
        std::fs::write(dir.join("R__000_old.sql"), "--").unwrap();
        std::fs::write(dir.join("R__legacy.sql"), "--").unwrap();
        std::fs::write(dir.join("README.txt"), "--").unwrap();

        let seq = next_repeatable_seq(&dir).unwrap();
        assert_eq!(seq, 8);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
