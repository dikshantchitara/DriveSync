using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Net;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Windows.Forms;

namespace DriveSyncApp
{
    internal static partial class Program
    {
        private static readonly UTF8Encoding Utf8NoBom = new UTF8Encoding(false);

        [ComImport, Guid("DCB00C01-570F-4A9B-8D69-199FDBA5723B")]
        private class NetworkListManagerCom { }

        [ComImport, Guid("DCB0000A-570F-4A9B-8D69-199FDBA5723B"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
        private interface INetworkCostManager
        {
            void GetCost(out uint cost, IntPtr destinationIPAddress);
        }

        private static void ResolveAppPaths()
        {
            string exeDir = "";
            try { exeDir = Path.GetDirectoryName(Application.ExecutablePath) ?? ""; } catch { }
            if (string.IsNullOrEmpty(exeDir)) exeDir = AppDomain.CurrentDomain.BaseDirectory ?? "";
            bool portable = File.Exists(Path.Combine(exeDir, "config.json"))
                || File.Exists(Path.Combine(exeDir, "portable.txt"))
                || Directory.Exists(Path.Combine(exeDir, "ui"));
            string root = portable
                ? exeDir
                : Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData), "DriveSync");
            try { Directory.CreateDirectory(root); }
            catch { root = exeDir; }
            BaseDir = root;
            string uiBeside = Path.Combine(exeDir, "ui");
            UiDir = Directory.Exists(Path.Combine(root, "ui")) ? Path.Combine(root, "ui") : uiBeside;
            LogsDir = Path.Combine(root, "logs");
            ConfigPath = Path.Combine(root, "config.json");
            ExcludePath = Path.Combine(root, "exclude.txt");
            UiProfileDir = Path.Combine(root, "ui_profile");
            SummaryPath = Path.Combine(LogsDir, "last_summary.json");
            SessionLogPath = Path.Combine(LogsDir, "sync_session.jsonl");
            CheckpointPath = Path.Combine(LogsDir, "checkpoint.json");
            HistoryPath = Path.Combine(LogsDir, "history.json");
            try { Directory.CreateDirectory(LogsDir); } catch { }
        }

        private static bool FileStartsWithBom(string path)
        {
            try
            {
                using (var fs = File.OpenRead(path))
                {
                    if (fs.Length < 3) return false;
                    return fs.ReadByte() == 0xEF && fs.ReadByte() == 0xBB && fs.ReadByte() == 0xBF;
                }
            }
            catch { return false; }
        }

        private static string CanonicalExcludeRule(string line)
        {
            string t = (line ?? "").Trim().TrimStart('\uFEFF');
            if (t.Length == 0 || t.StartsWith("#")) return t;
            if (string.Equals(t, "**/.venv/**", StringComparison.OrdinalIgnoreCase)) return "**/.venv*/**";
            if (t.StartsWith("**/")) return t;
            string body = t;
            if (body.EndsWith("/**")) body = body.Substring(0, body.Length - 3);
            switch (body.ToLowerInvariant())
            {
                case "node_modules": return "**/node_modules/**";
                case ".venv": return "**/.venv*/**";
                case "venv": return "**/venv/**";
                case ".git": return "**/.git/**";
                case ".next": return "**/.next/**";
                case "__pycache__": return "**/__pycache__/**";
                case ".tmp.driveupload": return "**/.tmp.driveupload/**";
                default: return t;
            }
        }

        private static string NormalizeExcludeText(string text)
        {
            bool fresh = string.IsNullOrWhiteSpace(text);
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var lines = new List<string>();
            if (!fresh)
            {
                foreach (string raw in text.Replace("\r\n", "\n").Replace('\r', '\n').Split('\n'))
                {
                    string line = CanonicalExcludeRule(raw);
                    if (line.Length == 0) continue;
                    if (!seen.Add(line)) continue;
                    lines.Add(line);
                }
            }
            if (fresh)
            {
                string[] defaults = {
                    "**/node_modules/**", "**/.venv*/**", "**/venv/**", "**/.git/**", "**/.next/**",
                    "**/__pycache__/**", "**/.tmp.driveupload/**", "Thumbs.db", "desktop.ini"
                };
                foreach (string d in defaults) if (seen.Add(d)) lines.Add(d);
            }
            return string.Join(Environment.NewLine, lines.ToArray()) + Environment.NewLine;
        }

        private static int BufferMbFor(int transfers)
        {
            return transfers > 16 ? 8 : 16;
        }

        private static string NormalizeOrderBy(string value)
        {
            string o = (value ?? "").Trim().ToLowerInvariant();
            if (o == "none") return "none";
            if (o == "mixed" || o == "size,mixed") return "mixed";
            if (o == "size,ascending" || o == "ascending") return "size,ascending";
            return "size,descending";
        }

