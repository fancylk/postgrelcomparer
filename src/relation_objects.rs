use std::collections::{BTreeMap, BTreeSet};

use anyhow::Result;
use tokio_postgres::Client;

use crate::emit::quote_ident;
use crate::introspect::TableId;

/// 单表上的附加对象（索引、约束、触发器、序列归属等），用于生成增量 DDL。
#[derive(Debug, Default, Clone)]
pub struct RelationObjects {
    /// (索引名, CREATE INDEX 完整语句)
    pub indexes: Vec<(String, String)>,
    /// (约束名, ADD CONSTRAINT 子句 body：不含表名前缀的 pg_get_constraintdef 结果)
    pub foreign_keys: Vec<(String, String)>,
    pub checks: Vec<(String, String)>,
    /// (触发器名, CREATE TRIGGER 完整语句)
    pub triggers: Vec<(String, String)>,
    /// ALTER SEQUENCE ... OWNED BY ...
    pub sequence_owned_by: Vec<String>,
}

pub async fn fetch_relation_objects(client: &Client, tid: &TableId) -> Result<RelationObjects> {
    let mut out = RelationObjects::default();

    let idx_rows = client
        .query(
            "
            SELECT ic.relname::text AS indexname,
                   pg_get_indexdef(ic.oid) AS idxdef
            FROM pg_index i
            JOIN pg_class tbl ON tbl.oid = i.indrelid
            JOIN pg_namespace ns ON ns.oid = tbl.relnamespace
            JOIN pg_class ic ON ic.oid = i.indexrelid
            WHERE ns.nspname = $1
              AND tbl.relname = $2
              AND NOT i.indisprimary
            ORDER BY ic.relname
            ",
            &[&tid.schema, &tid.name],
        )
        .await?;
    for r in idx_rows {
        let name: String = r.get(0);
        let def: String = r.get(1);
        out.indexes.push((name, def));
    }

    let con_rows = client
        .query(
            "
            SELECT c.conname::text AS conname,
                   c.contype::text AS ctype,
                   pg_get_constraintdef(c.oid) AS def
            FROM pg_constraint c
            JOIN pg_class r ON r.oid = c.conrelid
            JOIN pg_namespace n ON n.oid = r.relnamespace
            WHERE n.nspname = $1
              AND r.relname = $2
              AND c.contype IN ('f', 'c')
            ORDER BY c.conname
            ",
            &[&tid.schema, &tid.name],
        )
        .await?;
    for r in con_rows {
        let name: String = r.get(0);
        let ctype: String = r.get(1);
        let def: String = r.get(2);
        match ctype.as_str() {
            "f" => out.foreign_keys.push((name, def)),
            "c" => out.checks.push((name, def)),
            _ => {}
        }
    }

    let tr_rows = client
        .query(
            "
            SELECT t.tgname::text AS tgname,
                   pg_get_triggerdef(t.oid, true) AS def
            FROM pg_trigger t
            JOIN pg_class r ON r.oid = t.tgrelid
            JOIN pg_namespace n ON n.oid = r.relnamespace
            WHERE n.nspname = $1
              AND r.relname = $2
              AND NOT t.tgisinternal
            ORDER BY t.tgname
            ",
            &[&tid.schema, &tid.name],
        )
        .await?;
    for r in tr_rows {
        let name: String = r.get(0);
        let def: String = r.get(1);
        out.triggers.push((name, def));
    }

    let col_rows = client
        .query(
            "
            SELECT a.attname::text
            FROM pg_attribute a
            JOIN pg_class c ON c.oid = a.attrelid
            JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE n.nspname = $1
              AND c.relname = $2
              AND a.attnum > 0
              AND NOT a.attisdropped
            ORDER BY a.attnum
            ",
            &[&tid.schema, &tid.name],
        )
        .await?;

    let qual = tid.qualified();
    for r in col_rows {
        let col: String = r.get(0);
        let row = client
            .query_one(
                "SELECT pg_get_serial_sequence($1, $2)::text AS seq",
                &[&qual, &col],
            )
            .await;
        let Ok(row) = row else { continue };
        let seq: Option<String> = row.get(0);
        let Some(seq) = seq else { continue };
        if seq.is_empty() {
            continue;
        }
        let stmt = format!(
            "ALTER SEQUENCE {} OWNED BY {}.{};",
            quote_ident_split_qualified(&seq)?,
            tid.qualified(),
            quote_ident(&col)
        );
        out.sequence_owned_by.push(stmt);
    }

    Ok(out)
}

/// 将 `public.foo` 或 `"Foo"` 形式转为可安全用于 SQL 的限定名。
fn quote_ident_split_qualified(ident: &str) -> Result<String> {
    if ident.contains('.') {
        let (s, t) = ident
            .split_once('.')
            .ok_or_else(|| anyhow::anyhow!("非法序列名: {ident}"))?;
        Ok(format!("{}.{}", quote_ident(s), quote_ident(t)))
    } else {
        Ok(quote_ident(ident))
    }
}

/// 对「源独有」新表：追加索引、CHECK、触发器、序列归属；外键集中到 `fk_ddls`（避免顺序问题）。
pub fn ddl_for_new_table_from_source(
    tid: &TableId,
    src: &RelationObjects,
    fk_ddls: &mut Vec<String>,
) -> Vec<String> {
    let mut lines = Vec::new();
    lines.push(format!(
        "-- 新表 {} 的索引 / CHECK / 触发器 / 序列归属",
        tid.qualified()
    ));

    for (_, def) in &src.indexes {
        lines.push(def.clone());
    }
    for (name, def) in &src.checks {
        lines.push(format!(
            "ALTER TABLE {} ADD CONSTRAINT {} {};",
            tid.qualified(),
            quote_ident(name),
            def
        ));
    }
    for (_, def) in &src.triggers {
        lines.push(def.clone());
    }
    for s in &src.sequence_owned_by {
        lines.push(s.clone());
    }
    for (name, def) in &src.foreign_keys {
        fk_ddls.push(format!(
            "ALTER TABLE {} ADD CONSTRAINT {} {};",
            tid.qualified(),
            quote_ident(name),
            def
        ));
    }
    lines
}

