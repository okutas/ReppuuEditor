<#
  Builds the release EXE (app\target\release\reppuu.exe).

  Rust puts the source paths of the dependency crates into the EXE (the place reported when the program stops on an
  error). Those sources are under the cargo home (by default %USERPROFILE%\.cargo), so the paths contain the user name.
  This script maps the cargo home to the fixed name "cargo" with --remap-path-prefix.

  The flag depends on the machine, so it is not written in app\.cargo\config.toml. It is given with --config, which cargo
  adds to the rustflags of app\.cargo\config.toml (the static link of the C runtime). RUSTFLAGS is not used: when it is
  set, cargo ignores the rustflags of the config files.

  cargo is run in the app folder, because cargo reads .cargo\config.toml from the current folder.

  After the build the script looks at the EXE: the user folder path and VCRUNTIME140 (present only when the C runtime
  is linked dynamically) must not appear in it.

  Before the build it checks that app\help\licenses.html lists the current components (make-licenses.ps1 -Check).

  When the checks pass, app\help is copied to app\target\release\help (the folder next to the EXE). The previous copy is
  removed first, so that pages that no longer exist do not stay.

  Usage: powershell -NoProfile -ExecutionPolicy Bypass -File app\tools\build-release.ps1
#>
$ErrorActionPreference = 'Stop'

if ($env:RUSTFLAGS -or $env:CARGO_ENCODED_RUSTFLAGS) {
  throw 'RUSTFLAGS or CARGO_ENCODED_RUSTFLAGS is set. Clear it first: it makes cargo ignore the rustflags of app\.cargo\config.toml.'
}

$app = Split-Path -Parent $PSScriptRoot
if ($env:CARGO_HOME) { $cargoHome = $env:CARGO_HOME } else { $cargoHome = Join-Path $env:USERPROFILE '.cargo' }
$cargoHome = (Resolve-Path -LiteralPath $cargoHome).Path.TrimEnd('\')

# The value is a TOML array of literal strings (no escapes inside), so a path must not contain a single quote
if ($cargoHome.Contains("'")) { throw "The cargo home path contains a single quote: $cargoHome" }
$config = "target.x86_64-pc-windows-msvc.rustflags=['--remap-path-prefix=$cargoHome=cargo']"

& (Join-Path $PSScriptRoot 'make-licenses.ps1') -Check

# cargo writes its progress to stderr. With 'Stop', Windows PowerShell 5.1 can turn a captured stderr line into a
# terminating error, so the result is judged by the exit code instead
Push-Location -LiteralPath $app
$ErrorActionPreference = 'Continue'
try {
  & cargo build --release -p reppuu --config $config
  $code = $LASTEXITCODE
} finally {
  $ErrorActionPreference = 'Stop'
  Pop-Location
}
if ($code -ne 0) { throw "cargo build failed (exit code $code)" }

$exe = Join-Path $app 'target\release\reppuu.exe'
$bytes = [System.IO.File]::ReadAllBytes($exe)
# One character per byte, and UTF-16 (from an even and an odd offset) for the wide strings
$narrow = [System.Text.Encoding]::GetEncoding(28591).GetString($bytes)
$wideEven = [System.Text.Encoding]::Unicode.GetString($bytes)
$wideOdd = [System.Text.Encoding]::Unicode.GetString($bytes, 1, $bytes.Length - 1)
$userDir = $env:USERPROFILE.TrimEnd('\')
$found = @()
foreach ($text in $narrow, $wideEven, $wideOdd) {
  foreach ($word in $userDir, $userDir.Replace('\', '/'), 'VCRUNTIME140') {
    $n = ([regex]::Matches($text, [regex]::Escape($word), 'IgnoreCase')).Count
    if ($n -gt 0) { $found += "$word ($n)" }
  }
}
Write-Host ("EXE: {0} ({1:N0} bytes)" -f $exe, $bytes.Length)
if ($found.Count -gt 0) { throw ("Found in the EXE: " + ($found -join ', ')) }
Write-Host 'No user folder path and no VCRUNTIME140 in the EXE.'

$helpSource = Join-Path $app 'help'
if (-not (Test-Path -LiteralPath $helpSource -PathType Container)) { throw "The help folder was not found: $helpSource" }

$helpTarget = Join-Path (Split-Path -Parent $exe) 'help'
if (Test-Path -LiteralPath $helpTarget) {
  # Remove only the folder app\target\release\help itself (a link that points elsewhere is not followed)
  $item = Get-Item -LiteralPath $helpTarget -Force
  $expected = Join-Path $app 'target\release\help'
  $isLink = ($item.Attributes -band [System.IO.FileAttributes]::ReparsePoint) -ne 0
  if ($item.FullName -ne $expected -or $isLink) { throw "Not removed, unexpected help folder: $($item.FullName)" }
  Remove-Item -LiteralPath $helpTarget -Recurse -Force
}
Copy-Item -LiteralPath $helpSource -Destination $helpTarget -Recurse
Write-Host "Help: $helpTarget"
