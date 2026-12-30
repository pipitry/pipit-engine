# Run from PowerShell with rustup and the MSVC C++ build tools on PATH.
$ErrorActionPreference = 'Stop'
$env:SDL_AUDIO_DRIVER = 'dummy'
Remove-Item Env:CARGO_TARGET_DIR -ErrorAction SilentlyContinue
$driver = if ($env:PIPIT_CARGO) { $env:PIPIT_CARGO } else { 'cargo' }
Push-Location (Join-Path $PSScriptRoot '..')
try {
    & rustup show active-toolchain
    if ($LASTEXITCODE) { throw 'rustup failed' }
    & $driver fetch --locked
    if ($LASTEXITCODE) { throw 'Dependency fetch failed' }
    & $driver check --locked --workspace --all-targets
    if ($LASTEXITCODE) { throw 'Workspace check failed' }
} finally {
    Pop-Location
}