        private static string OrderByArg()
        {
            string o = NormalizeOrderBy(string.IsNullOrEmpty(_config.orderBy) ? "size,descending" : _config.orderBy);
            if (o == "none") return "";
            if (o == "mixed") return " --order-by size,mixed";
            if (o == "size,ascending") return " --order-by size,ascending";
            return " --order-by size,descending";
        }

        private static string NormalizeCompare(string value)
        {
            string c = (value ?? "").Trim().ToLowerInvariant();
            if (c == "size" || c == "size-only" || c == "sizeonly") return "size";
            if (c == "checksum" || c == "md5" || c == "hash" || c == "size+checksum" || c == "size+md5") return "checksum";
            return "modtime";
        }

        private static string CompareLabel()
        {
            string mode = NormalizeCompare(_config.compareMode);
            if (mode == "checksum") return "size+md5";
            if (mode == "size") return "size-only";
            return "size+modtime";
        }

        private static string CompareArg()
        {
            string mode = NormalizeCompare(_config.compareMode);
            if (mode == "checksum") return " --checksum";
            if (mode == "size") return " --size-only";
            return "";
        }

        private static bool InQuietHours()
        {
            if (!_config.quietHours) return false;
            int hour = DateTime.Now.Hour;
            int start = _config.quietStartHour;
            int end = _config.quietEndHour;
            if (start == end) return true;
            if (start < end) return hour >= start && hour < end;
            return hour >= start || hour < end;
        }

        private static int EffectiveBwLimitMb()
        {
            int cap = _config.bwlimitMb < 0 ? 0 : _config.bwlimitMb;
            if (InQuietHours())
            {
                int quiet = _config.quietBwlimitMb < 0 ? 0 : _config.quietBwlimitMb;
                if (cap == 0 || quiet < cap) cap = quiet;
            }
            return cap;
        }

        private static string BandwidthArg()
        {
            int cap = EffectiveBwLimitMb();
            return cap <= 0 ? " --bwlimit 0" : " --bwlimit " + cap + "M";
        }

        private static bool IsMeteredConnection()
        {
            try
            {
                var mgr = (INetworkCostManager)new NetworkListManagerCom();
                uint cost;
                mgr.GetCost(out cost, IntPtr.Zero);
                const uint metered = 2u | 4u | 0x10000u | 0x40000u | 0x80000u;
                return (cost & metered) != 0;
            }
            catch { return false; }
        }

        private static void RotateLogs()
        {
            try
            {
                Directory.CreateDirectory(LogsDir);
                TrimLog(SessionLogPath, 32L * 1024L * 1024L);
                TrimLog(Path.Combine(LogsDir, "backup_session.log"), 8L * 1024L * 1024L);
                string[] old = Directory.GetFiles(LogsDir, "rclone_*.jsonl");
                Array.Sort(old, StringComparer.OrdinalIgnoreCase);
                for (int i = 0; i < old.Length; i++)
                {
                    var info = new FileInfo(old[i]);
                    bool aged = info.LastWriteTimeUtc < DateTime.UtcNow.AddDays(-3);
                    bool huge = info.Length > 32L * 1024L * 1024L;
                    if (aged || huge || i < old.Length - 2)
                    {
                        try { info.Delete(); } catch { }
                    }
                }
            }
            catch { }
        }

        private static void TrimLog(string path, long maxBytes)
        {
            try
            {
                if (!File.Exists(path)) return;
                var info = new FileInfo(path);
                if (info.Length < maxBytes) return;
                string prev = path + ".prev";
                if (File.Exists(prev)) File.Delete(prev);
                File.Move(path, prev);
            }
            catch { }
        }

        private static void ExtractBundledRuntime()
        {
            string dir = "";
            try { dir = Path.GetDirectoryName(Application.ExecutablePath) ?? ""; } catch { return; }
            if (dir.Length == 0) return;
            ExtractResource("DriveSyncApp.runtime.Microsoft.Web.WebView2.Core.dll", Path.Combine(dir, "Microsoft.Web.WebView2.Core.dll"));
            ExtractResource("DriveSyncApp.runtime.Microsoft.Web.WebView2.WinForms.dll", Path.Combine(dir, "Microsoft.Web.WebView2.WinForms.dll"));
            ExtractResource("DriveSyncApp.runtime.WebView2Loader.dll", Path.Combine(dir, "WebView2Loader.dll"));
            ExtractResource("DriveSyncApp.runtime.rclone.exe", Path.Combine(dir, "rclone.exe"));
            // Mark the exe folder portable so a lone shared exe keeps config/logs beside itself.
            try
            {
                bool hasBundle = HasEmbeddedResource("DriveSyncApp.runtime.rclone.exe")
                    || HasEmbeddedResource("DriveSyncApp.ui.index.html");
                string marker = Path.Combine(dir, "portable.txt");
                if (hasBundle && !File.Exists(marker))
                {
                    File.WriteAllText(marker, "DriveSync portable mode. Keep this file next to DriveSync.exe." + Environment.NewLine, Utf8NoBom);
                }
            }
            catch { }
        }