/// 共有表：对比附加对象，生成 DROP/CREATE；外键 ADD 放入 `fk_ddls`。
pub fn diff_relation_objects_for_shared_table(
    tid: &TableId,
    src: &RelationObjects,
    tgt: &RelationObjects,
    fk_ddls: &mut Vec<String>,
) -> Vec<String> {
    let mut lines = Vec::new();

    // 索引：按名称对齐，定义不同则 DROP+CREATE
    let tgt_idx: BTreeMap<_, _> = tgt
        .indexes
        .iter()
        .map(|(n, d)| (n.clone(), d.clone()))
        .collect();
    for (name, def) in &src.indexes {
        match tgt_idx.get(name) {
            None => lines.push(def.clone()),
            Some(tdef) if normalize_sql(tdef) != normalize_sql(def) => {
                lines.push(format!(
                    "DROP INDEX IF EXISTS {}.{};",
                    quote_ident(&tid.schema),
                    quote_ident(name)
                ));
                lines.push(def.clone());
            }
            _ => {}
        }
    }
    for (name, _) in &tgt.indexes {
        if !src.indexes.iter().any(|(n, _)| n == name) {
            lines.push(format!(
                "DROP INDEX IF EXISTS {}.{};",
                quote_ident(&tid.schema),
                quote_ident(name)
            ));
        }
    }

    // CHECK
    let tgt_chk: BTreeMap<_, _> = tgt
        .checks
        .iter()
        .map(|(n, d)| (n.clone(), d.clone()))
        .collect();
    for (name, def) in &src.checks {
        match tgt_chk.get(name) {
            None => lines.push(format!(
                "ALTER TABLE {} ADD CONSTRAINT {} {};",
                tid.qualified(),
                quote_ident(name),
                def
            )),
            Some(tdef) if normalize_sql(tdef) != normalize_sql(def) => {
                lines.push(format!(
                    "ALTER TABLE {} DROP CONSTRAINT IF EXISTS {};",
                    tid.qualified(),
                    quote_ident(name)
                ));
                lines.push(format!(
                    "ALTER TABLE {} ADD CONSTRAINT {} {};",
                    tid.qualified(),
                    quote_ident(name),
                    def
                ));
            }
            _ => {}
        }
    }
    for (name, _) in &tgt.checks {
        if !src.checks.iter().any(|(n, _)| n == name) {
            lines.push(format!(
                "ALTER TABLE {} DROP CONSTRAINT IF EXISTS {};",
                tid.qualified(),
                quote_ident(name)
            ));
        }
    }

    // 外键：先 DROP 目标多余 / 变更的，再延后 ADD
    let tgt_fk: BTreeMap<_, _> = tgt
        .foreign_keys
        .iter()
        .map(|(n, d)| (n.clone(), d.clone()))
        .collect();
    for (name, def) in &src.foreign_keys {
        match tgt_fk.get(name) {
            None => {}
            Some(tdef) if normalize_sql(tdef) == normalize_sql(def) => {}
            _ => lines.push(format!(
                "ALTER TABLE {} DROP CONSTRAINT IF EXISTS {};",
                tid.qualified(),
                quote_ident(name)
            )),
        }
    }
    for (name, _) in &tgt.foreign_keys {
        if !src.foreign_keys.iter().any(|(n, _)| n == name) {
            lines.push(format!(
                "ALTER TABLE {} DROP CONSTRAINT IF EXISTS {};",
                tid.qualified(),
                quote_ident(name)
            ));
        }
    }
    for (name, def) in &src.foreign_keys {
        let need_add = match tgt_fk.get(name) {
            None => true,
            Some(tdef) => normalize_sql(tdef) != normalize_sql(def),
        };
        if need_add {
            fk_ddls.push(format!(
                "ALTER TABLE {} ADD CONSTRAINT {} {};",
                tid.qualified(),
                quote_ident(name),
                def
            ));
        }
    }

    // 触发器
    let tgt_tr: BTreeMap<_, _> = tgt
        .triggers
        .iter()
        .map(|(n, d)| (n.clone(), d.clone()))
        .collect();
    for (name, def) in &src.triggers {
        match tgt_tr.get(name) {
            None => lines.push(def.clone()),
            Some(tdef) if normalize_sql(tdef) != normalize_sql(def) => {
                lines.push(format!(
                    "DROP TRIGGER IF EXISTS {} ON {};",
                    quote_ident(name),
                    tid.qualified()
                ));
                lines.push(def.clone());
            }
            _ => {}
        }
    }
    for (name, _) in &tgt.triggers {
        if !src.triggers.iter().any(|(n, _)| n == name) {
            lines.push(format!(
                "DROP TRIGGER IF EXISTS {} ON {};",
                quote_ident(name),
                tid.qualified()
            ));
        }
    }

    // 序列归属（整句比较）
    let tgt_seq: BTreeSet<_> = tgt.sequence_owned_by.iter().cloned().collect();
    for s in &src.sequence_owned_by {
        if !tgt_seq.contains(s) {
            lines.push(s.clone());
        }
    }

    lines
}

fn normalize_sql(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}
