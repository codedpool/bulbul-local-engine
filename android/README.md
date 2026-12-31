# Android engine handoff

The [0.3.1 build](https://github.com/codedpool/bulbul-local-engine/actions/runs/53007623313) passed the native dependencies, export and ELF alignment checks. The downloaded ZIP and its contents were verified against the generated checksums. The 22-entry mobile menu includes Vaani Tiny Hindi and Whisper Base Kannada. Use the filtered ZIP menu for offline startup and [refresh signed updates](../INTEGRATION.md#android-and-distribution) through the Android core.

| Pin | Value |
|---|---|
| Engine commit | `44cb0eef0a181eae5ab6c133a5c3fe5b114105a6` |
| Inner ZIP | `bulbul-engine-0.3.1-android-arm64-v8a.zip` |
| SHA-256 | `6093425155206a0e5761904a9018dc8335b7307331b35d82dc05bb06ef1c8b69` |

Use the [signed ZIP](https://github.com/codedpool/bulbul-local-engine/releases/download/engine/bulbul-engine-0.3.1-android-arm64-v8a.zip) for this pin. For new pins run the Engine release workflow with publishing enabled. It targets arm64-v8a, API 26 and higher. It builds the Rust core for aarch64-linux-android as a compile check. The app links that crate from the same pinned Git revision. The Rust build output is not a standalone Android app.

The workflow artifact contains an inner versioned ZIP and its SHA-256 file. Keep the verified inner ZIP in release storage before Actions artifacts expire. Pin the engine commit and the inner ZIP digest in the app repository.

## App packaging

1. Fetch the exact inner ZIP in the app build workflow, before Gradle builds the APK or Android App Bundle. Compare its digest with the app's pinned value. Fail if absent or different.
2. Extract to a clean staging directory and verify `sha256sum -c SHA256SUMS`. Match `build.properties` to the expected commit and ABI.
3. Include the staged `jniLibs/arm64-v8a` directory in the app's native library inputs. Avoid duplicate copies from previous sherpa packages. Retain the license files. The bundled menu is a catalog, not model weights.
4. Use the matching sherpa JNI bindings or its C API, and call the exported llama, mtmd and Whisper C APIs through the app bridge in the isolated speech process. The two ggml implementations are private to their respective libraries.
5. Check packaged library presence and 16 KB ZIP alignment in the final app outputs. The engine workflow checks ELF segments only. Verify on a device during runtime validation.

The app still owns the Android service, JNI bridge, model selection, signing and packaging. No executable code needs to be downloaded by the phone after installation.
