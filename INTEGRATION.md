# Bulbul handoff for 0.3.2

## Desktop installation

Pin the engine repository revision in Bulbul. Use bulbul-engine-core with the download feature and bulbul-engine-protocol from that revision. Trust the checked-in `crates/core/engine.pub`. Never accept a replacement key downloaded alongside a manifest.

1. Use an app-private data folder. Serialize installs, startup and rollback across app instances. Stop and reap the old host before swapping files.
2. Call `installer.engine_update().await`. It verifies the signature on [engine-manifest.json](https://github.com/codedpool/bulbul-local-engine/releases/download/engine/engine-manifest.json), the desktop protocol and the target. Display `update.version()`. Call `update.install(&installer, &data, &cancel, progress).await` to stage the matching binary and check its compressed and unpacked hashes. Keep cancellation separate from user model downloads.
3. For offline startup use `engine::installed_engine(&data)` to recheck the saved manifest and executable. Launch the returned path directly with `--data-dir <absolute data folder>`. Pipe stdin and stdout and drain stderr separately. Leave old protocol installations untouched.
4. Require a timely protocol 2 ready response. On a failed upgrade, stop the new host, call `engine::rollback(&data)` once and retry the handshake on the verified previous version. Surface errors if no verified version is available. Never fall back to an arbitrary sibling executable. Defer retrying a known bad release.
5. Signed catalog files live under [catalog](https://github.com/codedpool/bulbul-local-engine/releases/tag/catalog). The release host downloads components on demand and verifies hashes from trusted metadata. A first model install needs network access. Preserve the included license materials.

## Desktop wire format

Use [the Rust codec](crates/protocol/src/message.rs). Each frame starts with two little-endian u32 byte lengths followed by UTF-8 JSON (up to 1 MiB) and optional audio (up to 256 MiB). Write each frame atomically relative to other requests. Match replies by unsigned seq and keep reading through progress events. The worker protocol is internal.

Example JSON headers in request order, waiting for each operation to succeed before continuing

```jsonl
{"seq":1,"type":"hello","protocol":2}
{"seq":2,"type":"menu","refresh":true}
{"seq":3,"type":"settings","idle_unload_seconds":60,"low_memory":true,"num_threads":0,"use_gpu":false}
{"seq":4,"type":"install","model_id":"moonshine-tiny-en"}
{"seq":5,"type":"load","model_id":"moonshine-tiny-en"}
{"seq":6,"type":"transcribe","sample_rate":16000,"language":"en"}
{"seq":7,"type":"unload"}
{"seq":8,"type":"prune"}
{"seq":9,"type":"shutdown"}
```

Attach raw mono little-endian float32 samples to transcribe only. Show transcript text and optional language. Handle busy, cancellation and disk space errors separately. Cancel an install with a new seq and the same model_id. Prune only when unloaded and downloads have stopped. It retains recent and last working versions.

Low memory mode trades reload time for releasing the backend after dictation. Zero idle timeout disables timed unloading. Estimated_weight_mib rounds unpacked file bytes up to MiB and approximates fully resident weights. Actual RAM depends on mapping, runtime, audio length and device. Keep unknown memory_mb values unknown.

## Beam search (development builds)

Read `supports_beam` on the selected menu entry. A missing flag means false. For supported transducers, send `{"seq":4,"type":"settings","beam":4}` before dictation. Widths 2 through 8 enable modified beam search. Higher widths can cost more CPU. Use 1 for greedy decoding or 0 to restore automatic selection. A dictionary requires beam search and uses width 4 when the setting is 0 or 1. Omitting the field leaves the setting unchanged. Other models ignore it.

Changing width can reload the recognizer on the next decode. Use a matching host and worker. The host reports an error if an older worker cannot apply an explicit width.

## Optional dictionary in 0.3.2

Read `supports_hotwords` from each desktop menu entry. Treat missing as false and explain when the model cannot use a dictionary. On a supported entry, pass a JSON array such as `"hotwords":["Bulbul","New Delhi"]` on `transcribe` or `stream_start`. Omit it for normal decoding. A new live session can use a new dictionary.

The worker supplies tokenized phrases to sherpa in memory. Hotwords bias the decoder and do not guarantee an exact spelling. Switching between greedy and modified beam search reloads the recognizer. Up to 256 entries are accepted, each at most 128 UTF-8 bytes. Avoid empty strings, control characters, slash, colon and the SentencePiece word boundary marker. Unsupported vocabulary can return an error. Never silently retry without the dictionary.

## Live dictation from 0.3.1

Check engine_version in ready. Older hosts can still handle batch transcription. After load, use one live session per host. Allocate a fresh unsigned stream_id per recording. Each header below is its own frame.

```jsonl
{"seq":10,"type":"stream_start","stream_id":41,"language":"en"}
{"seq":11,"type":"stream_audio","stream_id":41}
{"seq":12,"type":"stream_audio","stream_id":41}
{"seq":13,"type":"stream_finish","stream_id":41}
```

Attach 0.25 to 1 second of mono 16 kHz float32 little-endian PCM to each stream_audio, allowing a shorter last frame. Send no audio on finish. Keep capture separate from the pipe writer. Await each acknowledgement, buffer pending audio with a bound and retry a busy frame before sending later audio. Retain the recording until success so batch fallback is possible on overload or backend error.

Start returns done. Audio returns done or partial with stream_id, stable and preview. Replace the whole overlay on partial, showing stable followed by the revisable preview. Only insert the final transcript from finish. To discard instead, send stream_cancel with the same stream_id and ignore outstanding previews. Cancellation queues behind any active inference. Finish or cancel before switching models.

This is windowed transcription with offline models. Development builds start at two seconds of received audio and adapt the interval to three times the last decode duration, bounded to two through five seconds. Finishing bypasses this delay. Once the window grows past eight seconds, the engine commits a prefix at a quiet point and retains the tail. Model speed affects latency. The overlay may briefly lose provisional words at a boundary. This costs more CPU than batch decoding. Measure on the target device before enabling by default.

## Android and distribution

Use the core download feature and call `delivery::mobile_menu(&installer, &cache, bundled, true).await` from Android with the parsed ZIP menu and an app-private cache. Serialize refreshes. Pass false for offline startup. The engine applies Android eligibility and the 100 MiB unpacked limit after signature and version checks. A compatible new entry needs only a catalog publication. The desktop stream protocol requires a desktop host. Android microphone handling and live native inference remain app integration work.

Follow the [Android guide](android/README.md) to combine the verified native package with the app in its build workflow. Package the mobile menu and notices. Validate ABI, JNI calls, model loading, dictation, idle memory and peak memory on real phones before rollout. Desktop integration also needs runtime checks for cancellation, interruption, rollback and GPU fallback.

The engine signing key authenticates distribution data. Android app signing, Windows Authenticode and Apple notarization are separate. The local ignored .env holds Windows CurrentUser DPAPI ciphertext for the private key and password. Keep the Windows profile available for recovery. Store a separate encrypted portable recovery copy under owner control before migrating machines. Never log the decoded values or pass them as command-line arguments.
