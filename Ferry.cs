using System.ComponentModel;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;

namespace FileExplorer;

// Port of Ferry's transfer engine (Ferry: src-tauri/src/engine):
// scan first (totals + all conflicts in one pass), one conflict decision per job,
// CopyFileExW per file with pause/cancel in the progress callback, same-volume
// moves as renames, and one lane per destination volume.
// Optional xxHash3 verification after copying, as in Ferry (verify.rs).

public enum Phase { Queued, Scanning, Conflicts, Copying, Verifying, Done, Cancelled }
public enum Choice { Skip, Overwrite, Rename, Newer }

public record Conflict(int File, string Name, long SourceSize, DateTime SourceModified, long TargetSize, DateTime TargetModified)
{
    public string Detail => $"{MainWindow.Fmt(SourceSize)}, {SourceModified:yyyy-MM-dd HH:mm}  →  existing {MainWindow.Fmt(TargetSize)}, {TargetModified:yyyy-MM-dd HH:mm}";
}

public class Job : INotifyPropertyChanged
{
    public List<string> Sources { get; init; }
    public string Destination { get; init; }
    public bool IsMove { get; init; }
    public bool Verify { get; init; }
    public bool Parallel { get; init; } // Settings → Transfers: small files several at once, where the drives take it well
    public IReadOnlyDictionary<string, string> Names { get; init; } // source → the exact name it gets there (Undo puts back original names)
    public string Journal { get; internal set; } // where each arrival is written down as it happens, so a crash doesn't lose what Undo needs

    // 0 running, 1 paused, 2 cancelled — read from the CopyFileExW callback, so kept lock-free.
    volatile int state;
    public bool Paused => state == 1;
    public bool IsCancelled => state == 2;
    public void Pause() { if (state == 0) state = 1; Refresh(); }
    public void Resume() { if (state == 1) state = 0; Refresh(); }
    public void Cancel() { state = 2; resolved.TrySetResult(null); Refresh(); }

    public Phase Phase { get; internal set; }
    public long TotalBytes, DoneBytes, CurrentSize, CurrentDone;
    public int TotalFiles, DoneFiles, FailedFiles, SkippedFiles; // what was planned, what arrived, what didn't (an error), what was left (a conflict's Skip)
    public string Current { get; set; } = ""; // a property: the card shows it, and a binding cannot read a field
    public List<Conflict> Conflicts { get; internal set; } = new();
    public bool Merged { get; internal set; } // a folder went into a folder of the same name that was already there
    public readonly Dictionary<string, string> Duplicates = new(StringComparer.OrdinalIgnoreCase); // source → its "- Copy" beside it, which Undo removes
    public readonly System.Collections.Concurrent.ConcurrentQueue<string> Errors = new(); // written by the worker, read by the UI
    public readonly System.Collections.Concurrent.ConcurrentQueue<string> Notes = new();
    // What was done, for Undo, also when the job was cancelled or failed halfway: each item that arrived (Moved: the
    // source is gone, it came by rename), and the folders the job made that weren't there. A file that replaced another
    // is left out: the one it replaced can't come back.
    // Stamp: what the arrival looked like (Ferry.Stamp), so Undo leaves alone something put there in its place later.
    public readonly System.Collections.Concurrent.ConcurrentQueue<(string From, string To, bool Moved, long Stamp)> Completed = new();
    public readonly List<string> CreatedDirs = new();

