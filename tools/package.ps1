# Builds the files of a release into dist/:
#   SeamCutter-Setup.exe    installs the program
#   SeamCutter.exe          what copies without an installer update themselves with
#   SeamCutter-windows.zip  the same, with the guide and licenses
#
# With -Staging it only builds dist/SeamCutter Staging.exe, a copy to try things
# out with. It has settings of its own and doesn't update itself.
param([switch]$Staging)
$ErrorActionPreference = 'Stop'
Set-Location (Split-Path $PSScriptRoot)
function Invoke-Checked([scriptblock]$Command) {
    & $Command
    if ($LASTEXITCODE -ne 0) { throw "Failed: $Command" }
}

# Keeps the folders of this computer, and so the user's name, out of the program.
# A later match wins.
$flags = @(
    "--remap-path-prefix=$env:USERPROFILE=home"
    "--remap-path-prefix=$PWD=seamcutter"
)
$env:CARGO_ENCODED_RUSTFLAGS = $flags -join [char]0x1f
$features = if ($Staging) { @('--features', 'staging') } else { @() }
Invoke-Checked { cargo build --release --locked --bin seamcutter --bin seamcutter-setup @features }
$target = (cargo metadata --no-deps --format-version 1 | ConvertFrom-Json).target_directory

New-Item -ItemType Directory -Force dist | Out-Null
if ($Staging) {
    $text = [Text.Encoding]::ASCII.GetString([IO.File]::ReadAllBytes("$target/release/seamcutter.exe"))
    if (-not $text.Contains('SeamCutter Staging')) { throw 'This is not a staging build.' }
    Copy-Item "$target/release/seamcutter.exe" 'dist/SeamCutter Staging.exe'
    Get-ChildItem 'dist/SeamCutter Staging.exe' | Select-Object Name, Length
    return
}
Copy-Item "$target/release/seamcutter.exe" dist/SeamCutter.exe
Invoke-Checked { node tools/licenses.mjs dist/THIRD-PARTY-LICENSES.txt }
$files = 'dist/SeamCutter.exe', 'dist/THIRD-PARTY-LICENSES.txt', 'README.md', 'LICENSE'
Compress-Archive -Force $files dist/SeamCutter-windows.zip

# The setup program finds what it installs at its own end.
$out = [IO.File]::Create("$PWD/dist/SeamCutter-Setup.exe")
try {
    foreach ($part in "$target/release/seamcutter-setup.exe", "$PWD/dist/SeamCutter-windows.zip") {
        $data = [IO.File]::ReadAllBytes($part)
        $out.Write($data, 0, $data.Length)
    }
} finally { $out.Close() }
Get-ChildItem dist | Select-Object Name, Length
