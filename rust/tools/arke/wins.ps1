# Lists the visible top-level windows of the Rust build: class, title, rectangle.
$S = Split-Path $PSScriptRoot -Parent   # the rig lives in tools\arke
Add-Type -Path (Join-Path $S 'arke\watch.cs') -ReferencedAssemblies System.Drawing
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Text;
public static class W2 {
  [StructLayout(LayoutKind.Sequential)] public struct RECT { public int L, T, R, B; }
  [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
  [DllImport("user32.dll", CharSet = CharSet.Unicode)] public static extern int GetClassName(IntPtr h, StringBuilder s, int n);
  [DllImport("user32.dll")] public static extern int GetWindowLong(IntPtr h, int i);
  public static string Info(IntPtr h) { RECT r; GetWindowRect(h, out r); var s = new StringBuilder(100); GetClassName(h, s, 100); return s + " " + r.L + "," + r.T + " " + (r.R - r.L) + "x" + (r.B - r.T) + " style " + GetWindowLong(h, -16).ToString("X") + " ex " + GetWindowLong(h, -20).ToString("X"); }
}
'@
$env:FLR_PROFILE = Join-Path $S 'arke\profile-rs'; $env:FLR_NOACTIVATE = '1'
$proc = Start-Process "G:\Claude Projects\File Explorer\rust\target\release\FileLabs.exe" -PassThru
Start-Sleep -Milliseconds 2500
foreach ($h in [Watch]::Windows($null, [uint32]$proc.Id)) { "$h '$([Watch]::Title($h))' $([W2]::Info($h))" }
$proc.Refresh(); "exited: $($proc.HasExited)"
$proc | Stop-Process -Force
Get-ChildItem $env:FLR_PROFILE | Select-Object Name, Length
