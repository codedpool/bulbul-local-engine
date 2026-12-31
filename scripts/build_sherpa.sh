#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
# Copyright (c) 2026 Romanch Roshan Singh
set -euo pipefail
rev=$(git -C target/sherpa-src rev-parse HEAD)
grep -F "rev = \"$rev\"" crates/backend-sherpa/Cargo.toml
case "$1" in
  windows-x86_64) flags=(-A x64 -DSHERPA_ONNX_USE_STATIC_CRT=ON) ;;
  windows-aarch64) flags=(-A ARM64 -DSHERPA_ONNX_USE_STATIC_CRT=ON) ;;
  macos-x86_64) flags=(-DCMAKE_OSX_ARCHITECTURES=x86_64) ;;
  macos-aarch64) flags=(-DCMAKE_OSX_ARCHITECTURES=arm64) ;;
  linux-x86_64) flags=(-DSHERPA_ONNX_USE_CXX11_ABI=OFF) ;;
  linux-aarch64) flags=(-DSHERPA_ONNX_USE_CXX11_ABI=ON) ;;
  *) exit 2 ;;
esac
cmake -S target/sherpa-src -B target/sherpa-build "${flags[@]}" \
  -DCMAKE_BUILD_TYPE=Release -DCMAKE_INSTALL_PREFIX=target/sherpa-install \
  -DBUILD_SHARED_LIBS=OFF -DSHERPA_ONNX_ENABLE_C_API=ON \
  -DSHERPA_ONNX_ENABLE_BINARY=OFF -DSHERPA_ONNX_ENABLE_PORTAUDIO=OFF
cmake --build target/sherpa-build --config Release --target install --parallel 3
echo "$rev" > target/sherpa-install/lib/bulbul-revision
