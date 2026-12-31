# Bulbul Engine

The on-device speech-to-text engine for Bulbul. It offers a menu of speech models, downloads the one you pick, and runs it in a separate process.

## 0.3.1 integration

Start with the [protocol 2 handoff](INTEGRATION.md). The [engine release](https://github.com/codedpool/bulbul-local-engine/releases/tag/engine) supplies six desktop hosts, signed metadata and an Android ARM64 package. The [catalog](https://github.com/codedpool/bulbul-local-engine/releases/tag/catalog) updates separately. Runtime, recovery and device testing remain pending.

## Adding a model

1. Check the model card, redistribution terms, upstream backend revision and required file names. Copy an entry with the same backend and type in `menu/models.json`. Use a unique stable ID, explicit languages, license URL, author, conversion status and attribution. Keep experimental models marked. Add a minimum engine version when support requires new code.
2. Run `python menu/build_menu.py --inspect ID` from the root. Map the required files to their actual paths. Use immutable sources and review the resolved revision, sizes and hashes. Keep mobile opt-in explicit. Android currently accepts only selected sherpa and Whisper models up to 100 MiB unpacked.
3. Run `python menu/build_menu.py` or use `--rebuild ID` to refresh an existing source. Review the generated diff in `crates/core/menu.json`, update the [credits](THIRD_PARTY_NOTICES.md) and compile with `cargo check --workspace --all-targets --locked`.
4. Use the catalog workflow for compatible additions after the first engine release. For new backends, bump the workspace version and publish an engine first. Android can refresh the signed menu through the core library. Rebuild the ZIP for a new offline snapshot.

See the [audit and build record](AUDIT.md) for desktop artifacts, protocol changes and remaining validation.

## Indic speech recognition in 0.2.1

The [desktop workflow](https://github.com/codedpool/bulbul-local-engine/actions/runs/52999053520) embeds 94 catalog entries. The menu filters them by backend and platform. The [Android workflow](https://github.com/codedpool/bulbul-local-engine/actions/runs/52999059788) packages 22 explicitly selected entries. All 28 new options are experimental. Download sizes below are decimal MB and exclude backend dependencies.

| New choices | Model files | Android |
|---|---:|---|
| [Maya Transcribe](https://huggingface.co/maya-research/maya-transcribe), Hindi with English words in Latin script | 1,576 MB | No |
| [SraVaani 1.5](https://huggingface.co/SumanthBolle/SraVaani-1.5-sherpa-onnx-int8), multilingual INT8 NeMo TDT | 502 MB | No |
| [IndicConformer](https://huggingface.co/parismitaglobalsolutions/indicconformer-sherpa-onnx), 22 separate INT8 CTC models | 198 MB each | No |
| [Vaani Tiny Hindi](https://huggingface.co/madhushripatil032003/whisper-tiny-vaani-hindi-ggml), Q8 | 44 MB | Yes |
| [Whisper Base Kannada](https://huggingface.co/madhushripatil032003/whisper-kannada-base-ggml), Q8 | 82 MB | Yes |
| Vaani Small [Hindi](https://huggingface.co/madhushripatil032003/whisper-small-vaani-hindi-ggml) and [Kannada](https://huggingface.co/madhushripatil032003/whisper-small-vaani-kannada-ggml), Q8 | 264 MB each | No |

Maya uses its own prompt and decoding adapter with the existing Transformers environment. The Python runner is unavailable on Intel Macs. SraVaani and IndicConformer use community sherpa-onnx exports. Choose the IndicConformer checkpoint matching the spoken language. The model files are downloaded individually on demand.

Android selection is conservative. The package includes only explicitly approved sherpa-onnx and whisper.cpp models at or below 100 MiB on disk. That limit is a screening rule, not a RAM or speed measurement. The mobile app must call the native Whisper API with the selected model's language (`hi` or `kn`). Phone benchmarks and app integration are pending.

## TinyASR in 0.2.0

The [desktop workflow](https://github.com/codedpool/bulbul-local-engine/actions/runs/52991253341) builds the Rust bindings and native static libraries from [sherpa-onnx a54ab46](https://github.com/k2-fsa/sherpa-onnx/commit/a54ab46e41b8bf0463ef1ea2c5016d36acb3130f). Download the engine artifact for your platform and keep its matching worker beside the executable. Older v2.0.4 native archives lack TinyASR support.

The menu contains 32 experimental [TinyASR ONNX exports](https://k2-fsa.github.io/sherpa/onnx/tiny-asr/index.html) across 16 language or script choices, each with an INT8 and FP32 version. These are offline models with greedy decoding. Model downloads are separate from engine artifacts. The [original model card](https://huggingface.co/TelegramMessenger/TinyASR#license) identifies Apache-2.0 for the weights. Each downloaded archive also includes a GPLv3 LICENSE file, which the installer preserves.

For a local release build, check out the pinned sherpa-onnx revision in `target/sherpa-src`, then run `bash scripts/build_sherpa.sh <platform>` from the repository root. Use a platform name from the workflow matrix, such as `windows-x86_64`. Set `SHERPA_ONNX_LIB_DIR` to the absolute path of `target/sherpa-install/lib` before running `cargo build --release --locked --workspace`. The release worker checks the native revision marker. The upstream crate version alone cannot distinguish this source revision from its older release.

## Android

See the [Android arm64 bundle and app packaging instructions](android/README.md) for the mobile release.

## Layout

| Path | What it holds |
|---|---|
| `crates/protocol` | Messages between the app and the engine |
| `crates/core` | Model list, downloads, storage, running backends |
| `crates/host` | The desktop engine program, `bulbul-engine` |
| `crates/backend-*` | One crate per speech engine |

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
