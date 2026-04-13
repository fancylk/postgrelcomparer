use std::collections::BTreeSet;

use postgrelcomparer::introspect::TableId;
use postgrelcomparer::table_filter::{parse_table_specs, TableFilter};

fn tid(schema: &str, name: &str) -> TableId {
    TableId {
        schema: schema.to_string(),
        name: name.to_string(),
    }
}

#[test]
fn apply_exclude_only() {
    let mut src = BTreeSet::new();
    src.insert(tid("public", "a"));
    src.insert(tid("public", "b"));
    let mut ex = BTreeSet::new();
    ex.insert(tid("public", "b"));
    let f = TableFilter {
        include: None,
        exclude: ex,
    };
    let out = f.apply(&src).unwrap();
    assert_eq!(out.len(), 1);
    assert!(out.contains(&tid("public", "a")));
}

#[test]
fn apply_include_then_exclude() {
    let mut src = BTreeSet::new();
    src.insert(tid("public", "a"));
    src.insert(tid("public", "b"));
    src.insert(tid("public", "c"));
    let mut inc = BTreeSet::new();
    inc.insert(tid("public", "a"));
    inc.insert(tid("public", "b"));
    let mut ex = BTreeSet::new();
    ex.insert(tid("public", "b"));
    let f = TableFilter {
        include: Some(inc),
        exclude: ex,
    };
    let out = f.apply(&src).unwrap();
    assert_eq!(out.len(), 1);
    assert!(out.contains(&tid("public", "a")));
}

#[test]
fn parse_specs() {
    let v = vec!["public.t1".to_string(), "t2".to_string()];
    let s = parse_table_specs(&v, "public").unwrap();
    assert!(s.contains(&tid("public", "t1")));
    assert!(s.contains(&tid("public", "t2")));
}
