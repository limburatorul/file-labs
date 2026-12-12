. "$PSScriptRoot\live.ps1"
try {
  Start-App 'live1.txt'
  if ([Live]::FrontPid() -ne $Proc.Id) { [Live]::Move(160, 86); Start-Sleep -Milliseconds 80; [Live]::Down(160, 86, $false); [Live]::Up(160, 86, $false); Start-Sleep -Milliseconds 400; "clicked the title: in front $([Live]::FrontPid() -eq $Proc.Id)" }
  $L = Where-Rows 'L'; $R = Where-Rows 'R'
  "window $($L.win -join ',') to $($L.winmax -join ','); left row 1 at $($L.rows[1] -join ',')"
  $rc = @([int](($R.min[0] + $R.max[0]) / 2), [int](($R.min[1] + $R.max[1]) / 2))
  # copy alpha.txt, paste on the right
  Click $L.rows[1][0] $L.rows[1][1]; Keys 0x11, 0x43; Clip-Now
  Click $rc[0] $rc[1]; Keys 0x11, 0x56; Go 'a' 2000
  # cut beta.txt, paste on the right
  $L = Where-Rows 'L'; Click $L.rows[2][0] $L.rows[2][1]; Keys 0x11, 0x58; Clip-Now
  Click $rc[0] $rc[1]; Keys 0x11, 0x56; Go 'b' 2000
  # drag delta.cs to the right pane: same drive, so it moves
  $L = Where-Rows 'L'; Drag $L.rows[3][0] $L.rows[3][1] $rc[0] $rc[1]; Go 'c' 2500
  # drag with Ctrl: copies
  $L = Where-Rows 'L'; Drag $L.rows[3][0] $L.rows[3][1] $rc[0] $rc[1] -Hold 0x11; Go 'd' 2500
  Go 'e' 500
} catch { "ERROR: $_" } finally { Stop-App }
