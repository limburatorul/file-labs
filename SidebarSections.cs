using System.IO;
using System.Windows;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Media;

namespace FileExplorer;

// The sidebar's three sections as panels: a header that collapses them, and drag-and-drop on that
// header to reorder. Order and collapsed state are remembered.
public partial class MainWindow
{
    // The content panels live in MainWindow.xaml; a section is just a header wrapped around one.
    (string Key, string Title, string Glyph, Panel Content)[] Sections => new[]
    {
        ("quick",     CurrentQuickList.Name, "", (Panel)QuickAccess), // the list shown (MainWindow.QuickLists)
        ("favorites", "Favorites",    "", (Panel)Favorites),
        ("drives",    "Drives",       "", (Panel)Drives),
        ("tree",      "Folders",      "", (Panel)FolderTree),
    };

    // ---- Folders: Explorer's navigation tree, loaded one level at a time as branches open ----
    void BuildFolderTree()
    {
        var tree = new TreeView { Background = Brushes.Transparent, BorderThickness = new(0), Foreground = Hex("#E8EEF6"), Margin = new(2, 0, 0, 0) };
        // The default TreeViewItem paints its selection with the system colours — a white block on this
        // dark sidebar. These are the brushes its template asks for.
        tree.Resources[SystemColors.HighlightBrushKey] = Hex("#404C8DFF");
        tree.Resources[SystemColors.HighlightTextBrushKey] = Hex("#F2F6FB");
        tree.Resources[SystemColors.InactiveSelectionHighlightBrushKey] = Hex("#26FFFFFF");
        tree.Resources[SystemColors.InactiveSelectionHighlightTextBrushKey] = Hex("#E8EEF6");
        // The tree's own ScrollViewer is never scrollable here (the tree is as tall as its content) but still
        // swallows every wheel notch, so the sidebar never scrolled with the pointer over Folders. Pass it on.
        tree.PreviewMouseWheel += (_, e) =>
        {
            e.Handled = true;
            FolderTree.RaiseEvent(new MouseWheelEventArgs(e.MouseDevice, e.Timestamp, e.Delta) { RoutedEvent = MouseWheelEvent, Source = tree });
        };
        FolderTree.Children.Add(tree);
        folderTree = tree; // its drives arrive with the first drive read (ShowDriveNodes)
    }

    TreeView folderTree;

    // Asking every drive whether it's ready, on the UI thread, held up startup by up to 1.3 s (seven NAS
    // shares and a USB disk, measured); the drive rows are read in the background anyway.
    void ShowDriveNodes()
    {
        folderTree.Items.Clear();
        foreach (var d in shownDrives)
            folderTree.Items.Add(TreeNode(d.Name, d.Name.TrimEnd('\\') + (d.VolumeLabel != "" ? "  " + d.VolumeLabel : "")));
    }

    TreeViewItem TreeNode(string path, string label)
    {
        var header = new StackPanel { Orientation = Orientation.Horizontal };
        header.Children.Add(ShellIcon(path, "", 16, new(0, 0, 7, 0)));
        header.Children.Add(new TextBlock { Text = label, VerticalAlignment = VerticalAlignment.Center });
        var node = new TreeViewItem { Header = header, Tag = path, Foreground = Hex("#E8EEF6"), Padding = new(2, 3, 4, 3) };
        node.Items.Add("…"); // placeholder so the expander shows; replaced on first open
        node.Expanded += async (_, e) =>
        {
            e.Handled = true; // Expanded bubbles up to the parent nodes
            if (node.Items.Count != 1 || node.Items[0] is not string) return;
            var skip = Settings.ShowHidden ? FileAttributes.System : FileAttributes.Hidden | FileAttributes.System;
            var subs = await Task.Run(() =>
            {
                try { return Directory.EnumerateDirectories(path, "*", new EnumerationOptions { IgnoreInaccessible = true, AttributesToSkip = skip }).OrderBy(p => p, ExplorerOrder.Instance).Take(2000).ToList(); }
                catch (Exception ex) when (ex is IOException or UnauthorizedAccessException) { return new List<string>(); }
            });
            node.Items.Clear();
            foreach (var s in subs) node.Items.Add(TreeNode(s, Path.GetFileName(s)));
        };
        // clicking a row opens that folder in the active pane; the arrow only expands
        node.Selected += (_, e) => { e.Handled = true; if (node.IsSelected) active.Navigate(path); };
        node.PreviewMouseDown += (_, e) =>
        {
            if (e.ChangedButton != MouseButton.Middle || FindNode(e.OriginalSource as DependencyObject) != node) return;
            active.OpenInBackgroundTab(path);
            e.Handled = true;
        };
        // Windows' own menu for the drive or folder, as for a drive in Drives
        node.MouseRightButtonUp += (_, e) =>
        {
            if (FindNode(e.OriginalSource as DependencyObject) != node) return;
            e.Handled = true;
            ShellMenu.Show(this, Path.GetDirectoryName(path) ?? path, new[] { path }, rename: false);
        };
        return node;
    }