    // ---- the journal: one line per arrival, flushed a few times a second by the worker, never by the UI ----
    StreamWriter journal;
    long journalFlushed;
    internal void Arrived(string from, string to, bool moved)
    {
        var item = (from, to, moved, Ferry.Stamp(to));
        Completed.Enqueue(item);
        Write($"{(moved ? "moved" : "came")}\t{from}\t{to}\t{item.Item4}");
    }
    internal void MadeDir(string dir) { lock (CreatedDirs) CreatedDirs.Add(dir); Write($"dir\t{dir}"); }
    void Write(string line)
    {
        if (Journal == null) return;
        lock (Completed)
            try
            {
                if (journal == null)
                {
                    Directory.CreateDirectory(Path.GetDirectoryName(Journal));
                    journal = new StreamWriter(Journal, append: false);
                    journal.WriteLine($"{(IsMove ? "move" : "copy")}\t{Destination}");
                }
                journal.WriteLine(line);
                if (Environment.TickCount64 - journalFlushed > 250) { journal.Flush(); journalFlushed = Environment.TickCount64; }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { Notes.Enqueue("Undo notes couldn't be written: " + ex.Message); JournalBroken(); }
    }
    void JournalBroken() { try { journal?.Dispose(); } catch (IOException) { } journal = null; Journal = null; } // said once; Undo still has Completed
    internal void CloseJournal() { lock (Completed) try { journal?.Dispose(); } catch (IOException) { } finally { journal = null; } }
    public bool CanUndo { get; set; } // its Undo button: there is something to take back, and it hasn't been yet

    readonly TaskCompletionSource<Choice?> resolved = new();
    public void Resolve(Choice c) => resolved.TrySetResult(c);
    internal Choice? WaitForResolution() => resolved.Task.Result;

    // Speed reading, Shelf-style: age-weighted (time constant, not a sample window), so it neither
    // lurches when an old sample drops out nor freezes through thousands of small files.
    const double Tau = 1.5; // seconds
    readonly Stopwatch clock = Stopwatch.StartNew();
    double lastAt, lastPointAt = -1, rate, peak;
    internal void AddBytes(long delta)
    {
        Interlocked.Add(ref DoneBytes, delta);
        Interlocked.Add(ref CurrentDone, delta);
        lock (clock) AddRate(delta);
    }

    void AddRate(long delta)
    {
        double now = clock.Elapsed.TotalSeconds, dt = now - lastAt;
        if (dt <= 0) return;
        double instant = delta / dt;
        rate += (1 - Math.Exp(-dt / Tau)) * (instant - rate);
        lastAt = now;
        // chart: a point per report, throttled to ten a second, kept for ninety seconds
        if (now - lastPointAt < 0.1) return;
        lastPointAt = now;
        peak = Math.Max(peak, rate);
        lock (speeds)
        {
            speeds.Add((now * 1000, rate));
            while (speeds.Count > 900 || speeds[0].at < now * 1000 - 90000) speeds.RemoveAt(0);
        }
    }

    // ---- view ----
    public event PropertyChangedEventHandler PropertyChanged;
    public void Refresh() => PropertyChanged?.Invoke(this, new(null));
    /// Only the bar, every frame: the text and the chart change ten times a second (Refresh).
    public void RefreshBars() => PropertyChanged?.Invoke(this, new(nameof(Fraction)));

    string Verb => IsMove ? "Moving" : "Copying";
    // What really happened: a job with failed or skipped files says so in its title, not "Moved 5000" for 4,990.
    string Outcome => (FailedFiles > 0 ? $" · {FailedFiles} failed" : "") + (SkippedFiles > 0 ? $" · {SkippedFiles} skipped" : "");
    // The card's two lines: what is happening to how many, then where. Counts read as counts ("63,181 files", "1 file").
    internal static string Files(long n) => n == 1 ? "1 file" : $"{n:N0} files";
    static string Items(long n) => n == 1 ? "1 item" : $"{n:N0} items";
    public string Title => Phase switch
    {
        Phase.Done when FailedFiles > 0 || SkippedFiles > 0 => $"{(IsMove ? "Moved" : "Copied")} {DoneFiles:N0} of {Files(TotalFiles + SkippedFiles)}{Outcome}",
        Phase.Done => $"{(IsMove ? "Moved" : "Copied")} {Files(TotalFiles)}",
        Phase.Cancelled => $"Cancelled after {DoneFiles:N0} of {Files(TotalFiles + SkippedFiles)}{Outcome}",
        Phase.Queued => $"Waiting to {(IsMove ? "move" : "copy")} {Items(Sources.Count)}",
        Phase.Scanning => $"Scanning {Items(Sources.Count)}…",
        Phase.Verifying => $"Verifying {Files(TotalFiles)}",
        _ => $"{Verb} {Files(TotalFiles)}",
    } + (Paused ? " · paused" : "");
    public string Target => (Phase == Phase.Verifying ? "in " : "to ") + Destination;
    public double Fraction => TotalBytes > 0 ? (double)DoneBytes / TotalBytes : Phase == Phase.Done ? 1 : 0;
    // Under the bar: how much on the left, how far, how fast and how long on the right. Nothing before the job has been
    // counted (waiting, scanning); a finished one keeps only what it moved.
    public string Amount => Phase switch
    {
        Phase.Queued or Phase.Scanning => "",
        Phase.Conflicts => $"{MainWindow.Fmt(TotalBytes)} · {Files(TotalFiles)}",
        Phase.Done => $"{MainWindow.Fmt(DoneBytes)} · {Files(DoneFiles)}",
        _ => $"{MainWindow.Fmt(DoneBytes)} of {MainWindow.Fmt(TotalBytes)} · {DoneFiles:N0} of {Files(TotalFiles)}",
    };
    public bool HasFigures => Amount != "";
    public string Pace => !Copying ? "" : Lone || rate <= 0 ? PercentText : $"{PercentText} · {MainWindow.Fmt((long)rate)}/s · {Left((TotalBytes - DoneBytes) / rate)}";
    /// The only job running, in the Transfers window: the window's top already says its speed and its time to go in big
    /// letters, so the card does not say them again (MainWindow.UpdateTransfers).
    public bool Lone { get; set; }
    /// Time to go, the way it is said: "under a minute left", "8 min left", "1 h 8 min left".
    internal static string Left(double seconds)
    {
        if (!(seconds >= 60)) return "under a minute left";
        if (seconds > 360000) return "more than 100 h left"; // a transfer that has all but stopped
        long m = (long)Math.Ceiling(seconds / 60);
        return m < 60 ? $"{m} min left" : m % 60 == 0 ? $"{m / 60} h left" : $"{m / 60} h {m % 60} min left";
    }
    public long Remaining => Active ? Math.Max(0, TotalBytes - DoneBytes) : 0;
    public bool Active => Phase is Phase.Queued or Phase.Scanning or Phase.Copying or Phase.Verifying or Phase.Conflicts;
    public bool Finished => !Active;
    public bool Copying => Phase is Phase.Copying or Phase.Verifying;
    public bool HasConflicts => Phase == Phase.Conflicts;
    public string ConflictTitle => Conflicts.Count == 1 ? "1 file already exists in the destination" : $"{Conflicts.Count:N0} files already exist in the destination";
    public bool HasErrors => Errors.Count > 0 || Notes.Count > 0;
    // the first error itself, not only how many: "1 error(s)" beside a note read as if the note were the error
    public string ErrorSummary => string.Join("  ·  ", new[] { Errors.Count switch { 0 => null, 1 => Errors.First(), var n => $"{Errors.First()} (and {n - 1} more)" } }.Concat(Notes).Where(x => x != null));
    public string ErrorDetail => string.Join("\n", Errors.Take(50));
    public string PauseGlyph => Paused ? "\uE768" : "\uE769";
    public string PauseText => Paused ? "Resume" : "Pause";

    // ---- the Transfers window: a colour per job (its card and its band in the total chart), and the section it sits in ----
    System.Windows.Media.Brush hue = System.Windows.Media.Brushes.CornflowerBlue, hueSoft;
    public System.Windows.Media.Brush Hue { get => hue; set { hue = value; hueSoft = null; } }
    /// The same colour, thin: the ground of the card's tile, whose sign is drawn in the full colour.
    public System.Windows.Media.Brush HueSoft
    {
        get
        {
            if (hueSoft == null && hue is System.Windows.Media.SolidColorBrush { Color: var c })
            {
                hueSoft = new System.Windows.Media.SolidColorBrush(System.Windows.Media.Color.FromArgb(0x33, c.R, c.G, c.B));
                hueSoft.Freeze();
            }
            return hueSoft;
        }
    }
    /// The tile's sign (Segoe Fluent Icons): what the job is doing, read before any word of the card.
    public string Glyph => Phase switch
    {
        Phase.Queued => "",    // a clock: waiting its turn
        Phase.Scanning => "",  // looking through what was given
        Phase.Conflicts => "", // a question
        Phase.Done => "",      // a check mark
        Phase.Cancelled => "",
        _ => Paused ? "" : IsMove ? "" : "",
    };
    /// A bar only where there is progress to show: not on a job that waits, asks, or has ended.
    public bool ShowBar => Copying || Phase == Phase.Scanning;
    public int Seq { get; set; } // newest first within a section
    public int StateOrder => HasConflicts ? 0 : Phase == Phase.Queued ? 2 : Active ? 1 : 3;
    public string StateGroup => StateOrder switch { 0 => "Needs you", 1 => "Running", 2 => "Waiting", _ => "Done" };
    public int SeqOrder => StateOrder == 2 ? Seq : -Seq; // newest first, but those waiting in the order they will run
    public string PercentText => $"{Fraction * 100:0}%";
    public double Rate => Copying && !Paused ? rate : 0; // what this job adds to the total chart right now

    // Speed chart data (drawn by SpeedChart): timestamped points and the held ceiling.
    readonly List<(double at, double value)> speeds = new();
    public (double at, double value)[] SpeedSamples { get { lock (speeds) return speeds.ToArray(); } }
    public double SpeedCeiling => SpeedChart.NiceCeiling(peak);
    public bool HasGraph { get { lock (speeds) return speeds.Count >= 2; } }
}

public static class Ferry
{
    static readonly Dictionary<string, Task> lanes = new(StringComparer.OrdinalIgnoreCase);
    public static event Action<Job> Finished;

