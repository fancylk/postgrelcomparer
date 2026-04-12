use anyhow::{anyhow, Result};
use tokio_postgres::Client;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TableId {
    pub schema: String,
    pub name: String,
}

impl TableId {
    pub fn qualified(&self) -> String {
        format!(
            "{}.{}",
            crate::emit::quote_ident(&self.schema),
            crate::emit::quote_ident(&self.name)
        )
    }

    pub fn parse(spec: &str, default_schema: &str) -> Result<Self> {
        let s = spec.trim();
        if s.is_empty() {
            return Err(anyhow!("空表名"));
        }
        if let Some((sc, tb)) = s.split_once('.') {
            Ok(TableId {
                schema: sc.to_string(),
                name: tb.to_string(),
            })
        } else {
            Ok(TableId {
                schema: default_schema.to_string(),
                name: s.to_string(),
            })
        }
    }
}

#[derive(Debug, Clone)]
pub struct ServerInfo {
    pub version: String,
    pub version_num: i32,
}

pub async fn fetch_server_info(client: &Client) -> Result<ServerInfo> {
    let row = client
        .query_one(
            "SELECT version(), current_setting('server_version_num')::int",
            &[],
        )
        .await?;
    Ok(ServerInfo {
        version: row.get(0),
        version_num: row.get(1),
    })
}

#[derive(Debug, Clone)]
pub struct ColumnDef {
    pub name: String,
    pub type_sql: String,
    pub not_null: bool,
    pub default_expr: Option<String>,
}

#[derive(Debug, Clone)]
pub struct TableSchema {
    pub id: TableId,
    pub columns: Vec<ColumnDef>,
    /// 主键列名（按定义顺序）
    pub primary_key: Vec<String>,
    /// `pg_constraint` 中的主键约束名（用于 DROP/ADD CONSTRAINT）
    pub primary_key_constraint: Option<String>,
}

pub async fn list_user_base_tables(client: &Client) -> Result<Vec<TableId>> {
    let rows = client
        .query(
            "
            SELECT n.nspname, c.relname
            FROM pg_class c
            JOIN pg_namespace n ON n.oid = c.relnamespace
            WHERE c.relkind = 'r'
              AND n.nspname NOT IN ('pg_catalog', 'information_schema')
              AND n.nspname NOT LIKE 'pg\\_%' ESCAPE '\\'
            ORDER BY 1, 2
            ",
            &[],
        )
        .await?;
    Ok(rows
        .into_iter()
        .map(|r| TableId {
            schema: r.get(0),
            name: r.get(1),
        })
        .collect())
}

pub async fn fetch_table_schema(client: &Client, id: &TableId) -> Result<TableSchema> {
    let rows = client
        .query(
            "
            SELECT
              a.attname::text AS column_name,
              format_type(a.atttypid, a.atttypmod) AS col_type,
              a.attnotnull AS not_null,
              pg_get_expr(ad.adbin, ad.adrelid) AS col_default
            FROM pg_attribute a
            JOIN pg_class c ON c.oid = a.attrelid
            JOIN pg_namespace n ON n.oid = c.relnamespace
            LEFT JOIN pg_attrdef ad ON ad.adrelid = a.attrelid AND ad.adnum = a.attnum
            WHERE c.relkind = 'r'
              AND a.attnum > 0
              AND NOT a.attisdropped
              AND n.nspname = $1
              AND c.relname = $2
            ORDER BY a.attnum
            ",
            &[&id.schema, &id.name],
        )
        .await?;

    let pk_rows = client
        .query(
            "
            SELECT a.attname::text
            FROM pg_index i
            JOIN pg_class c ON c.oid = i.indrelid
            JOIN pg_namespace n ON n.oid = c.relnamespace
            JOIN pg_attribute a ON a.attrelid = c.oid AND a.attnum = ANY(i.indkey)
            WHERE i.indisprimary
              AND n.nspname = $1
              AND c.relname = $2
            ORDER BY array_position(i.indkey::int[], a.attnum)
            ",
            &[&id.schema, &id.name],
        )
        .await?;

    let pk_name_row = client
        .query_opt(
            "
            SELECT c.conname::text
            FROM pg_constraint c
            JOIN pg_class r ON r.oid = c.conrelid
            JOIN pg_namespace n ON n.oid = r.relnamespace
            WHERE c.contype = 'p'
              AND n.nspname = $1
              AND r.relname = $2
            LIMIT 1
            ",
            &[&id.schema, &id.name],
        )
        .await?;
    let primary_key_constraint: Option<String> = pk_name_row.map(|r| r.get(0));

    let columns: Vec<ColumnDef> = rows
        .into_iter()
        .map(|r| ColumnDef {
            name: r.get(0),
            type_sql: r.get(1),
            not_null: r.get(2),
            default_expr: r.get(3),
        })
        .collect();

    let primary_key: Vec<String> = pk_rows.into_iter().map(|r| r.get(0)).collect();

    Ok(TableSchema {
        id: id.clone(),
        columns,
        primary_key,
        primary_key_constraint,
    })
}
