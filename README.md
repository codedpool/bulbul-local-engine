# Bulbul Engine

The on-device speech-to-text engine for Bulbul. It offers a menu of speech models, downloads the one you pick, and runs it in a separate process.

It is under construction and not ready to use.

See the [audit and build record](AUDIT.md) for desktop artifacts, protocol changes and remaining validation.

## TinyASR in 0.2.0

The [desktop workflow](https://github.com/codedpool/bulbul-local-engine/actions/runs/52991253341) builds the Rust bindings and native static libraries from [sherpa-onnx a54ab46](https://github.com/k2-fsa/sherpa-onnx/commit/a54ab46e41b8bf0463ef1ea2c5016d36acb3130f). Download the engine artifact for your platform and keep its matching worker beside the executable. Older v2.0.4 native archives lack TinyASR support.

The menu contains 32 experimental [TinyASR ONNX exports](https://k2-fsa.github.io/sherpa/onnx/tiny-asr/index.html) across 16 language or script choices, each with an INT8 and FP32 version. These are offline models with greedy decoding. Model downloads are separate from engine artifacts. The [original model card](https://huggingface.co/TelegramMessenger/TinyASR#license) identifies Apache-2.0 for the weights. Each downloaded archive also includes a GPLv3 LICENSE file, which the installer preserves.

For a local release build, check out the pinned sherpa-onnx revision in `target/sherpa-src`, then run `bash scripts/build_sherpa.sh <platform>` from the repository root. Use a platform name from the workflow matrix, such as `windows-x86_64`. Set `SHERPA_ONNX_LIB_DIR` to the absolute path of `target/sherpa-install/lib` before running `cargo build --release --locked --workspace`. The release worker checks the native revision marker. The upstream crate version alone cannot distinguish this source revision from its older release.

## Android

See the [Android arm64 bundle and app packaging instructions](android/README.md) for the verified 0.2.0 workflow artifact.

## Layout

| Path | What it holds |
|---|---|
| `crates/protocol` | Messages between the app and the engine |
| `crates/core` | Model list, downloads, storage, running backends |
| `crates/host` | The desktop engine program, `bulbul-engine` |
| `crates/backend-*` | One crate per speech engine |

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
