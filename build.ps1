# Builds PostThought on Windows. Needs Rust from https://rustup.rs with the
# Visual Studio C++ build tools that its installer asks for.
$ErrorActionPreference = "Stop"
Set-Location $PSScriptRoot
cargo test --locked
if ($LASTEXITCODE) { exit $LASTEXITCODE }
cargo build --release --locked
if ($LASTEXITCODE) { exit $LASTEXITCODE }
Write-Host "Built: $PSScriptRoot\target\release\postthought.exe"
