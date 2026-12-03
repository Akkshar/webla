# Build the Rust core to WASM and place it next to the page.
# Optional: -Firmware copies the fx2lafw images from a local sigrok install
# into web/firmware/ (git-ignored; see README for licensing).
param([switch]$Firmware)
$ErrorActionPreference = 'Stop'
Set-Location $PSScriptRoot

cargo build --release --target wasm32-unknown-unknown --manifest-path core/Cargo.toml
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Copy-Item core/target/wasm32-unknown-unknown/release/webla_core.wasm web/core.wasm -Force
"web/core.wasm: {0:N0} bytes" -f (Get-Item web/core.wasm).Length

if ($Firmware) {
    $src = 'C:\Program Files\sigrok\sigrok-cli\share\sigrok-firmware'
    New-Item -ItemType Directory -Force web/firmware | Out-Null
    foreach ($f in 'fx2lafw-saleae-logic.fw', 'fx2lafw-sigrok-fx2-8ch.fw') {
        Copy-Item (Join-Path $src $f) web/firmware/ -Force
        "web/firmware/$f"
    }
}
