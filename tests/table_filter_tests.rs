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

#[test]
fn apply_schema_baseline_allows_include_only_on_source() {
    let mut target = BTreeSet::new();
    target.insert(tid("public", "a"));
    let mut source = BTreeSet::new();
    source.insert(tid("public", "a"));
    source.insert(tid("app", "orphan"));
    let mut inc = BTreeSet::new();
    inc.insert(tid("public", "a"));
    inc.insert(tid("app", "orphan"));
    let f = TableFilter {
        include: Some(inc),
        exclude: BTreeSet::new(),
    };
    let out = f.apply_schema_baseline(&target, &source).unwrap();
    assert_eq!(out.len(), 1);
    assert!(out.contains(&tid("public", "a")));
}

#[test]
fn source_only_tables_to_drop_all_when_no_include() {
    let mut source_only = BTreeSet::new();
    source_only.insert(tid("app", "a"));
    source_only.insert(tid("app", "b"));
    let f = TableFilter {
        include: None,
        exclude: BTreeSet::new(),
    };
    let drop = f.source_only_tables_to_drop(&source_only);
    assert_eq!(drop.len(), 2);
}

#[test]
fn source_only_tables_to_drop_respects_include_exclude() {
    let mut source_only = BTreeSet::new();
    source_only.insert(tid("app", "x"));
    source_only.insert(tid("app", "y"));
    let mut ex = BTreeSet::new();
    ex.insert(tid("app", "y"));
    let mut inc = BTreeSet::new();
    inc.insert(tid("public", "a"));
    inc.insert(tid("app", "x"));
    let f = TableFilter {
        include: Some(inc),
        exclude: ex,
    };
    let drop = f.source_only_tables_to_drop(&source_only);
    assert_eq!(drop.len(), 1);
    assert!(drop.contains(&tid("app", "x")));
}
