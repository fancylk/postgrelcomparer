#!/usr/bin/env bash
# 端到端幂等验证：在主场景通过后，重复执行同一份 DDL+DML，确保不报错且结果不变。
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"

SOURCE_URL="${SOURCE_URL:-postgres://postgres:postgres@127.0.0.1:55432/postgres}"
TARGET_URL="${TARGET_URL:-postgres://postgres:postgres@127.0.0.1:55433/postgres}"
OUT_DIR="${OUT_DIR:-$ROOT/e2etest/out}"

echo "==> 清理旧 e2e 容器与卷"
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" down -v >/dev/null 2>&1 || true

echo "==> 先跑主场景 e2e（生成并执行首轮增量）"
"$ROOT/e2etest/e2e-docker.sh"

echo "==> 二次执行同一份 DDL + DML（幂等性）"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$OUT_DIR/incremental_schema.sql"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$OUT_DIR/incremental_data.sql"

echo "==> 校验二次执行后目标仍与源一致"
python3 - <<'PY'
import subprocess
import sys
import os

source_url = os.environ.get("SOURCE_URL", "postgres://postgres:postgres@127.0.0.1:55432/postgres")
target_url = os.environ.get("TARGET_URL", "postgres://postgres:postgres@127.0.0.1:55433/postgres")

def dump_inserts(url: str):
    p = subprocess.run(
        [
            "pg_dump",
            url,
            "--data-only",
            "--column-inserts",
            "--no-owner",
            "--no-privileges",
            "-n",
            "public",
            "-n",
            "app",
        ],
        capture_output=True,
        text=True,
        check=True,
    )
    return sorted([ln for ln in p.stdout.splitlines() if ln.startswith("INSERT INTO")])

src = dump_inserts(source_url)
tgt = dump_inserts(target_url)

if src != tgt:
    print("失败: 二次执行后目标与源 INSERT 集合不一致", file=sys.stderr)
    src_set = set(src)
    tgt_set = set(tgt)
    for line in sorted(tgt_set - src_set)[:10]:
        print(f"+ {line}", file=sys.stderr)
    for line in sorted(src_set - tgt_set)[:10]:
        print(f"- {line}", file=sys.stderr)
    sys.exit(1)

print("==> [idempotent e2e] 通过")
PY
