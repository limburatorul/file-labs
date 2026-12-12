. "$PSScriptRoot\live.ps1"
function Pid-Windows { foreach ($c in '#32768', '#32770') { foreach ($w in [Watch]::Windows($c, [uint32]$Proc.Id)) { "$c '$([Watch]::Title($w))'" } } }
try {
  Start-App 'live2.txt' -Extra 'nativemenu=1'
  if ([Live]::FrontPid() -ne $Proc.Id) { throw 'the app did not come to the front' }
  $L = Where-Rows 'L'; $R = Where-Rows 'R'
  $rc = @([int](($R.min[0] + $R.max[0]) / 2), [int](($R.min[1] + $R.max[1]) / 2))
  Click $L.rows[1][0] $L.rows[1][1]
  Drag $L.rows[1][0] $L.rows[1][1] $rc[0] $rc[1] -Hold 0x11; Go 'a' 2500
  # Windows' own menu on a right click (the setting is on)
  $L = Where-Rows 'L'; Click $L.rows[2][0] $L.rows[2][1] -Right; Start-Sleep -Milliseconds 1500
  "menu windows: $((Pid-Windows) -join '; ')"
  Keys 0x1B; Start-Sleep -Milliseconds 400; Go 'b' 800
  # Properties
  Click $L.rows[2][0] $L.rows[2][1]; Keys 0x12, 0x0D; Start-Sleep -Milliseconds 2500
  "after Alt+Enter: $((Pid-Windows) -join '; ')"
  foreach ($w in [Watch]::Windows('#32770', [uint32]$Proc.Id)) { [void][Watch]::PostMessage($w, 0x10, [IntPtr]::Zero, [IntPtr]::Zero) }
  Start-Sleep -Milliseconds 800; "after closing: $((Pid-Windows) -join '; ') | in front: $([Live]::FrontPid() -eq $Proc.Id)"
  if ([Live]::FrontPid() -ne $Proc.Id) { [void][Watch]::SetForegroundWindow($Hwnd); Start-Sleep -Milliseconds 400 }
  Go 'c' 800
  $w = $L.win
  Click ($w[0] + 76) ($w[1] + 371); Go 'd' 2500; Keys 0x1B          # Recycle Bin in the sidebar
  Click ($w[0] + 1222) ($w[1] + 26); Go 'e' 1200; Keys 0x1B         # History
  Drag ($L.winmax[0] - 2) ($L.winmax[1] - 2) ($L.winmax[0] - 122) ($L.winmax[1] - 82); Go 'f' 1200   # the window's corner
  $L = Where-Rows 'L'; $R0 = $L.max[0] + 4
  Drag $R0 ($w[1] + 400) ($R0 - 150) ($w[1] + 400); Go 'g' 1200     # the bar between the panes
  $L = Where-Rows 'L'
  Click ($L.winmax[0] - 86) ($w[1] + 26); Go 'h' 1500               # maximize
  $L = Where-Rows 'L'
  Click ($L.winmax[0] - 86) ($L.win[1] + 26); Go 'i' 1500           # restore
  Go 'j' 500
} catch { "ERROR: $_" } finally { Stop-App }