    static TreeViewItem FindNode(DependencyObject d)
    {
        while (d != null && d is not TreeViewItem) d = d is Visual ? VisualTreeHelper.GetParent(d) : LogicalTreeHelper.GetParent(d);
        return d as TreeViewItem;
    }

    internal void BuildSidebar()
    {
        // One drop target for the whole sidebar. Per-section DragEnter/DragLeave flickered: those fire
        // again for every child the pointer crosses inside a section.
        if (!SidebarHost.AllowDrop)
        {
            SidebarHost.AllowDrop = true;
            SidebarHost.DragOver += Sidebar_DragOver;
            // DragLeave bubbles up from every child the pointer crosses, so it only counts when the
            // pointer is really outside the sidebar — otherwise the line blinked off and on again.
            SidebarHost.DragLeave += (_, e) =>
            {
                var p = e.GetPosition(SidebarHost);
                if (p.X < 0 || p.Y < 0 || p.X > SidebarHost.ActualWidth || p.Y > SidebarHost.ActualHeight) { Highlight(null); pinDrop = -1; }
            };
            SidebarHost.Drop += Sidebar_Drop;
        }
        SidebarHost.Children.Clear();
        var known = Sections.ToDictionary(s => s.Key);
        // saved order first, then anything it doesn't mention (a section added in a later version)
        var order = Settings.SidebarOrder.Where(known.ContainsKey)
            .Concat(Sections.Select(s => s.Key).Where(k => !Settings.SidebarOrder.Contains(k))).ToList();
        Settings.SidebarOrder = order;
        // Settings → Layout: sections left out, and single places in Favorites
        foreach (var key in order) if (!Settings.SidebarHidden.Contains(key)) SidebarHost.Children.Add(SectionPanel(known[key]));
        foreach (var place in Favorites.Children.OfType<Button>()) place.Visibility = Settings.SidebarHidden.Contains(place.Uid) ? Visibility.Collapsed : Visibility.Visible;
    }

    /// What Settings → Layout can leave out of the sidebar: the sections, then the places in Favorites.
    internal IEnumerable<(string Key, string Title)> SidebarParts =>
        Sections.Select(s => (s.Key, s.Key == "quick" ? "Quick access" : s.Title))
            .Concat(Favorites.Children.OfType<Button>().Select(b => (b.Uid, "  " + b.Uid)));

