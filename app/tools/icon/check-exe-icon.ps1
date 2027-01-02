param([string]$Exe)
# Reads the icon resources of reppuu.exe WITHOUT running it (LoadLibraryEx as a data file) and lists them.
$ErrorActionPreference = 'Stop'
$app = (Resolve-Path "$PSScriptRoot\..\..").Path
if (-not $Exe) { $Exe = "$app\target\release\reppuu.exe" }
Add-Type @"
using System;
using System.Runtime.InteropServices;
public static class R {
  [DllImport("kernel32.dll", CharSet=CharSet.Unicode, SetLastError=true)] public static extern IntPtr LoadLibraryExW(string f, IntPtr h, uint flags);
  [DllImport("kernel32.dll")] public static extern bool FreeLibrary(IntPtr m);
  [DllImport("kernel32.dll", SetLastError=true)] public static extern IntPtr FindResourceW(IntPtr m, IntPtr name, IntPtr type);
  [DllImport("kernel32.dll")] public static extern IntPtr LoadResource(IntPtr m, IntPtr r);
  [DllImport("kernel32.dll")] public static extern IntPtr LockResource(IntPtr r);
  [DllImport("kernel32.dll")] public static extern uint SizeofResource(IntPtr m, IntPtr r);
}
"@
$m = [R]::LoadLibraryExW($Exe, [IntPtr]::Zero, 0x2)   # LOAD_LIBRARY_AS_DATAFILE: nothing of the exe is executed
if ($m -eq [IntPtr]::Zero) { throw "cannot load $Exe as a data file" }
try {
  $RT_ICON = [IntPtr]3; $RT_GROUP_ICON = [IntPtr]14
  $g = [R]::FindResourceW($m, [IntPtr]1, $RT_GROUP_ICON)
  if ($g -eq [IntPtr]::Zero) { throw "RT_GROUP_ICON 1 not found" }
  $len = [R]::SizeofResource($m, $g)
  $buf = New-Object byte[] $len
  [Runtime.InteropServices.Marshal]::Copy([R]::LockResource([R]::LoadResource($m, $g)), $buf, 0, $len)
  $count = [BitConverter]::ToUInt16($buf, 4)
  "RT_GROUP_ICON 1: $len bytes, $count entries"
  for ($i = 0; $i -lt $count; $i++) {
    $o = 6 + 14 * $i
    $w = if ($buf[$o] -eq 0) { 256 } else { $buf[$o] }
    $id = [BitConverter]::ToUInt16($buf, $o + 12)
    $r = [R]::FindResourceW($m, [IntPtr]$id, $RT_ICON)
    $sz = if ($r -eq [IntPtr]::Zero) { "MISSING" } else { [R]::SizeofResource($m, $r) }
    "  RT_ICON {0}: {1}x{1}, {2} bytes in the group, {3} bytes in the exe" -f $id, $w, [BitConverter]::ToUInt32($buf, $o + 8), $sz
  }
} finally { [void][R]::FreeLibrary($m) }
