<#
  Makes the page of the licenses of the components in the EXE (app\help\licenses.html).

  The components are the crates that cargo links into the Windows release EXE (no build, dev or proc-macro
  dependencies) and the Rust standard library. The texts are the license files inside the source of each crate and the
  notices that come with the Rust toolchain (rust-docs). A text that is the same for several components is written once.
  The script stops when a crate has no license file.

  Run it again after changing the dependencies or the Rust toolchain.

  -Check  writes nothing. Stops when the components of the page differ from the current ones (used by
          build-release.ps1).

  Usage: powershell -NoProfile -ExecutionPolicy Bypass -File app\tools\make-licenses.ps1 [-Check]
#>
param([switch]$Check)
$ErrorActionPreference = 'Stop'

$app = Split-Path -Parent $PSScriptRoot
$page = Join-Path $app 'help\licenses.html'
$target = 'x86_64-pc-windows-msvc'
$utf8 = New-Object System.Text.UTF8Encoding($false)
# Crates that the standard library links on Windows
$stdCrates = @('cfg-if', 'hashbrown', 'rustc-demangle', 'windows-link')

Push-Location -LiteralPath $app
$ErrorActionPreference = 'Continue'
try {
  $tree = & cargo tree --locked --offline -e 'normal,no-proc-macro' --target $target -p reppuu --prefix none -f '{p}'
  $treeCode = $LASTEXITCODE
  $json = & cargo metadata --locked --offline --format-version 1 --filter-platform $target
  $metaCode = $LASTEXITCODE
  $sysroot = & rustc --print sysroot
  $rustVersion = & rustc --version
  $rustCode = $LASTEXITCODE
} finally {
  $ErrorActionPreference = 'Stop'
  Pop-Location
}
if ($treeCode -ne 0) { throw "cargo tree failed (exit code $treeCode)" }
if ($metaCode -ne 0) { throw "cargo metadata failed (exit code $metaCode)" }
if ($rustCode -ne 0) { throw "rustc failed (exit code $rustCode)" }

$packages = @{}
foreach ($p in (($json -join "`n") | ConvertFrom-Json).packages) { $packages["$($p.name) $($p.version)"] = $p }

# ---- components ----
$components = New-Object System.Collections.Generic.List[object]
$seen = @{}
foreach ($line in ($tree | Sort-Object)) {
  if ($line -notmatch '^(\S+) v(\S+)') { continue }
  $key = "$($Matches[1]) $($Matches[2])"
  $p = $packages[$key]
  if (-not $p) { throw "Not in cargo metadata: $key" }
  # The crates of this workspace have no source
  if (-not $p.source -or $seen.ContainsKey($key)) { continue }
  $seen[$key] = $true
  $components.Add([pscustomobject]@{ Name = $p.name; Version = $p.version; License = $p.license; Folder = (Split-Path -Parent $p.manifest_path) })
}
if ($components.Count -eq 0) { throw 'No components were found' }
$std = [pscustomobject]@{ Name = 'Rust standard library'; Version = ($rustVersion -split '\s+')[1]; License = 'MIT OR Apache-2.0'; Folder = $null }
$components.Add($std)

function ConvertTo-Html([string]$text) { return $text.Replace('&', '&amp;').Replace('<', '&lt;').Replace('>', '&gt;') }

function Get-Row($c) {
  return "<tr><td>$(ConvertTo-Html $c.Name)</td><td>$(ConvertTo-Html $c.Version)</td><td>$(ConvertTo-Html $c.License)</td></tr>"
}

$rows = @($components | ForEach-Object { Get-Row $_ })
if ($Check) {
  if (-not (Test-Path -LiteralPath $page)) { throw "Not found: $page (run app\tools\make-licenses.ps1)" }
  $written = @([IO.File]::ReadAllLines($page, $utf8) | Where-Object { $_.StartsWith('<tr><td>') })
  $difference = @(Compare-Object $written $rows)
  if ($difference.Count -gt 0) {
    throw ("help\licenses.html is not up to date (run app\tools\make-licenses.ps1): " + (($difference | ForEach-Object { "$($_.SideIndicator) $($_.InputObject)" }) -join '; '))
  }
  Write-Host "Licenses: $($rows.Count) components, up to date"
  return
}

# ---- texts ----
$order = New-Object System.Collections.Generic.List[string]
$users = @{}
function Add-Text([string]$text, [string]$user) {
  $lines = ($text -replace "`r`n", "`n" -replace "`r", "`n").Split("`n") | ForEach-Object { $_.TrimEnd() }
  $norm = ($lines -join "`n").Trim("`n")
  if (-not $norm) { return }
  if (-not $users.ContainsKey($norm)) {
    $users[$norm] = New-Object System.Collections.Generic.List[string]
    $order.Add($norm)
  }
  if (-not $users[$norm].Contains($user)) { $users[$norm].Add($user) }
}

