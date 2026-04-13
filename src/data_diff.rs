use std::collections::{BTreeMap, HashMap};

use anyhow::{anyhow, Result};
use tokio_postgres::types::ToSql;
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

pub async fn diff_table_data(
    source: &Client,
    target: &Client,
    schema: &TableSchema,
    target_schema: &TableSchema,
) -> Result<DataDiffResult> {
    let mut out = DataDiffResult::default();
    let tid = &schema.id;
    let key = tid.qualified();

    let common_cols = common_columns_ordered(schema, target_schema);
    if common_cols.is_empty() {
        return Err(anyhow!("表 {} 没有可对齐的共有列", key));
    }

    if schema.primary_key.is_empty() {
        multiset_diff_no_pk(source, target, tid, schema, &common_cols, &mut out).await?;
        return Ok(out);
    }

    pk_diff(
        source,
        target,
        tid,
        schema,
        target_schema,
        &common_cols,
        &mut out,
    )
    .await?;
    Ok(out)
}

/// 源库独有、将在目标库新建的表：生成全量 INSERT（按 ctid 逐行，避免主键依赖）。
pub async fn append_full_table_copy(
    source: &Client,
    schema: &TableSchema,
    out: &mut DataDiffResult,
) -> Result<()> {
    let tid = &schema.id;
    let cols: Vec<&str> = schema.columns.iter().map(|c| c.name.as_str()).collect();
    if cols.is_empty() {
        return Ok(());
    }

    let sel_cols: String = cols
        .iter()
        .map(|c| format!("t.{}", quote_ident(c)))
        .collect::<Vec<_>>()
        .join(", ");

    let sql = format!("SELECT t.ctid::text, {sel_cols} FROM {} t", tid.qualified());
    let rows = source.query(&sql, &[]).await?;

    let ch = out.per_table.entry(tid.qualified()).or_default();

    for row in rows {
        let ctid: String = row.get(0);
        let where_sql = "t.ctid = $1::tid";
        let params: [&(dyn ToSql + Sync); 1] = [&ctid];

        let mut vals = Vec::new();
        for cname in cols.iter() {
            let ctype = schema
                .columns
                .iter()
                .find(|c| c.name == *cname)
                .map(|c| c.type_sql.as_str())
                .unwrap_or("text");
            let lit = quote_cell(source, tid, cname, ctype, where_sql, &params).await?;
            vals.push(lit);
        }

        let col_list = cols
            .iter()
            .map(|c| quote_ident(c))
            .collect::<Vec<_>>()
            .join(", ");
        out.dml.push(format!(
            "INSERT INTO {} ({}) VALUES ({});",
            tid.qualified(),
            col_list,
            vals.join(", ")
        ));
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
    format!("md5(concat_ws(E'\\x1e', {}))", parts.join(", "))
}

async fn quote_cell(
    client: &Client,
    tid: &TableId,
    col_name: &str,
    col_type: &str,
    where_sql: &str,
    params: &[&(dyn ToSql + Sync)],
) -> Result<String> {
    let sql = format!(
        "SELECT quote_nullable((t.{})::{})::text FROM {} t WHERE {}",
        quote_ident(col_name),
        col_type,
        tid.qualified(),
        where_sql
    );
    let row = client
        .query_one(&sql, params)
        .await
        .map_err(|e| anyhow!("生成列字面量失败 {}.{}: {e}", tid.qualified(), col_name))?;
    let s: String = row.get(0);
    Ok(s)
}

async fn multiset_diff_no_pk(
    source: &Client,
    target: &Client,
    tid: &TableId,
    schema: &TableSchema,
    cols: &[String],
    out: &mut DataDiffResult,
) -> Result<()> {
    let hsql = row_hash_sql(cols, tid);
    let sql = format!(
        "SELECT ({hsql}) AS h, t.ctid::text AS ctid FROM {} t",
        tid.qualified()
    );

    let mut src_by_hash: HashMap<Vec<u8>, Vec<String>> = HashMap::new();
    for row in source.query(&sql, &[]).await? {
        let h: Vec<u8> = row.get(0);
        let ctid: String = row.get(1);
        src_by_hash.entry(h).or_default().push(ctid);
    }

    let mut tgt_by_hash: HashMap<Vec<u8>, Vec<String>> = HashMap::new();
    for row in target.query(&sql, &[]).await? {
        let h: Vec<u8> = row.get(0);
        let ctid: String = row.get(1);
        tgt_by_hash.entry(h).or_default().push(ctid);
    }

    let mut src_counts: HashMap<Vec<u8>, i64> = HashMap::new();
    for (h, v) in &src_by_hash {
        src_counts.insert(h.clone(), v.len() as i64);
    }
    let mut tgt_counts: HashMap<Vec<u8>, i64> = HashMap::new();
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
        "-- 表 {} 无主键：按物理行 (ctid) + 整行 md5 对齐；DELETE 使用子查询限定单行，INSERT 从源库拉取对应行。\n",
        tid.qualified()
    ));

    // 目标库多出的重复行：按哈希 multiset 删除多余物理行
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
                "DELETE FROM {} t WHERE t.ctid = '{}'::tid;",
                tid.qualified(),
                ctid.replace('\'', "''")
            ));
        }
    }

    // 源库多出的行：在目标库插入
    for (h, src_ctids) in &src_by_hash {
        let tc = tgt_counts.get(h).copied().unwrap_or(0);
        let sc = src_ctids.len() as i64;
        if sc <= tc {
            continue;
        }
        let excess = (sc - tc) as usize;
        let mut sorted = src_ctids.clone();
        sorted.sort();
        for ctid in sorted.iter().take(excess) {
            let ins = build_insert_from_ctid(source, tid, schema, cols, ctid).await?;
            out.dml.push(ins);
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

async fn build_insert_from_ctid(
    source: &Client,
    tid: &TableId,
    schema: &TableSchema,
    cols: &[String],
    ctid: &str,
) -> Result<String> {
    let where_sql = "t.ctid = $1::tid";
    let params: [&(dyn ToSql + Sync); 1] = [&ctid];
    let mut vals = Vec::new();
    for cname in cols {
        let ctype = schema
            .columns
            .iter()
            .find(|c| c.name == *cname)
            .map(|c| c.type_sql.as_str())
            .unwrap_or("text");
        let lit = quote_cell(source, tid, cname, ctype, where_sql, &params).await?;
        vals.push(lit);
    }
    let col_list = cols
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "INSERT INTO {} ({}) VALUES ({});",
        tid.qualified(),
        col_list,
        vals.join(", ")
    ))
}

