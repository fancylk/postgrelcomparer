//! 源侧多余表 DROP 块格式（与 `drop_extra` 模块一致）。

use std::collections::BTreeSet;

use postgrelcomparer::drop_extra::drop_source_only_table_block;
use postgrelcomparer::introspect::TableId;

fn tid(schema: &str, name: &str) -> TableId {
    TableId {
        schema: schema.to_string(),
        name: name.to_string(),
    }
}

#[test]
fn drop_block_none_when_empty() {
    assert!(drop_source_only_table_block(&BTreeSet::new()).is_none());
}

#[test]
fn drop_block_single_table_quoted() {
    let mut s = BTreeSet::new();
    s.insert(tid("app", "only_source"));
    let block = drop_source_only_table_block(&s).expect("non-empty");
    assert!(block.starts_with("-- 目标库不存在"));
    assert!(block.contains("DROP TABLE IF EXISTS \"app\".\"only_source\" CASCADE;"));
    assert!(!block.contains("\n\nDROP")); // 单表一段
}

#[test]
fn drop_block_multiple_sorted_by_table_id() {
    let mut s = BTreeSet::new();
    s.insert(tid("public", "zeta"));
    s.insert(tid("app", "alpha"));
    s.insert(tid("public", "beta"));
    let block = drop_source_only_table_block(&s).expect("non-empty");
    let pos_app = block.find("\"app\".\"alpha\"").expect("app.alpha");
    let pos_pub_b = block.find("\"public\".\"beta\"").expect("public.beta");
    let pos_pub_z = block.find("\"public\".\"zeta\"").expect("public.zeta");
    assert!(pos_app < pos_pub_b && pos_pub_b < pos_pub_z);
}

#[test]
fn drop_block_escapes_special_identifiers() {
    let mut s = BTreeSet::new();
    s.insert(tid(r#"weird"schema"#, r#"tbl"name"#));
    let block = drop_source_only_table_block(&s).expect("non-empty");
    assert!(block.contains(r#""weird""schema""#));
    assert!(block.contains(r#""tbl""name""#));
}
