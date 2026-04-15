//! 源库多出、目标不存在的用户基表：生成幂等 DROP 块（与写入 incremental_schema 首段一致）。

use std::collections::BTreeSet;

use crate::introspect::TableId;

const DROP_BLOCK_HEADER: &str = "-- 目标库不存在、仅源库存在的用户基表（对齐目标状态时删除；CASCADE 便于处理外键等依赖）";

/// 返回 `None` 表示无需生成 DROP 段。
pub fn drop_source_only_table_block(ids: &BTreeSet<TableId>) -> Option<String> {
    if ids.is_empty() {
        return None;
    }
    let mut lines = vec![DROP_BLOCK_HEADER.to_string()];
    for id in ids.iter() {
        lines.push(format!(
            "DROP TABLE IF EXISTS {} CASCADE;",
            id.qualified()
        ));
    }
    Some(lines.join("\n"))
}
