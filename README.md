# Bulbul Local Engine

[Bulbul](https://bulbultypes.xyz) turns speech into text on your device. This repository contains its Rust desktop engine, speech backends, model catalog and Android native libraries. The app handles the microphone, user interface and inserting text into other applications.

[Website](https://bulbultypes.xyz) · [Engine downloads](https://github.com/codedpool/bulbul-local-engine/releases/tag/engine) · [Live catalog](https://github.com/codedpool/bulbul-local-engine/releases/tag/catalog) · [Integration guide](INTEGRATION.md) · [Android packaging](android/README.md)

**Release 0.3.2** uses desktop protocol 2. The [release workflow](https://github.com/codedpool/bulbul-local-engine/actions/runs/53052800574) passed all 25 jobs. The bundled catalog contains 94 entries, including 22 selected for Android. These counts include language and precision variants. Hardware benchmarks, transcription accuracy and recovery testing are pending. See the [audit record](AUDIT.md).

## Where to start

| Goal | First step |
| --- | --- |
| Dictate in Bulbul | Visit [bulbultypes.xyz](https://bulbultypes.xyz). The release assets here are components for application developers. |
| Integrate the desktop engine | Follow the [verified installer and protocol guide](INTEGRATION.md). |
| Package an Android app | Use the [pinned ZIP and checksums](android/README.md) before the Gradle build. |
| Browse or contribute models | Explore the [model definitions](menu/models.json) and [add a model](#adding-a-model). |
| Build from source | Start with the [workspace check](#building-from-source). |

## How local transcription works

1. **Choose a model.** The engine starts with its bundled menu and can refresh it from a signed catalog. It filters entries by platform, engine version and available backends.
2. **Install once.** The engine downloads the selected weights and required backend components, checks their hashes and stores them in the app's data directory. Python-backed models also need a managed runtime and packages.
3. **Dictate offline.** Once the required files are installed, speech recognition runs locally. On desktop, the app sends audio to the host over standard input. The host supervises a separate worker or local server and returns text over standard output. Logs go to standard error.
4. **Manage resources.** Keep a model loaded for repeated dictation, set an idle timeout or enable low-memory mode to unload after each session. The next dictation may take longer while the model reloads.

Catalog refreshes, updates and initial downloads need network access. The app controls recording and any storage of audio or transcript history.

## Supported builds

| Platform | Architectures | Distribution |
| --- | --- | --- |
| Windows | x86-64, ARM64 | Desktop host and downloadable backends |
| macOS | Apple silicon, Intel | Desktop host and downloadable backends. Python runner unavailable on Intel. |
| Linux | x86-64, ARM64 | Desktop host and downloadable backends |
| Android | arm64-v8a, API 26+ | Native libraries, filtered menu, license files and checksums for app packaging |

Desktop Whisper server builds include Vulkan on Windows and Linux, Metal on Apple silicon and CPU on Intel Macs. Acceleration depends on the backend, device and drivers. If GPU startup fails, the engine can retry on CPU where a CPU build is available.

Android ships native code with the app. The mobile menu restricts model downloads to explicitly selected sherpa-onnx and whisper.cpp entries. The app provides the Android service and JNI bridge.

## Choosing a speech model

| Backend | Entries in 0.3.2 | Examples |
| --- | ---: | --- |
| sherpa-onnx | 79 | Moonshine, TinyASR, SenseVoice, SraVaani, IndicConformer |
| whisper.cpp | 7 | Whisper Small, Large v3, Large v3 Turbo and Indic fine-tunes |
| llama.cpp | 5 | Qwen3-ASR, Voxtral Mini and Cohere Transcribe |
| Python runner | 3 | Maya Transcribe, Hindi2Hinglish Swift and Kyutai STT |

For a small English download, start with `moonshine-tiny-en`. For a multilingual mobile option, look at `whisper-tiny`. For a language-specific model, check the output script as well as the spoken language. Compare actual results on the intended device before choosing a default.

**Storage and RAM differ.** `download_bytes` measures the transfer, `disk_bytes` describes unpacked model files and `estimated_weight_mib` rounds that file size up to MiB. Runtime buffers, audio duration, memory mapping and GPU allocations all affect peak usage. A missing `memory_mb` means the measurement is unknown.

### Indic speech recognition

These 28 entries are experimental. Download sizes are decimal MB rounded to the nearest MB and exclude backend dependencies.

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

### TinyASR

The menu contains 32 experimental [TinyASR ONNX exports](https://k2-fsa.github.io/sherpa/onnx/tiny-asr/index.html) across 16 language or script choices, each with an INT8 and FP32 version. These are offline models with greedy decoding. Model downloads are separate from engine artifacts. The [original model card](https://huggingface.co/TelegramMessenger/TinyASR#license) identifies Apache-2.0 for the weights. Each downloaded archive also includes a GPLv3 LICENSE file, which the installer preserves.

The Android snapshot includes all 16 INT8 variants. The desktop worker builds its Rust bindings and native code from the same [pinned sherpa-onnx revision](https://github.com/k2-fsa/sherpa-onnx/commit/a54ab46e41b8bf0463ef1ea2c5016d36acb3130f).

## Desktop integration

Use the signed installer in [engine.rs](crates/core/src/engine.rs) to select the host for the machine. Start the verified executable with `--data-dir <absolute-private-folder>`. Keep the previous verified installation until the new host completes its handshake.

Each message has two little-endian 32-bit byte lengths followed by UTF-8 JSON and optional audio. Use the [frame codec](crates/protocol/src/frame.rs) and [message types](crates/protocol/src/message.rs). The following examples show just the JSON headers. Wait for success at each step and match replies by `seq`.

```jsonl
{"seq":1,"type":"hello","protocol":2}
{"seq":2,"type":"menu","refresh":true}
{"seq":3,"type":"install","model_id":"moonshine-tiny-en"}
{"seq":4,"type":"load","model_id":"moonshine-tiny-en"}
{"seq":5,"type":"transcribe","sample_rate":16000,"language":"en"}
```

Attach mono float32 little-endian PCM to the transcription frame. Read progress events until the terminal response. For installation failure, rollback, cancellation and disk-space handling, see [INTEGRATION.md](INTEGRATION.md).

### Live previews

For hosts starting at 0.3.1, send `stream_start` after loading a model, then `stream_audio` frames with up to one second of 16 kHz audio each. Reuse the same `stream_id` throughout the recording and give each request a fresh `seq`.

- A `partial` reply contains a stable prefix and a revisable preview. Replace the displayed text on each update to avoid duplicates.
- `stream_finish` returns the final transcript. Use that result for insertion.
- `stream_cancel` discards the session after any current inference completes.

The desktop host starts with previews every two seconds of audio, extends that interval to at most five seconds on slower decoders, and commits text near quiet points once the window exceeds eight seconds. This approach works with offline decoders and uses extra CPU. Latency depends on model speed. Android live capture and inference require app-side integration.

On development builds, check [beam search support](INTEGRATION.md#beam-search-development-builds) before adjusting decoder width.

Starting in 0.3.2, check the menu entry’s `supports_hotwords` flag before sending a [dictionary](INTEGRATION.md#optional-dictionary-in-032) with batch or live audio.

## Live catalog and signed updates

GitHub Releases hosts the [model menu](https://github.com/codedpool/bulbul-local-engine/releases/download/catalog/menu.json), [component list](https://github.com/codedpool/bulbul-local-engine/releases/download/catalog/components.json) and [desktop manifest](https://github.com/codedpool/bulbul-local-engine/releases/download/engine/engine-manifest.json). Each has a matching `.sig` file. The client verifies signatures with the [pinned public key](crates/core/engine.pub) and keeps a local copy for offline use.

| Change | What to publish |
| --- | --- |
| New weights using an existing model type, supported files and decoder | Signed catalog only |
| New decoder or incompatible model format | Updated engine, then compatible catalog entries with a minimum engine version |
| Android model supported by existing native libraries | Signed catalog with explicit Android eligibility. The app must call `delivery::mobile_menu`. |
| New Android native code | Rebuilt native ZIP and a new app build |

Desktop clients request a refresh with `menu` and `refresh: true`. If a fetch fails, the host returns the available local menu. Android can refresh separately from its packaged snapshot. The [Menu release workflow](.github/workflows/catalog.yml) updates the signed lists without rebuilding the engine.

## Adding a model

1. Check the model card, redistribution terms, upstream backend revision and required file names. Copy an entry with the same backend and type in `menu/models.json`. Use a unique stable ID, explicit languages, license URL, author, conversion status and attribution. Keep experimental models marked. Add a minimum engine version when support requires new code.
2. Run `python menu/build_menu.py --inspect ID` from the root. Map the required files to their actual paths. Use immutable sources and review the resolved revision, sizes and hashes. Keep mobile opt-in explicit. Android currently accepts only selected sherpa and Whisper models up to 100 MiB unpacked.
3. Run `python menu/build_menu.py` or use `--rebuild ID` to refresh an existing source. Review the generated diff in `crates/core/menu.json`, update the [credits](THIRD_PARTY_NOTICES.md) and compile with `cargo check --workspace --all-targets --locked`.
4. Use the catalog workflow for compatible additions after the first engine release. For new backends, bump the workspace version and publish an engine first. Android can refresh the signed menu through the core library. Rebuild the ZIP for a new offline snapshot.

## Building from source

Use stable Rust, Git and a native compiler toolchain. For native worker builds, install CMake and Bash. Model catalog tooling uses Python 3. Run these commands from a terminal with network access for the initial dependencies.

```sh
git clone https://github.com/codedpool/bulbul-local-engine.git
cd bulbul-local-engine
cargo check --workspace --all-targets --locked
```

For a native Linux x86-64 release build, use the matching sherpa-onnx source revision. The release build checks a revision marker in the installed library directory.

```sh
git clone --no-checkout https://github.com/k2-fsa/sherpa-onnx.git target/sherpa-src
git -C target/sherpa-src checkout --detach a54ab46e41b8bf0463ef1ea2c5016d36acb3130f
bash scripts/build_sherpa.sh linux-x86_64
export SHERPA_ONNX_LIB_DIR="$PWD/target/sherpa-install/lib"
cargo build --release --locked --workspace
```

For Windows, macOS or ARM64, follow the platform flags and Rust target in the [engine workflow](.github/workflows/engine.yml). Local desktop builds use bundled catalog data by default. The publishing workflow configures the remote catalog and verification key. Native servers and the Android package have [separate server](.github/workflows/servers.yml) and [Android](.github/workflows/android.yml) build instructions.

## Troubleshooting

| Symptom | What to check |
| --- | --- |
| A model is missing | Refresh the catalog. Check the platform, minimum engine version, backend and mobile size limit. |
| The host rejects the first request | Send a framed `hello` for protocol 2 before requesting work. |
| Live text repeats | Replace the previous preview. Insert only the final result. |
| The next recording starts slowly | Check low-memory mode and the idle unload timeout. |
| A signature or hash check fails | Keep the verified local version and retry the download. Preserve verification checks. |

## Repository map

| Path | Responsibility |
| --- | --- |
| [crates/protocol](crates/protocol) | Desktop messages, framing and audio encoding |
| [crates/core](crates/core) | Catalog, installer, storage, backend supervision and recovery |
| [crates/host](crates/host) | Desktop executable, request queue and live transcription |
| [crates/backend-sherpa](crates/backend-sherpa) | Native sherpa-onnx worker |
| [runner](runner) | Python server and model adapters |
| [menu](menu) | Model definitions and catalog generator |
| [android](android) | Native builds, mobile filtering and package assembly |
| [scripts](scripts) | Native build helpers and release packaging |

## License

Bulbul Local Engine is distributed under [GPL-3.0-only](LICENSE). Model weights and dependencies have their own terms. Review the [model credits and dependency inventory](THIRD_PARTY_NOTICES.md) and [third-party license texts](THIRD_PARTY_LICENSES.txt) before redistribution.
