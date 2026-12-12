# The sidebar with real clicks: the Folders tree (open a branch, go to a drive, a new tab, Windows' menu), moving a section by
# dragging its header, hiding one from Settings; pictures in out-live at each step.
. "$PSScriptRoot\live.ps1"
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Mid {
    [StructLayout(LayoutKind.Sequential)] struct MI { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Explicit, Size = 40)] struct IN { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MI mi; }
    [DllImport("user32.dll")] static extern uint SendInput(uint n, IN[] i, int size);
    public static void Click() { var i = new IN[2]; i[0].mi.flags = 0x20; i[1].mi.flags = 0x40; SendInput(2, i, 40); }
}
'@
# a point in the sidebar, in its own logical pixels from the window's corner
function Side([double]$x, [double]$y) { $L = Where-Rows 'L'; @([int]($L.win[0] + $x * $L.ppp), [int]($L.win[1] + $y * $L.ppp)) }
try {
  # Folders first, then the rest: the tree's rows sit at the top of the sidebar
  Start-App 'live5.txt' -Extra @('sidebarorder=tree,favorites,quick,drives'); Front
  # measured on a picture of this layout: the Folders header at y 63, C: at 88, a row every 25
  $row = { param($n) 88 + 25 * $n }
  $p = Side 22 (& $row 0); Click $p[0] $p[1]; Start-Sleep -Milliseconds 1200; Go 'a' 800      # the arrow of C: opens it
  $p = Side 70 (& $row 0); Click $p[0] $p[1]; Start-Sleep -Milliseconds 1200; Go 'b' 800      # C: itself: the left pane goes there
  $p = Side 70 (& $row 1); OnPrimary $p[0] $p[1]; Guard; Mine $p[0] $p[1]; [Live]::Move($p[0], $p[1]); Start-Sleep -Milliseconds 80
  [Mid]::Click(); Start-Sleep -Milliseconds 800; Go 'c' 800                                    # a middle click on the next drive: a new tab
  $p = Side 70 (& $row 0); Click $p[0] $p[1] -Right; Start-Sleep -Milliseconds 1500
  "menu: front window is the app's: $([Live]::FrontPid() -eq $Proc.Id)"; Keys 0x1B; Start-Sleep -Milliseconds 500; Go 'd' 800
  # close C: again, then drag the Folders header down to the bottom of the sidebar: it leaves the top
  $p = Side 22 (& $row 0); Click $p[0] $p[1]; Start-Sleep -Milliseconds 500
  $from = Side 100 63; $to = Side 120 780; Drag $from[0] $from[1] $to[0] $to[1]; Start-Sleep -Milliseconds 800; Go 'e' 1000
  Go 'f' 1500
  $order = (Get-Content (Join-Path $Prof 'settings.txt') | Where-Object { $_ -like 'sidebarorder=*' }); "saved: $order"
} catch { "ERROR: $_" } finally { Stop-App }
