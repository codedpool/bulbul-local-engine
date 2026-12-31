#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-only
set -euo pipefail
bin="$ANDROID_HOME/ndk/$NDK_VERSION/toolchains/llvm/prebuilt/linux-x86_64/bin"
export CC_aarch64_linux_android="$bin/aarch64-linux-android26-clang"
export AR_aarch64_linux_android="$bin/llvm-ar"
cargo build --release --locked --target aarch64-linux-android -p bulbul-engine-core
mkdir -p target/dist
version=$(python3 -c 'import tomllib; print(tomllib.load(open("Cargo.toml","rb"))["workspace"]["package"]["version"])')
name="bulbul-engine-$version-android-arm64-v8a"
python3 android/mobile_menu.py crates/core/menu.json target/package/menu.json
cp THIRD_PARTY_NOTICES.md THIRD_PARTY_LICENSES.txt target/package/licenses/
cp LICENSE target/package/licenses/bulbul.txt
cd target/package
printf 'version=%s\ncommit=%s\nndk=%s\nmin_sdk=26\nabi=arm64-v8a\n' "$version" "$GITHUB_SHA" "$NDK_VERSION" > build.properties
libs=jniLibs/arm64-v8a
for lib in sherpa-onnx-jni sherpa-onnx-c-api onnxruntime bulbul-whisper bulbul-llama; do
  test -s "$libs/lib$lib.so"
done
for lib in "$libs"/*.so; do
  echo "$lib"
  "$bin/llvm-readelf" -h "$lib" | grep 'Machine:.*AArch64'
  "$bin/llvm-readelf" -lW "$lib" | python3 -c '
import sys
alignments = [int(row.split()[-1], 0) for row in sys.stdin if row.strip().startswith("LOAD ")]
print("LOAD segment alignments", alignments)
sys.exit(0 if alignments and min(alignments) >= 16384 else 1)'
  for needed in $("$bin/llvm-readelf" -d "$lib" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'); do
    if [[ ! -f "$libs/$needed" && ! -f "$bin/../sysroot/usr/lib/aarch64-linux-android/26/$needed" ]]; then
      echo "$lib requires missing $needed" >&2
      exit 1
    fi
  done
done
"$bin/llvm-nm" -D --defined-only "$libs/libbulbul-llama.so" > ../llama.exports
"$bin/llvm-nm" -D --defined-only "$libs/libbulbul-whisper.so" > ../whisper.exports
grep ' llama_model_load_from_file$' ../llama.exports
grep ' mtmd_init_from_file$' ../llama.exports
grep ' whisper_init_from_file_with_params$' ../whisper.exports
sha256sum build.properties menu.json sources/* licenses/* "$libs"/*.so > SHA256SUMS
zip -q -r "../dist/$name.zip" .
cd ../dist
sha256sum "$name.zip" | tee "$name.zip.sha256"
