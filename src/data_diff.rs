use std::collections::{BTreeMap, HashMap};

use anyhow::{anyhow, Result};
use tokio_postgres::Client;

use crate::emit::{quote_ident, quote_literal};
use crate::introspect::{TableId, TableSchema};

#[derive(Debug, Default, Clone)]
pub struct TableDataChange {
    pub inserts: usize,
    pub deletes: usize,
    pub updates: usize,
}

#[derive(Debug, Default)]
pub struct DataDiffResult {
    pub dml: Vec<String>,
    pub per_table: BTreeMap<String, TableDataChange>,
}

/// PK / multiset 分支共用入参（折叠 `clippy::too_many_arguments`）。
struct TableDataDiffWork<'a> {
    source_client: &'a Client,
    target_client: &'a Client,
    tid: &'a TableId,
    schema: &'a TableSchema,
    compare_cols: &'a [String],
    write_cols: &'a [String],
    idempotent: bool,
}

pub async fn diff_table_data(
    source: &Client,
    target: &Client,
    schema: &TableSchema,
    target_schema: &TableSchema,
    assume_post_schema_alignment: bool,
    idempotent: bool,
) -> Result<DataDiffResult> {
    let mut out = DataDiffResult::default();
    let tid = &schema.id;
    let key = tid.qualified();

    let compare_cols = common_columns_ordered(schema, target_schema);
    if compare_cols.is_empty() {
        return Err(anyhow!("表 {} 没有可对齐的共有列", key));
    }
    let write_cols = if assume_post_schema_alignment {
        schema.columns.iter().map(|c| c.name.clone()).collect()
    } else {
        compare_cols.clone()
    };

    let work = TableDataDiffWork {
        source_client: source,
        target_client: target,
        tid,
        schema,
        compare_cols: &compare_cols,
        write_cols: &write_cols,
        idempotent,
    };

    if schema.primary_key.is_empty() {
        multiset_diff_no_pk(&work, &mut out).await?;
        return Ok(out);
    }

    pk_diff(&work, &mut out).await?;
    Ok(out)
}

/// 目标库独有、将在源库新建的表：生成全量 INSERT（按 ctid 逐行，避免主键依赖）。
pub async fn append_full_table_copy(
    source: &Client,
    schema: &TableSchema,
    idempotent: bool,
    out: &mut DataDiffResult,
) -> Result<()> {
    let tid = &schema.id;
    let cols: Vec<String> = schema.columns.iter().map(|c| c.name.clone()).collect();
    if cols.is_empty() {
        return Ok(());
    }
    let literal_exprs = build_literal_exprs(schema, &cols, tid)?;

    let sql = format!(
        "SELECT {}.ctid::text, {} FROM {}",
        tid.qualified(),
        literal_exprs.join(", "),
        tid.qualified()
    );
    let rows = source.query(&sql, &[]).await?;

    let ch = out.per_table.entry(tid.qualified()).or_default();
    let mut seen_no_pk_row_counts: HashMap<String, i64> = HashMap::new();

    for row in rows {
        let vals = collect_literals_from_row(&row, 1, cols.len());
        if schema.primary_key.is_empty() {
            let key = vals.join("\x1f");
            let desired = seen_no_pk_row_counts.get(&key).copied().unwrap_or(0) + 1;
            seen_no_pk_row_counts.insert(key, desired);
            if idempotent {
                out.dml
                    .push(build_guarded_insert_for_no_pk(tid, &cols, &vals, desired));
            } else {
                out.dml.push(format!(
                    "{};",
                    build_insert_from_literals(tid, &cols, &vals)
                ));
            }
        } else if idempotent {
            out.dml.push(build_upsert_from_literals(
                tid,
                &cols,
                &vals,
                &schema.primary_key,
            ));
        } else {
            out.dml.push(format!(
                "{};",
                build_insert_from_literals(tid, &cols, &vals)
            ));
        }
        ch.inserts += 1;
    }

    Ok(())
}

fn common_columns_ordered(source: &TableSchema, target: &TableSchema) -> Vec<String> {
    let tset: std::collections::BTreeSet<_> = target.columns.iter().map(|c| &c.name).collect();
    source
        .columns
        .iter()
        .filter(|c| tset.contains(&c.name))
        .map(|c| c.name.clone())
        .collect()
}

