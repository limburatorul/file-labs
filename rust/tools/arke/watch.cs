// Timing from outside a program, without keys and without taking the focus: when did a window stop changing
// (pictures taken with PrintWindow), open a folder in Explorer without activating it, delete through the shell.
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

public static class Watch
{
    [StructLayout(LayoutKind.Sequential)] struct RECT { public int L, T, R, B; }
    delegate bool EnumProc(IntPtr h, IntPtr p);
    [DllImport("user32.dll")] static extern bool PrintWindow(IntPtr h, IntPtr dc, uint flags);
    [DllImport("user32.dll")] static extern bool GetWindowRect(IntPtr h, out RECT r);
    [DllImport("user32.dll")] public static extern IntPtr GetForegroundWindow();
    [DllImport("user32.dll")] static extern bool IsWindowVisible(IntPtr h);
    [DllImport("user32.dll")] static extern bool EnumWindows(EnumProc f, IntPtr p);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetWindowText(IntPtr h, StringBuilder s, int n);
    [DllImport("user32.dll")] public static extern bool PostMessage(IntPtr h, uint m, IntPtr w, IntPtr l);
    [DllImport("user32.dll")] public static extern bool SetForegroundWindow(IntPtr h);
    [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr h, out uint pid);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct SEI
    {
        public int cbSize; public uint fMask; public IntPtr hwnd; public string lpVerb, lpFile, lpParameters, lpDirectory; public int nShow;
        public IntPtr hInstApp, lpIDList; public string lpClass; public IntPtr hkeyClass; public uint dwHotKey; public IntPtr hIcon, hProcess;
    }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode, SetLastError = true)] static extern bool ShellExecuteEx(ref SEI i);

    [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
    struct SHFILEOPSTRUCT { public IntPtr hwnd; public uint wFunc; public string pFrom, pTo; public ushort fFlags; public bool fAnyOperationsAborted; public IntPtr hNameMappings; public string lpszProgressTitle; }
    [DllImport("shell32.dll", CharSet = CharSet.Unicode)] static extern int SHFileOperation(ref SHFILEOPSTRUCT op);

    public static string Title(IntPtr h) { var s = new StringBuilder(300); GetWindowText(h, s, 300); return s.ToString(); }

    /// Visible top-level windows of a class (null: any) and a process (0: any).
    public static List<IntPtr> Windows(string cls, uint pid)
    {
        var found = new List<IntPtr>();
        EnumWindows(delegate(IntPtr h, IntPtr p)
        {
            if (!IsWindowVisible(h)) return true;
            uint owner; GetWindowThreadProcessId(h, out owner);
            if (pid != 0 && owner != pid) return true;
            var s = new StringBuilder(100); GetClassName(h, s, 100);
            if (string.IsNullOrEmpty(cls) || s.ToString() == cls) found.Add(h);
            return true;
        }, IntPtr.Zero);
        return found;
    }

    /// Opens a folder in Explorer, asking for the window to be shown without being activated (SW_SHOWNOACTIVATE).
    public static bool OpenFolder(string path)
    {
        var i = new SEI(); i.cbSize = Marshal.SizeOf(typeof(SEI)); i.lpVerb = "open"; i.lpFile = path; i.nShow = 4;
        return ShellExecuteEx(ref i);
    }

    /// Deletes through the shell without any window: to the Recycle Bin (as far as the drive's setting allows) or for good.
    public static int ShellDelete(string path, bool recycle)
    {
        var op = new SHFILEOPSTRUCT(); op.wFunc = 3; op.pFrom = path + "\0";
        op.fFlags = (ushort)(0x4 | 0x10 | 0x400 | (recycle ? 0x40 : 0)); // SILENT, NOCONFIRMATION, NOERRORUI, ALLOWUNDO
        return SHFileOperation(ref op);
    }

    static byte[] buf = new byte[0];
    static ulong Shot(IntPtr h, string png)
    {
        RECT r; if (!GetWindowRect(h, out r)) return 0;
        int w = r.R - r.L, hh = r.B - r.T; if (w <= 0 || hh <= 0) return 0;
        using (var bmp = new Bitmap(w, hh, PixelFormat.Format32bppArgb))
        {
            using (var g = Graphics.FromImage(bmp)) { IntPtr dc = g.GetHdc(); PrintWindow(h, dc, 2); g.ReleaseHdc(dc); }
            if (png != null) bmp.Save(png, ImageFormat.Png);
            var d = bmp.LockBits(new Rectangle(0, 0, w, hh), ImageLockMode.ReadOnly, PixelFormat.Format32bppArgb);
            int n = d.Stride * hh; if (buf.Length < n) buf = new byte[n];
            Marshal.Copy(d.Scan0, buf, 0, n); bmp.UnlockBits(d);
            ulong x = 1469598103934665603;
            for (int k = 0; k < n; k++) { x ^= buf[k]; x *= 1099511628211; }
            return x;
        }
    }

    /// Milliseconds on `sw` of the last picture that differed from the one before, once the window has not changed
    /// for `quietMs`. The last picture is saved to `png`.
    public static double Settle(IntPtr h, Stopwatch sw, int quietMs, int limitMs, string png)
    {
        double lastChange = sw.Elapsed.TotalMilliseconds; ulong prev = 0;
        while (sw.ElapsedMilliseconds < limitMs)
        {
            double at = sw.Elapsed.TotalMilliseconds;
            ulong x = Shot(h, null);
            if (x != prev) { prev = x; lastChange = at; }
            else if (sw.Elapsed.TotalMilliseconds - lastChange >= quietMs) break;
            Thread.Sleep(10);
        }
        Shot(h, png);
        return lastChange;
    }

    /// As Settle, but keeps a picture of the window at each change (at most one per `everyMs`) as prefix-<ms>.png
    /// and returns the times of all changes.
    public static string Trace(IntPtr h, Stopwatch sw, int quietMs, int limitMs, int everyMs, string prefix)
    {
        double lastChange = sw.Elapsed.TotalMilliseconds, lastSaved = -100000; ulong prev = 0; var times = new StringBuilder();
        while (sw.ElapsedMilliseconds < limitMs)
        {
            double at = sw.Elapsed.TotalMilliseconds;
            bool save = at - lastSaved >= everyMs;
            string name = prefix + "-" + ((int)at).ToString("00000") + ".png";
            ulong x = Shot(h, save ? name : null);
            if (x != prev) { prev = x; lastChange = at; times.Append((int)at).Append(' '); if (save) lastSaved = at; }
            else { if (save) System.IO.File.Delete(name); if (sw.Elapsed.TotalMilliseconds - lastChange >= quietMs) break; }
            Thread.Sleep(10);
        }
        return times.ToString();
    }
}