    FrameworkElement SectionPanel((string Key, string Title, string Glyph, Panel Content) section)
    {
        bool collapsed = Settings.SidebarCollapsed.Contains(section.Key);

        var chevron = new TextBlock
        {
            Text = collapsed ? "" : "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 9,
            Foreground = Hex("#8A97AA"), Margin = new(0, 1, 7, 0), VerticalAlignment = VerticalAlignment.Center,
        };
        var title = new TextBlock { Text = section.Title, Foreground = (Brush)FindResource("Muted"), FontSize = 11, VerticalAlignment = VerticalAlignment.Center };
        if (Themes.Current.SideCaps) { title.Text = section.Title.ToUpperInvariant(); title.FontWeight = FontWeights.Bold; }
        else if (Themes.Current.SideCard is { A: 0 }) title.FontWeight = FontWeights.SemiBold; // no card around the group: its name carries it
        var grip = new TextBlock
        {
            Text = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 11, Foreground = Hex("#59FFFFFF"),
            VerticalAlignment = VerticalAlignment.Center, HorizontalAlignment = HorizontalAlignment.Right, Opacity = 0,
        };

        var headerRow = new DockPanel();
        DockPanel.SetDock(grip, Dock.Right);
        headerRow.Children.Add(grip);
        if (section.Key == "quick")
        {
            // Quick access lists (1.0.51): switch, add, rename, reorder and delete them from here, or by right-clicking the header
            var lists = new TextBlock
            {
                Text = "", FontFamily = new FontFamily("Segoe Fluent Icons, Segoe MDL2 Assets"), FontSize = 10, Foreground = Hex("#8A97AA"), Padding = new(6, 2, 6, 2),
                VerticalAlignment = VerticalAlignment.Center, Background = Brushes.Transparent, ToolTip = "Quick access lists: switch, add, rename, reorder, delete",
            };
            DockPanel.SetDock(lists, Dock.Right);
            lists.MouseLeftButtonDown += (_, e) => { e.Handled = true; var m = QuickListsMenu(); m.PlacementTarget = lists; m.Placement = System.Windows.Controls.Primitives.PlacementMode.Bottom; m.IsOpen = true; };
            headerRow.Children.Add(lists);
        }
        headerRow.Children.Add(chevron);
        headerRow.Children.Add(title);

        // Hover is a style trigger, not code: setting Background on every MouseEnter/MouseLeave made
        // the panel under the pointer flicker as the mouse crossed the header's children.
        var header = new Border { Child = headerRow, Padding = new(8, 5, 6, 5), Cursor = Cursors.Hand, Style = (Style)FindResource("SidebarHeader") };
        grip.SetBinding(UIElement.OpacityProperty, new System.Windows.Data.Binding("IsMouseOver")
        {
            RelativeSource = new System.Windows.Data.RelativeSource(System.Windows.Data.RelativeSourceMode.FindAncestor, typeof(Border), 1),
            Converter = new BoolToOpacity(),
        });

        section.Content.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        if (section.Key == "quick") QuickHint.Visibility = collapsed ? Visibility.Collapsed : QuickHint.Visibility;

        var body = new StackPanel();
        body.Children.Add(header);
        if (section.Content.Parent is Panel old) old.Children.Remove(section.Content);
        body.Children.Add(section.Content);
        if (section.Key == "quick")
        {
            if (QuickHint.Parent is Panel hintParent) hintParent.Children.Remove(QuickHint);
            body.Children.Add(QuickHint);
        }

        var wrapper = new Border
        {
            Child = body, Tag = section.Key, CornerRadius = new(7),
            BorderThickness = new(1), BorderBrush = Themes.Current.SideCard is { A: 0 } ? Brushes.Transparent : Hex("#16FFFFFF"), Background = Themes.Current.SideCard is Color card ? new SolidColorBrush(card) : Hex("#08FFFFFF"), Margin = new(0, 0, 0, Themes.Current.SideCard is { A: 0 } ? 12 : 8), Padding = new(2, 2, 2, 4),
        };

        header.MouseLeftButtonDown += (_, e) => { dragFrom = e.GetPosition(SidebarHost); dragKey = section.Key; };
        header.MouseMove += (_, e) =>
        {
            if (dragKey != section.Key || e.LeftButton != MouseButtonState.Pressed) return;
            var d = e.GetPosition(SidebarHost) - dragFrom;
            if (Math.Abs(d.Y) < SystemParameters.MinimumVerticalDragDistance) return;
            dragKey = null;
            DragDrop.DoDragDrop(wrapper, new DataObject("FileLabsSection", section.Key), DragDropEffects.Move);
        };
        if (section.Key == "quick") header.MouseRightButtonUp += (_, e) => { e.Handled = true; var m = QuickListsMenu(); m.PlacementTarget = header; m.IsOpen = true; };
        header.MouseLeftButtonUp += (_, e) =>
        {
            if (dragKey != section.Key) return; // a plain click: collapse or expand
            dragKey = null;
            Toggle(section.Key, section.Content, chevron);
        };

        return wrapper;
    }

