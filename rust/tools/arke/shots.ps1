# Real screen pictures of File Labs (WPF) and the Rust build in each theme: the window comes to the front for 3 s
# (acrylic is drawn only on an active window), is pictured from the screen (so the backdrop shows), then stopped.  shots.ps1 -Apps wpf,rust -Themes default,xp
param([string[]]$Apps = @('wpf', 'rust'), [string[]]$Themes = @('default', 'win98', 'xp', 'leopard', 'macos27', 'amber', 'phosphor'), [string]$Build = 'release')
$S = 'C:\Users\tucub\AppData\Local\Temp\claude\87a9726ac351e8b6\da54847a-49fe-42b4-9660-05700f2db299\scratchpad'
Add-Type -Path (Join-Path $S 'arke\watch.cs') -ReferencedAssemblies System.Drawing
Add-Type -AssemblyName System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Top {
    [DllImport("user32.dll")] public static extern bool SetWindowPos(IntPtr h, IntPtr after, int x, int y, int w, int hh, uint flags);
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out RECT r, int size);
    [DllImport("user32.dll")] public static extern bool SetCursorPos(int x, int y);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out long p);
    [DllImport("user32.dll")] public static extern void mouse_event(uint f, int x, int y, uint d, IntPtr e);
    [DllImport("user32.dll")] public static extern IntPtr WindowFromPoint(long p);
}
'@
$Apps = $Apps -split ","; $Themes = $Themes -split ","
$out = Join-Path $S 'arke\themes'; New-Item -ItemType Directory $out -Force | Out-Null
foreach ($app in $Apps) { foreach ($t in $Themes) {
  $prof = Join-Path $S "arke\profile-shot"; Remove-Item $prof -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $prof | Out-Null
  "window=100,60,1400,900", "maximized=0", "lastseen=1.0.81", "tabs.Left=G:\fl-test\rs\a", "activetab.Left=0", "tabs.Right=G:\fl-test\rs\b", "theme=$t" | Set-Content (Join-Path $prof 'settings.txt') -Encoding utf8
  if ($app -eq 'wpf') { $exe = Join-Path $S 'bench\app-ui\FileLabs.exe'; $cls = $null; $env:FILELABS_PROFILE = $prof; $env:FL_NOUPDATE = '1'; $env:FL_BENCH = '' }
  else { $exe = "G:\Claude Projects\File Explorer\rust\target\$Build\FileLabs.exe"; $cls = 'Window Class'; $env:FLR_PROFILE = $prof; $env:FLR_NOACTIVATE = ''; $env:FLR_TEST = ''; $env:FLR_BENCH = '' }
  $fg = [Watch]::GetForegroundWindow()
  $proc = Start-Process $exe -PassThru
  $h = [IntPtr]::Zero; $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt 20000 -and $h -eq [IntPtr]::Zero) { foreach ($w in [Watch]::Windows($cls, [uint32]$proc.Id)) { if ([Watch]::Title($w) -like 'File Labs*') { $h = $w } }; Start-Sleep -Milliseconds 50 }
  [void][Top]::SetWindowPos($h, [IntPtr](-1), 0, 0, 0, 0, 0x13)   # topmost; no move, no size, no activation
  Start-Sleep -Milliseconds 1500
  # acrylic shows only on the active window: one real click on the app's own title (primary monitor, checked first)
  $x = 100 + 150; $y = 60 + 24; [long]$pt = 0; [void][Top]::GetCursorPos([ref]$pt)
  if ([Watch]::GetForegroundWindow() -ne $h) {
    [void][Top]::SetCursorPos($x, $y); Start-Sleep -Milliseconds 60
    $under = [Top]::WindowFromPoint(([long]$y -shl 32) -bor $x)
    if ($under -eq $h) { [Top]::mouse_event(2, 0, 0, 0, [IntPtr]::Zero); [Top]::mouse_event(4, 0, 0, 0, [IntPtr]::Zero) } else { "  not clicked: another window is under $x,$y" }
    [void][Top]::SetCursorPos([int]($pt % 4294967296), [int]($pt -shr 32))
  }
  Start-Sleep -Milliseconds 1500
  $active = [Watch]::GetForegroundWindow() -eq $h
  $r = New-Object Top+RECT; [void][Top]::DwmGetWindowAttribute($h, 9, [ref]$r, 16)
  $bmp = New-Object Drawing.Bitmap ($r.R - $r.L), ($r.B - $r.T)
  $g = [Drawing.Graphics]::FromImage($bmp); $g.CopyFromScreen($r.L, $r.T, 0, 0, $bmp.Size); $g.Dispose()
  $bmp.Save((Join-Path $out "$app-$t.png")); $bmp.Dispose()
  "$app $t`: $($r.L),$($r.T) $($r.R - $r.L)x$($r.B - $r.T), active when pictured: $active"
  $proc | Stop-Process -Force; Start-Sleep -Milliseconds 300
  [void][Watch]::SetForegroundWindow($fg); Start-Sleep -Milliseconds 400   # the window that was in front before, back in front
} }
Remove-Item (Join-Path $S 'arke\profile-shot') -Recurse -Force -ErrorAction SilentlyContinue
