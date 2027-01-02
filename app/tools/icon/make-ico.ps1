param(
  [string]$Edge = "C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
  [int[]]$Sizes = @(16, 20, 24, 32, 40, 48, 64, 256)
)
# Renders crates\app\res\reppuu.svg at each size with headless Edge (own throw-away profile, own processes only),
# then writes crates\app\res\reppuu.ico (PNG-compressed entries) and crates\app\res\reppuu.res
# (RT_ICON 1.. + RT_GROUP_ICON 1, language neutral, no rc.exe). Check images go to target\icon\.
# Run this only when the picture changes; the .ico / .res are committed next to the svg.
$ErrorActionPreference = 'Stop'
Add-Type -AssemblyName System.Drawing
$app = (Resolve-Path "$PSScriptRoot\..\..").Path
$res = "$app\crates\app\res"
$svg = "$res\reppuu.svg"
$out = "$app\target\icon"
$png = "$out\png"
$html = "$out\html"
$profileDir = "$out\edge-profile"
New-Item -ItemType Directory -Force $png, $html, $profileDir | Out-Null
if (-not (Test-Path $svg)) { throw "missing $svg" }
if (-not (Test-Path $Edge)) { throw "missing $Edge" }
$svgText = [IO.File]::ReadAllText($svg, [Text.Encoding]::UTF8)
# drop the XML declaration so the svg can be inlined in html; the svg itself is not modified
$svgInline = [regex]::Replace($svgText, '^\s*<\?xml[^>]*\?>', '')

# Only processes of the Edge we started (identified by our own --user-data-dir) are ever stopped.
function Stop-OurEdge {
  Get-CimInstance Win32_Process -Filter "Name='msedge.exe'" |
    Where-Object { $_.CommandLine -and $_.CommandLine.Contains($profileDir) } |
    ForEach-Object { try { Stop-Process -Id $_.ProcessId -Force -ErrorAction Stop; Write-Host "stopped our msedge pid $($_.ProcessId)" } catch { } }
}

