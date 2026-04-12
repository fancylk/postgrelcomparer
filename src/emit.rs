/// 生成在 PostgreSQL 中安全可解析的标识符与字符串字面量（双引号 / 单引号转义）。
pub fn quote_ident(ident: &str) -> String {
    format!("\"{}\"", ident.replace('"', "\"\""))
}

pub fn quote_literal(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}
