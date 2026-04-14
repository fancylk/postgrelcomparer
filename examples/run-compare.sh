#!/usr/bin/env bash
set -euo pipefail

# 用法：
#   ./examples/run-compare.sh ./examples/config.v.toml
#   ./examples/run-compare.sh ./examples/config.r.toml
#   ./examples/run-compare.sh ./examples/config.r.toml \
#     --output-dir /tmp/out --flyway-root-dir /path/to/flyway
#
# 可选环境变量：
#   IMAGE=fancylk/postgrelcomparer:distroless
#   OUTPUT_DIR=/absolute/path/to/out
#   FLYWAY_ROOT_DIR=/absolute/path/to/flyway

usage() {
  cat <<'EOF'
用法:
  ./examples/run-compare.sh <config-file-path> [--output-dir <dir>] [--flyway-root-dir <dir>]

参数优先级:
  CLI 参数 > 环境变量 > 脚本默认值

环境变量:
  IMAGE
  OUTPUT_DIR
  FLYWAY_ROOT_DIR
EOF
}

if [[ $# -ge 1 && ( "$1" == "-h" || "$1" == "--help" ) ]]; then
  usage
  exit 0
fi

if [[ $# -lt 1 ]]; then
  usage >&2
  exit 1
fi

CONFIG_FILE="$1"
shift

CLI_OUTPUT_DIR=""
CLI_FLYWAY_ROOT_DIR=""
while [[ $# -gt 0 ]]; do
  case "$1" in
    --output-dir)
      if [[ $# -lt 2 ]]; then
        echo "缺少 --output-dir 的参数值" >&2
        exit 1
      fi
      CLI_OUTPUT_DIR="$2"
      shift 2
      ;;
    --flyway-root-dir)
      if [[ $# -lt 2 ]]; then
        echo "缺少 --flyway-root-dir 的参数值" >&2
        exit 1
      fi
      CLI_FLYWAY_ROOT_DIR="$2"
      shift 2
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      echo "未知参数: $1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

IMAGE="${IMAGE:-fancylk/postgrelcomparer:distroless}"
OUTPUT_DIR="${CLI_OUTPUT_DIR:-${OUTPUT_DIR:-/Users/taoge/postgrelcomparer/out-docker-config-driven}}"
FLYWAY_ROOT_DIR="${CLI_FLYWAY_ROOT_DIR:-${FLYWAY_ROOT_DIR:-/Users/taoge/Documents/IDEAProjects/airedge-dqa/airedge-backend-2.1/upgrade/src/main/resources/flyway}}"

if [[ ! -f "${CONFIG_FILE}" ]]; then
  echo "配置文件不存在: ${CONFIG_FILE}" >&2
  exit 1
fi
if [[ ! -d "${FLYWAY_ROOT_DIR}" ]]; then
  echo "Flyway 根目录不存在: ${FLYWAY_ROOT_DIR}" >&2
  exit 1
fi

mkdir -p "${OUTPUT_DIR}"

docker run --rm \
  -v "${OUTPUT_DIR}:/work/out" \
  -v "${FLYWAY_ROOT_DIR}:/flyway" \
  -v "${CONFIG_FILE}:/work/config.toml:ro" \
  -w /work \
  "${IMAGE}" \
  --config /work/config.toml
