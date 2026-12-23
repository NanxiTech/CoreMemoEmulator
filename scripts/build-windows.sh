#!/usr/bin/env bash
# 构建 CoreMemoEmulator Windows 桌面前端（release）。
# 产物：
#   target/release/CoreMemoEmulator.exe                    cargo 原始产物
#   target/release/CoreMemoEmulator-v<版本>-<架构>.exe      带版本/架构的可分发文件
#   CoreMemoEmulator-v<版本>-<架构>.exe                     复制到项目根目录，便于分发
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "${ROOT}"

cargo build -p corememo-windows --release "$@"

EXE="${ROOT}/target/release/CoreMemoEmulator.exe"
if [ ! -f "${EXE}" ]; then
    echo "错误: 未找到 ${EXE}" >&2
    exit 1
fi

# 版本号取 workspace.package.version，架构取实际编译目标（CARGO_BUILD_TARGET 优先）。
VERSION="$(sed -n 's/^version[[:space:]]*=[[:space:]]*"\([^"]*\)".*/\1/p' Cargo.toml | head -n1)"
TARGET="${CARGO_BUILD_TARGET:-$(rustc -vV | sed -n 's/^host: //p')}"
ARCH="$(printf '%s' "${TARGET}" | cut -d- -f1)"
if [ -z "${VERSION}" ] || [ -z "${ARCH}" ]; then
    echo "错误: 无法解析版本或架构（VERSION=${VERSION}, ARCH=${ARCH}）" >&2
    exit 1
fi

DIST_NAME="CoreMemoEmulator-v${VERSION}-${ARCH}.exe"
DIST_IN_TARGET="${ROOT}/target/release/${DIST_NAME}"
DIST_IN_ROOT="${ROOT}/${DIST_NAME}"
cp "${EXE}" "${DIST_IN_TARGET}"
cp "${EXE}" "${DIST_IN_ROOT}"

echo "已生成: ${EXE}"
echo "已生成: ${DIST_IN_TARGET}"
echo "已生成: ${DIST_IN_ROOT}"
