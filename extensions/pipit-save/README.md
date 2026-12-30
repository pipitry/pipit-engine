# pipit-save

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-save)

`pipit-save` stores versioned game documents and recovers a previous generation when the newest document is corrupt.

- Validate version and state limits without a database.
- Commit related changes together against an expected revision.
- Respect deletions and reject future versions during recovery.

## Cargo.toml

```toml
[dependencies]
pipit-save = { version = "0.1", features = ["storage"] }
serde = { version = "1", features = ["derive"] }
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — dependency-free `save_protocol` only. |
| `storage` | Transactional SQLite storage, Serde JSON and BLAKE3 integrity checks. |

## Commit settings in memory

```rust
use pipit_save::{Change, SaveDocument, SaveStore};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Settings { subtitles: bool }

impl SaveDocument for Settings {
    const KEY: &'static str = "settings";
    const VERSION: u32 = 1;
}

let db = SaveStore::in_memory().unwrap();
let revision = db.revision().unwrap();
let change = Change::put("player", &Settings { subtitles: true }).unwrap();
db.commit(revision, vec![change]).unwrap();
assert!(db.load::<Settings>("player").unwrap().is_some());
```

Capture a coherent world at a tick boundary. Use stable document keys, not entity handles or Rust type names. See [save and recovery rules](https://github.com/pipitry/pipit-engine/blob/main/docs/state.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
