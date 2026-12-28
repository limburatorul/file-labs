# Real keys and mouse on the Rust build, on the primary monitor only. Every key or click first checks that the window in
# front belongs to the app; if not, the run stops. The clipboard's text or file list is kept and put back, the mouse too.
# Dot-source it:  . .\live.ps1 ; Start-App 'script.txt' ; ... ; Stop-App
$S = Split-Path $PSScriptRoot -Parent
$Exe = 'G:\Claude Projects\File Explorer\rust\target\release\FileLabs.exe'
$Prof = Join-Path $S 'arke\profile-live'
$Out = Join-Path $S 'arke\out-live'
Add-Type -Path (Join-Path $S 'arke\watch.cs') -ReferencedAssemblies System.Drawing
Add-Type -AssemblyName System.Windows.Forms
Add-Type @'
using System; using System.Runtime.InteropServices; using System.Threading;
public static class Live {
    [StructLayout(LayoutKind.Sequential)] struct INPUT { public uint type; public long a; public long b; public long c; public long d; }
    [StructLayout(LayoutKind.Sequential)] struct MI { public int dx, dy; public uint data, flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Sequential)] struct KI { public ushort vk, scan; public uint flags, time; public IntPtr extra; }
    [StructLayout(LayoutKind.Explicit, Size = 40)] struct IN { [FieldOffset(0)] public uint type; [FieldOffset(8)] public MI mi; [FieldOffset(8)] public KI ki; }
    [DllImport("user32.dll")] static extern uint SendInput(uint n, IN[] i, int size);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] public static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);
    [DllImport("user32.dll")] static extern int GetSystemMetrics(int i);
    [DllImport("user32.dll")] public static extern bool GetCursorPos(out long p);
    public static uint FrontPid() { uint pid; GetWindowThreadProcessId(GetForegroundWindow(), out pid); return pid; }
    static void Mouse(uint flags, int x, int y) {
        var i = new IN[1]; i[0].type = 0;
        i[0].mi.dx = (int)Math.Round(x * 65535.0 / (GetSystemMetrics(0) - 1)); i[0].mi.dy = (int)Math.Round(y * 65535.0 / (GetSystemMetrics(1) - 1));
        i[0].mi.flags = flags | 0x8000; // absolute, on the primary monitor
        SendInput(1, i, 40);
    }
    public static void Move(int x, int y) { Mouse(0x0001, x, y); }
    public static void Down(int x, int y, bool right) { Mouse(0x0001 | (right ? 0x0008u : 0x0002u), x, y); }
    public static void Up(int x, int y, bool right) { Mouse(0x0001 | (right ? 0x0010u : 0x0004u), x, y); }
    [StructLayout(LayoutKind.Sequential)] public struct RECT { public int l, t, r, b; }
    [DllImport("user32.dll")] public static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] static extern IntPtr WindowFromPoint(long pt);
    [DllImport("user32.dll")] static extern IntPtr GetAncestor(IntPtr h, uint flags);
    public static IntPtr RootAt(int x, int y) { return GetAncestor(WindowFromPoint(((long)y << 32) | (uint)x), 2); }
    public static void Key(ushort vk, bool up) { var i = new IN[1]; i[0].type = 1; i[0].ki.vk = vk; i[0].ki.flags = up ? 2u : 0u; SendInput(1, i, 40); }
}
'@

