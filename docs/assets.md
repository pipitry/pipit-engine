# Building and loading addressable assets

Use logical addresses in game data, not pack filenames. Build one immutable
catalog per target. The `pack` feature provides Rust image processing, atlas
packing and caching. `build` also includes the Basis Universal encoder. The
[pack example](../extensions/pipit-addressables/examples/pack.rs) requires `build`.

## Prepare a catalog

For `assets/ui/coin.png`, put the following in `addressables.xml` outside the
input directory. Reserve two pixels on each side of the sprite for edge padding.

```xml
<addressables version="1">
  <group name="hud" compression="lz4">
    <image max-size="1020"/>
    <atlas max-size="1024" padding="2"/>
    <asset address="ui/hud/coin" path="ui/coin.png" platforms="*"/>
  </group>
</addressables>
```

```sh
cargo run --locked -p pipit-addressables --features build --example pack -- \
  assets addressables.xml asset-packs --platform macos
```

- Use `windows`, `macos`, `linux`, `android`, `ios` or `web` as the target. A
  filter selects data, not a supported graphics backend. Within a target each
  address is unique and each file belongs to one group. List side files explicitly;
  aliases may share one file. Atlas inputs need addresses.
- Use slash-separated relative UTF-8 paths without parent components, symlinks,
  backslashes, colons or `#`. Group names allow ASCII letters, digits, dashes
  and underscores. Keep the output directory outside the input tree.
- Compression choices are `stored`, `lz4` and `zstd`. Output consists of one
  content-named pack per nonempty group and `catalog.xml`. Packs precede the
  atomic catalog replacement. Do not rebuild inside a directory used by live readers.
- Group fingerprints cover selected file contents, metadata, paths, addresses
  and merged build rules, not file timestamps. A hit also checks the existing
  pack hash. A changed tool invalidates the cache. Append `--rebuild` to bypass it.

## Read sources and versions

Use `NativeAddressables::open` for local files. For a virtual filesystem, inject
an `AssetReadSource`. The catalog and its pack keys resolve within that same
source. Return a new, zero-positioned `Read + Seek` cursor per open and
`NotFound` for absent keys. The source can lend a cursor without boxing it:

```rust
use pipit_addressables::{AssetReadSource, NativeAddressables};

fn load<S: AssetReadSource>(source: S) -> std::io::Result<NativeAddressables<S>> {
    NativeAddressables::open_with_source(source, "asset-packs/catalog.xml")
}
```

Use `DynSource::new` for a uniform erased handle (`Send + Sync + 'static` source)
or a `PackSource` bound for code accepting both forms. Android APK packs should
use Stored compression at the APK level for random access. The group index is
lazy; an uncached payload reopens the pack, checks its length and seeks to the
indexed range. Do not synchronously reenter the cache from cursor operations or
destructors. The lock order is pixel page, file bytes, then group index.

`FsSource` rejects symlinks under its canonical root, but cannot prevent concurrent
replacement. Keep the root, ancestors and all files stable until the last clone
is gone. Open a new root and catalog for a new version. Clones share strong
content caches; `clear_cache` releases cache references, not external handles.
`AssetCatalog::read` avoids retaining contents. CRCs detect damage, not authorship.

## Image data and residency

`read` returns file bytes, including the entire atlas page for a sprite. With
`native-runtime`, `image` decodes PNG or JPEG into a shared straight-alpha RGBA8
page and a top-left, half-open pixel rectangle excluding padding. A row is
`4 * width` bytes. Validate the actual dimensions against the catalog.

For native pages the builder selects BC7 on desktop, ASTC 4×4 on mobile or
RGBA8 for web. Check the exact sampled format: sRGB support does not imply UNORM
support. `native_block::Header::parse` validates the contiguous mip chain;
`take` strips the 20-byte PTEX v1 trailer. Each block-compressed level rounds
both axes up to whole 4×4 blocks at 16 bytes each. Limits are 16384 per axis and
512 MiB per entry. The CPU fallback handles RGBA8 and BC7, not ASTC.

A typed store ID is weak. Hold a handle while using an asset and evict it
explicitly after all handles are dropped. Keep one event cursor per consumer
and clear events after all readers finish. Resolve declared secondary addresses
through a dependency graph, rejecting cycles.

`ReadinessTracker::prepare` starts a new generation. Capture it when work starts,
not when the reply arrives. Advance through `Read`, `Decoded` and `Uploaded`,
then submit receipts for the active cameras. Dormant cameras do not block;
a reactivated camera needs a fresh activation receipt. A failed preparation
requires a new generation.