fn row_hash_sql(cols: &[String], tid: &TableId) -> String {
    let parts: Vec<String> = cols
        .iter()
        .map(|c| {
            format!(
                "COALESCE({}.{}::text, E'\\\\N')",
                tid.qualified(),
                quote_ident(c)
            )
        })
        .collect();
    // 避免 concat_ws 变参在列数很多时触发 PostgreSQL 的 100 参数上限。
    format!(
        "md5(array_to_string(ARRAY[{}], E'\\x1e'))",
        parts.join(", ")
    )
}

fn build_literal_exprs(
    schema: &TableSchema,
    cols: &[String],
    tid: &TableId,
) -> Result<Vec<String>> {
    let mut exprs = Vec::with_capacity(cols.len());
    for cname in cols {
        let ctype = schema
            .columns
            .iter()
            .find(|c| c.name == *cname)
            .map(|c| c.type_sql.as_str())
            .ok_or_else(|| anyhow!("表 {} 缺少列定义 {}", tid.qualified(), cname))?;
        exprs.push(format!(
            "quote_nullable(({}.{})::{})::text",
            tid.qualified(),
            quote_ident(cname),
            ctype
        ));
    }
    Ok(exprs)
}

fn collect_literals_from_row(row: &tokio_postgres::Row, start: usize, count: usize) -> Vec<String> {
    let mut vals = Vec::with_capacity(count);
    for idx in start..(start + count) {
        let lit: String = row.get(idx);
        vals.push(lit);
    }
    vals
}

fn is_sql_null_literal(s: &str) -> bool {
    s.trim().eq_ignore_ascii_case("null")
}

fn needs_forced_update_for_extra_cols(
    extra_col_indexes: &[usize],
    source_literals: &[String],
) -> bool {
    extra_col_indexes
        .iter()
        .any(|idx| !is_sql_null_literal(&source_literals[*idx]))
}

fn build_insert_from_literals(tid: &TableId, cols: &[String], vals: &[String]) -> String {
    let col_list = cols
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "INSERT INTO {} ({}) VALUES ({})",
        tid.qualified(),
        col_list,
        vals.join(", ")
    )
}

fn build_upsert_from_literals(
    tid: &TableId,
    cols: &[String],
    vals: &[String],
    pk: &[String],
) -> String {
    let mut sql = build_insert_from_literals(tid, cols, vals);
    let pk_q = pk
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let pk_set: std::collections::BTreeSet<_> = pk.iter().collect();
    let sets = cols
        .iter()
        .filter(|c| !pk_set.contains(c))
        .map(|c| format!("{} = EXCLUDED.{}", quote_ident(c), quote_ident(c)))
        .collect::<Vec<_>>();
    let changed_predicates = cols
        .iter()
        .filter(|c| !pk_set.contains(c))
        .map(|c| {
            format!(
                "{}.{} IS DISTINCT FROM EXCLUDED.{}",
                tid.qualified(),
                quote_ident(c),
                quote_ident(c)
            )
        })
        .collect::<Vec<_>>();
    if sets.is_empty() {
        sql.push_str(&format!(" ON CONFLICT ({pk_q}) DO NOTHING;"));
    } else {
        sql.push_str(&format!(
            " ON CONFLICT ({pk_q}) DO UPDATE SET {} WHERE {};",
            sets.join(", "),
            changed_predicates.join(" OR ")
        ));
    }
    sql
}