async fn pk_diff(
    source: &Client,
    target: &Client,
    tid: &TableId,
    schema: &TableSchema,
    target_schema: &TableSchema,
    cols: &[String],
    out: &mut DataDiffResult,
) -> Result<()> {
    let pk = &schema.primary_key;
    for c in pk {
        if !cols.contains(c) {
            return Err(anyhow!(
                "表 {} 的主键列 {} 不在共有列中，无法生成 DML",
                tid.qualified(),
                c
            ));
        }
    }

    let hsql = row_hash_sql(cols, tid);
    let mut sel = Vec::new();
    for c in pk {
        sel.push(format!("{}.{}::text", tid.qualified(), quote_ident(c)));
    }
    sel.push(format!("{hsql} AS h"));
    let sql = format!("SELECT {} FROM {}", sel.join(", "), tid.qualified());

    let mut tgt: HashMap<String, Vec<u8>> = HashMap::new();
    for row in target.query(&sql, &[]).await? {
        let mut pk_vals = Vec::new();
        for i in 0..pk.len() {
            let v: Option<String> = row.get(i);
            pk_vals.push(v.unwrap_or_default());
        }
        let h: Vec<u8> = row.get(pk.len());
        let key = pk_vals.join("\x1f");
        tgt.insert(key, h);
    }

    let mut ch = TableDataChange::default();

    for row in source.query(&sql, &[]).await? {
        let mut pk_vals = Vec::new();
        for i in 0..pk.len() {
            let v: Option<String> = row.get(i);
            pk_vals.push(v.unwrap_or_default());
        }
        let h: Vec<u8> = row.get(pk.len());
        let key = pk_vals.join("\x1f");

        match tgt.remove(&key) {
            None => {
                ch.inserts += 1;
                let ins = fetch_insert_statement(source, tid, schema, cols, pk, &pk_vals).await?;
                out.dml.push(ins);
            }
            Some(th) => {
                if th != h {
                    ch.updates += 1;
                    let upd = fetch_update_statement(
                        source,
                        tid,
                        schema,
                        target_schema,
                        cols,
                        pk,
                        &pk_vals,
                    )
                    .await?;
                    out.dml.push(upd);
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

async fn fetch_insert_statement(
    source: &Client,
    tid: &TableId,
    schema: &TableSchema,
    cols: &[String],
    pk: &[String],
    pk_vals: &[String],
) -> Result<String> {
    let where_sql = where_pk_text_clause(pk, pk_vals);
    let mut vals = Vec::new();
    for cname in cols {
        let ctype = schema
            .columns
            .iter()
            .find(|c| c.name == *cname)
            .map(|c| c.type_sql.as_str())
            .unwrap_or("text");
        let lit = quote_cell(source, tid, cname, ctype, &where_sql, &[]).await?;
        vals.push(lit);
    }
    let col_list = cols
        .iter()
        .map(|c| quote_ident(c))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(format!(
        "INSERT INTO {} ({}) VALUES ({});",
        tid.qualified(),
        col_list,
        vals.join(", ")
    ))
}

async fn fetch_update_statement(
    source: &Client,
    tid: &TableId,
    schema: &TableSchema,
    target_schema: &TableSchema,
    cols: &[String],
    pk: &[String],
    pk_vals: &[String],
) -> Result<String> {
    let where_sql = where_pk_text_clause(pk, pk_vals);
    let pk_set: std::collections::BTreeSet<_> = pk.iter().collect();

    let mut sets = Vec::new();
    for cname in cols {
        if pk_set.contains(&cname) {
            continue;
        }
        let s_col = schema.columns.iter().find(|c| c.name == *cname);
        let t_col = target_schema.columns.iter().find(|c| c.name == *cname);
        let _type_changed = s_col.map(|c| &c.type_sql) != t_col.map(|c| &c.type_sql);
        if _type_changed {
            // 类型不同仍尝试按源类型序列化；目标执行时若失败需人工调整
        }
        let ctype = s_col
            .map(|c| c.type_sql.as_str())
            .or_else(|| t_col.map(|c| c.type_sql.as_str()))
            .unwrap_or("text");
        let lit = quote_cell(source, tid, cname, ctype, &where_sql, &[]).await?;
        sets.push(format!("{} = {}", quote_ident(cname), lit));
    }
    if sets.is_empty() {
        return Ok(format!(
            "-- 表 {} 主键外列无变化或仅主键列，跳过 UPDATE\n",
            tid.qualified()
        ));
    }
    Ok(format!(
        "UPDATE {} SET {} WHERE {};",
        tid.qualified(),
        sets.join(", "),
        where_sql
    ))
}

fn build_delete(tid: &TableId, pk: &[String], pk_vals: &[String]) -> String {
    let w = where_pk_text_clause(pk, pk_vals);
    format!("DELETE FROM {} WHERE {};", tid.qualified(), w)
}
