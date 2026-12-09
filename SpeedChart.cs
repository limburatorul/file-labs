using System.Globalization;
using System.Windows;
using System.Windows.Media;

namespace FileExplorer;

// Transfer speed over time, after Shelf's move chart (ScanProgressOverlay.tsx): smooth curve,
// accent fill fading to nothing, three grid lines with speeds, "Ns ago … now", and a ceiling that
// holds the fastest speed seen (50 MB/s floor) so a stretch of small files sits low instead of
// filling the chart. Drawn in real pixels — no stretched strokes.
public class SpeedChart : FrameworkElement
{
    public static readonly DependencyProperty SamplesProperty = DependencyProperty.Register(
        nameof(Samples), typeof(object), typeof(SpeedChart), // object: XAML templates reject array-typed properties
        new FrameworkPropertyMetadata(null, FrameworkPropertyMetadataOptions.AffectsRender));
    public object Samples { get => GetValue(SamplesProperty); set => SetValue(SamplesProperty, value); }

    public static readonly DependencyProperty CeilingProperty = DependencyProperty.Register(
        nameof(Ceiling), typeof(double), typeof(SpeedChart),
        new FrameworkPropertyMetadata(0.0, FrameworkPropertyMetadataOptions.AffectsRender));
    public double Ceiling { get => (double)GetValue(CeilingProperty); set => SetValue(CeilingProperty, value); }

    const double PadL = 58, PadR = 6, PadT = 6, PadB = 16;
    static readonly Brush Axis = Frozen(new SolidColorBrush(Color.FromRgb(0x8A, 0x97, 0xAA)));
    internal static readonly Pen Grid = FrozenPen(new SolidColorBrush(Color.FromArgb(0x1C, 0xFF, 0xFF, 0xFF)), 1);
    static readonly Typeface Face = new("Segoe UI");

    protected override void OnRender(DrawingContext dc)
    {
        var s = Samples as (double at, double value)[];
        double w = ActualWidth, h = ActualHeight, floor = h - PadB, right = w - PadR;
        if (s == null || s.Length < 2 || w < PadL + 20 || Ceiling <= 0) return;
        var accent = (Color)((SolidColorBrush)FindResource("Accent")).Color;
        double dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;

        foreach (var frac in new[] { 0.0, 0.5, 1.0 })
        {
            double y = Math.Round(PadT + (floor - PadT) * frac) + 0.5;
            dc.DrawLine(Grid, new Point(PadL, y), new Point(w, y));
            Label(dc, frac == 1 ? "0" : AxisSpeed(Ceiling * (1 - frac)), PadL - 8, y - 7, dpi, alignRight: true);
        }

        // placed by timestamp, not by index: reports aren't evenly spaced
        double first = s[0].at, span = Math.Max(1, s[^1].at - first);
        var pts = s.Select(p => new Point(PadL + (p.at - first) / span * (right - PadL),
                                          PadT + (floor - PadT) * (1 - Math.Min(1, p.value / Ceiling)))).ToArray();

        // Shelf's smoothPath: cubic per segment, controls at the horizontal midpoint holding each
        // endpoint's height — smooth, and it can't overshoot below zero the way Catmull-Rom does.
        var line = new StreamGeometry();
        var area = new StreamGeometry();
        using (var a = area.Open())
        using (var l = line.Open())
        {
            a.BeginFigure(new Point(pts[0].X, floor), true, true);
            a.LineTo(pts[0], false, false);
            l.BeginFigure(pts[0], false, false);
            for (int i = 1; i < pts.Length; i++)
            {
                double mid = (pts[i - 1].X + pts[i].X) / 2;
                var c1 = new Point(mid, pts[i - 1].Y); var c2 = new Point(mid, pts[i].Y);
                a.BezierTo(c1, c2, pts[i], false, true);
                l.BezierTo(c1, c2, pts[i], true, true);
            }
            a.LineTo(new Point(pts[^1].X, floor), false, false);
        }
        area.Freeze(); line.Freeze();

        var fill = new LinearGradientBrush(Color.FromArgb(0x61, accent.R, accent.G, accent.B), Color.FromArgb(0, accent.R, accent.G, accent.B), 90);
        fill.Freeze();
        dc.DrawGeometry(fill, null, area);
        dc.DrawGeometry(null, new Pen(new SolidColorBrush(accent), 1.5) { LineJoin = PenLineJoin.Round }, line);

        double seconds = span / 1000;
        if (seconds >= 1) Label(dc, $"{Math.Round(seconds)}s ago", PadL, h - 13, dpi);
        Label(dc, "now", right, h - 13, dpi, alignRight: true);
    }

    internal static void Label(DrawingContext dc, string text, double x, double y, double dpi, bool alignRight = false)
    {
        var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, Face, 10, Axis, dpi);
        dc.DrawText(ft, new Point(alignRight ? x - ft.Width : x, y));
    }

    /// Axis marks drop the decimal the live reading keeps. Decimal units (1 MB = 1000 KB), like every size in the app.
    internal static string AxisSpeed(double bps)
    {
        double mb = bps / 1e6;
        return mb >= 1 ? $"{Math.Round(mb)} MB/s" : $"{Math.Round(bps / 1000)} KB/s";
    }

    /// A round number at or above the fastest seen, never below 50 MB/s.
    public static double NiceCeiling(double bps)
    {
        double mb = Math.Max(bps, 50e6) / 1e6;
        double magnitude = Math.Pow(10, Math.Floor(Math.Log10(mb)));
        double step = new[] { 1.0, 2, 5, 10 }.First(x => mb <= x * magnitude);
        return step * magnitude * 1e6;
    }

    static Brush Frozen(Brush b) { b.Freeze(); return b; }
    static Pen FrozenPen(Brush b, double t) { var p = new Pen(b, t); p.Freeze(); return p; }
}