fn build_row_match_predicate(cols: &[String], vals: &[String]) -> String {
    cols.iter()
        .zip(vals.iter())
        .map(|(c, v)| format!("{} IS NOT DISTINCT FROM {}", quote_ident(c), v))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn build_guarded_insert_for_no_pk(
    tid: &TableId,
    cols: &[String],
    vals: &[String],
    desired_count: i64,
) -> String {
    let col_list = cols
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    let row_pred = build_row_match_predicate(cols, vals);
    format!(
        "INSERT INTO {} ({}) SELECT {} WHERE (SELECT COUNT(*) FROM {} WHERE {}) < {};",
        tid.qualified(),
        col_list,
        vals.join(", "),
        tid.qualified(),
        row_pred,
        desired_count
    )
}

async fn multiset_diff_no_pk(w: &TableDataDiffWork<'_>, out: &mut DataDiffResult) -> Result<()> {
    let source = w.source_client;
    let target = w.target_client;
    let tid = w.tid;
    let schema = w.schema;
    let compare_cols = w.compare_cols;
    let write_cols = w.write_cols;
    let idempotent = w.idempotent;

    let hsql = row_hash_sql(compare_cols, tid);
    let target_sql = format!(
        "SELECT ({hsql}) AS h, {}.ctid::text AS ctid FROM {}",
        tid.qualified(),
        tid.qualified()
    );
    let source_literal_exprs = build_literal_exprs(schema, write_cols, tid)?;
    let source_sql = format!(
        "SELECT ({hsql}) AS h, {}.ctid::text AS ctid, {} FROM {}",
        tid.qualified(),
        source_literal_exprs.join(", "),
        tid.qualified()
    );

    let mut src_by_hash: HashMap<String, Vec<String>> = HashMap::new();
    let mut src_literals_by_ctid: HashMap<String, Vec<String>> = HashMap::new();
    for row in source.query(&source_sql, &[]).await? {
        let h: String = row.get(0);
        let ctid: String = row.get(1);
        src_by_hash.entry(h).or_default().push(ctid.clone());
        src_literals_by_ctid.insert(ctid, collect_literals_from_row(&row, 2, write_cols.len()));
    }

    let mut tgt_by_hash: HashMap<String, Vec<String>> = HashMap::new();
    for row in target.query(&target_sql, &[]).await? {
        let h: String = row.get(0);
        let ctid: String = row.get(1);
        tgt_by_hash.entry(h).or_default().push(ctid);
    }

    let mut src_counts: HashMap<String, i64> = HashMap::new();
    for (h, v) in &src_by_hash {
        src_counts.insert(h.clone(), v.len() as i64);
    }
    let mut tgt_counts: HashMap<String, i64> = HashMap::new();
    for (h, v) in &tgt_by_hash {
        tgt_counts.insert(h.clone(), v.len() as i64);
    }

    let mut inserts = 0usize;
    let mut deletes = 0usize;
    for (h, sc) in &src_counts {
        let tc = tgt_counts.get(h).copied().unwrap_or(0);
        if *sc > tc {
            inserts += (sc - tc) as usize;
        }
    }
    for (h, tc) in &tgt_counts {
        let sc = src_counts.get(h).copied().unwrap_or(0);
        if *tc > sc {
            deletes += (tc - sc) as usize;
        }
    }

    out.dml.push(format!(
        "-- 表 {} 无主键：按物理行 (ctid) + 整行 md5 对齐；DELETE 使用子查询限定单行，INSERT 从目标库拉取对应行。\n",
        tid.qualified()
    ));

    // 待迁移库多出的重复行：按哈希 multiset 删除多余物理行
    for (h, tgt_ctids) in &tgt_by_hash {
        let sc = src_counts.get(h).copied().unwrap_or(0);
        let tc = tgt_ctids.len() as i64;
        if tc <= sc {
            continue;
        }
        let excess = (tc - sc) as usize;
        let mut sorted = tgt_ctids.clone();
        sorted.sort();
        for ctid in sorted.iter().take(excess) {
            out.dml.push(format!(
                "DELETE FROM {} WHERE {}.ctid = '{}'::tid;",
                tid.qualified(),
                tid.qualified(),
                ctid.replace('\'', "''")
            ));
        }
    }

    // 目标库多出的行：在源库插入
    for (h, src_ctids) in &src_by_hash {
        let tc = tgt_counts.get(h).copied().unwrap_or(0);
        let sc = src_ctids.len() as i64;
        if sc <= tc {
            continue;
        }
        let excess = (sc - tc) as usize;
        let mut sorted = src_ctids.clone();
        sorted.sort();
        for (idx, ctid) in sorted.iter().take(excess).enumerate() {
            if let Some(vals) = src_literals_by_ctid.get(ctid) {
                if idempotent {
                    let desired_count = tc + (idx as i64) + 1;
                    out.dml.push(build_guarded_insert_for_no_pk(
                        tid,
                        write_cols,
                        vals,
                        desired_count,
                    ));
                } else {
                    out.dml.push(format!(
                        "{};",
                        build_insert_from_literals(tid, write_cols, vals)
                    ));
                }
            }
        }
    }

    if inserts + deletes > 0 {
        out.per_table.insert(
            tid.qualified(),
            TableDataChange {
                inserts,
                deletes,
                updates: 0,
            },
        );
    }

    Ok(())
}

async fn pk_diff(w: &TableDataDiffWork<'_>, out: &mut DataDiffResult) -> Result<()> {
    let source = w.source_client;
    let target = w.target_client;
    let tid = w.tid;
    let schema = w.schema;
    let compare_cols = w.compare_cols;
    let write_cols = w.write_cols;
    let idempotent = w.idempotent;

    let pk = &schema.primary_key;
    for c in pk {
        if !compare_cols.contains(c) {
            return Err(anyhow!(
                "表 {} 的主键列 {} 不在共有列中，无法生成 DML",
                tid.qualified(),
                c
            ));
        }
    }

    let hsql = row_hash_sql(compare_cols, tid);
    let mut target_sel = Vec::new();
    for c in pk {
        target_sel.push(format!("{}.{}::text", tid.qualified(), quote_ident(c)));
    }
    target_sel.push(format!("{hsql} AS h"));
    let target_sql = format!("SELECT {} FROM {}", target_sel.join(", "), tid.qualified());

    let mut tgt: HashMap<String, String> = HashMap::new();
    for row in target.query(&target_sql, &[]).await? {
        let mut pk_vals = Vec::new();
        for i in 0..pk.len() {
            let v: Option<String> = row.get(i);
            pk_vals.push(v.unwrap_or_default());
        }
        let h: String = row.get(pk.len());
        let key = pk_vals.join("\x1f");
        tgt.insert(key, h);
    }

    let mut ch = TableDataChange::default();
    let force_update_for_extra_cols = write_cols.len() > compare_cols.len();
    let compare_col_set: std::collections::BTreeSet<_> = compare_cols.iter().collect();
    let extra_col_indexes: Vec<usize> = write_cols
        .iter()
        .enumerate()
        .filter_map(|(idx, c)| (!compare_col_set.contains(c)).then_some(idx))
        .collect();
    let source_literal_exprs = build_literal_exprs(schema, write_cols, tid)?;
    let mut source_sel = Vec::new();
    for c in pk {
        source_sel.push(format!("{}.{}::text", tid.qualified(), quote_ident(c)));
    }
    source_sel.push(format!("{hsql} AS h"));
    source_sel.extend(source_literal_exprs);
    let source_sql = format!("SELECT {} FROM {}", source_sel.join(", "), tid.qualified());

    for row in source.query(&source_sql, &[]).await? {
        let mut pk_vals = Vec::new();
        for i in 0..pk.len() {
            let v: Option<String> = row.get(i);
            pk_vals.push(v.unwrap_or_default());
        }
        let h: String = row.get(pk.len());
        let key = pk_vals.join("\x1f");
        let vals = collect_literals_from_row(&row, pk.len() + 1, write_cols.len());

        match tgt.remove(&key) {
            None => {
                ch.inserts += 1;
                if idempotent {
                    out.dml.push(build_upsert_from_literals(
                        tid,
                        write_cols,
                        &vals,
                        &schema.primary_key,
                    ));
                } else {
                    out.dml.push(format!(
                        "{};",
                        build_insert_from_literals(tid, write_cols, &vals)
                    ));
                }
            }
            Some(th) => {
                let needs_extra_cols_update = force_update_for_extra_cols
                    && needs_forced_update_for_extra_cols(&extra_col_indexes, &vals);
                if th != h || needs_extra_cols_update {
                    ch.updates += 1;
                    if let Some(upd) =
                        build_update_from_literals(tid, write_cols, pk, &pk_vals, &vals)
                    {
                        out.dml.push(upd);
                    }
                }
            }
        }
    }

    for (key, _) in tgt {
        let pk_vals: Vec<String> = key.split('\x1f').map(|s| s.to_string()).collect();
        ch.deletes += 1;
        out.dml.push(build_delete(tid, pk, &pk_vals));
    }

    if ch.inserts + ch.deletes + ch.updates > 0 {
        out.per_table.insert(tid.qualified(), ch);
    }

    Ok(())
}

fn where_pk_text_clause(pk: &[String], pk_vals: &[String]) -> String {
    pk.iter()
        .zip(pk_vals.iter())
        .map(|(c, v)| format!("{}::text = {}", quote_ident(c), quote_literal(v)))
        .collect::<Vec<_>>()
        .join(" AND ")
}

fn build_update_from_literals(
    tid: &TableId,
    cols: &[String],
    pk: &[String],
    pk_vals: &[String],
    vals: &[String],
) -> Option<String> {
    let where_sql = where_pk_text_clause(pk, pk_vals);
    let pk_set: std::collections::BTreeSet<_> = pk.iter().collect();

    let mut sets = Vec::new();
    let mut changed = Vec::new();
    for (idx, cname) in cols.iter().enumerate() {
        if pk_set.contains(&cname) {
            continue;
        }
        sets.push(format!("{} = {}", quote_ident(cname), vals[idx]));
        changed.push(format!(
            "{} IS DISTINCT FROM {}",
            quote_ident(cname),
            vals[idx]
        ));
    }
    if sets.is_empty() {
        return None;
    }
    Some(format!(
        "UPDATE {} SET {} WHERE {} AND ({});",
        tid.qualified(),
        sets.join(", "),
        where_sql,
        changed.join(" OR ")
    ))
}

fn build_delete(tid: &TableId, pk: &[String], pk_vals: &[String]) -> String {
    let w = where_pk_text_clause(pk, pk_vals);
    format!("DELETE FROM {} WHERE {};", tid.qualified(), w)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tid() -> TableId {
        TableId {
            schema: "public".to_string(),
            name: "demo".to_string(),
        }
    }

    #[test]
    fn upsert_uses_conflict_update_with_change_guard() {
        let sql = build_upsert_from_literals(
            &tid(),
            &["id".into(), "name".into()],
            &["'1'".into(), "'alice'".into()],
            &["id".into()],
        );
        assert!(sql.contains("ON CONFLICT (\"id\") DO UPDATE SET"));
        assert!(sql.contains("\"name\" = EXCLUDED.\"name\""));
        assert!(sql.contains("\"public\".\"demo\".\"name\" IS DISTINCT FROM EXCLUDED.\"name\""));
    }

    #[test]
    fn upsert_pk_only_falls_back_to_do_nothing() {
        let sql =
            build_upsert_from_literals(&tid(), &["id".into()], &["'1'".into()], &["id".into()]);
        assert!(sql.contains("ON CONFLICT (\"id\") DO NOTHING;"));
    }

    #[test]
    fn guarded_insert_for_no_pk_uses_count_predicate() {
        let sql = build_guarded_insert_for_no_pk(
            &tid(),
            &["a".into(), "b".into()],
            &["'1'".into(), "NULL".into()],
            2,
        );
        assert!(sql.contains("INSERT INTO \"public\".\"demo\" (\"a\", \"b\") SELECT '1', NULL"));
        assert!(sql.contains("\"a\" IS NOT DISTINCT FROM '1'"));
        assert!(sql.contains("\"b\" IS NOT DISTINCT FROM NULL"));
        assert!(sql.contains("< 2;"));
    }

    #[test]
    fn update_from_literals_is_guarded_and_skips_pk_only() {
        let sql = build_update_from_literals(
            &tid(),
            &["id".into(), "name".into()],
            &["id".into()],
            &["1".into()],
            &["'1'".into(), "'bob'".into()],
        )
        .unwrap();
        assert!(sql.contains("UPDATE \"public\".\"demo\" SET \"name\" = 'bob'"));
        assert!(sql.contains("\"name\" IS DISTINCT FROM 'bob'"));

        let none = build_update_from_literals(
            &tid(),
            &["id".into()],
            &["id".into()],
            &["1".into()],
            &["'1'".into()],
        );
        assert!(none.is_none());
    }

    #[test]
    fn forced_update_checks_extra_columns_non_null() {
        assert!(needs_forced_update_for_extra_cols(
            &[1],
            &["'1'".into(), "'x'".into()]
        ));
        assert!(!needs_forced_update_for_extra_cols(
            &[1],
            &["'1'".into(), "NULL".into()]
        ));
    }
}