    // Same destination volume → runs after the previous job there; other volumes run in parallel.
    public static Job Submit(IEnumerable<string> sources, string destination, bool move, IReadOnlyDictionary<string, string> names = null, string journal = null)
    {
        var job = new Job { Sources = sources.ToList(), Destination = destination, IsMove = move, Verify = Settings.Verify, Parallel = Settings.ParallelCopy, Names = names, Journal = journal };
        var lane = Path.GetPathRoot(destination);
        lock (lanes)
        {
            var prev = lanes.TryGetValue(lane, out var t) ? t : Task.CompletedTask;
            lanes[lane] = prev.ContinueWith(_ => Run(job), TaskContinuationOptions.LongRunning);
        }
        return job;
    }

    static void Run(Job job)
    {
        try
        {
            if (job.IsCancelled) { job.Phase = Phase.Cancelled; return; }
            job.Phase = Phase.Scanning;
            var plan = Scan(job);
            if (job.IsCancelled) { job.Phase = Phase.Cancelled; return; }

            Choice choice = Choice.Overwrite; // irrelevant when there are no conflicts
            if (plan.Conflicts.Count > 0)
            {
                job.Conflicts = plan.Conflicts;
                job.Phase = Phase.Conflicts;
                if (job.WaitForResolution() is not { } c) { job.Phase = Phase.Cancelled; return; }
                choice = c;
            }
            job.Phase = Phase.Copying;
            Transfer(job, plan, choice);
            job.Phase = job.IsCancelled ? Phase.Cancelled : Phase.Done;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException)
        {
            // e.g. destination vanished mid-job: stop, and say why on the card
            job.Errors.Enqueue(ex.Message);
            job.Phase = Phase.Cancelled;
        }
        finally
        {
            job.Current = ""; job.CurrentSize = job.CurrentDone = 0;
            job.CloseJournal();
            Finished?.Invoke(job);
        }
    }

