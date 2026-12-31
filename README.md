# Bulbul Engine

The on-device speech-to-text engine for Bulbul. It offers a menu of speech models, downloads the one you pick, and runs it in a separate process.

It is under construction and not ready to use.

See the [audit and build record](AUDIT.md) for desktop artifacts, protocol changes and remaining validation.

## Layout

| Path | What it holds |
|---|---|
| `crates/protocol` | Messages between the app and the engine |
| `crates/core` | Model list, downloads, storage, running backends |
| `crates/host` | The desktop engine program, `bulbul-engine` |
| `crates/backend-*` | One crate per speech engine |

## Licence

GPL-3.0-only. See [LICENSE](LICENSE).
