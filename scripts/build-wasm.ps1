$ErrorActionPreference = "Stop"

$Root = Split-Path -Parent $PSScriptRoot
$WasmCrate = Join-Path $Root "rust-core\sniffer-wasm"
$OutWasm = Join-Path $Root "service\sniffer.wasm"

Push-Location $WasmCrate
try {
    cargo build --release --target wasm32-unknown-unknown
    if ($LASTEXITCODE -ne 0) {
        throw "cargo build --release --target wasm32-unknown-unknown failed with exit code $LASTEXITCODE"
    }
} finally {
    Pop-Location
}

$Built = Join-Path $WasmCrate "target\wasm32-unknown-unknown\release\vcatch_sniffer_wasm.wasm"
if (-not (Test-Path $Built)) {
    throw "WASM artifact not found: $Built"
}
Copy-Item -Force $Built $OutWasm
Write-Host ("Built sniffer WASM: " + $OutWasm + " (" + (Get-Item $OutWasm).Length + " bytes)")