    record FileEntry(string Source, string Relative, long Size);
    class Plan
    {
        public List<FileEntry> Files = new();
        public List<string> Dirs = new();
        public List<Conflict> Conflicts = new();
        public Dictionary<string, (int Files, long Bytes)> PerSource = new(StringComparer.OrdinalIgnoreCase); // what each source holds
        public bool InBatch; // two files of this batch would land on the same name
    }

    static Plan Scan(Job job)
    {
        var plan = new Plan();
        int links = 0;
        var topNames = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        // folders that are not at the destination yet, and come once: nothing under them can meet a file already there
        var fresh = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        void Walk(string dir, string rel)
        {
            IEnumerable<FileSystemInfo> children;
            try { children = new DirectoryInfo(dir).EnumerateFileSystemInfos().ToList(); }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { job.Errors.Enqueue($"{dir}: {ex.Message}"); return; }
            foreach (var c in children)
            {
                if (job.IsCancelled) return;
                Add(c, Path.Combine(rel, c.Name));
            }
        }
        void Add(FileSystemInfo fsi, string rel)
        {
            if (fsi.Attributes.HasFlag(FileAttributes.ReparsePoint)) { links++; return; } // Ferry: links reported, not reproduced
            if (fsi is DirectoryInfo) { plan.Dirs.Add(rel); Walk(fsi.FullName, rel); }
            else
            {
                var f = (FileInfo)fsi;
                plan.Files.Add(new FileEntry(f.FullName, rel, f.Length));
                job.TotalBytes += f.Length; job.TotalFiles++;
            }
        }
        foreach (var s in job.Sources)
        {
            if (job.IsCancelled) break;
            FileSystemInfo fsi = Directory.Exists(s) ? new DirectoryInfo(s) : new FileInfo(s);
            if (!fsi.Exists) { job.Errors.Enqueue($"{s}: cannot be read"); continue; }
            bool here = Path.GetDirectoryName(s.TrimEnd('\\'))?.Equals(job.Destination.TrimEnd('\\'), StringComparison.OrdinalIgnoreCase) == true;
            if (here && job.IsMove) { job.Errors.Enqueue($"{fsi.Name}: already in this folder"); continue; }
            if (fsi is DirectoryInfo && (job.Destination + "\\").StartsWith(fsi.FullName.TrimEnd('\\') + "\\", StringComparison.OrdinalIgnoreCase))
            { job.Errors.Enqueue($"{fsi.Name}: can't copy a folder into itself"); continue; }
            // a copy into the folder it is already in is a duplicate beside it, as in Explorer ("name - Copy.ext")
            if (here) { var copy = CopyName(s.TrimEnd('\\'), fsi is DirectoryInfo); job.Duplicates[s] = copy; Add(fsi, Path.GetFileName(copy)); continue; }
            var name = job.Names?.GetValueOrDefault(s) ?? fsi.Name;
            // a folder poured into one already there, or two sources of the same name (from different folders): file by file
            if (!topNames.Add(name) || fsi is DirectoryInfo && Directory.Exists(Path.Combine(job.Destination, name))) { job.Merged = true; fresh.Remove(name); }
            else if (fsi is DirectoryInfo) fresh.Add(name);
            int files = job.TotalFiles; long bytes = job.TotalBytes;
            Add(fsi, name);
            plan.PerSource[s] = (job.TotalFiles - files, job.TotalBytes - bytes);
        }
        // A file conflicts with what is already there, and with a file earlier in this same batch that goes to the same
        // place (x.txt from two folders): asked about once like the others, instead of the second one failing.
        var first = new Dictionary<string, int>(StringComparer.OrdinalIgnoreCase);
        for (int i = 0; i < plan.Files.Count; i++)
        {
            var f = plan.Files[i];
            // so its files are not asked for one by one: a folder of 100,000 files spent seconds "Scanning" before a move
            // that is a single rename, and every copy of a new folder paid one more round trip per file on a share
            int cut = f.Relative.IndexOf('\\');
            if (cut > 0 && fresh.Contains(f.Relative[..cut])) continue;
            var target = new FileInfo(Path.Combine(job.Destination, f.Relative));
            if (target.Exists)
                plan.Conflicts.Add(new Conflict(i, f.Relative, f.Size, File.GetLastWriteTime(f.Source), target.Length, target.LastWriteTime));
            else if (first.TryGetValue(target.FullName, out var earlier))
            {
                plan.Conflicts.Add(new Conflict(i, f.Relative, f.Size, File.GetLastWriteTime(f.Source), plan.Files[earlier].Size, File.GetLastWriteTime(plan.Files[earlier].Source)));
                plan.InBatch = true;
            }
            else first[target.FullName] = i;
        }
        if (links > 0) job.Notes.Enqueue($"{links} shortcut(s) or junction(s) were left alone");
        return plan;
    }