    Border dropTarget;
    bool dropAfter;

    // Which section the pointer is over, and which half of it.
    (Border Target, bool After) SectionAt(DragEventArgs e)
    {
        var y = e.GetPosition(SidebarHost).Y;
        foreach (Border child in SidebarHost.Children)
        {
            var top = child.TranslatePoint(new Point(0, 0), SidebarHost).Y;
            if (y < top + child.ActualHeight) return (child, y > top + child.ActualHeight / 2);
        }
        return SidebarHost.Children.Count > 0 ? ((Border)SidebarHost.Children[^1], true) : (null, false);
    }

    void Sidebar_DragOver(object s, DragEventArgs e)
    {
        if (e.Data.GetDataPresent("FileLabsPin")) { e.Effects = DragDropEffects.Move; e.Handled = true; PinDropAt(e); return; }
        // a folder, a shortcut to one, or a tab, over Quick access: pinned where the line shows (Rico, 1.0.61)
        if (OverQuickAccess(e) && FoldersToPin(e).Count > 0) { e.Effects = DragDropEffects.Link; e.Handled = true; PinDropAt(e); return; }
        e.Effects = e.Data.GetDataPresent("FileLabsSection") ? DragDropEffects.Move : DragDropEffects.None;
        e.Handled = true;
        if (e.Effects == DragDropEffects.None) { Highlight(null); return; }
        var (target, after) = SectionAt(e);
        if (target == dropTarget && after == dropAfter) return; // nothing changed: leave the visuals alone
        dropAfter = after;
        Highlight(target);
    }

    // A line drawn over the sidebar where the section would land. Nothing in the list changes size,
    // so the sections cannot shift under the pointer and re-trigger the hit test — that was the flicker.
    void Highlight(Border target)
    {
        dropTarget = target;
        if (target == null) { DropLine.Visibility = Visibility.Collapsed; return; }
        // centre the line in the gap between two panels, which is where the dragged one will go
        var top = target.TranslatePoint(new Point(0, 0), SidebarHost).Y;
        double gap = target.Margin.Bottom / 2;
        double y = dropAfter ? top + target.ActualHeight + gap : top - gap;
        Canvas.SetTop(DropLine, Math.Max(0, y - DropLine.Height / 2));
        Canvas.SetLeft(DropLine, 2);
        DropLine.Width = Math.Max(0, SidebarHost.ActualWidth - 4);
        DropLine.Visibility = Visibility.Visible;
    }

    // ---- Quick access: a pinned folder dragged up or down its own list ----
    int pinDrop = -1;

    void PinDropAt(DragEventArgs e)
    {
        var y = e.GetPosition(QuickAccess).Y;
        int at = QuickAccess.Children.Count;
        for (int i = 0; i < QuickAccess.Children.Count; i++)
        {
            var c = (FrameworkElement)QuickAccess.Children[i];
            if (y < c.TranslatePoint(new Point(0, 0), QuickAccess).Y + c.ActualHeight / 2) { at = i; break; }
        }
        if (at == pinDrop) return; // only on change, or the line flickers
        pinDrop = at;
        if (QuickAccess.Children.Count == 0) return;
        var edge = at < QuickAccess.Children.Count ? (FrameworkElement)QuickAccess.Children[at] : (FrameworkElement)QuickAccess.Children[^1];
        var top = edge.TranslatePoint(new Point(0, 0), SidebarHost).Y + (at < QuickAccess.Children.Count ? 0 : edge.ActualHeight);
        Canvas.SetTop(DropLine, Math.Max(0, top - DropLine.Height / 2));
        Canvas.SetLeft(DropLine, 6);
        DropLine.Width = Math.Max(0, SidebarHost.ActualWidth - 12);
        DropLine.Visibility = Visibility.Visible;
    }

