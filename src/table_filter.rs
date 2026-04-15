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
    /// 数据维度等：基准仅为目标库用户基表时，include 须全部落在 `baseline` 内。
    pub fn apply(&self, baseline: &BTreeSet<TableId>) -> Result<BTreeSet<TableId>> {
        self.apply_intersect_baseline(baseline, baseline)
    }

    /// 结构维度：include 中的表名可落在目标或源任一侧（仅源存在的表不参与 CREATE/ALTER，但可配合「删除源侧多余表」写入 include 以限定 DROP 范围）。
    pub fn apply_schema_baseline(
        &self,
        target_ids: &BTreeSet<TableId>,
        source_ids: &BTreeSet<TableId>,
    ) -> Result<BTreeSet<TableId>> {
        let legal: BTreeSet<TableId> = target_ids.union(source_ids).cloned().collect();
        self.apply_intersect_baseline(target_ids, &legal)
    }

    fn apply_intersect_baseline(
        &self,
        baseline: &BTreeSet<TableId>,
        include_legal: &BTreeSet<TableId>,
    ) -> Result<BTreeSet<TableId>> {
        let base: BTreeSet<TableId> = if let Some(inc) = &self.include {
            if inc.is_empty() {
                return Ok(BTreeSet::new());
            }
            for id in inc {
                if !include_legal.contains(id) {
                    return Err(anyhow!(
                        "表 {} 不在当前用于校验的表名合法集合中（include 无效）",
                        id.qualified()
                    ));
                }
            }
            baseline.intersection(inc).cloned().collect()
        } else {
            baseline.clone()
        };

        Ok(base.difference(&self.exclude).cloned().collect())
    }

    /// 源库有而目标库无的用户基表：在启用「删除源侧多余表」时候选集合；先减 exclude，再在 include 模式下仅保留仍出现在 include 中的项。
    pub fn source_only_tables_to_drop(&self, source_only: &BTreeSet<TableId>) -> BTreeSet<TableId> {
        let after_exclude: BTreeSet<TableId> = source_only
            .difference(&self.exclude)
            .cloned()
            .collect();
        match &self.include {
            None => after_exclude,
            Some(inc) => after_exclude.intersection(inc).cloned().collect(),
        }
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