/// The Transfers window's chart: every running job's speed, stacked, each in its own colour, as wide as the window.
/// The window adds a sample ten times a second (MainWindow.JobFrame); the last 90 s are kept.
public class TotalChart : FrameworkElement
{
    readonly List<(double at, Dictionary<Job, double> rates)> samples = new();
    double peak;

    public void Add(double atMs, IEnumerable<Job> running)
    {
        var rates = running.ToDictionary(j => j, j => j.Rate);
        samples.Add((atMs, rates));
        peak = Math.Max(peak, rates.Values.Sum());
        while (samples.Count > 900 || samples[0].at < atMs - 90000) samples.RemoveAt(0);
        InvalidateVisual();
    }

    public void Clear() { samples.Clear(); peak = 0; InvalidateVisual(); }
    public bool HasData => samples.Count >= 2;

    const double PadT = 14, PadB = 18; // room for the top line's speed above it, and for "90 s ago … now" below

    /// A sample's speeds evened out over the last 0.8 s: ten readings a second drew a saw's edge, not a speed.
    double[] Smooth(Job job)
    {
        var smooth = new double[samples.Count];
        double sum = 0;
        for (int i = 0; i < samples.Count; i++)
        {
            sum += samples[i].rates.GetValueOrDefault(job);
            if (i >= 8) sum -= samples[i - 8].rates.GetValueOrDefault(job);
            smooth[i] = sum / Math.Min(i + 1, 8);
        }
        return smooth;
    }

    protected override void OnRender(DrawingContext dc)
    {
        double w = ActualWidth, h = ActualHeight, floor = h - PadB;
        if (samples.Count < 2 || w < 80) return;
        double ceiling = SpeedChart.NiceCeiling(peak), dpi = VisualTreeHelper.GetDpi(this).PixelsPerDip;
        // the theme's own quiet colours: the lines and the small print are there to be read when wanted, not seen first
        var quiet = TryFindResource("Muted") as Brush ?? Brushes.Gray;
        var hair = new Pen(TryFindResource("c1AFFFFFF") as Brush ?? quiet, 1);
        var face = new Typeface(System.Windows.Controls.TextBlock.GetFontFamily(this), FontStyles.Normal, FontWeights.Normal, FontStretches.Normal);
        void Say(string text, double x, double y, bool alignRight = false)
        {
            var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, face, 10.5, quiet, dpi);
            dc.DrawText(ft, new Point(alignRight ? x - ft.Width : x, y));
        }
        double Line(double frac) => Math.Round(PadT + (floor - PadT) * frac) + 0.5;
        foreach (var frac in new[] { 0.0, 0.5, 1.0 }) dc.DrawLine(hair, new Point(0, Line(frac)), new Point(w, Line(frac)));

        double first = samples[0].at, span = Math.Max(1, samples[^1].at - first);
        double right = w - 4; // the newest point, with room for its dot
        double X(int i) => (samples[i].at - first) / span * right;
        double Y(double v) => PadT + (floor - PadT) * (1 - Math.Min(1, v / ceiling));
        // bottom to top in the order they started, so a band never jumps from one place to another
        var jobs = samples.SelectMany(s => s.rates.Keys).Distinct().OrderBy(j => j.Seq).ToList();
        var below = new double[samples.Count];
        foreach (var job in jobs)
        {
            var rate = Smooth(job);
            var top = new double[samples.Count];
            for (int i = 0; i < samples.Count; i++) top[i] = below[i] + rate[i];
            var band = new StreamGeometry();
            var edge = new StreamGeometry();
            using (var b = band.Open())
            using (var e = edge.Open())
            {
                b.BeginFigure(new Point(X(0), Y(top[0])), true, true);
                e.BeginFigure(new Point(X(0), Y(top[0])), false, false);
                for (int i = 1; i < samples.Count; i++) { var p = new Point(X(i), Y(top[i])); b.LineTo(p, false, true); e.LineTo(p, true, true); }
                for (int i = samples.Count - 1; i >= 0; i--) b.LineTo(new Point(X(i), Y(below[i])), false, true);
            }
            band.Freeze(); edge.Freeze();
            var c = ((SolidColorBrush)job.Hue).Color;
            // fuller under its line, thinning downwards: the line is the reading, the fill only says whose it is
            var fill = new LinearGradientBrush(Color.FromArgb(0x66, c.R, c.G, c.B), Color.FromArgb(0x1A, c.R, c.G, c.B), 90);
            fill.Freeze();
            dc.DrawGeometry(fill, null, band);
            dc.DrawGeometry(null, new Pen(job.Hue, 1.75) { LineJoin = PenLineJoin.Round, StartLineCap = PenLineCap.Round, EndLineCap = PenLineCap.Round }, edge);
            // where it is now: a dot on the end of a job still running
            if (samples[^1].rates.ContainsKey(job)) dc.DrawEllipse(job.Hue, null, new Point(right, Y(top[^1])), 3, 3);
            below = top;
        }
        // the scale, on top of the bands so it reads over them: each line's speed just above it
        Say(SpeedChart.AxisSpeed(ceiling), 0, Line(0) - 14);
        Say(SpeedChart.AxisSpeed(ceiling / 2), 0, Line(0.5) - 14);
        double seconds = span / 1000;
        if (seconds >= 1) Say($"{Math.Round(seconds)} s ago", 0, floor + 4);
        Say("now", w, floor + 4, alignRight: true);
    }
}