    static bool SameVolume(string a, string b) => string.Equals(Path.GetPathRoot(a), Path.GetPathRoot(b), StringComparison.OrdinalIgnoreCase);

    static void Transfer(Job job, Plan plan, Choice choice)
    {
        // A move inside one volume is a rename: no bytes travel. Pause and Cancel are heard between items, and the
        // counts grow as each one goes (a folder counts all it holds); the card reads them at its own pace.
        if (job.IsMove && plan.Conflicts.Count == 0 && !job.Merged && job.Sources.All(s => SameVolume(s, job.Destination)))
        {
            foreach (var s in job.Sources)
            {
                while (job.Paused && !job.IsCancelled) Thread.Sleep(60);
                if (job.IsCancelled) return;
                if (!plan.PerSource.TryGetValue(s, out var holds)) continue; // the scan left it out, and said why
                var name = job.Names?.GetValueOrDefault(s) ?? Path.GetFileName(s.TrimEnd('\\'));
                var target = Path.Combine(job.Destination, name);
                job.Current = name;
                if (MoveFileEx(Long(s), Long(target), MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH))
                {
                    Interlocked.Add(ref job.DoneFiles, holds.Files);
                    Interlocked.Add(ref job.DoneBytes, holds.Bytes);
                    job.Arrived(s, target, moved: true);
                }
                else { job.Errors.Enqueue($"{name}: {LastError()}"); Interlocked.Add(ref job.FailedFiles, holds.Files); }
            }
            if (job.DoneFiles > 0) job.Notes.Enqueue("Moved within the same drive");
            return;
        }

        var conflicts = plan.Conflicts.ToDictionary(c => c.File);
        foreach (var d in plan.Dirs)
            try
            {
                var made = Path.Combine(job.Destination, d);
                if (Directory.Exists(made)) continue;
                Directory.CreateDirectory(made);
                job.MadeDir(made);
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { job.Errors.Enqueue($"{d}: {ex.Message}"); }

        var copied = new List<(string Source, string Target, long Size, string Relative)>();
        // where each file goes, decided first: a "Rename" target is picked before any copy runs beside it
        var work = new List<(FileEntry File, string Target, bool Overwrite)>();
        // every name this batch will use, so "Keep both" never hands the same "x (2).txt" to two files
        var taken = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        for (int i = 0; i < plan.Files.Count; i++)
        {
            var e = plan.Files[i];
            var target = Path.Combine(job.Destination, e.Relative);
            bool overwrite = false;
            if (conflicts.TryGetValue(i, out var c))
            {
                var ch = choice == Choice.Newer && c.SourceModified <= c.TargetModified ? Choice.Skip : choice;
                if (ch == Choice.Skip) { job.TotalBytes -= e.Size; job.TotalFiles--; job.SkippedFiles++; continue; }
                if (ch == Choice.Rename) target = UniqueName(target, taken); else overwrite = true;
            }
            taken.Add(target);
            work.Add((e, target, overwrite));
        }

        void One((FileEntry File, string Target, bool Overwrite) w)
        {
            var e = w.File;
            while (job.Paused && !job.IsCancelled) Thread.Sleep(60);
            if (job.IsCancelled) return;
            job.Current = e.Relative; job.CurrentSize = e.Size; job.CurrentDone = 0;
            Directory.CreateDirectory(Path.GetDirectoryName(w.Target));
            bool sameDiskMove = job.IsMove && SameVolume(e.Source, w.Target);
            string error = null;
            if (sameDiskMove)
            {
                if (MoveFileEx(Long(e.Source), Long(w.Target), MOVEFILE_COPY_ALLOWED | MOVEFILE_WRITE_THROUGH | (w.Overwrite ? MOVEFILE_REPLACE_EXISTING : 0)))
                    job.AddBytes(e.Size);
                else error = LastError();
            }
            else error = CopyOne(job, e.Source, w.Target, e.Size, w.Overwrite);
            if (ReferenceEquals(error, Stopped)) return; // cancelled inside the copy: the partial file is gone, nothing arrived
            // what arrived is counted and written down even when Cancel came just after: it is there, and Undo must know
            if (error == null)
            {
                Interlocked.Increment(ref job.DoneFiles);
                if (!sameDiskMove) lock (copied) copied.Add((e.Source, w.Target, e.Size, e.Relative));
                if (!w.Overwrite) job.Arrived(e.Source, w.Target, sameDiskMove);
            }
            else { job.Errors.Enqueue($"{e.Relative}: {error}"); Interlocked.Increment(ref job.FailedFiles); } // one bad file doesn't stop the other thousand
        }

        // 1.0.61: small files several at a time where both ends take it well (SSDs, network shares: a small file is mostly
        // waiting, on the drive or the network); on a spinning disk the heads would only jump between them, so one by one.
        // Big files always one by one: each already keeps the drive busy.
        // not when two files of the batch share a name: who goes first decides which one replaces the other
        bool together = job.Parallel && !plan.InBatch && Fast(job.Destination) && job.Sources.All(Fast);
        var small = together ? work.Where(w => w.File.Size < ParallelBelow).ToList() : new();
        if (small.Count > 1)
            System.Threading.Tasks.Parallel.ForEach(small, new ParallelOptions { MaxDegreeOfParallelism = ParallelWays }, (w, state) => { if (job.IsCancelled) state.Stop(); else One(w); });
        foreach (var w in small.Count > 1 ? work.Except(small) : work)
        {
            if (job.IsCancelled) return;
            One(w);
        }
        if (job.IsCancelled) return;

        var bad = job.Verify && !job.IsCancelled ? VerifyAll(job, copied) : new HashSet<string>();

        // Only now, with everything on the far side, does a cross-volume move delete anything —
        // and never a source whose copy failed verification.
        // Pause and Cancel are heard here too, between files: a source not removed yet simply stays (its copy is there,
        // and Undo, seeing the source still in place, takes back the copy rather than moving anything).
        if (job.IsMove && !job.IsCancelled)
        {
            foreach (var s in copied.Select(c => c.Source).Where(x => !bad.Contains(x)))
            {
                while (job.Paused && !job.IsCancelled) Thread.Sleep(60);
                if (job.IsCancelled) return;
                try { File.Delete(s); } catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { job.Errors.Enqueue($"{s}: not removed, {ex.Message}"); }
            }
            foreach (var s in job.Sources.Where(Directory.Exists)) RemoveEmptyTree(s);
        }
    }

    // Reads both copies back and compares xxHash3 digests. Returns the sources that don't match.
    static HashSet<string> VerifyAll(Job job, List<(string Source, string Target, long Size, string Relative)> files)
    {
        var bad = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        job.Phase = Phase.Verifying;
        job.DoneBytes = 0;
        job.TotalBytes = files.Sum(f => f.Size) * 2; // both copies are read
        foreach (var f in files)
        {
            if (job.IsCancelled) break;
            job.Current = f.Relative; job.CurrentSize = f.Size * 2; job.CurrentDone = 0;
            try
            {
                var a = Digest(job, f.Source);
                var b = Digest(job, f.Target);
                if (a == null || b == null) break; // cancelled midway: says nothing either way
                if (a != b) { bad.Add(f.Source); job.Errors.Enqueue($"{f.Relative}: copy does not match the source"); }
            }
            catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
            {
                bad.Add(f.Source);
                job.Errors.Enqueue($"{f.Relative}: could not verify, {ex.Message}");
            }
        }
        return bad;
    }

    static ulong? Digest(Job job, string path)
    {
        var hasher = new System.IO.Hashing.XxHash3();
        var buffer = new byte[1024 * 1024];
        using var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.Read, 1, FileOptions.SequentialScan);
        int n;
        while ((n = fs.Read(buffer, 0, buffer.Length)) > 0)
        {
            if (job.IsCancelled) return null;
            while (job.Paused) Thread.Sleep(60);
            hasher.Append(buffer.AsSpan(0, n));
            job.AddBytes(n);
        }
        return hasher.GetCurrentHashAsUInt64();
    }

