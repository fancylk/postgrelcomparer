use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;

use crate::emit::quote_ident;
use crate::introspect::{ColumnDef, TableId, TableSchema};
use crate::relation_objects::{
    ddl_for_new_table_from_source, diff_relation_objects_for_shared_table, RelationObjects,
};

#[derive(Debug, Default)]
pub struct SchemaDiff {
    pub ddl: Vec<String>,
    pub post_dml_ddl: Vec<String>,
    pub table_descriptions: Vec<String>,
}

fn col_map(cols: &[ColumnDef]) -> BTreeMap<String, &ColumnDef> {
    cols.iter().map(|c| (c.name.clone(), c)).collect()
}

/// 结构对齐：`desired_*` 来自目标状态库（对齐基准），`migration_*` 来自待迁移源库（当前形态）。
/// `baseline_table_ids` 为结构对比范围内的表 ID（由目标侧筛选得到）；`migration_existing_table_ids` 为该集合中在源库已存在的子集。
pub fn diff_schemas(
    baseline_table_ids: &BTreeSet<TableId>,
    migration_existing_table_ids: &BTreeSet<TableId>,
    desired_schemas: &BTreeMap<TableId, TableSchema>,
    migration_schemas: &BTreeMap<TableId, TableSchema>,
    desired_objs: &BTreeMap<TableId, RelationObjects>,
    migration_objs: &BTreeMap<TableId, RelationObjects>,
    idempotent: bool,
) -> Result<SchemaDiff> {
    let mut out = SchemaDiff::default();
    let mut fk_ddls: Vec<String> = Vec::new();
    let mut deferred_trigger_ddls: Vec<String> = Vec::new();

    // 基准有、待迁移库尚无：在源库 CREATE
    for tid in baseline_table_ids.difference(migration_existing_table_ids) {
        let desired = desired_schemas
            .get(tid)
            .ok_or_else(|| anyhow::anyhow!("缺少期望基线表结构: {}", tid.qualified()))?;
        out.ddl.push(build_create_table(desired, idempotent));
        let obj = desired_objs.get(tid).cloned().unwrap_or_default();
        let extra = ddl_for_new_table_from_source(
            tid,
            &obj,
            &mut fk_ddls,
            &mut deferred_trigger_ddls,
            idempotent,
        );
        if !extra.is_empty() {
            out.ddl.push(extra.join("\n"));
        }
        out.table_descriptions.push(format!(
            "表 {}：新增表（源库将执行 CREATE 及索引/约束/触发器等）",
            tid.qualified()
        ));
    }

    // 共有表：列级差异（期望 vs 待迁移库当前）
    for tid in baseline_table_ids.intersection(migration_existing_table_ids) {
        let desired_schema = desired_schemas
            .get(tid)
            .ok_or_else(|| anyhow::anyhow!("缺少期望基线表结构: {}", tid.qualified()))?;
        let migration_schema = migration_schemas
            .get(tid)
            .ok_or_else(|| anyhow::anyhow!("缺少待迁移库表结构: {}", tid.qualified()))?;
        let mut parts = Vec::new();
        let sm = col_map(&desired_schema.columns);
        let tm = col_map(&migration_schema.columns);

        // 待迁移库多出的列（基准无）：DROP
        for name in tm.keys() {
            if !sm.contains_key(name) {
                parts.push(format!(
                    "ALTER TABLE {} DROP COLUMN IF EXISTS {};",
                    tid.qualified(),
                    quote_ident(name)
                ));
            }
        }

        // 基准有、待迁移库无：ADD
        for (name, sc) in &sm {
            if !tm.contains_key(name) {
                let mut col = format!(
                    "ALTER TABLE {} ADD COLUMN {} {}",
                    tid.qualified(),
                    quote_ident(name),
                    sc.type_sql
                );
                if idempotent {
                    col = format!(
                        "ALTER TABLE {} ADD COLUMN IF NOT EXISTS {} {}",
                        tid.qualified(),
                        quote_ident(name),
                        sc.type_sql
                    );
                }
                if sc.not_null {
                    if let Some(def) = &sc.default_expr {
                        col.push_str(&format!(" DEFAULT {}", def));
                    }
                    col.push_str(" NOT NULL");
                } else if let Some(def) = &sc.default_expr {
                    col.push_str(&format!(" DEFAULT {}", def));
                }
                col.push(';');
                parts.push(col);
            }
        }

        // 共有列：类型 / NOT NULL / DEFAULT（按期望结构对齐到待迁移库）
        for (name, sc) in &sm {
            if let Some(tc) = tm.get(name) {
                if sc.type_sql != tc.type_sql {
                    parts.push(format!(
                        "ALTER TABLE {} ALTER COLUMN {} TYPE {} USING {}::{};",
                        tid.qualified(),
                        quote_ident(name),
                        sc.type_sql,
                        quote_ident(name),
                        sc.type_sql
                    ));
                }
                if sc.not_null != tc.not_null {
                    if sc.not_null {
                        parts.push(format!(
                            "ALTER TABLE {} ALTER COLUMN {} SET NOT NULL;",
                            tid.qualified(),
                            quote_ident(name)
                        ));
                    } else {
                        parts.push(format!(
                            "ALTER TABLE {} ALTER COLUMN {} DROP NOT NULL;",
                            tid.qualified(),
                            quote_ident(name)
                        ));
                    }
                }
                if sc.default_expr != tc.default_expr {
                    match &sc.default_expr {
                        Some(d) => parts.push(format!(
                            "ALTER TABLE {} ALTER COLUMN {} SET DEFAULT {};",
                            tid.qualified(),
                            quote_ident(name),
                            d
                        )),
                        None => parts.push(format!(
                            "ALTER TABLE {} ALTER COLUMN {} DROP DEFAULT;",
                            tid.qualified(),
                            quote_ident(name)
                        )),
                    }
                }
            }
        }

        if desired_schema.primary_key != migration_schema.primary_key {
            parts.extend(pk_realign_ddl(tid, desired_schema, migration_schema));
        }

        if !parts.is_empty() {
            out.ddl.push(format!(
                "-- 表结构对齐: {}\n{}",
                tid.qualified(),
                parts.join("\n")
            ));
            out.table_descriptions.push(format!(
                "表 {}：列/约束存在差异（已生成 {} 条 ALTER/提示）",
                tid.qualified(),
                parts.len()
            ));
        }

        let desired_obj = desired_objs.get(tid).cloned().unwrap_or_default();
        let migration_obj = migration_objs.get(tid).cloned().unwrap_or_default();
        let rel_ddl = diff_relation_objects_for_shared_table(
            tid,
            &desired_obj,
            &migration_obj,
            &mut fk_ddls,
            &mut deferred_trigger_ddls,
            idempotent,
        );
        if !rel_ddl.is_empty() {
            out.ddl.push(format!(
                "-- 表 {} 的索引 / CHECK / 外键 / 触发器 / 序列归属\n{}",
                tid.qualified(),
                rel_ddl.join("\n")
            ));
            out.table_descriptions.push(format!(
                "表 {}：索引或约束或触发器等对象存在差异（已生成增量 DDL）",
                tid.qualified()
            ));
        }
    }

    if !fk_ddls.is_empty() {
        out.ddl.push(format!(
            "-- 外键约束（靠后执行，避免被引用表尚未就绪）\n{}",
            fk_ddls.join("\n")
        ));
    }
    out.post_dml_ddl = deferred_trigger_ddls;

    Ok(out)
}

