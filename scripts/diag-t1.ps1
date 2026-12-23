# s-Aura T1 diagnostics v2 (read-only), CharSet=Unicode everywhere
Add-Type @"
using System;
using System.Text;
using System.Runtime.InteropServices;
public class D {
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern bool EnumWindows(EnumProc cb, IntPtr lp);
  public delegate bool EnumProc(IntPtr h, IntPtr lp);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetWindowTextW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern int GetClassNameW(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtrW(IntPtr h, int i);
  [DllImport("user32.dll")] public static extern bool IsWindowVisible(IntPtr h);
  [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
  [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(P p);
  [DllImport("user32.dll")] public static extern IntPtr GetAncestor(IntPtr h, uint f);
  [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out R r);
  [DllImport("user32.dll", CharSet=CharSet.Unicode)] public static extern IntPtr FindWindowExW(IntPtr p, IntPtr c, string cls, string win);
  [DllImport("user32.dll")] public static extern IntPtr GetShellWindow();
  [StructLayout(LayoutKind.Sequential)] public struct P { public int x; public int y; }
  [StructLayout(LayoutKind.Sequential)] public struct R { public int l; public int t; public int r; public int b; }
}
"@

$pid_ = (Get-Process s-aura -ErrorAction SilentlyContinue).Id
Write-Host "s-aura pid: $pid_"

function Info([IntPtr]$h) {
  $t = New-Object System.Text.StringBuilder 512
  $c = New-Object System.Text.StringBuilder 512
  [void][D]::GetWindowTextW($h, $t, 512)
  [void][D]::GetClassNameW($h, $c, 512)
  $ex = [D]::GetWindowLongPtrW($h, -20).ToInt64()
  $r = New-Object D+R
  [void][D]::GetWindowRect($h, [ref]$r)
  $pid2 = [uint32]0
  [void][D]::GetWindowThreadProcessId($h, [ref]$pid2)
  "hwnd=0x{0:X} pid={1} class='{2}' title='{3}' rect=({4},{5})-({6},{7}) ex=0x{8:X} [LAYERED={9} TRANSP={10} TOOL={11} NOACT={12}] vis={13}" -f `
    $h.ToInt64(), $pid2, $c.ToString(), $t.ToString(), $r.l, $r.t, $r.r, $r.b, $ex, `
    [bool]($ex -band 0x80000), [bool]($ex -band 0x20), [bool]($ex -band 0x80), [bool]($ex -band 0x8000000), [D]::IsWindowVisible($h)
}

Write-Host "=== 1) top-level windows of s-aura process ==="
$mine = New-Object System.Collections.ArrayList
$cb = { param($h, $lp)
  $p2 = [uint32]0
  [void][D]::GetWindowThreadProcessId($h, [ref]$p2)
  if ($p2 -eq $pid_) { [void]$mine.Add($h) }
  return $true
}
[void][D]::EnumWindows($cb, [IntPtr]::Zero)
$mine | ForEach-Object { Write-Host (Info $_) }

function HitTest([int]$x, [int]$y, [string]$tag) {
  [void][D]::SetCursorPos($x, $y)
  Start-Sleep -Milliseconds 400
  $p = New-Object D+P; $p.x = $x; $p.y = $y
  $hit = [D]::WindowFromPoint($p)
  $root = [D]::GetAncestor($hit, 2) # GA_ROOT
  Write-Host "--- $tag cursor=($x,$y)"
  Write-Host "  hit : $(Info $hit)"
  Write-Host "  root: $(Info $root)"
  foreach ($w in $mine) { Write-Host "  fence: $(Info $w)" }
}

HitTest 1600 900 "2) desktop empty area"
HitTest 150 150 "3) on panel"
HitTest 1600 900 "4) back to empty area"

Write-Host "=== 5) DefView / SysListView32 ==="
$progman = [D]::GetShellWindow()
Write-Host "Progman: $(Info $progman)"
$dv = [D]::FindWindowExW($progman, [IntPtr]::Zero, 'SHELLDLL_DefView', $null)
if ($dv -eq [IntPtr]::Zero) {
  Write-Host "DefView not under Progman; scanning all top-level..."
  $all = New-Object System.Collections.ArrayList
  $cb3 = { param($h, $lp) [void]$all.Add($h); return $true }
  [void][D]::EnumWindows($cb3, [IntPtr]::Zero)
  foreach ($w in $all) {
    $x = [D]::FindWindowExW($w, [IntPtr]::Zero, 'SHELLDLL_DefView', $null)
    if ($x -ne [IntPtr]::Zero) { $dv = $x; Write-Host "  found under: $(Info $w)"; break }
  }
}
if ($dv -ne [IntPtr]::Zero) {
  Write-Host "DefView: $(Info $dv)"
  $lv = [D]::FindWindowExW($dv, [IntPtr]::Zero, 'SysListView32', $null)
  if ($lv -ne [IntPtr]::Zero) { Write-Host "ListView: $(Info $lv)" }
  else { Write-Host "SysListView32 NOT FOUND under DefView" }
}
else { Write-Host "DefView NOT FOUND anywhere" }
