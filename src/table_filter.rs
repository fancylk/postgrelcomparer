use std::collections::BTreeSet;

use anyhow::{anyhow, Result};

use crate::introspect::TableId;

/// 单维度（结构或数据）的表筛选：先按 include 收缩，再减去 exclude。
#[derive(Debug, Clone, Default)]
pub struct TableFilter {
    /// `None` 表示「全部用户基表」；`Some` 表示仅这些表（须均存在于当前用于筛选的基准表集合）
    pub include: Option<BTreeSet<TableId>>,
    pub exclude: BTreeSet<TableId>,
}

impl TableFilter {
    pub fn apply(&self, source_tables: &BTreeSet<TableId>) -> Result<BTreeSet<TableId>> {
        let base: BTreeSet<TableId> = if let Some(inc) = &self.include {
            if inc.is_empty() {
                return Ok(BTreeSet::new());
            }
            for id in inc {
                if !source_tables.contains(id) {
                    return Err(anyhow!(
                        "表 {} 不在对齐基准库用户基表列表中（include 无效）",
                        id.qualified()
                    ));
                }
            }
            source_tables.intersection(inc).cloned().collect()
        } else {
            source_tables.clone()
        };

        Ok(base.difference(&self.exclude).cloned().collect())
    }
}

/// 解析逗号分隔的 `schema.table` 或 `table`（默认 schema `public`）。
pub fn parse_table_specs(specs: &[String], default_schema: &str) -> Result<BTreeSet<TableId>> {
    let mut out = BTreeSet::new();
    for sp in specs {
        let id = TableId::parse(sp, default_schema)?;
        out.insert(id);
    }
    Ok(out)
}
