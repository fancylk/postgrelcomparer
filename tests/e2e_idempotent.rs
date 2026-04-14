//! 端到端：同一份增量脚本重复执行后仍成功且结果一致（幂等）。
//! 显式运行：cargo test --test e2e_idempotent -- --ignored --nocapture

use std::process::Command;

#[test]
#[ignore = "requires docker/psql/pg_dump; run explicitly"]
fn e2e_idempotent_via_shell() {
    let root = env!("CARGO_MANIFEST_DIR");
    let script = format!("{root}/e2etest/e2e-docker-idempotent.sh");
    let status = Command::new("bash")
        .arg(&script)
        .status()
        .expect("无法执行 bash（幂等端到端脚本）");
    assert!(
        status.success(),
        "e2etest/e2e-docker-idempotent.sh 失败，退出码: {:?}",
        status.code()
    );
}
