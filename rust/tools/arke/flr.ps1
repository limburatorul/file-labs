# The Rust build on the same tests as arke.ps1 runs for File Labs, without keys and without taking the focus.
#   -Mode shot    start on -Left / -Right, wait -Wait ms, save a picture as flr-<Name>.png, stop
#   -Mode start   cold start on the folder of 100,000 files, timed from outside until the window stops changing
#   -Mode bench   the in-app steps
param([string]$Mode, [int]$Runs = 4, [string]$Left = 'G:\fl-test\arke\f100k', [string]$Right = 'G:\fl-test\arke\small', [int]$Wait = 2500,
      [string]$Name = 'shot', [int]$Timeout = 0, [string]$Build = 'release', [string[]]$Extra = @(), [string]$Script = '')
$S = Split-Path $PSScriptRoot -Parent   # the rig lives in tools\arke
$Exe = "G:\Claude Projects\File Explorer\rust\target\$Build\FileLabs.exe"
$B = 'G:\fl-test\arke'
$Prof = Join-Path $S 'arke\profile-rs'
Add-Type -Path (Join-Path $S 'arke\watch.cs') -ReferencedAssemblies System.Drawing

function Fresh([string]$L, [string]$R) {
  Remove-Item $Prof -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $Prof | Out-Null
  (@("window=100,60,1400,900", "maximized=0", "tabs.Left=$L", "activetab.Left=0", "tabs.Right=$R", "theme=default") + $Extra) | Set-Content (Join-Path $Prof 'settings.txt') -Encoding utf8
}
function Window($proc, $sw) {
  $h = [IntPtr]::Zero
  while ($sw.ElapsedMilliseconds -lt 30000 -and $h -eq [IntPtr]::Zero) { foreach ($w in [Watch]::Windows('Window Class', [uint32]$proc.Id)) { $h = $w }; if ($h -eq [IntPtr]::Zero) { Start-Sleep -Milliseconds 5 } }
  $h
}

$env:FLR_PROFILE = $Prof; $env:FLR_NOACTIVATE = '1'; $env:FLR_BENCH = ''; $env:FLR_BENCH_DIR = $B; $env:FLR_TRACE = ''; $env:FLR_TEST = ''
switch ($Mode) {
  'shot' {
    Fresh $Left $Right
    $fg = [Watch]::GetForegroundWindow()
    $sw = [Diagnostics.Stopwatch]::StartNew()
    $proc = Start-Process $Exe -PassThru
    $h = Window $proc $sw
    Start-Sleep -Milliseconds $Wait
    $ms = [Watch]::Settle($h, $sw, 300, 4000, (Join-Path $S "arke\flr-$Name.png"))
    $proc.Refresh()
    "shot $Name`: window $h, took the focus: {0}, memory {1:N0} MB, cpu {2:N0} ms" -f ([Watch]::GetForegroundWindow() -ne $fg -and [Watch]::GetForegroundWindow() -eq $h), ($proc.WorkingSet64 / 1MB), $proc.TotalProcessorTime.TotalMilliseconds
    $proc | Stop-Process -Force
  }
  'start' {
    Fresh $Left $Right
    for ($r = 0; $r -lt $Runs; $r++) {
      $trace = Join-Path $S "arke\flr-trace-$r.txt"; Remove-Item $trace -ErrorAction SilentlyContinue; $env:FLR_TRACE = $trace
      $fg = [Watch]::GetForegroundWindow()
      $sw = [Diagnostics.Stopwatch]::StartNew()
      $proc = Start-Process $Exe -PassThru
      $h = Window $proc $sw
      $shown = $sw.Elapsed.TotalMilliseconds
      $ms = [Watch]::Settle($h, $sw, 2500, 90000, (Join-Path $S "arke\flr-start-$r.png"))
      "Rust start $r`: window at {0:N0} ms, stopped changing at {1:N0} ms, took the focus: {2}" -f $shown, $ms, ([Watch]::GetForegroundWindow() -ne $fg -and [Watch]::GetForegroundWindow() -eq $h)
      $proc.Refresh(); $c0 = $proc.TotalProcessorTime.TotalMilliseconds; $ws = $proc.WorkingSet64 / 1MB; $pm = $proc.PrivateMemorySize64 / 1MB; $th = $proc.Threads.Count; Start-Sleep -Milliseconds 3000; $proc.Refresh()
      "   memory {0:N0} MB working set, {1:N0} MB private, {2} threads, cpu to that point {3:N0} ms, cpu over 3 idle seconds {4:N0} ms" -f $ws, $pm, $th, $c0, ($proc.TotalProcessorTime.TotalMilliseconds - $c0)
      $proc | Stop-Process -Force; Start-Sleep -Milliseconds 1200
      (Get-Content $trace -ErrorAction SilentlyContinue) -join '  |  '
    }
  }
  'test' {
    # the app drives itself from a script of made-up keys and clicks; pictures and the log land in arke\out-<Name>
    Fresh $Left $Right
    $out = Join-Path $S "arke\out-$Name"; Remove-Item $out -Recurse -Force -ErrorAction SilentlyContinue
    $env:FLR_TEST = (Join-Path $S "arke\$Script"); $env:FLR_TEST_OUT = $out
    $fg = [Watch]::GetForegroundWindow()
    $proc = Start-Process $Exe -PassThru
    $stole = 0; $sw = [Diagnostics.Stopwatch]::StartNew()
    while (-not $proc.HasExited -and $sw.ElapsedMilliseconds -lt $(if ($Timeout) { $Timeout } else { 240000 })) { if ([Watch]::Windows('Window Class', [uint32]$proc.Id).Contains([Watch]::GetForegroundWindow())) { $stole++ }; Start-Sleep -Milliseconds 100 }
    if (-not $proc.HasExited) {
      $proc.Refresh(); "the test timed out; responding: $($proc.Responding), cpu $([int]$proc.TotalProcessorTime.TotalMilliseconds) ms, windows: $(@([Watch]::Windows('Window Class', [uint32]$proc.Id)).Count)"
      [void][Watch]::Settle(@([Watch]::Windows('Window Class', [uint32]$proc.Id))[0], [Diagnostics.Stopwatch]::StartNew(), 300, 2000, (Join-Path $out 'hung.png'))
      $proc | Stop-Process -Force }
    "exit code $($proc.ExitCode), times the app's window was in front: $stole"
    Get-Content (Join-Path $out 'log.txt')
  }
  'bench' {
    for ($r = 1; $r -le $Runs; $r++) {
      Fresh "$B\small" "$B\small"
      $log = Join-Path $S "arke\flr-log-$r.txt"; Remove-Item $log -ErrorAction SilentlyContinue
      $env:FLR_BENCH = $log
      $proc = Start-Process $Exe -PassThru
      if (-not $proc.WaitForExit(300000)) { $proc | Stop-Process -Force; "run $r timed out" }
      Get-Content $log
    }
  }
}
