using System.Globalization;
using Avalonia;
using Avalonia.Automation;
using Avalonia.Controls;
using Avalonia.Controls.Primitives;
using Avalonia.Data;
using Avalonia.Layout;
using Avalonia.Media;

namespace FileExplorer;

/// Every copy and move, as on Windows (after Finder's copy window). On top the total speed with the time to go beside
/// it, and a chart as wide as the cards, each running job a band in its own colour; under it the jobs in sections, what
/// needs you first, then what runs, what waits its turn, and what is done. One margin all the way down.
sealed class TransfersWindow : Window
{
    readonly List<Job> jobs;
    readonly MainWindow main;
    const double Edge = 20;
    readonly TextBlock speed = new() { FontSize = 28, FontWeight = FontWeight.SemiBold };
    readonly TextBlock left = new() { FontSize = 13, Foreground = Fmt.Brush("#8CFFFFFF"), VerticalAlignment = VerticalAlignment.Bottom, Margin = new(12, 0, 0, 5) };
    readonly DockPanel top = new() { Margin = new(Edge, 16, Edge, 0), LastChildFill = false };
    readonly TotalChart chart = new() { Height = 104, Margin = new(Edge, 10, Edge, 0) };
    readonly StackPanel cards = new() { Margin = new(Edge, 14, Edge, 8) };
    readonly DockPanel root;
    string shape; // which job is in which phase: the cards are built again when that changes
    double sized = -1; // the height the window gave itself last: any other height is the user's, and stays

    public TransfersWindow(List<Job> jobs, MainWindow main)
    {
        this.jobs = jobs; this.main = main;
        Title = "Transfers — File Labs";
        Width = 640; Height = 200; MinWidth = 460; MinHeight = 120;
        Background = Fmt.Brush("#161A22"); Foreground = Fmt.Brush("#E8EEF6"); FontSize = 12;
        WindowStartupLocation = WindowStartupLocation.CenterOwner;
        DockPanel.SetDock(speed, Dock.Left); DockPanel.SetDock(left, Dock.Right);
        top.Children.Add(speed); top.Children.Add(left);
        DockPanel.SetDock(top, Dock.Top); DockPanel.SetDock(chart, Dock.Top);
        Content = root = new DockPanel { Children = { top, chart, new ScrollViewer { Content = cards, VerticalScrollBarVisibility = ScrollBarVisibility.Auto } } };
        Closed += (_, _) => { foreach (var j in jobs) j.Lone = false; }; // under the panes, or in the next window, a card says its own speed
        Rebuild();
    }

    public void Rebuild()
    {
        var order = jobs.OrderBy(j => j.StateOrder).ThenBy(j => j.SeqOrder).ToList();
        shape = Shape();
        cards.Children.Clear();
        // a section's name, shown once there is more than one section: over a single card "Running" says nothing new
        bool named = order.Select(j => j.StateOrder).Distinct().Count() > 1;
        int section = -1;
        foreach (var j in order)
        {
            if (named && j.StateOrder != section)
                cards.Children.Add(new TextBlock { Text = j.StateGroup, FontSize = 11, FontWeight = FontWeight.SemiBold, Foreground = Fmt.Brush("#8CFFFFFF"), Margin = new(0, 4, 0, 8) });
            section = j.StateOrder;
            cards.Children.Add(Card(j, main, Fit));
        }
        Tick();
        Fit();
    }

    /// As tall as what it shows, up to most of a screen, then the cards scroll; until it is resized by hand. (Left to
    /// size itself to its content, the window stayed at its smallest once the cards had been taken out and put back.)
    /// After the layout that follows a change: cards just made measure as nothing until their bindings have run.
    void Fit() => Avalonia.Threading.Dispatcher.UIThread.Post(FitNow, Avalonia.Threading.DispatcherPriority.Background);

    void FitNow()
    {
        if (sized >= 0 && Math.Abs(Height - sized) > 1) return;
        root.Measure(new Size(Bounds.Width > 0 ? Bounds.Width : Width, double.PositiveInfinity));
        Height = sized = Math.Clamp(Math.Ceiling(root.DesiredSize.Height), MinHeight, 760);
    }

    // a job's phase, not only its section: a card grows when its bar and figures come, and the window with it
    string Shape() => string.Join(",", jobs.Select(j => $"{j.Seq}:{j.Phase}:{j.HasErrors}"));