function Render-Png([int]$s) {
  $page = "$html\icon-$s.html"
  $doc = "<!doctype html><html><head><meta charset=`"utf-8`"><style>html,body{margin:0;padding:0;background:transparent;overflow:hidden}svg{display:block;width:${s}px;height:${s}px}</style></head><body>$svgInline</body></html>"
  [IO.File]::WriteAllText($page, $doc, (New-Object Text.UTF8Encoding($false)))
  $raw = "$png\raw-$s.png"
  if (Test-Path $raw) { Remove-Item $raw -Force }
  # Headless Edge may have a minimum window size: take a larger shot and crop the top-left s x s.
  $win = [Math]::Max($s, 512)
  $edgeArgs = @(
    "--headless", "--disable-gpu",
    "--user-data-dir=`"$profileDir`"", "--no-first-run", "--no-default-browser-check",
    "--hide-scrollbars", "--force-device-scale-factor=1", "--default-background-color=00000000",
    "--window-size=$win,$win", "--screenshot=`"$raw`"",
    ([Uri]$page).AbsoluteUri
  )
  $p = Start-Process -FilePath $Edge -ArgumentList $edgeArgs -PassThru -WindowStyle Hidden
  if (-not $p.WaitForExit(40000)) { Write-Host "Edge did not finish for $s px; stopping our Edge"; Stop-OurEdge }
  Start-Sleep -Milliseconds 300
  if (-not (Test-Path $raw)) { Stop-OurEdge; throw "no screenshot for $s px" }
  # crop with straight copy of the pixels (keeps alpha)
  $src = [System.Drawing.Bitmap]::FromFile($raw)
  try {
    if ($src.Width -lt $s -or $src.Height -lt $s) { throw "screenshot too small for ${s}: $($src.Width)x$($src.Height)" }
    $dst = New-Object System.Drawing.Bitmap $s, $s, ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
    $g = [System.Drawing.Graphics]::FromImage($dst)
    $g.CompositingMode = [System.Drawing.Drawing2D.CompositingMode]::SourceCopy
    $g.DrawImage($src, (New-Object System.Drawing.Rectangle 0, 0, $s, $s), 0, 0, $s, $s, [System.Drawing.GraphicsUnit]::Pixel)
    $g.Dispose()
    $dst.Save("$png\reppuu-$s.png", [System.Drawing.Imaging.ImageFormat]::Png)
    $dst.Dispose()
  } finally { $src.Dispose() }
  Remove-Item $raw -Force
}

foreach ($s in $Sizes) { Render-Png $s }
Stop-OurEdge

# ---- check alpha ----
foreach ($s in $Sizes) {
  $b = [System.Drawing.Bitmap]::FromFile("$png\reppuu-$s.png")
  try {
    $corner = $b.GetPixel(0, 0).A
    $center = $b.GetPixel([int]($s / 2), [int]($s / 2)).A
    $minA = 255; $nonOpaque = 0
    for ($y = 0; $y -lt $s; $y++) { for ($x = 0; $x -lt $s; $x++) { $a = $b.GetPixel($x, $y).A; if ($a -lt 255) { $nonOpaque++ }; if ($a -lt $minA) { $minA = $a } } }
    Write-Host ("size {0,3}: corner alpha {1}, center alpha {2}, min alpha {3}, translucent pixels {4}" -f $s, $corner, $center, $minA, $nonOpaque)
    if ($nonOpaque -eq 0) { throw "no transparency at $s px (background not transparent)" }
  } finally { $b.Dispose() }
}

# ---- .ico (ICONDIR + ICONDIRENTRY[] + PNG data) ----
$pngBytes = @{}
foreach ($s in $Sizes) { $pngBytes[$s] = [IO.File]::ReadAllBytes("$png\reppuu-$s.png") }
$ms = New-Object IO.MemoryStream
$w = New-Object IO.BinaryWriter $ms
$w.Write([uint16]0); $w.Write([uint16]1); $w.Write([uint16]$Sizes.Count)
$offset = 6 + 16 * $Sizes.Count
foreach ($s in $Sizes) {
  $dim = if ($s -ge 256) { 0 } else { $s }
  $w.Write([byte]$dim); $w.Write([byte]$dim); $w.Write([byte]0); $w.Write([byte]0)
  $w.Write([uint16]1); $w.Write([uint16]32)
  $w.Write([uint32]$pngBytes[$s].Length); $w.Write([uint32]$offset)
  $offset += $pngBytes[$s].Length
}
foreach ($s in $Sizes) { $w.Write($pngBytes[$s]) }
$w.Flush()
[IO.File]::WriteAllBytes("$res\reppuu.ico", $ms.ToArray())

# ---- .res: empty 32-byte header resource, then RT_ICON (3) id 1.., then RT_GROUP_ICON (14) id 1 ----
function Write-ResEntry([IO.BinaryWriter]$bw, [uint16]$type, [uint16]$id, [uint16]$memFlags, [byte[]]$data) {
  # header: DataSize, HeaderSize, TYPE (0xFFFF,id), NAME (0xFFFF,id), DataVersion, MemoryFlags, LanguageId, Version, Characteristics
  $bw.Write([uint32]$data.Length); $bw.Write([uint32]32)
  $bw.Write([uint16]0xFFFF); $bw.Write([uint16]$type)
  $bw.Write([uint16]0xFFFF); $bw.Write([uint16]$id)
  $bw.Write([uint32]0); $bw.Write([uint16]$memFlags); $bw.Write([uint16]0)
  $bw.Write([uint32]0); $bw.Write([uint32]0)
  $bw.Write($data)
  $pad = (4 - ($data.Length % 4)) % 4
  if ($pad -gt 0) { $bw.Write((New-Object byte[] $pad)) }
}
$rs = New-Object IO.MemoryStream
$rw = New-Object IO.BinaryWriter $rs
# resource 0: marks the 32-bit .res format
$rw.Write([uint32]0); $rw.Write([uint32]32)
$rw.Write([uint16]0xFFFF); $rw.Write([uint16]0); $rw.Write([uint16]0xFFFF); $rw.Write([uint16]0)
$rw.Write([uint32]0); $rw.Write([uint16]0); $rw.Write([uint16]0); $rw.Write([uint32]0); $rw.Write([uint32]0)
$id = 1
foreach ($s in $Sizes) { Write-ResEntry $rw 3 $id 0x1010 $pngBytes[$s]; $id++ }
# GRPICONDIR: reserved, type, count; GRPICONDIRENTRY: w, h, colors, reserved, planes, bitcount, bytes, id (14 bytes)
$gs = New-Object IO.MemoryStream
$gw = New-Object IO.BinaryWriter $gs
$gw.Write([uint16]0); $gw.Write([uint16]1); $gw.Write([uint16]$Sizes.Count)
$id = 1
foreach ($s in $Sizes) {
  $dim = if ($s -ge 256) { 0 } else { $s }
  $gw.Write([byte]$dim); $gw.Write([byte]$dim); $gw.Write([byte]0); $gw.Write([byte]0)
  $gw.Write([uint16]1); $gw.Write([uint16]32)
  $gw.Write([uint32]$pngBytes[$s].Length); $gw.Write([uint16]$id)
  $id++
}
$gw.Flush()
Write-ResEntry $rw 14 1 0x1030 $gs.ToArray()
$rw.Flush()
[IO.File]::WriteAllBytes("$res\reppuu.res", $rs.ToArray())

# ---- read both files back and show what is in them ----
Write-Host "--- reppuu.ico ---"
$ib = [IO.File]::ReadAllBytes("$res\reppuu.ico")
Write-Host ("file {0} bytes; reserved {1}, type {2}, count {3}" -f $ib.Length, [BitConverter]::ToUInt16($ib, 0), [BitConverter]::ToUInt16($ib, 2), [BitConverter]::ToUInt16($ib, 4))
$count = [BitConverter]::ToUInt16($ib, 4)
for ($i = 0; $i -lt $count; $i++) {
  $o = 6 + 16 * $i
  $wd = if ($ib[$o] -eq 0) { 256 } else { $ib[$o] }
  $hd = if ($ib[$o + 1] -eq 0) { 256 } else { $ib[$o + 1] }
  $len = [BitConverter]::ToUInt32($ib, $o + 8); $off = [BitConverter]::ToUInt32($ib, $o + 12)
  $isPng = ($ib[$off] -eq 0x89 -and $ib[$off + 1] -eq 0x50 -and $ib[$off + 2] -eq 0x4E -and $ib[$off + 3] -eq 0x47)
  Write-Host ("  entry {0}: {1}x{2}, planes {3}, bpp {4}, {5} bytes at {6}, png={7}" -f $i, $wd, $hd, [BitConverter]::ToUInt16($ib, $o + 4), [BitConverter]::ToUInt16($ib, $o + 6), $len, $off, $isPng)
}
Write-Host "--- reppuu.res ---"
$rb = [IO.File]::ReadAllBytes("$res\reppuu.res")
Write-Host ("file {0} bytes" -f $rb.Length)
$pos = 0; $n = 0
$typeNames = @{ 0 = "(header)"; 3 = "RT_ICON"; 14 = "RT_GROUP_ICON" }
while ($pos -lt $rb.Length) {
  $dsz = [BitConverter]::ToUInt32($rb, $pos); $hsz = [BitConverter]::ToUInt32($rb, $pos + 4)
  $type = [BitConverter]::ToUInt16($rb, $pos + 10); $nid = [BitConverter]::ToUInt16($rb, $pos + 14)
  $flags = [BitConverter]::ToUInt16($rb, $pos + 20); $lang = [BitConverter]::ToUInt16($rb, $pos + 22)
  Write-Host ("  #{0}: {1} id {2}, {3} bytes, header {4}, flags 0x{5:X4}, lang {6}" -f $n, $typeNames[[int]$type], $nid, $dsz, $hsz, $flags, $lang)
  $pos += $hsz + $dsz + ((4 - ($dsz % 4)) % 4)
  $n++
}
if ($pos -ne $rb.Length) { throw ".res size mismatch: parsed to $pos of $($rb.Length)" }

# ---- check images: enlarged with nearest neighbour, on a light and a dark background ----
function Write-Sheet([string]$path, [System.Drawing.Color]$bg, [System.Drawing.Color]$fg) {
  $cell = 290; $cols = 4; $rows = [Math]::Ceiling($Sizes.Count / $cols)
  $sheet = New-Object System.Drawing.Bitmap ($cell * $cols), ($cell * $rows + 0), ([System.Drawing.Imaging.PixelFormat]::Format32bppArgb)
  $g = [System.Drawing.Graphics]::FromImage($sheet)
  $g.Clear($bg)
  $g.InterpolationMode = [System.Drawing.Drawing2D.InterpolationMode]::NearestNeighbor
  $g.PixelOffsetMode = [System.Drawing.Drawing2D.PixelOffsetMode]::Half
  $font = New-Object System.Drawing.Font("Segoe UI", 11)
  $brush = New-Object System.Drawing.SolidBrush $fg
  $i = 0
  foreach ($s in $Sizes) {
    $k = [Math]::Max(1, [Math]::Floor(256 / $s))
    $img = [System.Drawing.Image]::FromFile("$png\reppuu-$s.png")
    $x = ($i % $cols) * $cell + 17; $y = [Math]::Floor($i / $cols) * $cell + 8
    $g.DrawImage($img, (New-Object System.Drawing.Rectangle $x, $y, ($s * $k), ($s * $k)), 0, 0, $s, $s, [System.Drawing.GraphicsUnit]::Pixel)
    $g.DrawString("$s px (x$k)", $font, $brush, $x, $y + 258)
    $img.Dispose()
    $i++
  }
  $g.Dispose()
  $sheet.Save($path, [System.Drawing.Imaging.ImageFormat]::Png)
  $sheet.Dispose()
}
Write-Sheet "$out\sheet-light.png" ([System.Drawing.Color]::FromArgb(255, 240, 240, 240)) ([System.Drawing.Color]::Black)
Write-Sheet "$out\sheet-dark.png" ([System.Drawing.Color]::FromArgb(255, 32, 32, 32)) ([System.Drawing.Color]::White)
Write-Host "check images: $png\reppuu-<size>.png, $out\sheet-light.png, $out\sheet-dark.png"