/// 主键：先去掉待迁移库上现有主键，再按期望结构（目标基准库）添加主键。
fn pk_realign_ddl(tid: &TableId, desired: &TableSchema, migration: &TableSchema) -> Vec<String> {
    let mut lines = Vec::new();
    if !migration.primary_key.is_empty() {
        if let Some(ref name) = migration.primary_key_constraint {
            lines.push(format!(
                "ALTER TABLE {} DROP CONSTRAINT IF EXISTS {};",
                tid.qualified(),
                quote_ident(name)
            ));
        } else {
            lines.push(format!(
                "-- 表 {} 待迁移端存在主键但未解析到约束名，请手工 DROP 主键后再执行后续 ADD",
                tid.qualified()
            ));
        }
    }
    if !desired.primary_key.is_empty() {
        let cols: Vec<String> = desired
            .primary_key
            .iter()
            .map(|c| quote_ident(c.as_str()))
            .collect();
        if let Some(ref name) = desired.primary_key_constraint {
            lines.push(format!(
                "ALTER TABLE {} ADD CONSTRAINT {} PRIMARY KEY ({});",
                tid.qualified(),
                quote_ident(name),
                cols.join(", ")
            ));
        } else {
            lines.push(format!(
                "ALTER TABLE {} ADD PRIMARY KEY ({});",
                tid.qualified(),
                cols.join(", ")
            ));
        }
    }
    lines
}

fn build_create_table(s: &TableSchema, idempotent: bool) -> String {
    let mut lines = Vec::new();
    if idempotent {
        lines.push(format!("CREATE TABLE IF NOT EXISTS {} (", s.id.qualified()));
    } else {
        lines.push(format!("CREATE TABLE {} (", s.id.qualified()));
    }
    let mut col_defs: Vec<String> = s
        .columns
        .iter()
        .map(|c| {
            let mut d = format!("    {} {}", quote_ident(&c.name), c.type_sql);
            if c.not_null {
                d.push_str(" NOT NULL");
            }
            if let Some(def) = &c.default_expr {
                d.push_str(&format!(" DEFAULT {}", def));
            }
            d
        })
        .collect();
    if !s.primary_key.is_empty() {
        let cols: Vec<String> = s
            .primary_key
            .iter()
            .map(|c| quote_ident(c.as_str()))
            .collect();
        if let Some(ref name) = s.primary_key_constraint {
            col_defs.push(format!(
                "    CONSTRAINT {} PRIMARY KEY ({})",
                quote_ident(name),
                cols.join(", ")
            ));
        } else {
            col_defs.push(format!("    PRIMARY KEY ({})", cols.join(", ")));
        }
    }
    lines.push(col_defs.join(",\n"));
    lines.push(");".to_string());

    lines.join("\n")
}