    bool OverQuickAccess(DragEventArgs e) =>
        SidebarHost.Children.OfType<Border>().FirstOrDefault(b => b.Tag as string == "quick") is { } section
        && new Rect(section.RenderSize).Contains(e.GetPosition(section));

    /// The folders a drag carries that aren't pinned yet: folders, the folders shortcuts open, a File Labs tab's folder.
    List<string> FoldersToPin(DragEventArgs e)
    {
        var found = new List<string>();
        if (e.Data.GetData("FileLabsFolder") is string tab && !PaneView.IsVirtual(tab)) found.Add(tab);
        if (e.Data.GetData(DataFormats.FileDrop) is string[] files)
            foreach (var f in files.Take(50))
                if (Directory.Exists(f)) found.Add(f);
                else if (f.EndsWith(".lnk", StringComparison.OrdinalIgnoreCase) && ShortcutTarget(f) is { } t && t != f && Directory.Exists(t)) found.Add(t);
        return found.Where(f => !pinned.Contains(f, StringComparer.OrdinalIgnoreCase)).Distinct(StringComparer.OrdinalIgnoreCase).ToList();
    }

    void Sidebar_Drop(object s, DragEventArgs e)
    {
        if (!e.Data.GetDataPresent("FileLabsPin") && OverQuickAccess(e) && FoldersToPin(e) is { Count: > 0 } add)
        {
            int place = pinDrop < 0 ? pinned.Count : Math.Min(pinDrop, pinned.Count);
            pinDrop = -1;
            Highlight(null);
            e.Effects = DragDropEffects.Link; // nothing moves: the source keeps its files, the tab stays where it was
            e.Handled = true;
            pinned.InsertRange(place, add);
            SaveQuickAccess();
            Status.Text = $"Pinned {string.Join(", ", add.Select(a => Path.GetFileName(a.TrimEnd('\\')) is { Length: > 0 } n ? n : a))} to {CurrentQuickList.Name}";
            return;
        }
        if (e.Data.GetData("FileLabsPin") is string pin)
        {
            int to = pinDrop, from = pinned.IndexOf(pin);
            pinDrop = -1;
            Highlight(null);
            e.Handled = true;
            if (from < 0 || to < 0 || to == from || to == from + 1) return;
            pinned.RemoveAt(from);
            pinned.Insert(to > from ? to - 1 : to, pin);
            SaveQuickAccess();
            return;
        }
        var target = dropTarget;
        bool after = dropAfter;
        Highlight(null);
        if (e.Data.GetData("FileLabsSection") is not string moved || target?.Tag is not string onto || moved == onto) return;
        Settings.SidebarOrder.Remove(moved);
        int at = Settings.SidebarOrder.IndexOf(onto) + (after ? 1 : 0);
        Settings.SidebarOrder.Insert(Math.Clamp(at, 0, Settings.SidebarOrder.Count), moved);
        Settings.Save();
        BuildSidebar();
        e.Handled = true;
    }

    // 0 when the header isn't hovered, 1 when it is — for the drag grip.
    class BoolToOpacity : System.Windows.Data.IValueConverter
    {
        public object Convert(object v, Type t, object p, System.Globalization.CultureInfo c) => v is true ? 1.0 : 0.0;
        public object ConvertBack(object v, Type t, object p, System.Globalization.CultureInfo c) => throw new NotSupportedException();
    }

    Point dragFrom;
    string dragKey;

    void Toggle(string key, Panel content, TextBlock chevron)
    {
        bool collapsed = !Settings.SidebarCollapsed.Remove(key);
        if (collapsed) Settings.SidebarCollapsed.Add(key);
        content.Visibility = collapsed ? Visibility.Collapsed : Visibility.Visible;
        if (!collapsed) Motion.Enter(content, ms: 160); // unfolding: fade the contents in rather than having them appear mid-list
        if (key == "quick") QuickHint.Visibility = collapsed || pinned.Count > 0 ? Visibility.Collapsed : Visibility.Visible;
        chevron.Text = collapsed ? "" : "";
        Settings.Save();
    }
}
