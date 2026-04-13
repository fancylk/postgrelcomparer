//! 端到端：表名分维度筛选（需 Docker + psql + pg_dump 环境由 shell 脚本检查）。
//! 本地/CI 无 Docker 时跳过：`cargo test` 默认不运行。
//! 显式运行：`cargo test --test e2e_table_filters -- --ignored --nocapture`

use std::process::Command;

#[test]
#[ignore = "需要 Docker 与 psql；运行: ./scripts/e2e-table-filters.sh 或 cargo test -- --ignored"]
fn e2e_table_filters_via_shell() {
    let root = env!("CARGO_MANIFEST_DIR");
    let script = format!("{root}/scripts/e2e-table-filters.sh");
    let status = Command::new("bash")
        .arg(&script)
        .status()
        .expect("无法执行 bash（端到端脚本）");
    assert!(
        status.success(),
        "e2e-table-filters.sh 失败，退出码: {:?}",
        status.code()
    );
}