    /// Ten times a second (MainWindow's job timer): the total and its chart, and the cards again when a job changed section.
    public void Tick()
    {
        if (Shape() != shape) { Rebuild(); return; }
        var running = jobs.Where(j => j.Copying).ToList();
        double total = running.Sum(j => j.Rate);
        bool busy = jobs.Any(j => j.Active);
        // the speed and its chart while something runs; after that just the cards
        bool topped = busy || jobs.Count == 0;
        if (top.IsVisible != topped) { top.IsVisible = topped; Fit(); }
        bool charted = busy && TotalChart.HasData;
        if (chart.IsVisible != charted) { chart.IsVisible = charted; Fit(); }
        speed.Text = jobs.Count == 0 ? "No transfers yet" : running.Count > 0 && running.All(j => j.Paused) ? "Paused" : running.Count > 0 ? $"{Fmt.Size((long)total)}/s"
            : jobs.Any(j => j.HasConflicts) ? "Waiting for you" : busy ? "Waiting" : "Done";
        left.Text = total > 0 ? Job.Left(jobs.Sum(j => j.Remaining) / total) : "";
        // one job running: the top is that job's speed and time, and its card leaves them out
        foreach (var j in jobs) j.Lone = running.Count == 1 && j.Copying;
        chart.InvalidateVisual();
    }

    static Binding B(string path) => new(path) { Mode = BindingMode.OneWay };

