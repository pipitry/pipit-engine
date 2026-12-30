# pipit-addressables

Part of [Pipit Engine](https://github.com/pipitry/pipit-engine) · [简体中文总览](https://github.com/pipitry/pipit-engine/blob/main/README.zh-CN.md) · [docs.rs](https://docs.rs/pipit-addressables)

`pipit-addressables` maps stable asset names to platform-specific packs and tracks when a scene is ready to draw.

- Build one pack per nonempty XML group, with optional atlases and image transcoding.
- Read catalogs from a filesystem or a host-supplied seekable source.
- Track typed handles, dependency edges and per-camera readiness.

## Cargo.toml

```toml
[dependencies]
pipit-addressables = "0.1"
```

## Feature flags

| Feature | What it enables |
| --- | --- |
| `default` | `[]` — catalogs, pack readers, stores, decoders and readiness tracking. |
| `native-runtime` | Decode PNG and JPEG images on demand. |
| `pack` | Build packs and atlases with image processing and caching, without Basis Universal. |
| `build` | Build packs and atlases with the Basis Universal encoder. |

## Keep an asset alive

```rust
use pipit_addressables::store::AssetStore;

let mut store = AssetStore::new();
let id = store.insert(vec![1_u8, 2, 3]);
let handle = store.handle(id).unwrap();
assert_eq!(store.remove(id), None);
drop(handle);
assert_eq!(store.remove(id), Some(vec![1, 2, 3]));
assert!(!store.contains(id));
```

An ID identifies a slot and generation; only handles prevent removal. The host decides when to evict unreferenced assets. See [packs, sources and readiness](https://github.com/pipitry/pipit-engine/blob/main/docs/assets.md).

## License

[MITNC-1.0](https://github.com/pipitry/pipit-engine/blob/main/LICENSE) · MIT + NO CLAUDE License.