foreach ($c in $components) {
  if (-not $c.Folder) { continue }
  $files = @(Get-ChildItem -LiteralPath $c.Folder -File | Where-Object { $_.Name -match '^(LICEN[CS]E|COPYING|NOTICE|COPYRIGHT|UNLICENSE)' } | Sort-Object Name)
  if ($files.Count -eq 0) { throw "No license file in $($c.Name) $($c.Version)" }
  foreach ($f in $files) { Add-Text ([IO.File]::ReadAllText($f.FullName, [Text.Encoding]::UTF8)) "$($c.Name) $($c.Version)" }
}

# ---- the standard library ----
$rustDoc = Join-Path $sysroot 'share\doc\rust'
$copyright = Join-Path $rustDoc 'COPYRIGHT-library.html'
if (-not (Test-Path -LiteralPath $copyright)) { throw "Not found: $copyright (rust-docs is needed)" }
$html = [IO.File]::ReadAllText($copyright, [Text.Encoding]::UTF8)
$inTree = $html.IndexOf('<h2 id="short-version">')
$outOfTree = $html.IndexOf('<h2 id="out-of-tree-dependencies">')
if ($inTree -lt 0 -or $outOfTree -lt $inTree) { throw "Unexpected contents: $copyright" }
$user = "$($std.Name) $($std.Version)"

$notes = $html.Substring($inTree, $outOfTree - $inTree)
$notes = $notes -replace '(?s)<[^>]+>', ''
$notes = [Net.WebUtility]::HtmlDecode($notes)
$notes = (($notes -replace "`r", '').Split("`n") | ForEach-Object { $_.Trim() }) -join "`n" -replace "`n{3,}", "`n`n"
Add-Text $notes $user

foreach ($file in (Get-ChildItem -LiteralPath (Join-Path $rustDoc 'licenses') -File -Filter '*.txt' | Sort-Object Name)) {
  if ($notes -notmatch "(?m)^License:.*(?<![\w.-])$([regex]::Escape($file.BaseName))(?![\w.-])") { continue }
  $text = [IO.File]::ReadAllText($file.FullName, [Text.Encoding]::UTF8)
  if ($file.BaseName -eq 'MIT') { $text = $text.Replace('Copyright (c) <year> <copyright holders>', 'Copyright (c) The Rust Project Developers') }
  Add-Text $text $user
}

$sections = $html.Substring($outOfTree) -split '<h3>'
foreach ($name in $stdCrates) {
  $pattern = "^\S+ $([regex]::Escape($name))-(\d[^<]*)</h3>"
  $section = @($sections | Where-Object { $_ -match $pattern }) | Select-Object -Last 1
  if (-not $section) { throw "Not in the notices of the standard library: $name" }
  [void]($section -match $pattern)
  $label = "$name $($Matches[1]) (in the Rust standard library)"
  $blocks = [regex]::Matches($section, '(?s)<pre>(.*?)</pre>')
  if ($blocks.Count -eq 0) { throw "No license text for $label" }
  foreach ($b in $blocks) { Add-Text ([Net.WebUtility]::HtmlDecode($b.Groups[1].Value)) $label }
}

# ---- page ----
$out = New-Object System.Collections.Generic.List[string]
foreach ($line in @(
    '<!DOCTYPE html>', '<html lang="en">', '<head>', '<meta charset="utf-8">',
    '<meta name="viewport" content="width=device-width, initial-scale=1">',
    '<title>Third-party licenses - Reppuu Editor Help</title>', '<link rel="stylesheet" href="style.css">', '</head>',
    '<body>', '<header class="top">', '<nav>', '<span class="product">Reppuu Editor Help</span>',
    '<a href="ja/index.html" lang="ja">&#30446;&#27425;</a>', '<a href="en/index.html">Contents</a>', '</nav>', '</header>',
    '<main>', '<h1>Third-party licenses</h1>',
    '<p>Reppuu Editor includes the components listed below. Their copyright notices and license texts follow. A text that applies to several components is given once.</p>',
    '<h2 id="components">Components</h2>', '<div class="table">', '<table>',
    '<thead><tr><th>Component</th><th>Version</th><th>License</th></tr></thead>', '<tbody>')) { $out.Add($line) }
$out.AddRange([string[]]$rows)
foreach ($line in '</tbody>', '</table>', '</div>', '<h2 id="texts">License texts</h2>') { $out.Add($line) }
foreach ($norm in $order) {
  $out.Add("<h3>$(ConvertTo-Html ($users[$norm] -join ', '))</h3>")
  $out.Add("<pre class=`"license`">$(ConvertTo-Html $norm)</pre>")
}
foreach ($line in '</main>', '</body>', '</html>') { $out.Add($line) }
[IO.File]::WriteAllText($page, (($out -join "`n") + "`n"), $utf8)
Write-Host ("Licenses: {0} components, {1} texts, {2:N0} bytes" -f $rows.Count, $order.Count, (Get-Item -LiteralPath $page).Length)