    /// One job's card; also under the panes (MainWindow.RebuildBottom). On the left a tile in the job's colour with a sign
    /// for what it is doing; beside it what and where with its buttons at the end of that line, its bar where there is
    /// progress to show, the figures, the file in hand. `grew`: its conflicts list filled in.
    internal static Control Card(Job j, MainWindow main, Action grew)
    {
        var quiet = Fmt.Brush("#8CFFFFFF");
        var sign = new TextBlock { FontFamily = new FontFamily(Glyph.Font), FontSize = 16, Foreground = j.Hue, HorizontalAlignment = HorizontalAlignment.Center, VerticalAlignment = VerticalAlignment.Center };
        sign.Bind(TextBlock.TextProperty, B(nameof(Job.Sign)));
        var tile = new Border { Width = 32, Height = 32, CornerRadius = new(8), Background = j.HueSoft, Margin = new(0, 1, 12, 0), VerticalAlignment = VerticalAlignment.Top, Child = sign };

        var title = new TextBlock { FontWeight = FontWeight.SemiBold, FontSize = 13, TextTrimming = TextTrimming.CharacterEllipsis };
        title.Bind(TextBlock.TextProperty, B(nameof(Job.Title)));
        var target = new TextBlock { Foreground = quiet, Margin = new(0, 1, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis };
        target.Bind(TextBlock.TextProperty, B(nameof(Job.Target)));
        ToolTip.SetTip(target, j.Destination);

        // pause, cancel, dismiss: small and round, each named in a tooltip and to a screen reader; Undo keeps its word
        Button Round(string glyph, string name, Action run, string visibleWhen)
        {
            var b = new Button { Classes = { "job", "round" }, Content = new TextBlock { Text = glyph, FontFamily = new FontFamily(Glyph.Font) } };
            ToolTip.SetTip(b, name);
            AutomationProperties.SetName(b, name);
            b.Bind(IsVisibleProperty, B(visibleWhen));
            b.Click += (_, _) => run();
            return b;
        }
        var undo = new Button { Classes = { "job" }, Content = "Undo" };
        ToolTip.SetTip(undo, "Take back what this transfer did, also when it was cancelled or stopped halfway");
        undo.Bind(IsVisibleProperty, B(nameof(Job.CanUndo)));
        undo.Click += (_, _) => main.UndoJob(j);
        var pause = Round(Glyph.Pause, "Pause", () => { if (j.Paused) j.Resume(); else j.Pause(); }, nameof(Job.Copying));
        ((TextBlock)pause.Content).Bind(TextBlock.TextProperty, B(nameof(Job.PauseGlyph)));
        pause.Bind(ToolTip.TipProperty, B(nameof(Job.PauseText)));
        pause.Bind(AutomationProperties.NameProperty, B(nameof(Job.PauseText)));
        var buttons = new StackPanel
        {
            Orientation = Orientation.Horizontal, VerticalAlignment = VerticalAlignment.Center, Margin = new(12, 0, -6, 0),
            Children = { undo, pause, Round(Glyph.Close, "Cancel", j.Cancel, nameof(Job.Active)), Round(Glyph.Close, "Dismiss", () => main.DismissJob(j), nameof(Job.Finished)) },
        };
        var head = new DockPanel { MinHeight = 34, Children = { buttons, new StackPanel { VerticalAlignment = VerticalAlignment.Center, Children = { title, target } } } };
        DockPanel.SetDock(buttons, Dock.Right);

        var bar = new ProgressBar { Height = 6, CornerRadius = new(3), Margin = new(0, 10, 0, 0), Foreground = j.Hue };
        bar.Bind(RangeBase.ValueProperty, B(nameof(Job.Fraction)));
        bar.Bind(IsVisibleProperty, B(nameof(Job.ShowBar)));

        // one line of figures: how much on the left, how far, how fast and how long on the right
        var pace = new TextBlock { Foreground = quiet, Margin = new(12, 0, 0, 0) };
        pace.Bind(TextBlock.TextProperty, B(nameof(Job.Pace)));
        var amount = new TextBlock { Foreground = quiet, TextTrimming = TextTrimming.CharacterEllipsis };
        amount.Bind(TextBlock.TextProperty, B(nameof(Job.Amount)));
        var figures = new DockPanel { Margin = new(0, 8, 0, 0), Children = { pace, amount } };
        DockPanel.SetDock(pace, Dock.Right);
        figures.Bind(IsVisibleProperty, B(nameof(Job.HasFigures)));

        var current = new TextBlock { Foreground = quiet, FontSize = 11, Opacity = 0.75, Margin = new(0, 3, 0, 0), TextTrimming = TextTrimming.CharacterEllipsis };
        current.Bind(TextBlock.TextProperty, B(nameof(Job.Current)));
        current.Bind(IsVisibleProperty, B(nameof(Job.Copying)));

        var errors = new TextBlock { Foreground = Fmt.Brush("#F87171"), FontSize = 11, Margin = new(0, 6, 0, 0), TextWrapping = TextWrapping.Wrap };
        errors.Bind(TextBlock.TextProperty, B(nameof(Job.ErrorSummary)));
        errors.Bind(IsVisibleProperty, B(nameof(Job.HasErrors)));
        errors.Bind(ToolTip.TipProperty, B(nameof(Job.ErrorDetail)));

        // what it needs from you: the files already there, and one answer for all of them
        var conflictTitle = new TextBlock { Foreground = Fmt.Brush("#FFD23F"), FontWeight = FontWeight.SemiBold };
        conflictTitle.Bind(TextBlock.TextProperty, B(nameof(Job.ConflictTitle)));
        var list = new StackPanel();
        var choices = new UniformGrid { Rows = 1, Margin = new(0, 0, -6, 0) };
        foreach (var (text, c, on) in new[] { ("Keep both", Choice.Rename, true), ("Replace if newer", Choice.Newer, false), ("Replace", Choice.Overwrite, false), ("Skip", Choice.Skip, false) })
        {
            var b = new Button { Content = text, Classes = { "job", "choice" } };
            if (on) b.Classes.Add("on");
            var choice = c;
            b.Click += (_, _) => j.Resolve(choice);
            choices.Children.Add(b);
        }
        var conflicts = new StackPanel { Margin = new(0, 10, 0, 2), Children = { conflictTitle, new ScrollViewer { MaxHeight = 96, Margin = new(0, 6, 0, 10), Content = list }, choices } };
        conflicts.Bind(IsVisibleProperty, B(nameof(Job.HasConflicts)));
        void Fill()
        {
            if (!j.HasConflicts || list.Children.Count > 0) return;
            foreach (var c in j.Conflicts.Take(200))
            {
                var detail = new TextBlock { Text = c.Detail, Foreground = quiet, FontSize = 11 };
                var row = new DockPanel { Margin = new(0, 1), Children = { detail, new TextBlock { Text = c.Name, FontSize = 11, TextTrimming = TextTrimming.CharacterEllipsis, Margin = new(0, 0, 12, 0) } } };
                DockPanel.SetDock(detail, Dock.Right);
                list.Children.Add(row);
            }
            grew();
        }
        Fill();
        j.PropertyChanged += (_, _) => Avalonia.Threading.Dispatcher.UIThread.Post(Fill);

        var body = new DockPanel { Children = { tile, new StackPanel { Children = { head, bar, figures, current, errors, conflicts } } } };
        DockPanel.SetDock(tile, Dock.Left);
        return new Border
        {
            DataContext = j, Background = Fmt.Brush("#0DFFFFFF"), BorderBrush = Fmt.Brush("#16FFFFFF"), BorderThickness = new(1), CornerRadius = new(10),
            Padding = new(14, 12), Margin = new(0, 0, 0, 10), Child = body,
        };
    }
}

/// The Transfers window's chart: every running job's speed, stacked, each in its own colour, as wide as the cards. The
/// main window adds a sample ten times a second while anything is copied, whether the Transfers window is open or not
/// (it is made anew each time it opens); the last 90 s are kept.
sealed class TotalChart : Control
{
    static readonly List<(double at, Dictionary<Job, double> rates)> samples = new();
    static double peak;

