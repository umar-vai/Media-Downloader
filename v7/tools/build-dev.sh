#!/usr/bin/env bash
# Build Media Downloader 7 on this PC. Every cache, temp file and build output goes to I:,
# because C: has no free space. Usage: tools/build-dev.sh [cargo build arguments]
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_HOME="I:/rust/cargo"
export CARGO_TARGET_DIR="I:/Midea downloader/v7-target"
export TMP="I:/rust/tmp" TEMP="I:/rust/tmp"
export CARGO_NET_GIT_FETCH_WITH_CLI=false
# BoringSSL's bindings (bindgen) need libclang: LLVM unpacked on I:.
export LIBCLANG_PATH="I:/rust/llvm/clang+llvm-23.1.7-x86_64-pc-windows-msvc/bin"
export ASM_NASM="C:/Users/umaar/tools/nasm-2.16.03/nasm.exe"
export PATH="/c/Users/umaar/tools/nasm-2.16.03:/c/Program Files (x86)/Microsoft Visual Studio/2022/BuildTools/Common7/IDE/CommonExtensions/Microsoft/CMake/CMake/bin:$PATH"
exec cargo build -p mdm-app "$@"
