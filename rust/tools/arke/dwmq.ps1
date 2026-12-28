param([string]$Which = 'rust')
$S = Split-Path $PSScriptRoot -Parent
Add-Type -Path (Join-Path $S 'arke\watch.cs') -ReferencedAssemblies System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices;
public static class Q {
    [DllImport("dwmapi.dll")] public static extern int DwmGetWindowAttribute(IntPtr h, int a, out int v, int size);
    [DllImport("user32.dll")] public static extern IntPtr GetWindowLongPtr(IntPtr h, int i);
}
'@
$prof = Join-Path $S 'arke\profile-shot'; Remove-Item $prof -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $prof | Out-Null
"window=100,60,1400,900", "lastseen=1.0.81", "tabs.Left=G:\fl-test\rs\a", "tabs.Right=G:\fl-test\rs\b", "theme=default" | Set-Content (Join-Path $prof 'settings.txt') -Encoding utf8
if ($Which -eq 'wpf') { $exe = Join-Path $S 'bench\app-ui\FileLabs.exe'; $cls = $null; $env:FILELABS_PROFILE = $prof; $env:FL_NOUPDATE = '1' } else { $exe = 'G:\Claude Projects\File Explorer\rust\target\release\FileLabs.exe'; $cls = 'Window Class'; $env:FLR_PROFILE = $prof; $env:FLR_NOACTIVATE = '1' }
$p = Start-Process $exe -PassThru; Start-Sleep -Milliseconds 2500
foreach ($w in [Watch]::Windows($cls, [uint32]$p.Id)) { if ([Watch]::Title($w) -like 'File Labs*') {
  $v = 0; $r = [Q]::DwmGetWindowAttribute($w, 38, [ref]$v, 4)
  "{0}: backdrop attr={1} (hr {2}), exstyle=0x{3:X}, style=0x{4:X}" -f $Which, $v, $r, [int64][Q]::GetWindowLongPtr($w, -20), [int64][Q]::GetWindowLongPtr($w, -16) } }
$p | Stop-Process -Force; Remove-Item $prof -Recurse -Force
