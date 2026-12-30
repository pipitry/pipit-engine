# pipit-mod

Pure contracts for deterministic, scriptable extensions. No VM, filesystem, graphics or platform features are enabled. Requires Rust 1.99 and the protocol-only pipit-quickjs crate. Licensed under MITNC-1.0.

## Loading

Parse a TOML or JSON Manifest. Supply a SHA-256 package identity to ModLoader::resolve for each package. The loader checks Cargo SemVer ranges against API 1.0.0 and installed packages, then chooses the lexically smallest ready identifier at each step. Compare LoadOrderDigest before restoring a replay. Example:

```toml
id = "garden"
name = "Garden"
version = "1.0.0"
api_version = "1"
capabilities = ["sim.content"]
[entrypoints]
sim = "main.js"
[dependencies.optional]
weather = "^1.2"
```

Implement ModScriptEngine and ModScriptInstance with a fresh bounded VM per owner. Intersect capabilities with user grants and check each host operation. Build a Registry through Discover, Construct, Register, Modify, Freeze and Runtime. Registration requires owner:path; patches run low to high, events high to low, ties in registration order. A failed event loses its tentative changes and disables its owner. External side effects must be transactional in the host.

## Public services

A host can expose a synchronous JS facade without enabling a VM in this crate. Give the library only `services.export`. The consumer needs `services.use` and a required or optional dependency on the library. Package ranges belong in the manifest; the range passed to the service lookup checks the independent service version.

```js
// Library entry point, in the "weather" package.
api.exportService({id: 'weather:wind', version: '1.0.0', methods: {
    sample({speed}, scale) {
        return {value: {unit: 'm/s'}, buffers: [new Float32Array([speed * scale[0]])]};
    }
}});

// In a consumer callback, after registration and freeze:
if (api.hasService('weather:wind', '^1')) {
    const wind = api.useService('weather:wind', '^1');
    const result = wind.sample({speed: 2}, new Float32Array([3]));
}
```

- Advance `ServiceRegistry` through the same phases as the content registry. During Register, export a namespaced `ServiceSpec` with a SemVer version and named method signatures. Keep actual callbacks private to the provider. Allow at most 32 services per owner and 64 methods per service.
- Use `resolve` on **every** call, including cached proxies. It checks the caller and provider grants, direct dependency, provider availability and optional service version range. Use `has_service` for optional fallback. Do not forward the caller's permissions, storage or render context. Run the provider on its own budget and disable it on fault; report a catchable error to the caller.
- Validate `ServicePayload` in both directions: one JSON value (256 KiB, depth 8) and at most 16 copied buffers (4 MiB total). Return JSON alone or `{value, buffers}`. A host accepting ArrayBuffer and Uint8/16/32 or Float32 views must copy only the visible byte range and recreate the type in the receiving realm. Never share JS handles. Use `CallGuard` for the full synchronous chain, including the original caller, and unwind on both success and error. Re-entry and more than eight active owners are rejected.

PMOD1 stores lexical pairs of little-endian u32-prefixed UTF-8 names and byte payloads followed by SHA-256 of everything preceding it. Maximum 256 entries and 16 MiB total. This is corruption detection, not authentication. Do not execute untrusted native shader payloads. Validate program layout, provenance and device support in the host before using GpuDrawSubmission. Apply ScopedStorage quotas on restore as well as writes. Insert VirtualOverlay layers in resolved order.

Run `cargo test -p pipit-mod --no-default-features` to exercise the protocol without a VM.
