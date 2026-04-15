//! 端到端：删除源侧多余表（最小库场景）。
//! 显式运行：`cargo test --test e2e_drop_extra_source_small -- --ignored --nocapture`

use std::process::Command;

#[test]
#[ignore = "requires docker/psql/pg_dump; run explicitly"]
fn e2e_drop_extra_source_small_via_shell() {
    let root = env!("CARGO_MANIFEST_DIR");
    let script = format!("{root}/e2etest/e2e-drop-extra-source-small.sh");
    let status = Command::new("bash")
        .arg(&script)
        .status()
        .expect("无法执行 bash（e2e-drop-extra-source-small）");
    assert!(
        status.success(),
        "e2etest/e2e-drop-extra-source-small.sh 失败，退出码: {:?}",
        status.code()
    );
}
