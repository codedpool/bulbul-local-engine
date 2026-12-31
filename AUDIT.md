# Bulbul Engine audit and build record

## 0.3.2 targeted Windows x86-64 checks

All 86 workspace library and binary tests passed, including the real engine version check. Built the native worker from the pinned sherpa revision. Used the catalog Whisper Tiny INT8 and Parakeet TDT 110M INT8 files and the latter archive's 16 kHz 0.wav sample.

- One Whisper worker returned transcripts for hi-Latn, auto, en-IN, an empty tag, hinglish and en, then unloaded normally. Unrecognized tags select detection.
- Before the gate, Whisper invented text on 40 seconds of zeros. The patched desktop batch path returned empty text on 40 and 90 seconds of zeros and a 31.25 ms tap. Speech immediately afterward returned text.
- With Python Random(30) Gaussian noise added at standard deviation 0.06 to normalized PCM, Parakeet returned Keith by default, Phoebe with the single entry Phoebe and City with the unrelated entry anymore. The live preview and final transcript also contained Phoebe. This measures one sample, not overall accuracy.
- The pinned offline CTC implementation lacks per-stream hotword support. Enable the dictionary only when supports_hotwords is true. TinyASR and SraVaani retain greedy decoding.

**0.3.1** The [release workflow](https://github.com/codedpool/bulbul-local-engine/actions/runs/53007623313) passed 25 jobs. Verified the signed protocol 2 manifest, 94-model menu, 37-component catalog, runner and Android bundle. Compared GitHub asset sizes and SHA-256 digests against signed desktop metadata and checked the Android ZIP contents. Live dictation uses rolling previews. Inference speed, accuracy, recovery and memory remain unmeasured. See the [current integration guide](INTEGRATION.md) for signed updates, rollback, memory controls and packaging. The records below describe previous versions.

**0.2.0 update.** The [six desktop builds](https://github.com/codedpool/bulbul-local-engine/actions/runs/52991253341) and [Android arm64 bundle](android/README.md) passed. All six extracted engine binaries contain all 66 menu IDs. Their workers contain the pinned sherpa revision. Android packages five native libraries with 16 KB ELF alignment. No dictation, runtime memory or device tests were performed. The earlier build record below predates TinyASR and Android packaging.

The [desktop build](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831) uses [commit 6f34796](https://github.com/codedpool/bulbul-local-engine/commit/6f347964c493d9535deb31c0bab8774f9e2b8167). The earlier run on 9a91079 was stopped after its workers compiled so the patched build could start.

## Build and distribution

**Passed.** All six worker jobs, backend packaging and all six engine jobs succeeded. Publication was skipped by design. GitHub reported a Node 20 deprecation warning for older action versions. Review these before a future workflow upgrade.

| System | x86-64 | ARM64 |
|---|---|---|
| Windows | [Download](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831/artifacts/18324930302) | [Download](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831/artifacts/18324216442) |
| macOS | [Download](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831/artifacts/18322879840) | [Download](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831/artifacts/18323752715) |
| Linux | [Download](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831/artifacts/18323352954) | [Download](https://github.com/codedpool/bulbul-local-engine/actions/runs/52950625831/artifacts/18324960383) |

All six extracted packages contained nonempty engine and worker binaries, server.py, the Transformers adapter, requirements and Python version files. These are temporary Actions artifacts, subject to repository retention settings.

Local compilation passed with `cargo check --workspace --all-targets --locked --offline` on Windows. Cargo copied incremental files where hard links were unavailable. No tests, inference, benchmarks or executable smoke checks were run. The project schedules these in phase 10.

GitHub Actions builds optimized binaries. Select the `engine-<platform>` artifact for your computer. Keep the engine, matching sherpa worker and runner folder together. Restore execute permissions on the two binaries after ZIP extraction on Unix if necessary. Models, Python environments and other inference packages are separate downloads.

The default workflow dispatch builds standalone artifacts with an embedded catalog. It skips release signing, publication and remote catalog refresh. To publish a release, the repository owner must provision the ENGINE_PUBLIC_KEY variable and ENGINE_SIGNING_KEY and ENGINE_SIGNING_KEY_PASSWORD secrets. Choose a fresh workspace version before reusing published asset names. Only dispatch with publish enabled when ready to release.

## Ten findings and changes

| Finding | Change | Phase 10 acceptance check |
|---|---|---|
| Concurrent installation | A service-wide asynchronous lock protects shared backend downloads, extraction and Python provisioning. Model transfers proceed outside it. | Start two models sharing a new backend. Cancel one and confirm the other can load. Repeat with a shared Python adapter. |
| Offline version resolution | The engine searches the current component list, older verified generations and its bundled list for an installed program. | Install A, refresh to B without downloading B, disconnect, restart and load A. |
| Memory growth | One queued input frame, eight queued model jobs, 256 MiB of admitted audio including the active job, eight background operations and 64 queued replies. Saturated job queues return busy. | Stall inference, send additional work and check busy replies, cancellation and peak memory. |
| Stale markers | Model markers record the file list with sizes and hashes. A changed manifest requires repair. Components compare the marker with the catalog archive digest. Legacy ID-only models remain usable as unverified. | Change a hash without changing file length. Check repair_required, reinstall and verify. |
| Custom dependencies | Install accepts a registered custom ID, checks its layout and provisions its backend without downloading or deleting user files. | Start with only a custom model, install its dependencies and load it. |
| Early cancellation | Install reserves the ID and token before dispatch. Dropping the reservation releases the ID. | Send install and cancel back-to-back, then retry the same ID. |
| Interrupted catalog writes | Refreshes are serialized. Each verified document and signature are staged together and renamed into a versioned directory. Startup ignores incomplete generations. | Interrupt each write and confirm recovery to a valid previous generation. |
| GPU failure scope | GPU failure is remembered by backend. Explicitly enabling GPU clears failures for the next load. | Fail a GPU backend, use another, then unload and retry the first. |
| Protocol negotiation | Send hello with protocol 2 before work. Incompatible versions return unsupported. Shutdown remains available. | Try work before hello, then a mismatched hello and a valid one. |
| Readiness | Official and custom menu entries distinguish missing dependencies from present files. Stale managed manifests report repair_required. | Remove a worker or Python environment. Check dependencies_missing and restore through install. |

## Boundaries

- Locks coordinate one service instance. Do not point multiple independent writers at the same data directory. A queued cancellation takes effect when its provisioning turn arrives.
- The audio budget excludes the reader, input channel, decoded samples, inference buffers and model memory. A non-reading client can backpressure output.
- A matching manifest records prior verification. It does not detect every subsequent same-size local edit. Manual installations remain unverified.
- Offline selection requires an available trusted descriptor and matching installation. It is not a per-model last-successful-load pin. A newer installed backend that fails at runtime does not automatically roll back. GPU recovery is per backend, not per physical device.
- Catalog generations are retained for fallback. Disk cleanup and retention policy remain open. The menu and component documents advance independently.
- Desktop builds do not establish support for every backend on every CPU or GPU. Additional macOS backend packaging, Vulkan and CUDA coverage, Python adapters, expanded model coverage, Android packaging, app integration and updater rollback remain separate roadmap work.
- No production signing keys were created, no release was published and no app repository was changed.
