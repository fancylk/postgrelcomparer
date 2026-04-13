use postgrelcomparer::emit::{quote_ident, quote_literal};
use postgrelcomparer::introspect::TableId;

#[test]
fn quote_ident_escapes_double_quote() {
    assert_eq!(quote_ident(r#"a"b"#), r#""a""b""#);
}

#[test]
fn quote_literal_escapes_single_quote() {
    assert_eq!(quote_literal("O'Reilly"), "'O''Reilly'");
}

#[test]
fn table_id_parse_default_schema() {
    let t = TableId::parse("orders", "public").unwrap();
    assert_eq!(t.schema, "public");
    assert_eq!(t.name, "orders");
}

#[test]
fn table_id_parse_qualified() {
    let t = TableId::parse("billing.invoices", "public").unwrap();
    assert_eq!(t.schema, "billing");
    assert_eq!(t.name, "invoices");
}
