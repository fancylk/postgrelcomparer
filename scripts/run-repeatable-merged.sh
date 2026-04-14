#!/usr/bin/env bash
set -euo pipefail

# 用法：
#   ./scripts/run-repeatable-merged.sh
# 可通过环境变量覆盖默认值，例如：
#   IMAGE=postgrelcomparer:distroless SOURCE_URL=... TARGET_URL=... ./scripts/run-repeatable-merged.sh
# 默认使用 Docker Hub 镜像：fancylk/postgrelcomparer:distroless

IMAGE="${IMAGE:-fancylk/postgrelcomparer:distroless}"
SOURCE_URL="${SOURCE_URL:-postgres://postgres:postgres@host.docker.internal:5433/3.0.2final}"
TARGET_URL="${TARGET_URL:-postgres://postgres:postgres@host.docker.internal:5433/3.0.3final}"
OUTPUT_DIR="${OUTPUT_DIR:-/Users/taoge/postgrelcomparer/out-docker-repeatable-merged}"
FLYWAY_ROOT_DIR="${FLYWAY_ROOT_DIR:-/Users/taoge/Documents/IDEAProjects/airedge-dqa/airedge-backend-2.1/upgrade/src/main/resources/flyway}"
REPEATABLE_NAME="${REPEATABLE_NAME:-compare_302_to_303final}"
REPEATABLE_SUFFIX="${REPEATABLE_SUFFIX:-deploysql}"
REPEATABLE_DIR="${REPEATABLE_DIR:-}"

if [[ ! -d "${FLYWAY_ROOT_DIR}" ]]; then
  echo "Flyway 根目录不存在: ${FLYWAY_ROOT_DIR}" >&2
  exit 1
fi

mkdir -p "${OUTPUT_DIR}"

repeatable_dir_args=()
if [[ -n "${REPEATABLE_DIR}" ]]; then
  repeatable_dir_args+=(--migration-repeatable-dir "${REPEATABLE_DIR}")
fi

docker run --rm \
  -v "${OUTPUT_DIR}:/work/out" \
  -v "${FLYWAY_ROOT_DIR}:/flyway" \
  -w /work \
  "${IMAGE}" \
  --source-url "${SOURCE_URL}" \
  --target-url "${TARGET_URL}" \
  --output-dir /work/out \
  --compare-content both \
  --sql-output-mode merged \
  --migration-repeatable true \
  --migration-repeatable-name "${REPEATABLE_NAME}" \
  --migration-repeatable-suffix "${REPEATABLE_SUFFIX}" \
  --migration-root-dir /flyway \
  "${repeatable_dir_args[@]}"

echo "完成。"
echo "summary: ${OUTPUT_DIR}/summary.txt"
if [[ -n "${REPEATABLE_DIR}" ]]; then
  echo "repeatable: ${REPEATABLE_DIR}/R__NNN_${REPEATABLE_NAME}_${REPEATABLE_SUFFIX}.sql（实际文件名按目录内最大 NNN 递增）"
else
  echo "repeatable: ${FLYWAY_ROOT_DIR}/migration/projectupdates/R__NNN_${REPEATABLE_NAME}_${REPEATABLE_SUFFIX}.sql（实际文件名按目录内最大 NNN 递增）"
fi
