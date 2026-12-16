# Build the portable native LCD Studio (Rust): dist\LCDStudio-native\LCDStudio.exe + dist\LCDStudio-native-portable.zip
# Run from the project root:  powershell -ExecutionPolicy Bypass -File tools\package_native.ps1
# The zip holds only the app and its guides: no backups (they belong to one screen), no designs, no saved images.
$ErrorActionPreference = "Stop"
$root = Split-Path $PSScriptRoot -Parent
Set-Location "$root\studio-rs"
$tc = "$HOME\.rustup\toolchains\stable-x86_64-pc-windows-gnu\lib\rustlib\x86_64-pc-windows-gnu\bin"
$env:PATH = "$HOME\.cargo\bin;$tc\self-contained;$tc;$env:PATH"
# own target folder: packaging works while LCD Studio is open (a running exe cannot be replaced)
$env:CARGO_TARGET_DIR = "$root\studio-rs\target-pkg"
# keep this PC's folder names out of the exe (panic messages embed source paths); RUSTFLAGS replaces config.toml's flags
$env:RUSTFLAGS = "-C linker-flavor=ld.lld -C link-self-contained=yes --remap-path-prefix=$HOME=~ --remap-path-prefix=$root=."
cargo build --release
if ($LASTEXITCODE -ne 0) { throw "build failed" }
Set-Location $root
$out = "dist\LCDStudio-native"
New-Item -ItemType Directory -Force $out | Out-Null
Copy-Item "studio-rs\target-pkg\x86_64-pc-windows-gnullvm\release\lcd-studio.exe" "$out\LCDStudio.exe" -Force
Copy-Item docs\STUDIO.md "$out\README.md" -Force
Copy-Item docs\RECOVERY.md "$out\RECOVERY.md" -Force
Copy-Item LICENSE "$out\LICENSE.txt" -Force
Copy-Item THIRD-PARTY-LICENSES.md "$out\THIRD-PARTY-LICENSES.md" -Force
$leak = Select-String -Path "$out\LCDStudio.exe" -Pattern ([regex]::Escape($HOME)) -SimpleMatch -Quiet
if ($leak) { throw "the exe still contains this PC's user folder path" }
Compress-Archive -Path "$out\LCDStudio.exe", "$out\README.md", "$out\RECOVERY.md", "$out\LICENSE.txt", "$out\THIRD-PARTY-LICENSES.md" -DestinationPath dist\LCDStudio-native-portable.zip -Force
Write-Host "Built $out\LCDStudio.exe and dist\LCDStudio-native-portable.zip"
