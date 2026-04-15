#!/usr/bin/env bash
# 端到端：验证 --schema-tables / --schema-exclude-tables / --data-tables / --data-exclude-tables
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$ROOT"
# shellcheck source=e2etest/lib.sh
source "$ROOT/e2etest/lib.sh"

SOURCE_URL="${SOURCE_URL:-postgres://postgres:postgres@127.0.0.1:55432/postgres}"
TARGET_URL="${TARGET_URL:-postgres://postgres:postgres@127.0.0.1:55433/postgres}"
OUT_DIR="${OUT_DIR:-$ROOT/e2etest/out-filters}"

need_cmd docker
need_cmd psql
need_cmd grep

echo "==> [filters e2e] 启动 PostgreSQL 15"
docker compose -f "$ROOT/e2etest/docker-compose.e2e.yml" up -d

wait_pg "$TARGET_URL" "目标库"
wait_pg "$SOURCE_URL" "源库"

echo "==> 灌入筛选场景 SQL"
psql "$TARGET_URL" -v ON_ERROR_STOP=1 -f "$ROOT/e2etest/sql/filters_target.sql"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$ROOT/e2etest/sql/filters_source.sql"

rm -rf "$OUT_DIR"
mkdir -p "$OUT_DIR"

echo "==> 运行 postgrelcomparer（分维度表筛选）"
cargo run --quiet --release -- \
  --source-url "$SOURCE_URL" \
  --target-url "$TARGET_URL" \
  --output-dir "$OUT_DIR" \
  --schema-tables public.filter_sync,public.filter_schema_only,public.filter_skip_dml \
  --schema-exclude-tables public.filter_skip_ddl \
  --data-tables public.filter_sync,public.filter_skip_ddl \
  --data-exclude-tables public.filter_schema_only

DDL="$OUT_DIR/incremental_schema.sql"
DML="$OUT_DIR/incremental_data.sql"
SUM="$OUT_DIR/summary.txt"

test -f "$DDL" && test -f "$DML" && test -f "$SUM"

echo "==> 断言生成物与筛选一致"
# DDL 应涉及 filter_sync、filter_schema_only、filter_skip_dml；不应为 filter_skip_ddl 生成结构语句（不出现其限定名）
grep -q 'filter_sync' "$DDL" || {
  echo "DDL 应包含 filter_sync" >&2
  exit 1
}
grep -q 'filter_schema_only' "$DDL" || {
  echo "DDL 应包含 filter_schema_only" >&2
  exit 1
}
grep -q 'filter_skip_dml' "$DDL" || {
  echo "DDL 应包含 filter_skip_dml（结构纳入 schema 集合）" >&2
  exit 1
}
if grep -q 'filter_skip_ddl' "$DDL"; then
  echo "DDL 不应包含 filter_skip_ddl（已 schema 排除）" >&2
  exit 1
fi

# DML 应涉及 filter_sync、filter_skip_ddl；不应涉及 filter_schema_only / filter_skip_dml
grep -q 'filter_sync' "$DML" || {
  echo "DML 应包含 filter_sync" >&2
  exit 1
}
grep -q 'filter_skip_ddl' "$DML" || {
  echo "DML 应包含 filter_skip_ddl" >&2
  exit 1
}
if grep -q 'filter_schema_only' "$DML"; then
  echo "DML 不应包含 filter_schema_only（已 data 排除）" >&2
  exit 1
fi
if grep -q 'filter_skip_dml' "$DML"; then
  echo "DML 不应包含 filter_skip_dml（已 data 排除）" >&2
  exit 1
fi

grep -q '对比范围' "$SUM" || {
  echo "summary 应含「对比范围」" >&2
  exit 1
}

echo "==> 对源执行 DDL + DML"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$DDL"
psql "$SOURCE_URL" -v ON_ERROR_STOP=1 -f "$DML"

echo "==> 断言目标库状态"
# filter_sync 行级应与源一致（共有列 id, v；flag 为 DDL 新增列，由 DEFAULT 填充，不参与数据 diff）
diff -q <(psql "$SOURCE_URL" -At -c "SELECT id, v FROM public.filter_sync ORDER BY id") \
  <(psql "$TARGET_URL" -At -c "SELECT id, v FROM public.filter_sync ORDER BY id") >/dev/null

# filter_schema_only：列集合与源一致；数据不要求一致（未做数据同步）
SC_COLS_SRC=$(psql "$SOURCE_URL" -At -c "SELECT column_name FROM information_schema.columns WHERE table_schema='public' AND table_name='filter_schema_only' ORDER BY ordinal_position")
SC_COLS_TGT=$(psql "$TARGET_URL" -At -c "SELECT column_name FROM information_schema.columns WHERE table_schema='public' AND table_name='filter_schema_only' ORDER BY ordinal_position")
if [[ "$SC_COLS_SRC" != "$SC_COLS_TGT" ]]; then
  echo "filter_schema_only 列不一致" >&2
  echo "src: $SC_COLS_SRC" >&2
  echo "tgt: $SC_COLS_TGT" >&2
  exit 1
fi

# filter_skip_ddl：目标仍无 extra 列；共有列 (id,v) 与源一致
if psql "$TARGET_URL" -At -c "SELECT 1 FROM information_schema.columns WHERE table_schema='public' AND table_name='filter_skip_ddl' AND column_name='extra'" | grep -q 1; then
  echo "filter_skip_ddl 不应出现 extra 列（结构未同步）" >&2
  exit 1
fi
diff -q <(psql "$SOURCE_URL" -At -c "SELECT id, v FROM public.filter_skip_ddl ORDER BY id") \
  <(psql "$TARGET_URL" -At -c "SELECT id, v FROM public.filter_skip_ddl ORDER BY id") >/dev/null

# filter_skip_dml：数据未同步，源仍为 source
T=$(psql "$SOURCE_URL" -At -c "SELECT v FROM public.filter_skip_dml WHERE id=1")
if [[ "$T" != "source" ]]; then
  echo "filter_skip_dml 应仍为 source，实际: $T" >&2
  exit 1
fi

echo "==> [filters e2e] 通过"
