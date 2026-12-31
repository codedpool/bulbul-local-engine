#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
backend=$1
ndk="$ANDROID_HOME/ndk/$NDK_VERSION"
out=target/package
libs="$out/jniLibs/arm64-v8a"
mkdir -p "$libs" "$out/sources" "$out/licenses"
rev=$(git -C target/source rev-parse HEAD)
echo "$rev" > "$out/sources/$backend.txt"
cp target/source/LICENSE "$out/licenses/$backend.txt"
args=(-G Ninja -B target/native -DCMAKE_BUILD_TYPE=Release
      "-DCMAKE_TOOLCHAIN_FILE=$ndk/build/cmake/android.toolchain.cmake"
      -DANDROID_ABI=arm64-v8a -DANDROID_PLATFORM=android-26 -DANDROID_STL=c++_static
      -DCMAKE_SHARED_LINKER_FLAGS=-Wl,-z,max-page-size=16384)
if [[ "$backend" == sherpa ]]; then
  grep -F "$rev" crates/backend-sherpa/Cargo.toml
  cmake -S target/source "${args[@]}" -DBUILD_SHARED_LIBS=ON \
    -DSHERPA_ONNX_ENABLE_JNI=ON -DSHERPA_ONNX_ENABLE_C_API=ON \
    -DSHERPA_ONNX_ENABLE_BINARY=OFF -DSHERPA_ONNX_ENABLE_PORTAUDIO=OFF \
    -DSHERPA_ONNX_LINK_LIBSTDCPP_STATICALLY=OFF -DCMAKE_INSTALL_PREFIX="$PWD/target/install"
  cmake --build target/native --target install --parallel 3
  cp -L target/install/lib/{libonnxruntime,libsherpa-onnx-c-api,libsherpa-onnx-jni}.so "$libs/"
else
  cmake -S android "${args[@]}" -DBACKEND="$backend"
  cmake --build target/native --target bulbul --parallel 3
  cp "target/native/libbulbul-$backend.so" "$libs/"
fi
"$ndk/toolchains/llvm/prebuilt/linux-x86_64/bin/llvm-strip" --strip-unneeded "$libs"/*.so