# Brings the app's window to the front with a real click on its own top strip, only if that point is the app's window.
function Front {
  if ([Live]::FrontPid() -eq $script:Proc.Id) { return }
  $r = New-Object 'Live+RECT'; [void][Live]::GetWindowRect($script:Hwnd, [ref]$r)
  $x = $r.l + 150; $y = $r.t + 24; OnPrimary $x $y
  if ([Live]::RootAt($x, $y) -ne $script:Hwnd) { throw "stopped: $x,$y is not on the app's window, nothing clicked" }
  [Live]::Move($x, $y); Start-Sleep -Milliseconds 80; [Live]::Down($x, $y, $false); Start-Sleep -Milliseconds 40; [Live]::Up($x, $y, $false)
  for ($i = 0; $i -lt 30 -and [Live]::FrontPid() -ne $script:Proc.Id; $i++) { Start-Sleep -Milliseconds 100 }
}
function Guard { if ([Live]::FrontPid() -ne $script:Proc.Id) { throw "stopped: the window in front is not the app's (pid $([Live]::FrontPid()) $((Get-Process -Id ([Live]::FrontPid()) -EA SilentlyContinue).ProcessName))" } }
function OnPrimary([int]$x, [int]$y) { if ($x -lt 0 -or $y -lt 0 -or $x -ge 3840 -or $y -ge 2160) { throw "stopped: $x,$y is not on the primary monitor" } }
function Mine([int]$x, [int]$y) { if ([Live]::RootAt($x, $y) -ne $script:Hwnd) { throw "stopped: $x,$y is covered by another window, nothing clicked" } }
function Click([int]$x, [int]$y, [switch]$Right, [switch]$Double) {
  OnPrimary $x $y; Guard; Mine $x $y
  [Live]::Move($x, $y); Start-Sleep -Milliseconds 60
  $n = 1; if ($Double) { $n = 2 }
  for ($i = 0; $i -lt $n; $i++) { [Live]::Down($x, $y, $Right); Start-Sleep -Milliseconds 40; [Live]::Up($x, $y, $Right); Start-Sleep -Milliseconds 70 }
}
function Drag([int]$x1, [int]$y1, [int]$x2, [int]$y2, [int[]]$Hold = @()) {
  OnPrimary $x1 $y1; OnPrimary $x2 $y2; Guard; Mine $x1 $y1; Mine $x2 $y2
  try {
    [Live]::Move($x1, $y1); Start-Sleep -Milliseconds 80; [Live]::Down($x1, $y1, $false); Start-Sleep -Milliseconds 120
    for ($i = 1; $i -le 20; $i++) {
      if ($i -eq 8) { foreach ($k in $Hold) { [Live]::Key($k, $false) } } # the modifier goes down once the drag is under way, as a hand does it
      [Live]::Move([int]($x1 + ($x2 - $x1) * $i / 20), [int]($y1 + ($y2 - $y1) * $i / 20)); Start-Sleep -Milliseconds 25
    }
    Start-Sleep -Milliseconds 250; [Live]::Up($x2, $y2, $false)
    Start-Sleep -Milliseconds 200
  } finally { foreach ($k in $Hold) { [Live]::Key($k, $true) } }
  Start-Sleep -Milliseconds 150
}
# Keys by virtual-key code, the first ones held while the last is pressed: Keys 0x11,0x43 is Ctrl+C
function Keys([int[]]$vk) {
  Guard
  for ($i = 0; $i -lt $vk.Count; $i++) { [Live]::Key($vk[$i], $false); Start-Sleep -Milliseconds 25 }
  for ($i = $vk.Count - 1; $i -ge 0; $i--) { [Live]::Key($vk[$i], $true); Start-Sleep -Milliseconds 25 }
  Start-Sleep -Milliseconds 120
}
# Lets the app's script go past `hold <name>` and returns the lines it logged up to the next hold.
function Go([string]$name, [int]$Wait = 1500) {
  $before = @(Get-Content (Join-Path $Out 'log.txt') -ErrorAction SilentlyContinue).Count
  New-Item -ItemType File (Join-Path $Out "go-$name") -Force | Out-Null
  Start-Sleep -Milliseconds $Wait
  @(Get-Content (Join-Path $Out 'log.txt')) | Select-Object -Skip $before
}
function Where-Rows([string]$side) {
  $line = @(Get-Content (Join-Path $Out 'log.txt')) | Where-Object { $_ -like "where $side *" } | Select-Object -Last 1
  $m = [regex]::Match($line, 'rows (.*?) \| pane (\S+) (\S+) \| col3 (\S+) \| win (\S+) (\S+)(?: \| ppp (\S+))?')
  $pt = { param($t) $a = $t -split ','; ,@([int]$a[0], [int]$a[1]) }
  @{ rows = @($m.Groups[1].Value -split ' ' | ForEach-Object { & $pt $_ }); min = & $pt $m.Groups[2].Value; max = & $pt $m.Groups[3].Value; col3 = & $pt $m.Groups[4].Value; win = & $pt $m.Groups[5].Value; winmax = & $pt $m.Groups[6].Value; ppp = $(if ($m.Groups[7].Success) { [double]$m.Groups[7].Value } else { 1.0 }) }
}
function Start-App([string]$script, [string]$Left = 'G:\fl-test\rs\a', [string]$Right = 'G:\fl-test\rs\b', [string[]]$Extra = @()) {
  Remove-Item $Prof, $Out -Recurse -Force -ErrorAction SilentlyContinue; New-Item -ItemType Directory $Prof | Out-Null
  (@("window=100,60,1400,900", "maximized=0", "tabs.Left=$Left", "activetab.Left=0", "tabs.Right=$Right", "theme=default") + $Extra) | Set-Content (Join-Path $Prof 'settings.txt') -Encoding utf8
  $env:FLR_PROFILE = $Prof; $env:FLR_NOACTIVATE = ''; $env:FLR_BENCH = ''; $env:FLR_TRACE = ''; $env:FLR_TEST_REAL = '1'
  $env:FLR_TEST = (Join-Path $S "arke\$script"); $env:FLR_TEST_OUT = $Out
  $script:Mouse = [Windows.Forms.Cursor]::Position
  $script:ClipText = $null; $script:ClipFiles = $null
  if ([Windows.Forms.Clipboard]::ContainsFileDropList()) { $script:ClipFiles = [Windows.Forms.Clipboard]::GetFileDropList() }
  elseif ([Windows.Forms.Clipboard]::ContainsText()) { $script:ClipText = [Windows.Forms.Clipboard]::GetText() }
  $script:Front = [Live]::GetForegroundWindow()
  $script:Proc = Start-Process $Exe -PassThru
  $h = [IntPtr]::Zero; $sw = [Diagnostics.Stopwatch]::StartNew()
  while ($sw.ElapsedMilliseconds -lt 15000 -and $h -eq [IntPtr]::Zero) { foreach ($w in [Watch]::Windows('Window Class', [uint32]$Proc.Id)) { $h = $w }; Start-Sleep -Milliseconds 50 }
  $script:Hwnd = $h; Start-Sleep -Milliseconds 1500
  "started pid $($Proc.Id), in front: $([Live]::FrontPid() -eq $Proc.Id)"
}
function Stop-App {
  if (-not $Proc.HasExited) { $Proc | Stop-Process -Force }
  if ($ClipFiles) { [Windows.Forms.Clipboard]::SetFileDropList($ClipFiles) } elseif ($ClipText) { [Windows.Forms.Clipboard]::SetText($ClipText) } else { [Windows.Forms.Clipboard]::Clear() }
  [Windows.Forms.Cursor]::Position = $Mouse
  "stopped; clipboard and mouse put back"
}
function Clip-Now { if ([Windows.Forms.Clipboard]::ContainsFileDropList()) { 'clipboard files: ' + (([Windows.Forms.Clipboard]::GetFileDropList() | ForEach-Object { $_ }) -join ', ') + '; effect ' + ([Windows.Forms.Clipboard]::GetData('Preferred DropEffect') | ForEach-Object { $_.ReadByte() }) } else { 'clipboard: no files' } }
