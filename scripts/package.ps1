# Builds dist\mars-<version>-windows-x64.zip, ready to copy to another laptop.
# Run it from anywhere: powershell -ExecutionPolicy Bypass -File scripts\package.ps1
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)

cargo build --release --locked
if ($LASTEXITCODE -ne 0) { throw 'the build failed' }

$target = if ($env:CARGO_TARGET_DIR) { $env:CARGO_TARGET_DIR } else { 'target' }
$exe = Join-Path $target 'release\mars.exe'
$bytes = [IO.File]::ReadAllBytes((Resolve-Path $exe).Path)
if ([Text.Encoding]::ASCII.GetString($bytes) -match '(?i)vcruntime\d+\.dll') {
    throw 'mars.exe needs vcruntime140.dll and would not start on a clean laptop. See .cargo\config.toml'
}
$version = (& $exe --version).Split(' ')[1]

$name = "mars-$version-windows-x64"
$folder = "dist\$name"
if (Test-Path $folder) { Remove-Item -Recurse -Force $folder }
New-Item -ItemType Directory -Force "$folder\docs" | Out-Null
Copy-Item $exe, README.md, mars.example.toml $folder
Copy-Item docs\handover.md, docs\packet-format.md, docs\landing-estimator.md "$folder\docs"
Copy-Item -Recurse docs\images "$folder\docs"
Compress-Archive -Force -Path $folder -DestinationPath "dist\$name.zip"
Write-Output "wrote dist\$name.zip"