    public static void Sample(double atMs, IEnumerable<Job> running)
    {
        var rates = running.ToDictionary(j => j, j => j.Rate);
        samples.Add((atMs, rates));
        peak = Math.Max(peak, rates.Values.Sum());
        while (samples.Count > 900 || samples[0].at < atMs - 90000) samples.RemoveAt(0);
    }

    public static void Clear() { samples.Clear(); peak = 0; }
    public static bool HasData => samples.Count >= 2;

    const double PadT = 14, PadB = 18; // room for the top line's speed above it, and for "90 s ago … now" below

    /// A round number at or above the fastest seen, never below 50 MB/s.
    static double NiceCeiling(double bps)
    {
        double mb = Math.Max(bps, 50e6) / 1e6, magnitude = Math.Pow(10, Math.Floor(Math.Log10(mb)));
        return new[] { 1.0, 2, 5, 10 }.First(x => mb <= x * magnitude) * magnitude * 1e6;
    }
    static string AxisSpeed(double bps) => bps >= 1e6 ? $"{Math.Round(bps / 1e6)} MB/s" : $"{Math.Round(bps / 1000)} KB/s";

    /// A job's speeds evened out over the last 0.8 s: ten readings a second drew a saw's edge, not a speed.
    static double[] Smooth(Job job)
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

    public override void Render(DrawingContext dc)
    {
        double w = Bounds.Width, h = Bounds.Height, floor = h - PadB;
        if (samples.Count < 2 || w < 80) return;
        double ceiling = NiceCeiling(peak);
        var quiet = Fmt.Brush("#8CFFFFFF");
        var hair = new Pen(Fmt.Brush("#1AFFFFFF"), 1);
        void Say(string text, double x, double y, bool alignRight = false)
        {
            var ft = new FormattedText(text, CultureInfo.InvariantCulture, FlowDirection.LeftToRight, Typeface.Default, 10.5, quiet);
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
                b.BeginFigure(new Point(X(0), Y(top[0])), true);
                e.BeginFigure(new Point(X(0), Y(top[0])), false);
                for (int i = 1; i < samples.Count; i++) { var p = new Point(X(i), Y(top[i])); b.LineTo(p); e.LineTo(p); }
                for (int i = samples.Count - 1; i >= 0; i--) b.LineTo(new Point(X(i), Y(below[i])));
                b.EndFigure(true);
                e.EndFigure(false);
            }
            var c = (job.Hue as ISolidColorBrush)?.Color ?? Colors.CornflowerBlue;
            // fuller under its line, thinning downwards: the line is the reading, the fill only says whose it is
            var fill = new LinearGradientBrush
            {
                StartPoint = new RelativePoint(0, 0, RelativeUnit.Relative), EndPoint = new RelativePoint(0, 1, RelativeUnit.Relative),
                GradientStops = { new GradientStop(Color.FromArgb(0x66, c.R, c.G, c.B), 0), new GradientStop(Color.FromArgb(0x1A, c.R, c.G, c.B), 1) },
            };
            dc.DrawGeometry(fill, null, band);
            dc.DrawGeometry(null, new Pen(job.Hue, 1.75) { LineJoin = PenLineJoin.Round, LineCap = PenLineCap.Round }, edge);
            // where it is now: a dot on the end of a job still running
            if (samples[^1].rates.ContainsKey(job)) dc.DrawEllipse(job.Hue, null, new Point(right, Y(top[^1])), 3, 3);
            below = top;
        }
        // the scale, on top of the bands so it reads over them: each line's speed just above it
        Say(AxisSpeed(ceiling), 0, Line(0) - 14);
        Say(AxisSpeed(ceiling / 2), 0, Line(0.5) - 14);
        double seconds = span / 1000;
        if (seconds >= 1) Say($"{Math.Round(seconds)} s ago", 0, floor + 4);
        Say("now", w, floor + 4, alignRight: true);
    }
}
