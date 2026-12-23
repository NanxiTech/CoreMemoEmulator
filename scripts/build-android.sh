#!/usr/bin/env bash
# 交叉编译 CoreMemoEmulator FFI（corememo-ffi → libcorememo.so）为 Android 各 ABI，
# 并把产物复制到 apps/android/app/src/main/jniLibs/<abi>/。
#
# 用法:
#   scripts/build-android.sh [debug|release]
#
# 环境变量:
#   ANDROID_NDK_HOME   NDK 根目录（未设置时依次尝试 $ANDROID_HOME/ndk、$ANDROID_SDK_ROOT/ndk、
#                      D:/ProgramData/AndroidSDK/ndk 下版本号最大的 NDK）
#   ANDROID_API        最低 API 级别（默认 21）
#   ANDROID_ABIS       空格分隔的目标 ABI 列表（默认 "arm64-v8a armeabi-v7a x86_64"）
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
PROFILE="${1:-release}"
ANDROID_API="${ANDROID_API:-21}"
ANDROID_ABIS="${ANDROID_ABIS:-arm64-v8a armeabi-v7a x86_64}"
OUT_DIR="${ROOT}/apps/android/app/src/main/jniLibs"

# 把 Windows 风格路径（D:\Foo\Bar）转为 Git Bash / MSYS 可识别的 /d/Foo/Bar
to_posix() {
    local p="$1"
    if [[ "${p}" =~ ^[A-Za-z]:[\\/] ]]; then
        local drive="${p:0:1}"
        drive="$(echo "${drive}" | tr 'A-Z' 'a-z')"
        p="/${drive}/${p:3}"
    fi
    p="${p//\\//}"
    printf '%s' "${p}"
}

find_ndk() {
    local candidates=()
    [ -n "${ANDROID_NDK_HOME:-}" ] && candidates+=("${ANDROID_NDK_HOME}")
    [ -n "${ANDROID_HOME:-}" ] && candidates+=("${ANDROID_HOME}")
    [ -n "${ANDROID_SDK_ROOT:-}" ] && candidates+=("${ANDROID_SDK_ROOT}")
    candidates+=("/d/ProgramData/AndroidSDK" "/c/Users/${USER:-}/AppData/Local/Android/Sdk" "$HOME/Android/Sdk")
    for raw in "${candidates[@]}"; do
        local ndk_home="$(to_posix "${raw}")/ndk"
        if [ -d "${ndk_home}" ]; then
            ls -1 "${ndk_home}" | sort -V | tail -n 1 | sed "s|^|${ndk_home}/|"
            return
        fi
    done
}

NDK="$(to_posix "${ANDROID_NDK_HOME:-}")"
if [ -z "${NDK}" ] || [ ! -d "${NDK}" ]; then
    NDK="$(find_ndk || true)"
fi
if [ -z "${NDK}" ]; then
    echo "错误: 找不到 Android NDK，请设置 ANDROID_NDK_HOME" >&2
    exit 1
fi
NDK="$(to_posix "${NDK}")"
# 兼容 Windows / macOS / Linux 的 NDK 主机目录名
HOST_TAG=""
for tag in windows-x86_64 darwin-x86_64 darwin-arm64 linux-x86_64; do
    if [ -d "${NDK}/toolchains/llvm/prebuilt/${tag}" ]; then
        HOST_TAG="${tag}"
        break
    fi
done
if [ -z "${HOST_TAG}" ]; then
    echo "错误: 在 ${NDK} 下找不到 LLVM 工具链" >&2
    exit 1
fi
BIN="${NDK}/toolchains/llvm/prebuilt/${HOST_TAG}/bin"
echo "NDK: ${NDK} (${HOST_TAG}), API=${ANDROID_API}, profile=${PROFILE}"

clang_wrapper() {
    # 返回某 triple 对应的 clang 包装器路径（Windows 上为 .cmd）
    local triple="$1"
    # Rust 的 armv7 目标名为 armv7-linux-androideabi，而 NDK 的 clang 包装器名为 armv7a-...
    local clang_prefix="${triple/armv7-linux/armv7a-linux}"
    local base="${BIN}/${clang_prefix}${ANDROID_API}-clang"
    if [ -f "${base}.cmd" ]; then
        echo "${base}.cmd"
    else
        echo "${base}"
    fi
}

abi_triple() {
    case "$1" in
        arm64-v8a) echo "aarch64-linux-android" ;;
        armeabi-v7a) echo "armv7-linux-androideabi" ;;
        x86_64) echo "x86_64-linux-android" ;;
        *) echo "" ;;
    esac
}

CARGO_FLAGS=()
if [ "${PROFILE}" = "release" ]; then
    CARGO_FLAGS+=(--release)
fi

for abi in ${ANDROID_ABIS}; do
    triple="$(abi_triple "${abi}")"
    if [ -z "${triple}" ]; then
        echo "跳过未知 ABI: ${abi}" >&2
        continue
    fi
    linker="$(clang_wrapper "${triple}")"
    if [ ! -f "${linker}" ]; then
        echo "跳过 ${abi}: 找不到 ${linker}" >&2
        continue
    fi
    echo "==> 构建 ${abi} (${triple})"
    env_name="$(echo "${triple}" | tr 'a-z-' 'A-Z_')"
    env "CARGO_TARGET_${env_name}_LINKER=${linker}" \
        cargo build -p corememo-ffi --manifest-path "${ROOT}/Cargo.toml" --target "${triple}" "${CARGO_FLAGS[@]}"
    out="${ROOT}/target/${triple}/${PROFILE}/libcorememo.so"
    if [ ! -f "${out}" ]; then
        echo "错误: 未找到产物 ${out}" >&2
        exit 1
    fi
    mkdir -p "${OUT_DIR}/${abi}"
    cp -f "${out}" "${OUT_DIR}/${abi}/libcorememo.so"
    echo "    -> ${OUT_DIR}/${abi}/libcorememo.so ($(wc -c < "${out}" | tr -d ' ') bytes)"
done

echo "完成。"
