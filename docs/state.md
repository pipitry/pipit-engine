# Save documents, scripts and mods

## Save a coherent state

Capture an application snapshot at a complete tick boundary. Use stable
application keys rather than table handles. Restore dependencies and check
mod order before installing the snapshot into a live world.

`pipit-save` exposes only `save_protocol` by default. The [storage example](../extensions/pipit-save/README.md)
uses an in-memory database. With `storage` enabled, iOS links system SQLite;
other targets use a bundled build. A database has its own schema version and
nonzero application ID. Use the same ID every time. An open failure is not an
empty save.

1. Identify documents by `(scope, SaveDocument::KEY)`. Increment `VERSION` when
   meaning or layout changes. Migrate and validate on read. `load_with` delegates
   semantic validation to the supplied preparation callback. Reads do not
   silently rewrite documents.
2. Retain the revision from the same snapshot, using `load_snapshot` when needed.
   Commit related changes together, with 1–64 changes per transaction. Revision
   checks apply to the entire database. On conflict reload and reconcile; never
   retry a stale write by substituting the latest revision.
3. A corrupt document can fall back one generation. Surface `Loaded::recovered`
   to the player. A valid deletion tombstone stops lookup. A broken tombstone,
   future version or two invalid generations must not trigger an automatic reset.
   `discard_prefix` physically deletes history; reserve it for regenerable data.

## Bundle JavaScript separately from the VM

Use `pipit-quickjs/build` in an offline tool and `runtime` in the client. The
builder compiles and collects static requests without evaluating input modules.
PJS1 contains normalized UTF-8 sources, metadata and ordered module records,
not VM bytecode. The default limits include 64 modules, 4 MiB of input source
and 16 MiB per bundle. The BLAKE3 checksum detects corruption, not authorship.

Relative imports must stay under the source root. Explicitly authorize external
`pipit:` and `mod:` names in `BuildOptions::external_modules` and register them
before loading the bundle. Dynamic imports do not extend the static graph: they
can only find mounted modules. Keep build inputs immutable throughout collection.

Create a fresh `JsRuntime` per trust domain. Modules in a runtime share permissions.
The host controls virtual time, seeds, logging and registered callbacks. When
top-level await is pending, run a bounded number of FIFO jobs with `drain_jobs`
and retry. Do not block or reenter the VM from a buffer callback. Interrupts are
checked at safe points, not on every instruction. A VM budget does not cap host
allocations, native callbacks, compiler scratch memory or process RSS. If you
need hard isolation, run scripts in a separately constrained process.

## Mod order and services

Parse a TOML or JSON `Manifest` and supply package identities to `ModLoader::resolve`.
It checks version ranges and chooses the lexicographically first ready owner.
Compare `LoadOrderDigest` before replay. PMOD1 stores ordered name/payload pairs
with a trailing SHA-256 checksum; limits are 256 entries and 16 MiB. Verify
provenance separately, especially for native shader data.

- Intersect manifest requests with user grants. Check capabilities on every
  operation. Register names under `owner:path` and freeze the registry before
  runtime. Patches run low to high priority, events high to low; ties preserve
  registration order. Stage external effects so a failed callback cannot leave
  partially applied changes.
- The provider needs `services.export`; the consumer needs `services.use` and
  a declared dependency. Check service versions independently of package versions.
  Run each call with the provider's permissions and budget, never the caller's.
- Copy only the visible byte range of typed arrays; never share VM handles.
  Each direction allows one JSON value (256 KiB, depth eight) and up to 16 buffers
  totaling 4 MiB. Keep `CallGuard` active across the full synchronous chain.
  Reject reentry or more than eight active owners; unwind on both success and error.
