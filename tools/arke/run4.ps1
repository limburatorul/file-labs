# Window buttons in every theme, with real clicks: maximize, restore, minimize, close (98, XP, Windows 11) and Leopard's lights.
. "$PSScriptRoot\live.ps1"
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class WinState {
    [DllImport("user32.dll")] public static extern bool IsZoomed(IntPtr h);
    [DllImport("user32.dll")] public static extern bool IsIconic(IntPtr h);
    [DllImport("user32.dll")] public static extern bool ShowWindow(IntPtr h, int cmd);
}
'@
# the centre of window button k (0 minimize, 1 maximize, 2 close) on the right pane's tab row, from File Labs' sizes
function Button([string]$kind, [int]$k) {
  $R = Where-Rows 'R'; $s = $R.ppp
  $cells = @{ '98' = @(23, 23, 25); 'xp' = @(27, 27, 27); '' = @(44, 44, 44) }[$kind]
  $steps = @{ '98' = @(25, 25, 27); 'xp' = @(29, 29, 29); '' = @(46, 46, 46) }[$kind]
  $x = $R.max[0] / $s - 8 - (($steps | Measure-Object -Sum).Sum) # the buttons end 8 px inside the pane
  for ($i = 0; $i -lt $k; $i++) { $x += $steps[$i] }
  $x += $cells[$k] / 2
  @([int]($x * $s), [int]($R.min[1] + 20 * $s))
}
function Light([int]$k) { $L = Where-Rows 'L'; $s = $L.ppp; @([int]($L.win[0] + (18 + 20 * $k) * $s), [int]($L.win[1] + 25 * $s)) }
foreach ($theme in $(if ($args.Count) { $args } else { 'win98', 'xp', 'default', 'leopard' })) {
  try {
    Start-App 'live4.txt' -Extra @("theme=$theme"); Front
    $kind = @{ win98 = '98'; xp = 'xp'; default = ''; leopard = 'lights' }[$theme]
    $at = { param($k) if ($kind -eq 'lights') { Light @(1, 2, 0)[$k] } else { Button $kind $k } } # lights from the left: close, minimize, maximize
    $step = 'maximize'; $p = & $at 1; Click $p[0] $p[1]; Start-Sleep -Milliseconds 800; $z = [WinState]::IsZoomed($Hwnd); Go 'a' 700 | Out-Null
    $step = 'restore'; $p = & $at 1; Click $p[0] $p[1]; Start-Sleep -Milliseconds 800; $r = -not [WinState]::IsZoomed($Hwnd); Go 'b' 700 | Out-Null
    $step = 'minimize'; $p = & $at 0; Click $p[0] $p[1]; Start-Sleep -Milliseconds 800; $m = [WinState]::IsIconic($Hwnd)
    [WinState]::ShowWindow($Hwnd, 9) | Out-Null; Start-Sleep -Milliseconds 700; Front; Go 'c' 700 | Out-Null
    $step = 'close'; $p = & $at 2; Click $p[0] $p[1]; $closed = $Proc.WaitForExit(4000)
    "{0}: maximize {1}, restore {2}, minimize {3}, close {4}" -f $theme, $z, $r, $m, $closed
  } catch { "$theme ERROR at $step (point $($p -join ',')): $_" } finally { Stop-App | Out-Null }
}