    static void RemoveEmptyTree(string root)
    {
        try
        {
            // A junction or folder link was left alone by the copy. Walking into it would delete empty
            // folders in whatever it points to, and deleting it would lose the link: it stays, and so
            // does the folder holding it.
            if (File.GetAttributes(root).HasFlag(FileAttributes.ReparsePoint)) return;
            foreach (var d in Directory.GetDirectories(root)) RemoveEmptyTree(d);
            Directory.Delete(root); // throws if something was left (skipped/failed files) — then it stays
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { }
    }

    /// "x (2).txt", "x (3).txt"… the first free on disk and not already given to another file of the batch.
    internal static string UniqueName(string target, HashSet<string> taken)
    {
        string dir = Path.GetDirectoryName(target), stem = Path.GetFileNameWithoutExtension(target), ext = Path.GetExtension(target);
        for (int n = 2; n < 100000; n++)
        {
            var candidate = Path.Combine(dir, $"{stem} ({n}){ext}");
            if (!taken.Contains(candidate) && !File.Exists(candidate) && !Directory.Exists(candidate)) return candidate;
        }
        return target;
    }

    /// What an item looks like now, to tell it from something put in its place later: a file by its size and last
    /// write, a folder by when it was made. 0 when it isn't there.
    public static long Stamp(string path)
    {
        try
        {
            var f = new FileInfo(path);
            if (f.Exists) return unchecked(f.LastWriteTimeUtc.Ticks * 1_000_003 + f.Length);
            var d = new DirectoryInfo(path);
            return d.Exists ? d.CreationTimeUtc.Ticks : 0;
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ArgumentException) { return 0; }
    }

    static readonly string Stopped = new("cancelled"); // CopyOne's answer when Cancel stopped it midway (compared by reference)

    /// Explorer's name for a duplicate beside the original: "a - Copy.txt", then "a - Copy (2).txt"; a folder keeps
    /// its dots ("v1.2 - Copy").
    internal static string CopyName(string path, bool folder)
    {
        string dir = Path.GetDirectoryName(path), name = Path.GetFileName(path);
        string stem = folder ? name : Path.GetFileNameWithoutExtension(name), ext = folder ? "" : Path.GetExtension(name);
        for (int n = 1; n < 10000; n++)
        {
            var candidate = Path.Combine(dir, $"{stem} - Copy{(n > 1 ? $" ({n})" : "")}{ext}");
            if (!File.Exists(candidate) && !Directory.Exists(candidate)) return candidate;
        }
        return path;
    }

    // ---- several at once: on which drives ----
    internal const long ParallelBelow = 16L * 1024 * 1024;
    internal const int ParallelWays = 4; // ponytail: fixed; measured on NVMe and a 1 GbE NAS, tune per drive if it ever matters
    static readonly System.Collections.Concurrent.ConcurrentDictionary<string, bool> fast = new(StringComparer.OrdinalIgnoreCase);

    /// A network path, or a drive Windows says has no seek penalty (SSD, NVMe). A spinning disk, or one Windows won't
    /// say about, is not.
    internal static bool Fast(string path)
    {
        if (path.StartsWith(@"\\")) return true;
        var root = Path.GetPathRoot(path);
        if (string.IsNullOrEmpty(root)) return false;
        return fast.GetOrAdd(root, r =>
        {
            try { if (new DriveInfo(r).DriveType == DriveType.Network) return true; } catch (ArgumentException) { return false; }
            using var h = CreateFile($@"\\.\{r.TrimEnd('\\')}", 0, 3 /* read | write sharing */, IntPtr.Zero, 3 /* OPEN_EXISTING */, 0, IntPtr.Zero);
            if (h.IsInvalid) return false;
            var query = new STORAGE_PROPERTY_QUERY { PropertyId = 7 /* StorageDeviceSeekPenaltyProperty */ };
            return DeviceIoControl(h, IOCTL_STORAGE_QUERY_PROPERTY, ref query, Marshal.SizeOf<STORAGE_PROPERTY_QUERY>(), out var seek, Marshal.SizeOf<DEVICE_SEEK_PENALTY_DESCRIPTOR>(), out _, IntPtr.Zero)
                   && seek.IncursSeekPenalty == 0;
        });
    }

    const uint IOCTL_STORAGE_QUERY_PROPERTY = 0x2D1400;
    [StructLayout(LayoutKind.Sequential)] struct STORAGE_PROPERTY_QUERY { public int PropertyId, QueryType; public byte Extra; }
    [StructLayout(LayoutKind.Sequential)] struct DEVICE_SEEK_PENALTY_DESCRIPTOR { public uint Version, Size; public byte IncursSeekPenalty; }
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern Microsoft.Win32.SafeHandles.SafeFileHandle CreateFile(string name, uint access, uint share, IntPtr security, uint disposition, uint flags, IntPtr template);
    [DllImport("kernel32.dll", SetLastError = true)]
    static extern bool DeviceIoControl(Microsoft.Win32.SafeHandles.SafeFileHandle h, uint code, ref STORAGE_PROPERTY_QUERY input, int inSize, out DEVICE_SEEK_PENALTY_DESCRIPTOR output, int outSize, out int returned, IntPtr overlapped);

    // ---- CopyFileExW ----
    const uint COPY_FILE_FAIL_IF_EXISTS = 0x1, COPY_FILE_NO_BUFFERING = 0x1000;
    const long UnbufferedThreshold = 64L * 1024 * 1024; // big files bypass the cache instead of evicting everything else
    const uint PROGRESS_CONTINUE = 0, PROGRESS_CANCEL = 1;
    const uint MOVEFILE_REPLACE_EXISTING = 0x1, MOVEFILE_COPY_ALLOWED = 0x2, MOVEFILE_WRITE_THROUGH = 0x8;

    delegate uint ProgressRoutine(long total, long transferred, long streamSize, long streamTransferred, uint stream, uint reason, IntPtr src, IntPtr dst, IntPtr data);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool CopyFileEx(string src, string dst, ProgressRoutine progress, IntPtr data, IntPtr cancel, uint flags);
    [DllImport("kernel32.dll", CharSet = CharSet.Unicode, SetLastError = true)]
    static extern bool MoveFileEx(string src, string dst, uint flags);

    static string Long(string p) => p.StartsWith(@"\\?\") ? p : p.StartsWith(@"\\") ? @"\\?\UNC\" + p[2..] : @"\\?\" + p;
    static string LastError() => new Win32Exception(Marshal.GetLastWin32Error()).Message;

    static string CopyOne(Job job, string src, string dst, long size, bool overwrite)
    {
        long seen = 0;
        ProgressRoutine cb = (_, transferred, _, _, _, _, _, _, _) =>
        {
            if (transferred > seen) { job.AddBytes(transferred - seen); seen = transferred; }
            // Pause blocks inside the copy with both handles open; resume continues exactly here.
            while (job.Paused) Thread.Sleep(60);
            return job.IsCancelled ? PROGRESS_CANCEL : PROGRESS_CONTINUE;
        };
        uint flags = (overwrite ? 0 : COPY_FILE_FAIL_IF_EXISTS) | (size >= UnbufferedThreshold ? COPY_FILE_NO_BUFFERING : 0);
        bool ok = CopyFileEx(Long(src), Long(dst), cb, IntPtr.Zero, IntPtr.Zero, flags);
        var err = ok ? null : LastError();
        GC.KeepAlive(cb);
        if (!ok && job.IsCancelled)
        {
            try { File.Delete(dst); } catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { } // partial file
            return Stopped;
        }
        return err;
    }
}
