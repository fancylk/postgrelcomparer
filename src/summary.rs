use std::collections::BTreeMap;

use crate::data_diff::TableDataChange;
use crate::introspect::ServerInfo;

pub fn build_summary(
    source: &ServerInfo,
    target: &ServerInfo,
    schema_lines: &[String],
    data_by_table: &BTreeMap<String, TableDataChange>,
    filter_lines: &[String],
) -> String {
    let mut s = String::new();
    s.push_str("======== PostgreSQL 对比汇总 ========\n\n");
    s.push_str(&format!("源库版本: {}\n", source.version.trim()));
    s.push_str(&format!(
        "源库 server_version_num: {}\n",
        source.version_num
    ));
    s.push_str(&format!("目标库版本: {}\n", target.version.trim()));
    s.push_str(&format!(
        "目标库 server_version_num: {}\n\n",
        target.version_num
    ));

    if !filter_lines.is_empty() {
        s.push_str("对比范围（按表名）:\n");
        for line in filter_lines {
            s.push_str(line);
            s.push('\n');
        }
        s.push('\n');
    }

    s.push_str("表结构变化描述:\n");
    if schema_lines.is_empty() {
        s.push_str("  （无结构性差异，或所选范围内无表结构差异）\n");
    } else {
        for line in schema_lines {
            s.push_str("  - ");
            s.push_str(line);
            s.push('\n');
        }
    }

    let changed_tables: Vec<_> = data_by_table
        .iter()
        .filter(|(_, c)| c.inserts + c.deletes + c.updates > 0)
        .collect();

    s.push_str("\n数据内容变更描述:\n");
    s.push_str(&format!("共 {} 张表内容有变化\n", changed_tables.len()));

    for (name, c) in &changed_tables {
        s.push_str(&format!(
            "  - {}：增加 {} 条数据，删除 {} 条数据，修改 {} 条数据\n",
            name, c.inserts, c.deletes, c.updates
        ));
    }

    if changed_tables.is_empty() {
        s.push_str("  （无数据差异，或所选表无主键且未产生可计数差异）\n");
    }

    s.push_str("\n=====================================\n");
    s
}