        private static bool HasEmbeddedResource(string name)
        {
            try
            {
                using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream(name))
                    return stream != null;
            }
            catch { return false; }
        }

        private static void ExtractResource(string name, string dest)
        {
            try
            {
                if (File.Exists(dest)) return;
                using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream(name))
                {
                    if (stream == null) return;
                    using (var fs = File.Create(dest)) stream.CopyTo(fs);
                }
            }
            catch { }
        }

        private static string ExeDirectory()
        {
            try
            {
                string dir = Path.GetDirectoryName(Application.ExecutablePath);
                if (!string.IsNullOrEmpty(dir)) return dir;
            }
            catch { }
            return AppDomain.CurrentDomain.BaseDirectory ?? "";
        }

        private static string TryDownloadRclone()
        {
            try
            {
                if (string.IsNullOrEmpty(BaseDir)) return "";
                string dest = Path.Combine(BaseDir, "rclone.exe");
                if (File.Exists(dest)) return dest;
                string zip = Path.Combine(Path.GetTempPath(), "drivesync-rclone.zip");
                using (var client = new WebClient())
                {
                    client.DownloadFile("https://downloads.rclone.org/rclone-current-windows-amd64.zip", zip);
                }
                using (var zipStream = File.OpenRead(zip))
                using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Read))
                {
                    foreach (var entry in archive.Entries)
                    {
                        if (!entry.FullName.EndsWith("rclone.exe", StringComparison.OrdinalIgnoreCase)) continue;
                        using (Stream input = entry.Open())
                        using (Stream output = File.Create(dest)) input.CopyTo(output);
                        return dest;
                    }
                }
            }
            catch { }
            return "";
        }

        private static bool IsIgnoredWatchPath(string path)
        {
            if (string.IsNullOrEmpty(path)) return true;
            string p = path.Replace('/', '\\').ToLowerInvariant();
            string[] noise = new string[] {
                "\\node_modules\\", "\\.git\\", "\\.next\\", "\\__pycache__\\",
                "\\.venv", "\\venv\\", "\\.data\\", "\\.pytest_cache\\", "\\.ruff_cache\\",
                "\\dist\\", "\\build\\", ".egg-info\\", "\\thumbs.db", "\\desktop.ini",
                "\\.tmp.driveupload\\"
            };
            for (int i = 0; i < noise.Length; i++)
            {
                if (p.IndexOf(noise[i], StringComparison.Ordinal) >= 0) return true;
            }
            return false;
        }

        private static bool ShouldIgnoreWatchEvent(FolderMapping folder, string fullPath, List<string> patterns)
        {
            if (string.IsNullOrEmpty(fullPath)) return true;
            if (!string.IsNullOrEmpty(LogsDir))
            {
                try
                {
                    string logsFull = Path.GetFullPath(LogsDir).TrimEnd('\\') + "\\";
                    string candFull = Path.GetFullPath(fullPath);
                    if (candFull.StartsWith(logsFull, StringComparison.OrdinalIgnoreCase)) return true;
                }
                catch { }
            }
            if (IsIgnoredWatchPath(fullPath)) return true;
            if (folder != null && !string.IsNullOrEmpty(folder.localPath) && patterns != null && patterns.Count > 0)
            {
                string rel = StripOneRoot(fullPath, folder.localPath);
                if (rel.Length > 0 && IsExcludedRel(rel, patterns)) return true;
            }
            return false;
        }

        private static void InvalidateCheckpointFolder(FolderMapping folder)
        {
            if (folder == null) return;
            string key = FolderKey(folder);
            lock (StateLock)
            {
                if (_checkpoint != null && _checkpoint.done != null && _checkpoint.done.Count > 0)
                {
                    int removed = _checkpoint.done.RemoveAll(delegate(string d) {
                        return string.Equals(d, key, StringComparison.OrdinalIgnoreCase);
                    });
                    if (removed > 0 && _checkpoint.resumable) SaveCheckpointUnsafe();
                }
            }
        }

        private static void SetupFolderWatchers()
        {
            try
            {
                if (_watchTimer != null) { _watchTimer.Dispose(); _watchTimer = null; }
                foreach (FileSystemWatcher watcher in _folderWatchers)
                {
                    try { watcher.EnableRaisingEvents = false; watcher.Dispose(); } catch { }
                }
                _folderWatchers.Clear();
                if (!_config.watchFolders || _config.folders == null) return;
                var patterns = LoadExcludePatterns();
                foreach (FolderMapping folder in _config.folders)
                {
                    if (folder == null || !folder.enabled || string.IsNullOrEmpty(folder.localPath) || !Directory.Exists(folder.localPath)) continue;
                    FolderMapping captured = folder;
                    var watch = new FileSystemWatcher(folder.localPath);
                    watch.IncludeSubdirectories = true;
                    watch.NotifyFilter = NotifyFilters.FileName | NotifyFilters.DirectoryName | NotifyFilters.LastWrite | NotifyFilters.Size;
                    FileSystemEventHandler onChange = delegate(object sender, FileSystemEventArgs e)
                    {
                        if (e.ChangeType == WatcherChangeTypes.Deleted) return;
                        if (ShouldIgnoreWatchEvent(captured, e.FullPath, patterns)) return;
                        InvalidateCheckpointFolder(captured);
                        ScheduleWatchedSync();
                    };
                    watch.Created += onChange;
                    watch.Changed += onChange;
                    watch.Renamed += delegate(object sender, RenamedEventArgs e)
                    {
                        if (ShouldIgnoreWatchEvent(captured, e.FullPath, patterns)) return;
                        InvalidateCheckpointFolder(captured);
                        ScheduleWatchedSync();
                    };
                    watch.EnableRaisingEvents = true;
                    _folderWatchers.Add(watch);
                }
            }
            catch { }
        }

        private static void ScheduleWatchedSync()
        {
            try
            {
                if (_watchTimer != null) _watchTimer.Dispose();
                // 12s debounce: batch rapid multi-file saves while syncing edits promptly.
                _watchTimer = new System.Threading.Timer(delegate
                {
                    try
                    {
                        if (_shuttingDown || !_config.watchFolders) return;
                        if (_userHold || _stopRequested || AutoStartBlocked())
                        {
                            _watchRestart = false;
                            return;
                        }
                        if (_sync.running)
                        {
                            _watchRestart = true;
                            return;
                        }
                        _stopRequested = false;
                        StartSync(false, false, false);
                    }
                    catch { }
                }, null, 12000, Timeout.Infinite);
            }
            catch { }
        }

        private static Dictionary<string, object> PreviewStateObject()
        {
            lock (PreviewLock)
            {
                return new Dictionary<string, object> {
                    { "running", _preview.running },
                    { "path", _preview.path ?? "" },
                    { "files", _preview.files },
                    { "bytes", _preview.bytes },
                    { "capped", _preview.capped },
                    { "error", _preview.error ?? "" },
                    { "largest", _preview.largest ?? new List<string>() },
                    { "busiest", _preview.busiest ?? new List<string>() },
                    { "perFolder", _preview.perFolder ?? new List<string>() }
                };
            }
        }

        private static void BeginPreviewScan(string localPath)
        {
            var roots = new List<string>();
            if (!string.IsNullOrEmpty(localPath) && Directory.Exists(localPath)) roots.Add(localPath);
            else
            {
                lock (StateLock)
                {
                    if (_config.folders != null)
                    {
                        foreach (FolderMapping f in _config.folders)
                        {
                            if (f != null && f.enabled && Directory.Exists(f.localPath)) roots.Add(f.localPath);
                        }
                    }
                }
            }
            lock (PreviewLock)
            {
                _preview.running = true;
                _preview.path = roots.Count == 1 ? roots[0] : "All enabled folders";
                _preview.error = roots.Count == 0 ? "No folder to scan." : "";
                _preview.files = 0;
                _preview.bytes = 0;
                _preview.capped = false;
                _preview.largest = new List<string>();
                _preview.busiest = new List<string>();
                _preview.perFolder = new List<string>();
            }
            if (roots.Count == 0)
            {
                lock (PreviewLock) { _preview.running = false; }
                return;
            }
            ThreadPool.QueueUserWorkItem(delegate { RunPreviewScan(roots); });
        }

        private static void RunPreviewScan(List<string> roots)
        {
            try
            {
                var patterns = LoadExcludePatterns();
                long files = 0;
                long bytes = 0;
                bool capped = false;
                var sizeRank = new List<KeyValuePair<string, long>>();
                var countRank = new List<KeyValuePair<string, long>>();
                var perFolderList = new List<string>();
                foreach (string root in roots)
                {
                    long rootFiles = 0;
                    long rootBytes = 0;
                    string[] dirs;
                    try { dirs = Directory.GetDirectories(root); }
                    catch { continue; }
                    foreach (string dir in dirs)
                    {
                        string name = Path.GetFileName(dir);
                        if (IsExcludedRel(name, patterns)) continue;
                        long subFiles = 0;
                        long subBytes = 0;
                        WalkPreview(dir, name, patterns, ref subFiles, ref subBytes, ref files, ref capped);
                        files += subFiles;
                        bytes += subBytes;
                        rootFiles += subFiles;
                        rootBytes += subBytes;
                        sizeRank.Add(new KeyValuePair<string, long>(name, subBytes));
                        countRank.Add(new KeyValuePair<string, long>(name, subFiles));
                        if (capped) break;
                    }
                    if (!capped)
                    {
                        try
                        {
                            foreach (string file in Directory.GetFiles(root))
                            {
                                string name = Path.GetFileName(file);
                                if (IsExcludedRel(name, patterns)) continue;
                                files++;
                                rootFiles++;
                                long fLen = 0;
                                try { fLen = new FileInfo(file).Length; } catch { }
                                bytes += fLen;
                                rootBytes += fLen;
                            }
                        }
                        catch { }
                    }
                    perFolderList.Add(root + " — " + rootFiles + " files (" + FormatBytesShort(rootBytes) + ")");
                    if (capped) break;
                }
                sizeRank.Sort(delegate (KeyValuePair<string, long> a, KeyValuePair<string, long> b) { return b.Value.CompareTo(a.Value); });
                countRank.Sort(delegate (KeyValuePair<string, long> a, KeyValuePair<string, long> b) { return b.Value.CompareTo(a.Value); });
                lock (PreviewLock)
                {
                    _preview.running = false;
                    _preview.files = files;
                    _preview.bytes = bytes;
                    _preview.capped = capped;
                    _preview.largest = RankLines(sizeRank, true);
                    _preview.busiest = RankLines(countRank, false);
                    _preview.perFolder = perFolderList;
                }
            }
            catch (Exception ex)
            {
                lock (PreviewLock)
                {
                    _preview.running = false;
                    _preview.error = ex.Message;
                }
            }
        }

        private static void WalkPreview(string dir, string rel, List<string> patterns, ref long subFiles, ref long subBytes, ref long totalFiles, ref bool capped)
        {
            if (capped || totalFiles + subFiles > 250000) { capped = true; return; }
            string[] files;
            string[] dirs;
            try
            {
                files = Directory.GetFiles(dir);
                dirs = Directory.GetDirectories(dir);
            }
            catch { return; }
            foreach (string file in files)
            {
                string child = rel + "/" + Path.GetFileName(file);
                if (IsExcludedRel(child, patterns)) continue;
                subFiles++;
                try { subBytes += new FileInfo(file).Length; } catch { }
                if (totalFiles + subFiles > 250000) { capped = true; return; }
            }
            foreach (string childDir in dirs)
            {
                string child = rel + "/" + Path.GetFileName(childDir);
                if (IsExcludedRel(child, patterns)) continue;
                WalkPreview(childDir, child, patterns, ref subFiles, ref subBytes, ref totalFiles, ref capped);
                if (capped) return;
            }
        }

        private static List<string> RankLines(List<KeyValuePair<string, long>> rows, bool asBytes)
        {
            var list = new List<string>();
            int n = Math.Min(8, rows.Count);
            for (int i = 0; i < n; i++)
            {
                string amount = asBytes ? FormatBytesShort(rows[i].Value) : (rows[i].Value + " files");
                list.Add(rows[i].Key + " — " + amount);
            }
            return list;
        }

        private static Dictionary<string, object> DriveBrowserState()
        {
            lock (DriveListLock)
            {
                return new Dictionary<string, object> {
                    { "busy", _driveListBusy },
                    { "path", _driveListPath ?? "" },
                    { "error", _driveListError ?? "" },
                    { "items", _driveItems ?? new List<Dictionary<string, object>>() }
                };
            }
        }

        private static void BeginDriveList(string sub)
        {
            sub = (sub ?? "").Replace('\\', '/').Trim().Trim('/');
            if (sub.IndexOf("..") >= 0 || sub.IndexOf('"') >= 0)
            {
                lock (DriveListLock) { _driveListError = "That Drive path is not valid."; _driveListBusy = false; }
                return;
            }
            lock (DriveListLock)
            {
                _driveListBusy = true;
                _driveListPath = sub;
                _driveListError = "";
            }
            ThreadPool.QueueUserWorkItem(delegate
            {
                string remote;
                lock (StateLock) { remote = string.IsNullOrEmpty(_config.remote) ? "gdrive" : _config.remote; }
                string spec = remote + ":" + sub;
                string output;
                int code = RunRcloneExit("lsjson \"" + spec + "\" --max-depth 1", out output);
                var items = new List<Dictionary<string, object>>();
                string error = "";
                if (code != 0) error = TrimErr(output, code);
                else
                {
                    try
                    {
                        var arr = Json.Deserialize<System.Collections.ArrayList>(output ?? "[]");
                        if (arr != null)
                        {
                            foreach (object item in arr)
                            {
                                var row = item as Dictionary<string, object>;
                                if (row == null) continue;
                                items.Add(new Dictionary<string, object> {
                                    { "name", GetStr(row, "Name", GetStr(row, "name", "")) },
                                    { "path", GetStr(row, "Path", GetStr(row, "path", "")) },
                                    { "size", GetLong(row, "Size") == 0 ? GetLong(row, "size") : GetLong(row, "Size") },
                                    { "isDir", GetBool(row, "IsDir", GetBool(row, "isDir", false)) }
                                });
                            }
                        }
                    }
                    catch (Exception ex) { error = ex.Message; }
                }
                lock (DriveListLock)
                {
                    _driveItems = items;
                    _driveListError = error;
                    _driveListBusy = false;
                }
            });
        }

        private static bool StartFileDownload(string remotePath, string localDir, out string error)
        {
            error = null;
            remotePath = (remotePath ?? "").Replace('\\', '/').Trim().Trim('/');
            if (remotePath.Length == 0 || remotePath.IndexOf("..") >= 0 || remotePath.IndexOf('"') >= 0)
            {
                error = "Choose a file on Drive.";
                return false;
            }
            if (_backupRunning)
            {
                error = "A download is already running.";
                return false;
            }
            if (string.IsNullOrEmpty(localDir))
            {
                error = "Choose a folder on this PC.";
                return false;
            }
            try { localDir = Path.GetFullPath(localDir); Directory.CreateDirectory(localDir); }
            catch (Exception ex) { error = ex.Message; return false; }
            string remote;
            lock (StateLock) { remote = string.IsNullOrEmpty(_config.remote) ? "gdrive" : _config.remote; }
            string fileName = remotePath;
            int slash = fileName.LastIndexOf('/');
            if (slash >= 0) fileName = fileName.Substring(slash + 1);
            string dest = Path.Combine(localDir, fileName);
            _backupRunning = true;
            _backupError = false;
            _backupRemote = remotePath;
            _backupLocal = dest;
            _backupBytes = 0;
            _backupTotal = 0;
            _backupSpeed = 0;
            _backupStatus = "Downloading " + remotePath + ".";
            var thread = new Thread((ThreadStart)delegate
            {
                try
                {
                    string log = Path.Combine(LogsDir, "backup_session.log");
                    try { if (File.Exists(log)) File.Delete(log); } catch { }
                    string args = "copyto \"" + remote + ":" + remotePath + "\" \"" + dest + "\"" + CompareArg() + BandwidthArg()
                        + " --retries 8 --stats 2s --stats-one-line --log-level INFO --log-file \"" + log + "\"";
                    var psi = new ProcessStartInfo(_rclonePath, args);
                    psi.CreateNoWindow = true;
                    psi.UseShellExecute = false;
                    psi.WorkingDirectory = BaseDir;
                    using (var proc = Process.Start(psi))
                    {
                        _backupProc = proc;
                        while (!proc.HasExited) { ReadBackupProgress(log); Thread.Sleep(800); }
                        ReadBackupProgress(log);
                        _backupProc = null;
                        _backupError = proc.ExitCode != 0;
                        _backupStatus = proc.ExitCode == 0 ? "Saved " + dest + "." : "Download stopped with exit code " + proc.ExitCode + ".";
                    }
                }
                catch (Exception ex)
                {
                    _backupError = true;
                    _backupStatus = "Download failed. " + ex.Message;
                }
                finally { _backupRunning = false; }
            });
            thread.IsBackground = true;
            thread.Start();
            return true;
        }

        private static void CancelBackup()
        {
            try
            {
                var proc = _backupProc;
                if (proc != null && !proc.HasExited) proc.Kill();
            }
            catch { }
            _backupStatus = "Download cancelled.";
        }

        private static void ReadBackupProgress(string log)
        {
            try
            {
                if (!File.Exists(log)) return;
                string tail;
                using (var fs = new FileStream(log, FileMode.Open, FileAccess.Read, FileShare.ReadWrite))
                {
                    long start = Math.Max(0, fs.Length - 2500);
                    fs.Seek(start, SeekOrigin.Begin);
                    using (var sr = new StreamReader(fs)) tail = sr.ReadToEnd();
                }
                int mark = tail.LastIndexOf("Transferred:", StringComparison.OrdinalIgnoreCase);
                if (mark < 0) return;
                string line = tail.Substring(mark);
                int nl = line.IndexOf('\n');
                if (nl > 0) line = line.Substring(0, nl);
                var match = System.Text.RegularExpressions.Regex.Match(line, @"([\d.]+)\s*([KMGT]?i?B)\s*/\s*([\d.]+)\s*([KMGT]?i?B).*?([\d.]+)\s*([KMGT]?i?B)/s", System.Text.RegularExpressions.RegexOptions.IgnoreCase);
                if (!match.Success) return;
                _backupBytes = ParseRcloneSize(match.Groups[1].Value, match.Groups[2].Value);
                _backupTotal = ParseRcloneSize(match.Groups[3].Value, match.Groups[4].Value);
                _backupSpeed = ParseRcloneSize(match.Groups[5].Value, match.Groups[6].Value);
            }
            catch { }
        }

        private static long ParseRcloneSize(string number, string unit)
        {
            double n;
            if (!double.TryParse(number, System.Globalization.NumberStyles.Float, System.Globalization.CultureInfo.InvariantCulture, out n)) return 0;
            string u = (unit ?? "").ToUpperInvariant();
            double mul = 1;
            if (u.StartsWith("K")) mul = 1024;
            else if (u.StartsWith("M")) mul = 1024d * 1024d;
            else if (u.StartsWith("G")) mul = 1024d * 1024d * 1024d;
            else if (u.StartsWith("T")) mul = 1024d * 1024d * 1024d * 1024d;
            return (long)(n * mul);
        }

        private static long VfsCacheBytes()
        {
            if ((DateTime.UtcNow - _vfsCacheAt).TotalSeconds < 20 && _vfsCacheBytes >= 0) return _vfsCacheBytes;
            long total = 0;
            try
            {
                string dir = Path.Combine(BaseDir, "vfs-cache");
                if (Directory.Exists(dir)) total = FolderBytes(dir);
            }
            catch { }
            _vfsCacheBytes = total;
            _vfsCacheAt = DateTime.UtcNow;
            return total;
        }

        private static long FolderBytes(string dir)
        {
            long total = 0;
            try
            {
                foreach (string file in Directory.GetFiles(dir))
                {
                    try { total += new FileInfo(file).Length; } catch { }
                }
                foreach (string child in Directory.GetDirectories(dir)) total += FolderBytes(child);
            }
            catch { }
            return total;
        }

        private static string ClearVfsCache()
        {
            RefreshMountProcess(false);
            lock (MountLock)
            {
                if (_mountProcess != null && !_mountProcess.HasExited) return "Turn the drive letter off before clearing its cache.";
            }
            try
            {
                string dir = Path.Combine(BaseDir, "vfs-cache");
                if (Directory.Exists(dir)) Directory.Delete(dir, true);
                Directory.CreateDirectory(dir);
                _vfsCacheBytes = 0;
                _vfsCacheAt = DateTime.UtcNow;
                AddLog("notice", "Cleared the drive-letter cache.");
                return "";
            }
            catch (Exception ex) { return ex.Message; }
        }

        private static void MaybeStartNextFolder(List<FolderMapping> folders, int index, string remote, int transfers, int checkers, int chunkMb, int pacerMs, int tpsLimit, int minAge, bool dryRun)
        {
            if (!_config.pipelineFolders || dryRun) return;
            int next = index + 1;
            if (next >= folders.Count) return;
            FolderMapping fm = folders[next];
            if (fm == null || fm.archiveUpload) return;
            string key = FolderKey(fm);
            if (DoneContains(key)) return;
            if (_sideRclone != null && !_sideRclone.HasExited) return;
            int sideTransfers = Math.Min(4, Math.Max(1, transfers));
            int chunkUsed = EffectiveChunkMb(sideTransfers, chunkMb);
            string target = remote + ":" + fm.remotePath;
            string logFile = Path.Combine(LogsDir, "sync_side.jsonl");
            try { if (File.Exists(logFile)) File.Delete(logFile); } catch { }
            string args = BuildCopyArgs(fm.localPath, target, sideTransfers, Math.Min(checkers, 8), chunkUsed, pacerMs, tpsLimit, minAge, logFile, false, null, false);
            _sideFolderKey = key;
            var thread = new Thread((ThreadStart)delegate
            {
                try
                {
                    AddLog("info", "Preparing the next folder while this one uploads: " + fm.localPath);
                    var psi = new ProcessStartInfo(_rclonePath, args);
                    psi.CreateNoWindow = true;
                    psi.UseShellExecute = false;
                    psi.WorkingDirectory = BaseDir;
                    using (var proc = Process.Start(psi))
                    {
                        _sideRclone = proc;
                        proc.WaitForExit();
                        _sideRclone = null;
                        if (proc.ExitCode == 0 && !_stopRequested)
                        {
                            ConsumeSideFolderLog(logFile, fm.localPath);
                            MarkSideFolderDone(key);
                            AddLog("info", "Finished the overlapping folder " + fm.localPath + ".");
                        }
                    }
                }
                catch (Exception ex) { AddLog("notice", "Could not overlap the next folder. " + ex.Message); }
            });
            thread.IsBackground = true;
            thread.Start();
        }

        private static void WaitForSideFolder(string key)
        {
            if (!string.Equals(_sideFolderKey, key, StringComparison.OrdinalIgnoreCase)) return;
            var proc = _sideRclone;
            while (proc != null && !proc.HasExited && !_stopRequested && !_shuttingDown) Thread.Sleep(500);
        }

        private static bool UploadFolderAsArchive(FolderMapping fm, string remote, int index, int total)
        {
            try
            {
                if (fm == null || !Directory.Exists(fm.localPath)) return false;
                string stage = Path.Combine(BaseDir, "staging");
                Directory.CreateDirectory(stage);
                string leaf = Path.GetFileName(fm.localPath.TrimEnd('\\', '/'));
                if (string.IsNullOrEmpty(leaf)) leaf = "folder";
                foreach (char c in Path.GetInvalidFileNameChars()) leaf = leaf.Replace(c, '_');
                string zipPath = Path.Combine(stage, leaf + ".zip");
                if (File.Exists(zipPath)) File.Delete(zipPath);
                var patterns = LoadExcludePatterns();
                int added = 0;
                using (var zipStream = File.Create(zipPath))
                using (var archive = new ZipArchive(zipStream, ZipArchiveMode.Create))
                {
                    AddZipTree(archive, fm.localPath, "", patterns, ref added);
                }
                if (added == 0)
                {
                    try { File.Delete(zipPath); } catch { }
                    AddLog("notice", "Nothing to archive in " + fm.localPath + ".");
                    return false;
                }
                AddLog("info", "Packed " + added + " files from " + fm.localPath + " (folder " + (index + 1) + " of " + total + ") into one archive.");
                string dest = remote + ":" + (fm.remotePath ?? "").Trim('/') + "/" + leaf + ".zip";
                string logFile = SessionLogPath;
                string args = "copyto \"" + zipPath + "\" \"" + dest + "\" --rc --rc-addr 127.0.0.1:" + RcPort + " --rc-no-auth"
                    + CompareArg() + BandwidthArg() + " --buffer-size 16M --max-buffer-memory 2G --transfers 1 --drive-chunk-size 256M"
                    + " --retries 12 --use-json-log --stats 2s --log-level INFO --log-file \"" + logFile + "\"";
                var psi = new ProcessStartInfo(_rclonePath, args);
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.WorkingDirectory = BaseDir;
                using (var proc = Process.Start(psi))
                {
                    _activeRclone = proc;
                    proc.WaitForExit();
                    _activeRclone = null;
                    if (proc.ExitCode == 0 && !_stopRequested)
                    {
                        try { File.Delete(zipPath); } catch { }
                        return true;
                    }
                    AddLog("error", "Archive upload stopped with exit code " + proc.ExitCode + ".");
                    return false;
                }
            }
            catch (Exception ex)
            {
                AddLog("error", "Could not archive " + fm.localPath + ". " + ex.Message);
                return false;
            }
        }

        private static void AddZipTree(ZipArchive archive, string dir, string rel, List<string> patterns, ref int added)
        {
            foreach (string file in Directory.GetFiles(dir))
            {
                string name = Path.GetFileName(file);
                string child = rel.Length == 0 ? name : rel + "/" + name;
                if (IsExcludedRel(child, patterns)) continue;
                var entry = archive.CreateEntry(child.Replace('\\', '/'), CompressionLevel.Optimal);
                using (Stream input = File.OpenRead(file))
                using (Stream output = entry.Open()) input.CopyTo(output);
                added++;
            }
            foreach (string childDir in Directory.GetDirectories(dir))
            {
                string name = Path.GetFileName(childDir);
                string child = rel.Length == 0 ? name : rel + "/" + name;
                if (IsExcludedRel(child, patterns)) continue;
                AddZipTree(archive, childDir, child, patterns, ref added);
            }
        }
    }

    public class PreviewSnapshot
    {
        public bool running;
        public string path = "";
        public long files;
        public long bytes;
        public bool capped;
        public string error = "";
        public List<string> largest = new List<string>();
        public List<string> busiest = new List<string>();
        public List<string> perFolder = new List<string>();
    }
}
