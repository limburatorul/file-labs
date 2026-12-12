. "$PSScriptRoot\live.ps1"
try {
  Start-App 'live3.txt'
  if ([Live]::FrontPid() -ne $Proc.Id) { throw 'the app did not come to the front' }
  $L = Where-Rows 'L'; $R = Where-Rows 'R'
  $rc = @([int](($R.min[0] + $R.max[0]) / 2), [int](($R.min[1] + $R.max[1]) / 2))
  Click $L.rows[1][0] $L.rows[1][1]
  Drag $L.rows[1][0] $L.rows[1][1] $rc[0] $rc[1] -Hold 0x11; Go 'a' 2500; Go 'b' 300
} catch { "ERROR: $_" } finally { Stop-App }
