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
and retry. Missing static imports can be mounted before retrying a failed load.
Cached module diagnostics keep at most 4096 UTF-8 bytes per field.

Oxide shares dependencies and does not report job ownership. `drain_jobs` checks
tracked entry promises after each job. An ordinary rejection does not stop other
jobs. On detecting a resource failure during evaluation or draining, the host
stops dispatching jobs in that batch, preserves settled results and changes all
tracked entries still `Waiting` to `Failed`. It blocks new `eval_module` entries
and dynamic `import()` requests. Closing the loader does not cancel queued
module continuations or untracked dynamic import promises. Draining again can
run code with side effects even for an entry the host has marked `Failed`.

**Discard and rebuild the `JsRealm` after observing `BudgetExceeded`, `Timeout`,
`MemoryLimit` or `StackOverflow`.** Detection has limits in `quickjs-oxide 0.6.0`:
heap and stack failures delivered as promise rejections are classified by printed
error text, which scripts can imitate or change. An internal OOM in `execute_async`
can be lost when the calling reaction has no promise capability. A callback that
enters another runtime can also encounter stale interrupt state: Oxide clears it
only on the outermost entry on the thread.

Do not block or reenter the VM from a buffer callback. Interrupts are
checked at safe points, not on every instruction. A VM budget does not cap host
allocations, native callbacks, compiler scratch memory or process RSS. If you
need hard isolation, run scripts in a separately constrained process.

Prepared calls pin a function, not its global or export binding. Re-prepare
on rebinding. In the serde feature, prepared JSON calls check realm identity
before processing inputs. One host turn shares `interrupt_polls` and `timeout`
across conversion, execution and result decoding. This can span multiple Oxide
API entries, each with its own internal countdown to the next interrupt poll.
For existing JSON trees use the value or keyed
variant: these define own data properties even for `__proto__`. Generic serde
uses the original parser to preserve field order, f32 and wide integer spelling.
New calls accept up to 4096 arguments and 16 MiB of input (compact JSON for
generic arguments, or 16 bytes per node plus UTF-8 keys and strings for direct
data; numbers outside finite f64 additionally charge their wire bytes and use
the captured parser). Container depth follows native depth, clamped to 1–64. The new output
paths limit JSON to 16 MiB UTF-8 and retain serde_json's recursion guard. The
byte check follows the VM intrinsic: it cannot cap intermediate scratch space.
Unknown script objects go straight to the captured stringify: the embedding API
cannot rule out a Proxy without potentially triggering observable traps. For
`call_prepared_event_json`, a returned object identical to the freshly built
ordinary input can use direct reads. The limits of 32 own keys and 1024 UTF-16
units per key or string are fast-path admission checks after enumeration, not
preallocation limits for Oxide. Reserved `$serde_json::private::` keys always
use stringify and serde_json decoding. Check the prototype chain before looking
for `toJSON`, read only descriptors, and fall back for hooks, accessors, nested
objects, unusual strings or numbers and large results. Arrays always use the
intrinsic so holes, inherited indices and element getters keep their semantics.

## Mod order and services

Parse a TOML or JSON `Manifest` and supply package identities to `ModLoader::resolve`.
It checks version ranges and chooses the lexicographically first ready owner.
Compare `LoadOrderDigest` before replay. PMOD1 stores ordered name/payload pairs
with a trailing SHA-256 checksum; limits are 256 entries and 16 MiB. Verify
provenance separately, especially for native shader data.

- Intersect manifest requests with user grants. Check capabilities on every
  operation. Register names under `owner:path` and freeze the registry before
  runtime. Patches run low to high priority, events high to low; ties preserve
  registration order. Verify the owner and `Capability::Events`, use `try_subscribe`
  to cap total registrations, and resolve `JsError::Pending` before dispatch.
  Use lazy dispatch to skip inactive topics. Only batch
  explicitly read-only observers; each chunk runs in priority order and a fault
  disables that owner for subsequent chunks. Bound item bytes separately.
  Stage external effects so a failed callback cannot leave
  partially applied changes.
- The provider needs `services.export`; the consumer needs `services.use` and
  a declared dependency. Check service versions independently of package versions.
  Run each call with the provider's permissions and budget, never the caller's.
- Copy only the visible byte range of typed arrays; never share VM handles.
  Each direction allows one JSON value (256 KiB, depth eight) and up to 16 buffers
  totaling 4 MiB. `ServicePayload::validate` needs no full JSON output buffer
  on success and stops serialization at the first over-quota write. Keep `CallGuard` active across the full synchronous chain.
  Reject reentry or more than eight active owners; unwind on both success and error.
- Keep `ModProfiler` outside replay state. Record ticks explicitly. Percentiles
  use nearest rank over recent calls; totals, faults, maximum and strict budget
  overruns accumulate until reset. Excess series and labels longer than 192 bytes
  drop observations, not events. No timing is exposed to scripts.

Run `python3 scripts/mod-perf.py` from the checkout for five paired release runs
against the pinned pre-optimization commit. Results go to `target/mod-opt/`.
