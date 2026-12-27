using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Drawing2D;
using System.IO;
using System.IO.Compression;
using System.Management;
using System.Reflection;
using System.Net;
using System.Net.NetworkInformation;
using System.Text;
using System.Text.RegularExpressions;
using System.Threading;
using System.Web.Script.Serialization;
using System.Windows.Forms;
using Microsoft.Web.WebView2.Core;
using Microsoft.Web.WebView2.WinForms;
using Microsoft.Win32;

namespace DriveSyncApp
{
    internal static partial class Program
    {
        private static string BaseDir;
        private static string UiDir;
        private static string LogsDir;
        private static string ConfigPath;
        private static string ExcludePath;
        private static string UiProfileDir;
        private const string TaskName = "DriveSync_Hourly";
        private const int HttpPort = 48219;
        private const int RcPort = 5572;

        private static readonly object StateLock = new object();
        private static readonly JavaScriptSerializer Json = new JavaScriptSerializer { MaxJsonLength = 8 * 1024 * 1024 };

        private static AppConfig _config = new AppConfig();
        private static SyncStatus _sync = new SyncStatus();
        private static List<RemoteInfo> _remotes = new List<RemoteInfo>();
        private static QuotaInfo _quota = new QuotaInfo();
        private static readonly List<LogEntry> _logs = new List<LogEntry>();
        private static int _nextLogId = 1;
        private static string _rclonePath = "rclone.exe";

        private static NotifyIcon _trayIcon;
        private static Form _uiHostForm;
        private static DashboardForm _dashboard;
        private static bool _retryMainBusy;
        private static HttpListener _listener;
        private static volatile bool _shuttingDown;
        private static volatile bool _stopRequested;
        private static Process _activeRclone;
        private static Process _activeAuthProc;
        private static string _pendingAuthUrl = "";
        private static string _authError = "";
        private static Thread _syncThread;
        private static Process _reviewRclone;
        private static ReviewSnapshot _review = new ReviewSnapshot();
        private static long _rateBytes = -1;
        private static DateTime _rateAt = DateTime.MinValue;
        private static double _lastCurrentSpeed;
        private const int SkipNameCap = 500;
        private static long _lastSkipLogAt;
        private static long _lastProgressLogChecks;
        private static long _lastProgressLogTransfers;
        private const int ReviewItemCap = 8000;
        private static string SummaryPath;
        private static string SessionLogPath;
        private static string CheckpointPath;
        private static string HistoryPath;
        private static Process _sideRclone;
        private static string _sideFolderKey = "";
        private static long _sideDoneBytes;
        private static long _sideDoneTotalBytes;
        private static long _sideDoneTransfers;
        private static long _sideDoneTotalTransfers;
        private static long _sideDoneChecks;
        private static long _sideDoneTotalChecks;
        private static long _sideDoneErrors;
        private static long _logFolderBytes;
        private static long _logFolderTotalBytes;
        private static long _logFolderTransfers;
        private static long _logFolderTotalTransfers;
        private static long _logFolderChecks;
        private static long _logFolderTotalChecks;
        private static long _logFolderErrors;
        private static double _logFolderSpeed;
        private static double _logFolderElapsed;
        private static Process _backupProc;
        private static long _backupBytes;
        private static long _backupTotal;
        private static double _backupSpeed;
        private static volatile bool _watchRestart;
        private static volatile bool _userHold;
        private static volatile bool _fatalCopyFault;
        private static volatile bool _holdNoted;
        private static volatile bool _announceResume;
        private static DateTime _lastBalloonAt = DateTime.MinValue;
        private static string _lastBalloonKey = "";
        private static readonly object BalloonLock = new object();
        private static readonly List<FileSystemWatcher> _folderWatchers = new List<FileSystemWatcher>();
        private static System.Threading.Timer _watchTimer;
        private static readonly object PreviewLock = new object();
        private static PreviewSnapshot _preview = new PreviewSnapshot();
        private static readonly object DriveListLock = new object();
        private static string _driveListPath = "";
        private static string _driveListError = "";
        private static bool _driveListBusy;
        private static List<Dictionary<string, object>> _driveItems = new List<Dictionary<string, object>>();
        private static long _vfsCacheBytes;
        private static DateTime _vfsCacheAt = DateTime.MinValue;

        static Program()
        {
            ResolveAppPaths();
        }
        private static SyncCheckpoint _checkpoint = new SyncCheckpoint();
        private static List<RunRecord> _history = new List<RunRecord>();
        private static bool _resumeThisRun;
        private static bool _trackCheckpoint;
        private static bool _haltForError;
        private static string _pauseReason = "";
        private static int _activeFolderIndex;
        private static bool _networkAnnounced;
        private static volatile bool _retryRunning;
        private static volatile bool _backupRunning;
        private static string _backupStatus = "";
        private static string _backupRemote = "";
        private static string _backupLocal = "";
        private static bool _backupError;
        private static Process _mountProcess;
        private static string _mountStatus = "";
        private static string _mountLetter = "G";
        private static string _mountRemote = "";
        private static bool _mountError;
        private static DateTime _mountScanAt = DateTime.MinValue;
        private static readonly object MountLock = new object();
        private static string _retryStatus = "";
        private static int _retryTotal;
        private static int _retryDone;
        private static volatile bool _retryHostMode;
        private static Process _retryRclone;

        [STAThread]
        private static void Main(string[] args)
        {
            ExtractBundledRuntime();
            // Paths are set in the static ctor before extract; refresh after portable.txt / rclone land beside the exe.
            ResolveAppPaths();
            bool headless = false;
            bool minimized = false;
            bool syncNow = false;
            foreach (string arg in args)
            {
                if (string.Equals(arg, "--headless", StringComparison.OrdinalIgnoreCase)) headless = true;
                else if (string.Equals(arg, "--minimized", StringComparison.OrdinalIgnoreCase)) minimized = true;
                else if (string.Equals(arg, "--sync-now", StringComparison.OrdinalIgnoreCase)) syncNow = true;
                else if (string.Equals(arg, "--retry-host", StringComparison.OrdinalIgnoreCase))
                {
                    RunRetryHost();
                    return;
                }
            }

            bool createdNew;
            using (var mutex = new Mutex(true, @"Local\DriveSync_v2_Mutex", out createdNew))
            {
                if (!createdNew)
                {
                    if (syncNow)
                    {
                        PostLocal("/api/sync/start", "{\"dryRun\":false,\"automatic\":true}");
                    }
                    else if (!headless && !minimized)
                    {
                        PostLocal("/api/focus", "{}");
                    }
                    return;
                }

                Directory.CreateDirectory(BaseDir);
                Directory.CreateDirectory(UiDir);
                Directory.CreateDirectory(LogsDir);
                Directory.CreateDirectory(UiProfileDir);

                AppDomain.CurrentDomain.UnhandledException += delegate(object sender, UnhandledExceptionEventArgs ue)
                {
                    try { File.AppendAllText(Path.Combine(LogsDir, "crash.log"), DateTime.Now.ToString("s") + " Unhandled: " + ue.ExceptionObject + Environment.NewLine); } catch { }
                };
                Application.ThreadException += delegate(object sender, ThreadExceptionEventArgs te)
                {
                    try { File.AppendAllText(Path.Combine(LogsDir, "crash.log"), DateTime.Now.ToString("s") + " ThreadEx: " + te.Exception + Environment.NewLine); } catch { }
                };
                Application.SetUnhandledExceptionMode(UnhandledExceptionMode.CatchException);

                _rclonePath = ResolveRclonePath();
                LoadConfig();
                EnsureExcludeFile();
                RotateLogs();
                SetupFolderWatchers();
                LoadLastSummary();
                LoadHistory();
                LoadCheckpoint();

                Application.EnableVisualStyles();
                Application.SetCompatibleTextRenderingDefault(false);

                _uiHostForm = new HiddenHostForm();

                SetupTray();
                StartHttpServer();

                AddLog("info", "DriveSync background host started (rclone: " + _rclonePath + ")");
                ThreadPool.QueueUserWorkItem(delegate { RefreshAccountsAndQuota(); });
                RefreshMountProcess(true);
                ThreadPool.QueueUserWorkItem(delegate { TryAutoMountOnLaunch(); });

                if (AdoptLiveCopy())
                {
                    AddLog("info", "Attached to the copy that was already running. It was not started again.");
                }
                else if (AutoStartBlocked())
                {
                    if (!_holdNoted)
                    {
                        _holdNoted = true;
                        AddLog("info", "Staying paused until you press Resume.");
                    }
                }
                else if (syncNow || (_config.resumeOnLaunch && _checkpoint.resumable && !_checkpoint.dryRun))
                {
                    bool auto = !syncNow;
                    ThreadPool.QueueUserWorkItem(delegate {
                        Thread.Sleep(auto ? 1500 : 500);
                        if (_shuttingDown || AutoStartBlocked()) return;
                        if (auto) AddLog("info", "Continuing the unfinished copy from " + (_checkpoint.currentLocal ?? "the last folder") + ".");
                        StartSync(false, false, false);
                    });
                }

                // A scheduled --sync-now launch stays in the tray. Closing the console keeps it closed.
                if (!headless && !minimized && !syncNow)
                {
                    OpenDashboard();
                }

                Application.Run();
            }
        }

        private class HiddenHostForm : Form
        {
            public HiddenHostForm()
            {
                ShowInTaskbar = false;
                FormBorderStyle = FormBorderStyle.FixedToolWindow;
                WindowState = FormWindowState.Minimized;
                StartPosition = FormStartPosition.Manual;
                Location = new Point(-32000, -32000);
                Size = new Size(1, 1);
                Opacity = 0;
                CreateHandle();
            }

            protected override void WndProc(ref Message m)
            {
                const int WM_QUERYENDSESSION = 0x0011;
                const int WM_ENDSESSION = 0x0016;
                if (m.Msg == WM_QUERYENDSESSION || m.Msg == WM_ENDSESSION) NoteSessionEnding();
                base.WndProc(ref m);
            }
        }

        private static void SetupTray()
        {
            var menu = new ContextMenuStrip();
            var openItem = new ToolStripMenuItem("Open DriveSync Console", null, delegate { OpenDashboard(); });
            openItem.Font = new Font(openItem.Font, FontStyle.Bold);
            var startItem = new ToolStripMenuItem("Start sync", null, delegate { StartSync(false, false); });
            var freshItem = new ToolStripMenuItem("Start over", null, delegate { StartSync(false, true); });
            var stopItem = new ToolStripMenuItem("Pause sync", null, delegate { StopSync(); });
            menu.Opening += delegate {
                bool resume = _checkpoint != null && _checkpoint.resumable && !_sync.running;
                startItem.Text = resume ? "Resume sync" : "Start sync";
            };
            var logsItem = new ToolStripMenuItem("Open Logs Folder", null, delegate {
                try { Process.Start("explorer.exe", LogsDir); } catch { }
            });
            var exitItem = new ToolStripMenuItem("Exit DriveSync", null, delegate { ShutdownApp(); });

            menu.Items.Add(openItem);
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add(startItem);
            menu.Items.Add(freshItem);
            menu.Items.Add(stopItem);
            menu.Items.Add(logsItem);
            menu.Items.Add(new ToolStripSeparator());
            menu.Items.Add(exitItem);

            _trayIcon = new NotifyIcon();
            _trayIcon.Icon = BuildTrayIcon();
            _trayIcon.Text = "DriveSync: Idle";
            _trayIcon.ContextMenuStrip = menu;
            _trayIcon.Visible = true;
            _trayIcon.DoubleClick += delegate { OpenDashboard(); };
        }

        private static Icon BuildTrayIcon()
        {
            using (var bmp = new Bitmap(32, 32))
            using (var g = Graphics.FromImage(bmp))
            {
                g.SmoothingMode = SmoothingMode.AntiAlias;
                g.Clear(Color.FromArgb(20, 22, 26));
                using (var border = new Pen(Color.FromArgb(245, 179, 66), 2f))
                {
                    g.DrawRectangle(border, 2, 2, 27, 27);
                }
                using (var arrow = new Pen(Color.FromArgb(110, 182, 255), 3f))
                {
                    arrow.StartCap = LineCap.Round;
                    arrow.EndCap = LineCap.Round;
                    g.DrawLine(arrow, 16, 22, 16, 8);
                    g.DrawLine(arrow, 10, 14, 16, 8);
                    g.DrawLine(arrow, 22, 14, 16, 8);
                }
                IntPtr hIcon = bmp.GetHicon();
                return Icon.FromHandle(hIcon);
            }
        }

        private static void UpdateTrayText(string text)
        {
            if (_trayIcon == null) return;
            if (text.Length > 63) text = text.Substring(0, 63);
            try
            {
                if (_uiHostForm != null && _uiHostForm.IsHandleCreated)
                {
                    _uiHostForm.BeginInvoke((MethodInvoker)delegate {
                        try { _trayIcon.Text = text; } catch { }
                    });
                }
            }
            catch { }
        }

        private static void ShutdownApp()
        {
            NoteSessionEnding();
            StopSync();
            KillActiveAuthProc();
            KillReviewRclone();
            try
            {
                if (_listener != null && _listener.IsListening) _listener.Stop();
            }
            catch { }
            try
            {
                if (_trayIcon != null)
                {
                    _trayIcon.Visible = false;
                    _trayIcon.Dispose();
                }
            }
            catch { }
            Application.ExitThread();
        }

        private static void OpenDashboard()
        {
            if (_uiHostForm == null || _uiHostForm.IsDisposed)
            {
                OpenExternalDashboard();
                return;
            }
            try
            {
                if (_uiHostForm.InvokeRequired)
                    _uiHostForm.BeginInvoke((MethodInvoker)delegate { ShowDashboardForm(); });
                else
                    ShowDashboardForm();
            }
            catch
            {
                OpenExternalDashboard();
            }
        }

        private static void ShowDashboardForm()
        {
            try
            {
                if (_dashboard == null || _dashboard.IsDisposed)
                {
                    _dashboard = new DashboardForm("http://127.0.0.1:" + HttpPort + "/");
                    _dashboard.FormClosing += DashboardClosing;
                }
                if (_dashboard.WindowState == FormWindowState.Minimized)
                    _dashboard.WindowState = FormWindowState.Normal;
                _dashboard.ShowInTaskbar = true;
                _dashboard.Show();
                _dashboard.TopMost = true;
                _dashboard.TopMost = false;
                _dashboard.BringToFront();
                _dashboard.Activate();
            }
            catch (Exception ex)
            {
                try { AddLog("error", "In-window dashboard failed: " + ex.Message); } catch { }
                OpenExternalDashboard();
            }
        }

        private static void DashboardClosing(object sender, FormClosingEventArgs e)
        {
            if (_shuttingDown) return;
            if (e.CloseReason != CloseReason.UserClosing) return;
            e.Cancel = true;
            try
            {
                if (_dashboard != null)
                {
                    _dashboard.ShowInTaskbar = false;
                    _dashboard.Hide();
                }
            }
            catch { }
        }

        private static void OpenExternalDashboard()
        {
            string url = "http://127.0.0.1:" + HttpPort + "/";
            string[] edgeCandidates = new[] {
                @"C:\Program Files (x86)\Microsoft\Edge\Application\msedge.exe",
                @"C:\Program Files\Microsoft\Edge\Application\msedge.exe",
                @"C:\Program Files\Google\Chrome\Application\chrome.exe"
            };
            foreach (string browser in edgeCandidates)
            {
                if (File.Exists(browser))
                {
                    try
                    {
                        var psi = new ProcessStartInfo(browser);
                        psi.Arguments = "--app=" + url + " --user-data-dir=\"" + UiProfileDir + "\" --window-size=1280,840";
                        psi.UseShellExecute = false;
                        Process.Start(psi);
                        return;
                    }
                    catch { }
                }
            }
            try { Process.Start(url); } catch { }
        }

        private sealed class DashboardForm : Form
        {
            private readonly WebView2 _view;
            private readonly Label _fallbackLabel;
            private readonly string _url;
            private bool _fellBack;

            public DashboardForm(string url)
            {
                _url = url;
                Text = "DriveSync";
                StartPosition = FormStartPosition.CenterScreen;
                ClientSize = new Size(1280, 840);
                MinimumSize = new Size(960, 640);
                ShowInTaskbar = true;

                _fallbackLabel = new Label();
                _fallbackLabel.Dock = DockStyle.Fill;
                _fallbackLabel.TextAlign = ContentAlignment.MiddleCenter;
                _fallbackLabel.Visible = false;
                Controls.Add(_fallbackLabel);

                _view = new WebView2();
                _view.Dock = DockStyle.Fill;
                var props = new CoreWebView2CreationProperties();
                props.UserDataFolder = Path.Combine(BaseDir, "webview2_profile");
                _view.CreationProperties = props;
                _view.CoreWebView2InitializationCompleted += OnViewReady;
                Controls.Add(_view);
                Controls.SetChildIndex(_view, 0);
                Load += OnLoadForm;
            }

            private void OnLoadForm(object sender, EventArgs e)
            {
                try
                {
                    Directory.CreateDirectory(Path.Combine(BaseDir, "webview2_profile"));
                    _view.EnsureCoreWebView2Async();
                }
                catch (Exception ex)
                {
                    ShowBrowserFallback(ex.Message);
                }
            }

            private void OnViewReady(object sender, CoreWebView2InitializationCompletedEventArgs e)
            {
                if (e.IsSuccess && _view.CoreWebView2 != null)
                {
                    _view.CoreWebView2.Navigate(_url);
                    return;
                }
                string reason = "WebView2 failed to start";
                if (e.InitializationException != null && !string.IsNullOrEmpty(e.InitializationException.Message))
                    reason = e.InitializationException.Message;
                ShowBrowserFallback(reason);
            }

            private void ShowBrowserFallback(string reason)
            {
                if (_fellBack) return;
                _fellBack = true;
                try { _view.Visible = false; } catch { }
                _fallbackLabel.Visible = true;
                _fallbackLabel.Text = "DriveSync could not embed the dashboard (" + reason + "). A browser window was opened instead.";
                OpenExternalDashboard();
            }
        }

        private static void PostLocal(string path, string jsonBody)
        {
            try
            {
                var req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + HttpPort + path);
                req.Method = "POST";
                req.ContentType = "application/json";
                req.Timeout = 2000;
                byte[] bytes = Encoding.UTF8.GetBytes(jsonBody ?? "{}");
                req.ContentLength = bytes.Length;
                using (var s = req.GetRequestStream()) s.Write(bytes, 0, bytes.Length);
                using (var resp = req.GetResponse()) { }
            }
            catch { }
        }

        private static string ResolveRclonePath()
        {
            string exeDir = ExeDirectory();
            string besideExe = Path.Combine(exeDir, "rclone.exe");
            if (!string.IsNullOrEmpty(exeDir) && File.Exists(besideExe)) return besideExe;
            string besideBase = Path.Combine(BaseDir ?? "", "rclone.exe");
            if (!string.IsNullOrEmpty(BaseDir) && File.Exists(besideBase)) return besideBase;
            string wingetRoot = Path.Combine(
                Environment.GetFolderPath(Environment.SpecialFolder.LocalApplicationData),
                @"Microsoft\WinGet\Packages");
            if (Directory.Exists(wingetRoot))
            {
                try
                {
                    string[] found = Directory.GetFiles(wingetRoot, "rclone.exe", SearchOption.AllDirectories);
                    if (found.Length > 0) return found[0];
                }
                catch { }
            }
            string downloaded = TryDownloadRclone();
            if (!string.IsNullOrEmpty(downloaded)) return downloaded;
            return besideExe.Length > 0 ? besideExe : "rclone.exe";
        }

        private static void StartHttpServer()
        {
            _listener = new HttpListener();
            _listener.Prefixes.Add("http://127.0.0.1:" + HttpPort + "/");
            _listener.Start();

            var t = new Thread(HttpAcceptLoop);
            t.IsBackground = true;
            t.Start();
        }

        private static void HttpAcceptLoop()
        {
            while (!_shuttingDown && _listener != null && _listener.IsListening)
            {
                try
                {
                    var ctx = _listener.GetContext();
                    ThreadPool.QueueUserWorkItem(delegate { HandleRequest(ctx); });
                }
                catch
                {
                    if (_shuttingDown) break;
                }
            }
        }

        private static void HandleRequest(HttpListenerContext ctx)
        {
            var req = ctx.Request;
            var res = ctx.Response;
            try
            {
                string path = (req.Url.AbsolutePath ?? "/").TrimEnd('/');
                if (string.IsNullOrEmpty(path)) path = "/";

                if (path.StartsWith("/api/", StringComparison.OrdinalIgnoreCase))
                {
                    HandleApi(path, req, res);
                    return;
                }

                ServeStatic(path, res);
            }
            catch (Exception ex)
            {
                try { WriteJson(res, 500, new Dictionary<string, object> { { "ok", false }, { "error", ex.Message } }); } catch { }
            }
            finally
            {
                try { res.OutputStream.Close(); } catch { }
            }
        }

        private static void ServeStatic(string path, HttpListenerResponse res)
        {
            string rel = path == "/" ? "index.html" : path.TrimStart('/').Replace('/', Path.DirectorySeparatorChar);
            rel = rel.Replace("..", "");
            byte[] data = null;
            string full = Path.GetFullPath(Path.Combine(UiDir, rel));
            string rootFull = Path.GetFullPath(UiDir);
            if (full.StartsWith(rootFull, StringComparison.OrdinalIgnoreCase) && File.Exists(full))
            {
                data = File.ReadAllBytes(full);
            }
            else
            {
                string resName = "DriveSyncApp.ui." + rel.Replace(Path.DirectorySeparatorChar, '.');
                using (Stream stream = Assembly.GetExecutingAssembly().GetManifestResourceStream(resName))
                {
                    if (stream != null)
                    {
                        var ms = new MemoryStream();
                        stream.CopyTo(ms);
                        data = ms.ToArray();
                    }
                }
            }
            if (data == null)
            {
                res.StatusCode = 404;
                return;
            }

            string ext = Path.GetExtension(rel).ToLowerInvariant();
            if (ext == ".html") res.ContentType = "text/html; charset=utf-8";
            else if (ext == ".css") res.ContentType = "text/css; charset=utf-8";
            else if (ext == ".js") res.ContentType = "application/javascript; charset=utf-8";
            else if (ext == ".svg") res.ContentType = "image/svg+xml";
            else res.ContentType = "application/octet-stream";

            res.Headers["Cache-Control"] = "no-store";
            res.ContentLength64 = data.Length;
            res.OutputStream.Write(data, 0, data.Length);
        }

        private static Dictionary<string, object> ReadJsonBody(HttpListenerRequest req)
        {
            using (var sr = new StreamReader(req.InputStream, Encoding.UTF8))
            {
                string text = sr.ReadToEnd();
                if (string.IsNullOrWhiteSpace(text)) return new Dictionary<string, object>();
                return Json.Deserialize<Dictionary<string, object>>(text) ?? new Dictionary<string, object>();
            }
        }

        private static void WriteJson(HttpListenerResponse res, int status, object payload)
        {
            try
            {
                byte[] bytes = Encoding.UTF8.GetBytes(Json.Serialize(payload));
                res.StatusCode = status;
                res.ContentType = "application/json; charset=utf-8";
                res.Headers["Cache-Control"] = "no-store";
                res.ContentLength64 = bytes.Length;
                res.OutputStream.Write(bytes, 0, bytes.Length);
            }
            catch { }
        }

        private static string GetStr(Dictionary<string, object> d, string key, string fallback)
        {
            object v;
            if (d != null && d.TryGetValue(key, out v) && v != null) return Convert.ToString(v);
            return fallback;
        }

        private static int GetInt(Dictionary<string, object> d, string key, int fallback)
        {
            object v;
            int n;
            if (d != null && d.TryGetValue(key, out v) && v != null && int.TryParse(Convert.ToString(v), out n)) return n;
            return fallback;
        }

        private static bool GetBool(Dictionary<string, object> d, string key, bool fallback)
        {
            object v;
            bool b;
            if (d != null && d.TryGetValue(key, out v) && v != null && bool.TryParse(Convert.ToString(v), out b)) return b;
            return fallback;
        }

        private static void HandleApi(string path, HttpListenerRequest req, HttpListenerResponse res)
        {
            if (path == "/api/state" && req.HttpMethod == "GET")
            {
                RefreshMountProcess(false);
                object stateObj;
                lock (StateLock)
                {
                    bool connected = false;
                    bool remoteExists = false;
                    foreach (var r in _remotes)
                    {
                        if (string.Equals(r.name, _config.remote, StringComparison.OrdinalIgnoreCase))
                        {
                            remoteExists = true;
                            connected = r.hasToken;
                            break;
                        }
                    }

                    stateObj = new Dictionary<string, object>
                    {
                        { "connected", connected },
                        { "remoteExists", remoteExists },
                        { "activeRemote", _config.remote },
                        { "pendingAuthUrl", _pendingAuthUrl },
                        { "authError", _authError },
                        { "remotes", _remotes },
                        { "quota", _quota },
                        { "excludes", ReadExcludeText() },
                        { "scheduleEnabled", IsScheduledTaskEnabled() },
                        { "autostartEnabled", IsAutostartEnabled() },
                        { "sync", _sync.Clone() },
                        { "config", new Dictionary<string, object> {
                            { "mode", _config.mode },
                            { "transfers", _config.transfers },
                            { "checkers", _config.checkers },
                            { "chunkSizeMb", _config.chunkSizeMb },
                            { "pacerMinSleepMs", _config.pacerMinSleepMs },
                            { "tpsLimit", _config.tpsLimit },
                            { "clientId", _config.clientId },
                            { "hasSavedSecret", !string.IsNullOrEmpty(_config.clientSecret) },
                            { "useCustomClient", _config.useCustomClient },
                            { "rootFolderId", _config.rootFolderId },
                            { "theme", _config.theme },
                            { "folders", _config.folders },
                            { "uploadVerb", "copy" },
                            { "compare", NormalizeCompare(_config.compareMode) },
                            { "compareMode", NormalizeCompare(_config.compareMode) },
                            { "driveDeletesOnSync", false },
                            { "effectiveChunkMb", EffectiveChunkMb(_config.transfers, _config.chunkSizeMb) },
                            { "bufferMb", BufferMbFor(_config.transfers) },
                            { "bandwidthCap", _config.bwlimitMb > 0 || _config.quietHours },
                            { "bwlimitMb", _config.bwlimitMb },
                            { "orderBy", string.IsNullOrEmpty(_config.orderBy) ? "size,descending" : _config.orderBy },
                            { "quietHours", _config.quietHours },
                            { "quietStartHour", _config.quietStartHour },
                            { "quietEndHour", _config.quietEndHour },
                            { "quietBwlimitMb", _config.quietBwlimitMb },
                            { "pauseOnMetered", _config.pauseOnMetered },
                            { "verboseSkips", _config.verboseSkips },
                            { "watchFolders", _config.watchFolders },
                            { "pipelineFolders", _config.pipelineFolders },
                            { "resumeOnLaunch", _config.resumeOnLaunch },
                            { "minAgeMinutes", _config.minAgeMinutes },
                            { "notifyOnComplete", _config.notifyOnComplete },
                            { "mountOnLaunch", _config.mountOnLaunch },
                            { "mountLetter", _config.mountLetter ?? "G" },
                            { "mountRemote", _config.mountRemote ?? "" }
                        }},
                        { "review", ReviewStateObject() },
                        { "checkpoint", CheckpointObject() },
                        { "retry", RetryStateObject() },
                        { "mount", MountStateObject() },
                        { "backup", BackupStateObject() },
                        { "preview", PreviewStateObject() },
                        { "driveBrowser", DriveBrowserState() },
                        { "history", _history },
                        { "networkOnline", NetworkUp() }
                    };
                }
                WriteJson(res, 200, stateObj);
                return;
            }

            if (path == "/api/logs" && req.HttpMethod == "GET")
            {
                int since = 0;
                int.TryParse(req.QueryString["since"], out since);
                var list = new List<LogEntry>();
                lock (StateLock)
                {
                    foreach (var e in _logs)
                    {
                        if (e.id > since) list.Add(e);
                    }
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "entries", list } });
                return;
            }

            if (path == "/api/focus")
            {
                OpenDashboard();
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            var body = ReadJsonBody(req);

            if (path == "/api/sync/start")
            {
                bool dry = GetBool(body, "dryRun", false);
                bool fresh = GetBool(body, "fresh", false);
                bool automatic = GetBool(body, "automatic", false);
                if (automatic && AutoStartBlocked())
                {
                    WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "started", false } });
                    return;
                }
                StartSync(dry, fresh, !automatic);
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/sync/retry-failed" || path == "/api/sync/retry-files")
            {
                var paths = ReadStringList(body, "paths");
                string err;
                int started;
                if (!StartReupload(paths, out started, out err))
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> {
                    { "ok", true },
                    { "started", started },
                    { "status", _retryStatus ?? "" }
                });
                return;
            }

            if (path == "/api/folders/open")
            {
                string lp = GetStr(body, "localPath", "").Trim();
                if (Directory.Exists(lp))
                {
                    try { Process.Start("explorer.exe", "\"" + lp + "\""); } catch { }
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/folders/move")
            {
                int index = GetInt(body, "index", -1);
                int dir = GetInt(body, "dir", 0);
                lock (StateLock)
                {
                    int j = index + (dir < 0 ? -1 : 1);
                    if (index >= 0 && j >= 0 && index < _config.folders.Count && j < _config.folders.Count)
                    {
                        var tmp = _config.folders[index];
                        _config.folders[index] = _config.folders[j];
                        _config.folders[j] = tmp;
                        SaveConfig();
                    }
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/folders/sync-one")
            {
                string lp = GetStr(body, "localPath", "").Trim();
                string err = StartOneFolder(lp);
                if (err != null)
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/sync/stop")
            {
                StopSync();
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/folders/add")
            {
                string picked = PickFolderOnSta();
                if (!string.IsNullOrEmpty(picked))
                {
                    lock (StateLock)
                    {
                        string leaf = Path.GetFileName(picked.TrimEnd('\\'));
                        if (string.IsNullOrEmpty(leaf)) leaf = "DriveRoot";
                        bool exists = false;
                        foreach (var f in _config.folders)
                        {
                            if (string.Equals(f.localPath, picked, StringComparison.OrdinalIgnoreCase)) { exists = true; break; }
                        }
                        if (!exists)
                        {
                            _config.folders.Add(new FolderMapping {
                                enabled = true,
                                localPath = picked,
                                remotePath = "LaptopSync/" + leaf
                            });
                            SaveConfig();
                            AddLog("info", "Added sync folder: " + picked + " -> " + _config.remote + ":LaptopSync/" + leaf);
                        }
                    }
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "path", picked ?? "" } });
                return;
            }

            if (path == "/api/folders/save")
            {
                object rawFolders;
                if (body.TryGetValue("folders", out rawFolders) && rawFolders is System.Collections.ArrayList)
                {
                    var list = new List<FolderMapping>();
                    foreach (object item in (System.Collections.ArrayList)rawFolders)
                    {
                        var map = item as Dictionary<string, object>;
                        if (map == null) continue;
                        string lp = GetStr(map, "localPath", "").Trim();
                        string rp = GetStr(map, "remotePath", "").Trim().Trim('/');
                        if (string.IsNullOrEmpty(lp)) continue;
                        list.Add(new FolderMapping {
                            enabled = GetBool(map, "enabled", true),
                            localPath = lp,
                            remotePath = string.IsNullOrEmpty(rp) ? "LaptopSync" : rp,
                            archiveUpload = GetBool(map, "archiveUpload", false)
                        });
                    }
                    lock (StateLock)
                    {
                        _config.folders = list;
                        SaveConfig();
                    }
                    SetupFolderWatchers();
                    AddLog("info", "Updated folder mappings (" + list.Count + " folders).");
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/excludes/save")
            {
                string text = GetStr(body, "excludes", "");
                File.WriteAllText(ExcludePath, NormalizeExcludeText(text), Utf8NoBom);
                AddLog("info", "Updated exclude rules.");
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/settings/theme")
            {
                string theme = GetStr(body, "theme", "dark");
                lock (StateLock)
                {
                    _config.theme = (theme == "light") ? "light" : "dark";
                    SaveConfig();
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/settings/save")
            {
                lock (StateLock)
                {
                    string mode = GetStr(body, "mode", "sync");
                    // Uploads are always one-way. "sync" used to mirror-delete Drive files.
                    _config.mode = "copy";
                    _config.transfers = Clamp(GetInt(body, "transfers", 16), 1, 64);
                    _config.checkers = Clamp(GetInt(body, "checkers", 32), 1, 64);
                    _config.chunkSizeMb = EffectiveChunkMb(_config.transfers, Clamp(GetInt(body, "chunkSizeMb", 128), 8, 256));
                    _config.pacerMinSleepMs = Clamp(GetInt(body, "pacerMinSleepMs", 10), 1, 1000);
                    _config.tpsLimit = Clamp(GetInt(body, "tpsLimit", 0), 0, 100);
                    _config.orderBy = NormalizeOrderBy(GetStr(body, "orderBy", _config.orderBy));
                    string prevCompare = NormalizeCompare(_config.compareMode);
                    string nextCompare = NormalizeCompare(GetStr(body, "compareMode", GetStr(body, "compare", _config.compareMode)));
                    _config.compareMode = nextCompare;
                    if (!string.Equals(prevCompare, nextCompare, StringComparison.OrdinalIgnoreCase))
                    {
                        if (_sync.running && !_stopRequested && !_userHold)
                        {
                            _watchRestart = true;
                        }
                        else if (_checkpoint != null && _checkpoint.resumable && _checkpoint.done != null)
                        {
                            _checkpoint.done.Clear();
                            SaveCheckpointUnsafe();
                        }
                    }
                    _config.bwlimitMb = Clamp(GetInt(body, "bwlimitMb", _config.bwlimitMb), 0, 1024);
                    _config.quietHours = GetBool(body, "quietHours", _config.quietHours);
                    _config.quietStartHour = Clamp(GetInt(body, "quietStartHour", _config.quietStartHour), 0, 23);
                    _config.quietEndHour = Clamp(GetInt(body, "quietEndHour", _config.quietEndHour), 0, 23);
                    _config.quietBwlimitMb = Clamp(GetInt(body, "quietBwlimitMb", _config.quietBwlimitMb), 0, 1024);
                    _config.pauseOnMetered = GetBool(body, "pauseOnMetered", _config.pauseOnMetered);
                    // Always capture skipped file names for the Already on Drive panel.
                    _config.verboseSkips = true;
                    _config.watchFolders = GetBool(body, "watchFolders", _config.watchFolders);
                    _config.pipelineFolders = GetBool(body, "pipelineFolders", _config.pipelineFolders);
                    if (body.ContainsKey("resumeOnLaunch")) _config.resumeOnLaunch = GetBool(body, "resumeOnLaunch", true);
                    _config.notifyOnComplete = GetBool(body, "notifyOnComplete", _config.notifyOnComplete);
                    _config.minAgeMinutes = Clamp(GetInt(body, "minAgeMinutes", _config.minAgeMinutes), 0, 1440);
                    SaveConfig();
                    ApplyLiveTransfers(_config.transfers, _config.checkers);
                    SetupFolderWatchers();
                }
                SetScheduledTask(GetBool(body, "scheduleEnabled", false));
                SetAutostart(GetBool(body, "autostartEnabled", false));
                AddLog("info", "Saved speed & background settings.");
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/account/select")
            {
                string name = SanitizeRemoteName(GetStr(body, "name", "gdrive"));
                lock (StateLock)
                {
                    _config.remote = name;
                    SaveConfig();
                }
                ThreadPool.QueueUserWorkItem(delegate { RefreshAccountsAndQuota(); });
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/account/disconnect")
            {
                string name = SanitizeRemoteName(GetStr(body, "name", ""));
                if (!string.IsNullOrEmpty(name))
                {
                    RunRcloneSimple("config delete \"" + name + "\"");
                    AddLog("notice", "Disconnected Google Drive remote: " + name);
                    RefreshAccountsAndQuota();
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/account/refresh")
            {
                ThreadPool.QueueUserWorkItem(delegate { RefreshAccountsAndQuota(); });
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/account/save-credentials")
            {
                string name = SanitizeRemoteName(GetStr(body, "name", _config.remote));
                string cid = GetStr(body, "clientId", "").Trim();
                string csec = GetStr(body, "clientSecret", "").Trim();
                string rootId = GetStr(body, "rootFolderId", "").Trim();
                lock (StateLock)
                {
                    _config.remote = name;
                    if (!string.IsNullOrEmpty(cid)) _config.clientId = cid;
                    if (!string.IsNullOrEmpty(csec)) _config.clientSecret = csec;
                    if (body.ContainsKey("rootFolderId")) _config.rootFolderId = rootId;
                    SaveConfig();
                }
                AddLog("info", "Saved Google Cloud OAuth credentials locally (no new sign-in).");
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/review" && req.HttpMethod == "GET")
            {
                WriteJson(res, 200, ReviewPayload(true));
                return;
            }

            if (path == "/api/review/scan")
            {
                string err = StartReviewScan();
                if (err != null)
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/review/delete")
            {
                var requested = ReadStringList(body, "paths");
                int confirm = GetInt(body, "confirmCount", -1);
                string err;
                int accepted;
                if (!TryBeginReviewDelete(requested, confirm, out accepted, out err))
                {
                    WriteJson(res, 400, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "started", true }, { "count", accepted } });
                return;
            }

            if (path == "/api/review/restore")
            {
                var requested = ReadStringList(body, "paths");
                string err;
                int accepted;
                if (!TryBeginReviewRestore(requested, out accepted, out err))
                {
                    WriteJson(res, 400, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "started", true }, { "count", accepted } });
                return;
            }

            if (path == "/api/account/cancel-auth")
            {
                KillActiveAuthProc();
                lock (StateLock)
                {
                    _pendingAuthUrl = "";
                    _authError = "Authorization cancelled by user.";
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/backup/start")
            {
                string remoteSub = GetStr(body, "remotePath", "").Trim();
                string localDir = GetStr(body, "localPath", "").Trim();
                string err;
                if (!StartBackup(remoteSub, localDir, out err))
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "status", _backupStatus } });
                return;
            }

            if (path == "/api/drive/mount")
            {
                bool on = GetBool(body, "enabled", false);
                string letter = GetStr(body, "letter", "G").Trim().ToUpperInvariant();
                string remoteSub = GetStr(body, "remotePath", "").Replace('\\', '/').Trim().Trim('/');
                string err = on ? TryStartMount(letter, remoteSub) : TryStopMount();
                if (!string.IsNullOrEmpty(err))
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err }, { "mount", MountStateObject() } });
                    return;
                }
                if (on && letter.Length == 1 && letter[0] >= 'D' && letter[0] <= 'Z')
                {
                    lock (StateLock)
                    {
                        _config.mountLetter = letter;
                        _config.mountRemote = remoteSub;
                        SaveConfig();
                    }
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "status", _mountStatus ?? "" }, { "mount", MountStateObject() } });
                return;
            }

            if (path == "/api/drive/mount-prefs")
            {
                bool autoMount = GetBool(body, "mountOnLaunch", false);
                string letter = GetStr(body, "letter", "").Trim().ToUpperInvariant();
                string remoteSub = GetStr(body, "remotePath", "").Replace('\\', '/').Trim().Trim('/');
                lock (StateLock)
                {
                    _config.mountOnLaunch = autoMount;
                    if (letter.Length == 1 && letter[0] >= 'D' && letter[0] <= 'Z') _config.mountLetter = letter;
                    if (body.ContainsKey("remotePath")) _config.mountRemote = remoteSub;
                    SaveConfig();
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "mountOnLaunch", autoMount }, { "mount", MountStateObject() } });
                return;
            }

            if (path == "/api/drive/open")
            {
                RefreshMountProcess(false);
                bool running;
                string letter;
                lock (MountLock)
                {
                    running = _mountProcess != null && !_mountProcess.HasExited;
                    letter = string.IsNullOrEmpty(_mountLetter) ? "G" : _mountLetter;
                }
                string root = letter + ":\\";
                if (!running || !Directory.Exists(root))
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", "Drive letter " + letter + ": is not mounted yet." } });
                    return;
                }
                try { Process.Start("explorer.exe", "\"" + root + "\""); } catch { }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/account/connect" || path == "/api/account/switch-client")
            {
                bool copyRunning;
                lock (StateLock) { copyRunning = _sync.running; }
                if (path == "/api/account/switch-client" && copyRunning)
                {
                    WriteJson(res, 409, new Dictionary<string, object> {
                        { "ok", false },
                        { "error", "A copy is using the current sign-in. Pause it, switch the client, then press Resume. Finished folders stay finished, and a file already on Drive at the same size is not uploaded again." }
                    });
                    return;
                }
                string name = SanitizeRemoteName(GetStr(body, "name", _config.remote));
                string cid = GetStr(body, "clientId", "").Trim();
                string csec = GetStr(body, "clientSecret", "").Trim();
                string rootId = GetStr(body, "rootFolderId", "").Trim();
                bool isSwitch = (path == "/api/account/switch-client");
                bool useCustom = isSwitch
                    ? GetBool(body, "useCustom", !string.IsNullOrEmpty(cid))
                    : (!string.IsNullOrEmpty(cid) || _config.useCustomClient);

                lock (StateLock)
                {
                    _config.remote = name;
                    if (!string.IsNullOrEmpty(cid)) _config.clientId = cid;
                    if (!string.IsNullOrEmpty(csec)) _config.clientSecret = csec;
                    if (body.ContainsKey("rootFolderId")) _config.rootFolderId = rootId;
                    _config.useCustomClient = useCustom;

                    if (useCustom)
                    {
                        cid = _config.clientId;
                        csec = _config.clientSecret;
                    }
                    else
                    {
                        cid = "";
                        csec = "";
                    }
                    rootId = _config.rootFolderId;
                    SaveConfig();
                }

                if (useCustom && string.IsNullOrEmpty(cid))
                {
                    WriteJson(res, 400, new Dictionary<string, object> { { "ok", false }, { "error", "Enter your Desktop OAuth Client ID and Client Secret first." } });
                    return;
                }

                ThreadPool.QueueUserWorkItem(delegate {
                    RunRcloneAuthFlow(name, useCustom, cid, csec, rootId);
                });

                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/open-logs")
            {
                try { Process.Start("explorer.exe", LogsDir); } catch { }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/preview/scan")
            {
                BeginPreviewScan(GetStr(body, "localPath", "").Trim());
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/browse/folder")
            {
                string picked = PickFolderOnSta();
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "path", picked ?? "" } });
                return;
            }

            if (path == "/api/drive/list")
            {
                BeginDriveList(GetStr(body, "path", ""));
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/drive/download-file")
            {
                string err;
                if (!StartFileDownload(GetStr(body, "remotePath", ""), GetStr(body, "localPath", ""), out err))
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/backup/cancel")
            {
                CancelBackup();
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            if (path == "/api/drive/cache/clear")
            {
                string err = ClearVfsCache();
                if (!string.IsNullOrEmpty(err))
                {
                    WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err } });
                    return;
                }
                WriteJson(res, 200, new Dictionary<string, object> { { "ok", true } });
                return;
            }

            WriteJson(res, 404, new Dictionary<string, object> { { "ok", false }, { "error", "Not found" } });
        }

        private static string PickFolderOnSta()
        {
            if (_uiHostForm == null || !_uiHostForm.IsHandleCreated) return "";
            string result = "";
            var done = new ManualResetEventSlim(false);
            _uiHostForm.BeginInvoke((MethodInvoker)delegate {
                try
                {
                    using (var dlg = new FolderBrowserDialog())
                    {
                        dlg.Description = "Select a local folder to sync to Google Drive";
                        dlg.ShowNewFolderButton = true;
                        if (dlg.ShowDialog() == DialogResult.OK)
                        {
                            result = dlg.SelectedPath;
                        }
                    }
                }
                finally
                {
                    done.Set();
                }
            });
            done.Wait(TimeSpan.FromMinutes(3));
            return result;
        }

        private static string SanitizeRemoteName(string name)
        {
            string clean = Regex.Replace(name ?? "gdrive", @"[^a-zA-Z0-9_\-]", "");
            return string.IsNullOrEmpty(clean) ? "gdrive" : clean;
        }

        private static int Clamp(int val, int min, int max)
        {
            if (val < min) return min;
            if (val > max) return max;
            return val;
        }

        private static List<KeyValuePair<Process, string>> GetRcloneProcessesWithCmd()
        {
            var list = new List<KeyValuePair<Process, string>>();
            try
            {
                var cmdByPid = new Dictionary<int, string>();
                using (var searcher = new ManagementObjectSearcher("SELECT ProcessId, CommandLine FROM Win32_Process WHERE Name = 'rclone.exe'"))
                using (var results = searcher.Get())
                {
                    foreach (ManagementObject obj in results)
                    {
                        try
                        {
                            int pid = Convert.ToInt32(obj["ProcessId"]);
                            string cmd = obj["CommandLine"] != null ? obj["CommandLine"].ToString() : "";
                            cmdByPid[pid] = cmd;
                        }
                        catch { }
                    }
                }
                foreach (var kv in cmdByPid)
                {
                    try
                    {
                        Process p = Process.GetProcessById(kv.Key);
                        if (!p.HasExited) list.Add(new KeyValuePair<Process, string>(p, kv.Value));
                    }
                    catch { }
                }
            }
            catch
            {
                try
                {
                    foreach (Process p in Process.GetProcessesByName("rclone"))
                    {
                        list.Add(new KeyValuePair<Process, string>(p, ""));
                    }
                }
                catch { }
            }
            return list;
        }

        private static bool AdoptLiveCopy()
        {
            Dictionary<string, object> stats = QueryRcStats();
            if (stats == null) return false;
            Process live = null;
            foreach (var item in GetRcloneProcessesWithCmd())
            {
                string cmd = item.Value ?? "";
                bool isMount = Regex.IsMatch(cmd, @"\brclone(?:\.exe)?""?\s+mount\b", RegexOptions.IgnoreCase);
                bool isCopy = Regex.IsMatch(cmd, @"\brclone(?:\.exe)?""?\s+copy\b|--rc-addr", RegexOptions.IgnoreCase);
                if (!isMount && (isCopy || string.IsNullOrEmpty(cmd)))
                {
                    live = item.Key;
                    break;
                }
            }
            if (live == null) return false;
            _activeRclone = live;
            lock (StateLock)
            {
                _sync.running = true;
                _sync.uploadVerb = "copy";
                _sync.compare = CompareLabel();
                _sync.lastStatus = "Attached to the copy that was already running.";
            }
            var thread = new Thread((ThreadStart)WatchAdoptedRclone);
            thread.IsBackground = true;
            thread.Start();
            return true;
        }

        private static void WatchAdoptedRclone()
        {
            try
            {
                int misses = 0;
                while (!_stopRequested && misses < 5)
                {
                    Dictionary<string, object> stats = QueryRcStats();
                    if (stats == null)
                    {
                        misses++;
                        Thread.Sleep(800);
                        continue;
                    }
                    misses = 0;
                    {
                        long bytes = GetLong(stats, "bytes");
                        double speed = GetDouble(stats, "speed");
                        double current = UpdateCurrentSpeed(bytes);
                        lock (StateLock)
                        {
                            _sync.running = true;
                            _sync.bytes = bytes;
                            _sync.totalBytes = GetLong(stats, "totalBytes");
                            _sync.transfers = GetLong(stats, "transfers");
                            _sync.totalTransfers = GetLong(stats, "totalTransfers");
                            _sync.checks = GetLong(stats, "checks");
                            _sync.totalChecks = GetLong(stats, "totalChecks");
                            _sync.skipped = _sync.checks;
                            _sync.errors = GetLong(stats, "errors");
                            _sync.speed = speed;
                            _sync.averageSpeed = GetDouble(stats, "elapsedTime") > 1 ? bytes / GetDouble(stats, "elapsedTime") : speed;
                            _sync.currentSpeed = current > 0 ? current : speed;
                            _sync.eta = GetNullableDouble(stats, "eta");
                            _sync.elapsedTime = GetDouble(stats, "elapsedTime");
                            _sync.transferring = ParseTransferring(stats);
                            _sync.checking = ParseChecking(stats);
                            _sync.uploadingNow = _sync.transferring.Count;
                            PlaceAdoptedFolder(_sync.transferring);
                            if (_sync.speedHistory == null) _sync.speedHistory = new List<double>();
                            _sync.speedHistory.Add(_sync.currentSpeed);
                            if (_sync.speedHistory.Count > 48) _sync.speedHistory.RemoveAt(0);
                        }
                    }
                    Thread.Sleep(800);
                }
            }
            catch { }
            finally
            {
                lock (StateLock)
                {
                    _sync.running = false;
                    _sync.transferring = new List<TransferItem>();
                    _sync.checking = new List<string>();
                    _sync.uploadingNow = 0;
                    _sync.speed = 0;
                    _sync.currentSpeed = 0;
                }
                _activeRclone = null;
            }
        }

        private static void PlaceAdoptedFolder(List<TransferItem> items)
        {
            List<FolderMapping> maps;
            lock (StateLock)
            {
                maps = _config.folders == null ? new List<FolderMapping>() : new List<FolderMapping>(_config.folders);
            }
            var enabled = new List<FolderMapping>();
            foreach (FolderMapping f in maps)
            {
                if (f != null && f.enabled && !string.IsNullOrEmpty(f.localPath)) enabled.Add(f);
            }
            int found = -1;
            if (items != null)
            {
                foreach (TransferItem t in items)
                {
                    if (t == null || string.IsNullOrEmpty(t.name)) continue;
                    string rel = t.name.Replace('/', Path.DirectorySeparatorChar);
                    for (int i = 0; i < enabled.Count; i++)
                    {
                        try
                        {
                            if (File.Exists(Path.Combine(enabled[i].localPath, rel))) { found = i; break; }
                        }
                        catch { }
                    }
                    if (found >= 0) break;
                }
            }
            lock (StateLock)
            {
                _sync.folderTotal = enabled.Count;
                if (found >= 0)
                {
                    _sync.folderIndex = found;
                    _sync.currentLocal = enabled[found].localPath;
                }
            }
        }

        private static void StartSync(bool dryRun)
        {
            StartSync(dryRun, false);
        }

        private static void StartSync(bool dryRun, bool fresh, bool userInitiated = true)
        {
            if (!userInitiated && AutoStartBlocked())
            {
                if (!_holdNoted)
                {
                    _holdNoted = true;
                    AddLog("info", "Staying paused until you press Resume.");
                }
                return;
            }
            lock (StateLock)
            {
                if (_sync.running) return;
                if (userInitiated)
                {
                    _userHold = false;
                    _holdNoted = false;
                    if (_checkpoint != null)
                    {
                        _checkpoint.userHold = false;
                        if (string.Equals(_checkpoint.reason, "user", StringComparison.OrdinalIgnoreCase)
                            || string.Equals(_checkpoint.reason, "error", StringComparison.OrdinalIgnoreCase))
                        {
                            _checkpoint.reason = "";
                        }
                        SaveCheckpointUnsafe();
                    }
                }
                _announceResume = userInitiated;
                _fatalCopyFault = false;
                _stopRequested = false;
                _haltForError = false;
                _pauseReason = "";
                _networkAnnounced = false;
                _trackCheckpoint = !dryRun;
                _resumeThisRun = _trackCheckpoint && !fresh && _checkpoint != null && _checkpoint.resumable;
                if (_trackCheckpoint && fresh) ClearCheckpointUnsafe();
                if (_trackCheckpoint && !_resumeThisRun)
                {
                    _checkpoint = new SyncCheckpoint();
                    _checkpoint.resumable = true;
                    _checkpoint.phase = "running";
                    _checkpoint.dryRun = false;
                }

                long keepBytes = _resumeThisRun ? _checkpoint.bytes : 0;
                long keepTransfers = _resumeThisRun ? _checkpoint.transfers : 0;
                long keepChecks = _resumeThisRun ? _checkpoint.checks : 0;
                long keepErrors = _resumeThisRun ? _checkpoint.errors : 0;
                long keepSkipBytes = _resumeThisRun ? _checkpoint.skippedBytes : 0;
                long keepSkipListed = _resumeThisRun ? _checkpoint.skippedListed : 0;
                var keepSkips = _resumeThisRun && _checkpoint.skippedFiles != null
                    ? new List<string>(_checkpoint.skippedFiles) : new List<string>();
                long keepUploadedListed = _resumeThisRun ? _checkpoint.uploadedListed : 0;
                var keepUploaded = _resumeThisRun && _checkpoint.uploadedFiles != null
                    ? new List<string>(_checkpoint.uploadedFiles) : new List<string>();

                _sync = new SyncStatus();
                _sync.running = true;
                _sync.dryRun = dryRun;
                _sync.uploadVerb = "copy";
                _config.compareMode = NormalizeCompare(_config.compareMode);
                _config.verboseSkips = true;
                _sync.compare = CompareLabel();
                _sync.parallelism = _config.transfers;
                _sync.effectiveChunkMb = EffectiveChunkMb(_config.transfers, _config.chunkSizeMb);
                _sync.resumedRun = _resumeThisRun;
                _sync.bytes = keepBytes;
                _sync.transfers = keepTransfers;
                _sync.checks = keepChecks;
                _sync.skipped = keepChecks;
                _sync.errors = keepErrors;
                _sync.skippedBytes = keepSkipBytes;
                _sync.skippedListed = keepSkipListed;
                _sync.skippedFiles = keepSkips;
                _sync.uploadedListed = keepUploadedListed;
                _sync.uploadedFiles = keepUploaded;
                _sync.failedFiles = _checkpoint.failedFiles == null ? new List<string>() : new List<string>(_checkpoint.failedFiles);
                if (_resumeThisRun)
                {
                    _sync.lastStatus = "Resuming at " + (_checkpoint.currentLocal ?? "the unfinished folder") + ". Finished folders stay finished.";
                }
                else
                {
                    _sync.lastStatus = dryRun ? ("Starting dry run (copy, " + _sync.compare + ")...") : ("Starting one-way copy (" + _sync.compare + ")...");
                }
                _sideDoneBytes = 0; _sideDoneTotalBytes = 0; _sideDoneTransfers = 0; _sideDoneTotalTransfers = 0;
                _sideDoneChecks = 0; _sideDoneTotalChecks = 0; _sideDoneErrors = 0;
                _rateBytes = -1;
                _rateAt = DateTime.MinValue;
                _lastCurrentSpeed = 0;
                _lastSkipLogAt = 0;
                _lastProgressLogChecks = -1;
                _lastProgressLogTransfers = -1;
            }
            if (!_resumeThisRun)
            {
                try { if (File.Exists(SummaryPath)) File.Delete(SummaryPath); } catch { }
                try { if (File.Exists(SessionLogPath)) File.Delete(SessionLogPath); } catch { }
            }

            _syncThread = new Thread((ThreadStart)delegate { RunSyncLoop(dryRun); });
            _syncThread.IsBackground = true;
            _syncThread.Start();
        }

        private static string StartOneFolder(string localPath)
        {
            if (string.IsNullOrEmpty(localPath) || !Directory.Exists(localPath)) return "That folder is not on this laptop.";
            lock (StateLock)
            {
                if (_sync.running) return "A copy is already running.";
                if (_checkpoint != null && _checkpoint.resumable) return "Resume or start over before copying a single folder. A paused copy is still waiting.";
            }
            lock (StateLock)
            {
                var kept = new List<FolderMapping>();
                foreach (var f in _config.folders)
                {
                    if (string.Equals(f.localPath, localPath, StringComparison.OrdinalIgnoreCase))
                    {
                        kept.Add(new FolderMapping { enabled = true, localPath = f.localPath, remotePath = f.remotePath, archiveUpload = f.archiveUpload });
                    }
                }
                if (kept.Count == 0) return "That folder is not in the mapped list.";
                _oneFolder = kept;
            }
            StartSync(false, true);
            return null;
        }

        private static List<FolderMapping> _oneFolder;

        private static bool StartReupload(List<string> requested, out int started, out string error)
        {
            started = 0;
            error = null;
            if (_retryRunning)
            {
                error = "A re-upload is already running.";
                return false;
            }
            var jobs = ResolveReupload(requested);
            int count = 0;
            foreach (var pair in jobs) count += pair.Value.Count;
            if (count == 0)
            {
                error = "None of those files were found in the mapped folders. They may still be uploading.";
                return false;
            }
            started = count;
            _retryTotal = count;
            _retryDone = 0;
            _retryRunning = true;
            _retryStatus = "Re-uploading " + count + " file(s) into the same Drive folder.";
            var copy = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
            foreach (var pair in jobs) copy[pair.Key] = new List<string>(pair.Value);
            AddLog("info", _retryStatus);
            var thread = new Thread((ThreadStart)delegate { RunReupload(copy); });
            thread.IsBackground = true;
            thread.Start();
            return true;
        }

        private static Dictionary<string, List<string>> ResolveReupload(List<string> requested)
        {
            var jobs = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
            var busy = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            List<FolderMapping> maps;
            string prefer;
            lock (StateLock)
            {
                maps = new List<FolderMapping>(_config.folders);
                prefer = _sync.currentLocal ?? "";
                _retryMainBusy = _sync.running;
                if (_sync.transferring != null)
                {
                    foreach (var t in _sync.transferring)
                    {
                        if (t == null || string.IsNullOrEmpty(t.name)) continue;
                        NoteBusy(busy, t.name);
                    }
                }
            }
            if (_retryHostMode)
            {
                try
                {
                    var req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + HttpPort + "/api/state");
                    req.Method = "GET";
                    req.Timeout = 4000;
                    using (var resp = (HttpWebResponse)req.GetResponse())
                    using (var sr = new StreamReader(resp.GetResponseStream(), Encoding.UTF8))
                    {
                        var state = Json.Deserialize<Dictionary<string, object>>(sr.ReadToEnd());
                        object syncObj;
                        if (state != null && state.TryGetValue("sync", out syncObj))
                        {
                            var sync = syncObj as Dictionary<string, object>;
                            if (sync != null && GetBool(sync, "running", false)) _retryMainBusy = true;
                            object raw;
                            if (sync != null && sync.TryGetValue("transferring", out raw) && raw is System.Collections.ArrayList)
                            {
                                foreach (object o in (System.Collections.ArrayList)raw)
                                {
                                    var m = o as Dictionary<string, object>;
                                    if (m == null) continue;
                                    NoteBusy(busy, GetStr(m, "name", ""));
                                }
                            }
                            if (sync != null && string.IsNullOrEmpty(prefer)) prefer = GetStr(sync, "currentLocal", "");
                        }
                    }
                }
                catch { }
            }

            var raws = new List<string>();
            if (requested != null)
            {
                foreach (string raw in requested)
                {
                    if (!string.IsNullOrEmpty(raw)) raws.Add(raw);
                }
            }
            if (raws.Count == 0 && _checkpoint != null && _checkpoint.failedFiles != null)
            {
                foreach (string entry in _checkpoint.failedFiles)
                {
                    if (!string.IsNullOrEmpty(entry)) raws.Add(entry);
                }
            }

            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (string raw in raws)
            {
                string pinned;
                string rel = ResolveOneReupload(raw, maps, out pinned);
                if (rel.Length == 0) continue;
                if (busy.Contains(rel) || !seen.Add((pinned ?? "") + "|" + rel)) continue;
                string root = pinned;
                if (string.IsNullOrEmpty(root) || !FileUnderRoot(root, rel))
                    root = FindMappedFile(rel, maps, prefer);
                if (string.IsNullOrEmpty(root)) continue;
                List<string> list;
                if (!jobs.TryGetValue(root, out list))
                {
                    list = new List<string>();
                    jobs[root] = list;
                }
                list.Add(rel);
            }
            return jobs;
        }

        private static void NoteBusy(HashSet<string> busy, string name)
        {
            if (busy == null || string.IsNullOrEmpty(name)) return;
            busy.Add(name.Replace('\\', '/'));
            string rel = NormalizeRel(name);
            if (rel.Length > 0) busy.Add(rel);
        }

        private static string NormalizeRel(string raw)
        {
            string rel = (raw ?? "").Trim();
            int cut = rel.IndexOf(" — ", StringComparison.Ordinal);
            if (cut > 0) rel = rel.Substring(0, cut).Trim();
            cut = rel.IndexOf(": Failed to copy:", StringComparison.OrdinalIgnoreCase);
            if (cut > 0) rel = rel.Substring(0, cut).Trim();
            int bar = rel.LastIndexOf('|');
            if (bar >= 0 && bar < rel.Length - 1)
            {
                string left = rel.Substring(0, bar);
                string right = rel.Substring(bar + 1).Trim();
                if (right.Length > 0 && (left.IndexOf(':') >= 0 || left.IndexOf('\\') >= 0 || left.IndexOf('/') >= 0))
                    rel = right;
            }
            rel = rel.Replace('\\', '/').Trim();
            if (rel.Length >= 2 && char.IsLetter(rel[0]) && rel[1] == ':')
            {
                string stripped = StripMappedRoot(rel.Replace('/', '\\'));
                if (stripped.Length == 0) return "";
                rel = stripped.Replace('\\', '/');
            }
            while (rel.StartsWith("/")) rel = rel.Substring(1);
            if (rel.Length == 0 || rel.IndexOf("..", StringComparison.Ordinal) >= 0 || rel.IndexOf(':') >= 0) return "";
            return rel;
        }

        private static string ResolveOneReupload(string raw, List<FolderMapping> maps, out string pinnedRoot)
        {
            pinnedRoot = "";
            string text = (raw ?? "").Trim();
            int cut = text.IndexOf(" — ", StringComparison.Ordinal);
            if (cut > 0) text = text.Substring(0, cut).Trim();
            cut = text.IndexOf(": Failed to copy:", StringComparison.OrdinalIgnoreCase);
            if (cut > 0) text = text.Substring(0, cut).Trim();
            int bar = text.LastIndexOf('|');
            if (bar > 0)
            {
                string left = text.Substring(0, bar).Trim();
                string right = NormalizeRel(text.Substring(bar + 1));
                if (right.Length > 0 && Directory.Exists(left))
                {
                    pinnedRoot = left;
                    return right;
                }
            }
            string win = text.Replace('/', '\\');
            if (win.Length >= 2 && char.IsLetter(win[0]) && win[1] == ':')
            {
                string root = MatchMappedRoot(win, maps);
                if (root.Length > 0)
                {
                    string rel = StripOneRoot(win, root);
                    if (rel.Length > 0)
                    {
                        pinnedRoot = root;
                        return rel;
                    }
                }
            }
            return NormalizeRel(text);
        }

        private static string MatchMappedRoot(string absPath, List<FolderMapping> maps)
        {
            string full;
            try { full = Path.GetFullPath(absPath); }
            catch { return ""; }
            if (maps == null) return "";
            string best = "";
            foreach (FolderMapping f in maps)
            {
                if (f == null || string.IsNullOrEmpty(f.localPath)) continue;
                string root;
                try { root = Path.GetFullPath(f.localPath).TrimEnd('\\'); }
                catch { continue; }
                if (full.StartsWith(root + "\\", StringComparison.OrdinalIgnoreCase) || string.Equals(full, root, StringComparison.OrdinalIgnoreCase))
                {
                    if (root.Length > best.Length) best = f.localPath;
                }
            }
            return best;
        }

        private static string StripOneRoot(string absPath, string rootPath)
        {
            try
            {
                string full = Path.GetFullPath(absPath);
                string root = Path.GetFullPath(rootPath).TrimEnd('\\');
                string prefix = root + "\\";
                if (!full.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) return "";
                return full.Substring(prefix.Length).Replace('\\', '/');
            }
            catch { return ""; }
        }

        private static string StripMappedRoot(string absPath)
        {
            List<FolderMapping> maps;
            lock (StateLock)
            {
                maps = _config.folders == null ? new List<FolderMapping>() : new List<FolderMapping>(_config.folders);
            }
            string root = MatchMappedRoot(absPath, maps);
            if (root.Length == 0) return "";
            return StripOneRoot(absPath, root);
        }

        private static bool FileUnderRoot(string root, string rel)
        {
            try
            {
                string baseRoot = Path.GetFullPath(root);
                string full = Path.GetFullPath(Path.Combine(baseRoot, rel.Replace('/', Path.DirectorySeparatorChar)));
                if (!full.StartsWith(baseRoot, StringComparison.OrdinalIgnoreCase)) return false;
                return File.Exists(full);
            }
            catch { return false; }
        }

        private static string FindMappedFile(string rel, List<FolderMapping> maps, string prefer)
        {
            string relWin = rel.Replace('/', Path.DirectorySeparatorChar);
            var order = new List<FolderMapping>();
            foreach (var f in maps)
            {
                if (f == null || !f.enabled || string.IsNullOrEmpty(f.localPath)) continue;
                if (string.Equals(f.localPath, prefer, StringComparison.OrdinalIgnoreCase)) order.Insert(0, f);
                else order.Add(f);
            }
            foreach (var f in order)
            {
                try
                {
                    string root = Path.GetFullPath(f.localPath);
                    string full = Path.GetFullPath(Path.Combine(root, relWin));
                    if (!full.StartsWith(root, StringComparison.OrdinalIgnoreCase)) continue;
                    if (File.Exists(full)) return f.localPath;
                }
                catch { }
            }
            return "";
        }

        private static void RunReupload(Dictionary<string, List<string>> jobs)
        {
            try
            {
                string remote;
                int transfers, checkers, chunkMb, pacerMs, tpsLimit, minAge;
                var maps = new List<FolderMapping>();
                bool mainBusy;
                lock (StateLock)
                {
                    remote = _config.remote;
                    transfers = _config.transfers;
                    checkers = _config.checkers;
                    chunkMb = _config.chunkSizeMb;
                    pacerMs = _config.pacerMinSleepMs;
                    tpsLimit = _config.tpsLimit;
                    minAge = _config.minAgeMinutes;
                    maps.AddRange(_config.folders);
                    mainBusy = _sync.running || _retryMainBusy;
                }
                if (!mainBusy) mainBusy = LiveCopyIsRunning();
                if (mainBusy && transfers > 4) transfers = 4;
                if (mainBusy && chunkMb > 64) chunkMb = 64;
                int chunkUsed = EffectiveChunkMb(transfers, chunkMb);
                foreach (var pair in jobs)
                {
                    string remotePath = "";
                    foreach (var f in maps)
                    {
                        if (string.Equals(f.localPath, pair.Key, StringComparison.OrdinalIgnoreCase)) { remotePath = f.remotePath; break; }
                    }
                    if (string.IsNullOrEmpty(remotePath)) continue;
                    string listPath = Path.Combine(LogsDir, "retry-files.txt");
                    File.WriteAllLines(listPath, pair.Value.ToArray(), new UTF8Encoding(false));
                    string target = remote + ":" + remotePath.Trim('/');
                    string logFile = Path.Combine(LogsDir, "retry_session.jsonl");
                    string args = BuildRetryArgs(pair.Key, target, transfers, checkers, chunkUsed, pacerMs, tpsLimit, minAge, logFile, listPath);
                    AddLog("info", "Re-uploading " + pair.Value.Count + " file(s) to " + target);
                    var psi = new ProcessStartInfo(_rclonePath, args);
                    psi.CreateNoWindow = true;
                    psi.UseShellExecute = false;
                    psi.WorkingDirectory = BaseDir;
                    psi.RedirectStandardOutput = true;
                    psi.RedirectStandardError = true;
                    try { File.AppendAllText(Path.Combine(LogsDir, "retry-host.log"), DateTime.Now.ToString("s") + " copy " + pair.Value.Count + " file(s) to " + target + Environment.NewLine); } catch { }
                    using (var proc = Process.Start(psi))
                    {
                        _retryRclone = proc;
                        string errText = "";
                        var outReader = new Thread((ThreadStart)delegate
                        {
                            try { proc.StandardOutput.ReadToEnd(); } catch { }
                        });
                        var errReader = new Thread((ThreadStart)delegate
                        {
                            try { errText = proc.StandardError.ReadToEnd(); } catch { }
                        });
                        outReader.IsBackground = true;
                        errReader.IsBackground = true;
                        outReader.Start();
                        errReader.Start();
                        proc.WaitForExit();
                        outReader.Join(2000);
                        errReader.Join(2000);
                        try { File.AppendAllText(Path.Combine(LogsDir, "retry-host.log"), DateTime.Now.ToString("s") + " exit " + proc.ExitCode + " " + target + Environment.NewLine); } catch { }
                        _retryRclone = null;
                        if (proc.ExitCode == 0)
                        {
                            _retryDone += pair.Value.Count;
                            _retryStatus = "Re-uploaded " + _retryDone + " of " + _retryTotal + " into the same Drive folder.";
                            AddLog("info", "Finished re-upload into " + target);
                            if (!_retryHostMode)
                            {
                                lock (StateLock)
                                {
                                    if (_checkpoint.failedFiles != null)
                                    {
                                        _checkpoint.failedFiles.RemoveAll(delegate(string e) {
                                            return e.StartsWith(pair.Key + "|", StringComparison.OrdinalIgnoreCase);
                                        });
                                        SaveCheckpointUnsafe();
                                    }
                                }
                            }
                        }
                        else
                        {
                            AddLog("error", "Re-upload into " + target + " stopped with exit code " + proc.ExitCode);
                        }
                    }
                }
            }
            catch (Exception ex)
            {
                try { File.AppendAllText(Path.Combine(LogsDir, "retry-host.log"), DateTime.Now.ToString("s") + " " + ex + Environment.NewLine); } catch { }
                AddLog("error", "Re-upload failed: " + ex.Message);
            }
            finally
            {
                _retryRunning = false;
                if (_retryDone >= _retryTotal && _retryTotal > 0) _retryStatus = "Re-upload finished. " + _retryDone + " file(s) were sent to the same Drive folder.";
                else if (string.IsNullOrEmpty(_retryStatus)) _retryStatus = "Re-upload stopped.";
                AddLog("info", _retryStatus);
            }
        }

        private static string BuildRetryArgs(string local, string target, int transfers, int checkers, int chunkMb, int pacerMs, int tpsLimit, int minAgeMinutes, string logFile, string filesFrom)
        {
            var args = new StringBuilder();
            args.Append("copy \"").Append(local).Append("\" \"").Append(target).Append("\"");
            args.Append(" --files-from \"").Append(filesFrom).Append("\"");
            args.Append(CompareArg()).Append(" --fast-list").Append(BandwidthArg());
            args.Append(" --buffer-size ").Append(BufferMbFor(transfers)).Append("M --max-buffer-memory 512M");
            args.Append(" --retries 12 --retries-sleep 5s --low-level-retries 20 --timeout 10m --contimeout 60s");
            args.Append(" --transfers ").Append(transfers);
            args.Append(" --checkers ").Append(Math.Min(checkers, 16));
            args.Append(" --drive-chunk-size ").Append(chunkMb).Append("M");
            args.Append(" --drive-upload-cutoff ").Append(chunkMb).Append("M");
            args.Append(" --drive-pacer-min-sleep ").Append(pacerMs).Append("ms --drive-pacer-burst 1000");
            if (tpsLimit > 0) args.Append(" --tpslimit ").Append(tpsLimit);
            if (minAgeMinutes > 0) args.Append(" --min-age ").Append(minAgeMinutes).Append("m");
            // --files-from cannot be combined with --exclude-from. The list is already the exact files.
            args.Append(" --stats 5s --log-level INFO --log-file \"").Append(logFile).Append("\"");
            return args.ToString();
        }

        private static Dictionary<string, object> RetryStateObject()
        {
            return new Dictionary<string, object> {
                { "running", _retryRunning },
                { "status", _retryStatus ?? "" },
                { "total", _retryTotal },
                { "done", _retryDone }
            };
        }

        private static bool StartBackup(string remoteSub, string localDir, out string error)
        {
            error = null;
            if (_backupRunning)
            {
                error = "A download is already running.";
                return false;
            }
            remoteSub = (remoteSub ?? "").Replace('\\', '/').Trim().Trim('/');
            if (remoteSub.Length == 0 || remoteSub.IndexOf("..") >= 0 || remoteSub.IndexOf(':') >= 0)
            {
                error = "Enter a Drive folder such as LaptopSync/Documents.";
                return false;
            }
            if (string.IsNullOrEmpty(localDir) || localDir.IndexOf("..") >= 0)
            {
                error = "Enter a folder on this PC, such as D:\\DriveBackup.";
                return false;
            }
            try { localDir = Path.GetFullPath(localDir); }
            catch { error = "That folder path is not valid."; return false; }
            try { Directory.CreateDirectory(localDir); }
            catch (Exception ex) { error = "Could not create that folder. " + ex.Message; return false; }
            string remote;
            lock (StateLock) { remote = string.IsNullOrEmpty(_config.remote) ? "gdrive" : _config.remote; }
            string source = remote + ":" + remoteSub;
            _backupRunning = true;
            _backupError = false;
            _backupRemote = remoteSub;
            _backupLocal = localDir;
            _backupStatus = "Downloading " + source + " into " + localDir + ". Files already there at the same size are skipped.";
            string dest = localDir;
            var thread = new Thread((ThreadStart)delegate
            {
                try
                {
                    var args = new StringBuilder();
                    args.Append("copy \"").Append(source).Append("\" \"").Append(dest).Append("\"");
                    args.Append(" --size-only --fast-list").Append(BandwidthArg()).Append(" --transfers 4 --checkers 8");
                    args.Append(" --retries 8 --retries-sleep 5s --low-level-retries 10 --timeout 10m");
                    args.Append(" --stats 2s --stats-one-line --log-level INFO --log-file \"").Append(Path.Combine(LogsDir, "backup_session.log")).Append("\"");
                    var psi = new ProcessStartInfo(_rclonePath, args.ToString());
                    psi.CreateNoWindow = true;
                    psi.UseShellExecute = false;
                    psi.WorkingDirectory = BaseDir;
                    string blog = Path.Combine(LogsDir, "backup_session.log");
                    try { if (File.Exists(blog)) File.Delete(blog); } catch { }
                    using (var proc = Process.Start(psi))
                    {
                        _backupProc = proc;
                        while (!proc.HasExited && !_shuttingDown)
                        {
                            ReadBackupProgress(blog);
                            Thread.Sleep(1000);
                        }
                        if (!proc.HasExited) proc.WaitForExit();
                        ReadBackupProgress(blog);
                        _backupProc = null;
                        _backupError = proc.ExitCode != 0;
                        _backupStatus = proc.ExitCode == 0
                            ? "Download finished in " + dest + "."
                            : "Download stopped with exit code " + proc.ExitCode + ".";
                    }
                }
                catch (Exception ex)
                {
                    _backupError = true;
                    _backupStatus = "Download failed. " + ex.Message;
                }
                finally
                {
                    _backupRunning = false;
                }
            });
            thread.IsBackground = true;
            thread.Start();
            return true;
        }

        private static Dictionary<string, object> BackupStateObject()
        {
            return new Dictionary<string, object> {
                { "running", _backupRunning },
                { "status", _backupStatus ?? "" },
                { "remotePath", _backupRemote ?? "" },
                { "localPath", _backupLocal ?? "" },
                { "error", _backupError },
                { "bytes", _backupBytes },
                { "totalBytes", _backupTotal },
                { "speed", _backupSpeed }
            };
        }

        private static Dictionary<string, object> MountStateObject()
        {
            string defLetter, defRemote;
            lock (StateLock)
            {
                defLetter = string.IsNullOrEmpty(_config.mountLetter) ? "G" : _config.mountLetter;
                defRemote = _config.mountRemote ?? "";
            }
            lock (MountLock)
            {
                bool running = _mountProcess != null && !_mountProcess.HasExited;
                string letter = running && !string.IsNullOrEmpty(_mountLetter)
                    ? _mountLetter
                    : (string.IsNullOrEmpty(_mountLetter) ? defLetter : _mountLetter);
                string remotePath = running ? (_mountRemote ?? "") : (string.IsNullOrEmpty(_mountRemote) ? defRemote : _mountRemote);
                return new Dictionary<string, object> {
                    { "running", running },
                    { "letter", letter },
                    { "remotePath", remotePath },
                    { "status", _mountStatus ?? "" },
                    { "error", _mountError },
                    { "winfspInstalled", WinFspInstalled() },
                    { "cacheBytes", VfsCacheBytes() }
                };
            }
        }

        private static void TryAutoMountOnLaunch()
        {
            bool shouldMount;
            string letter, remoteSub;
            lock (StateLock)
            {
                shouldMount = _config.mountOnLaunch;
                letter = string.IsNullOrEmpty(_config.mountLetter) ? "G" : _config.mountLetter;
                remoteSub = _config.mountRemote ?? "";
            }
            if (!shouldMount || !WinFspInstalled()) return;
            RefreshMountProcess(true);
            lock (MountLock)
            {
                if (_mountProcess != null && !_mountProcess.HasExited) return;
            }
            string err = TryStartMount(letter, remoteSub);
            if (!string.IsNullOrEmpty(err)) AddLog("notice", "Auto-mount skipped: " + err);
            else AddLog("info", "Auto-mounted Google Drive as " + letter + ":.");
        }

        private static bool TryParseMountCommandLine(string cmd, out string letter, out string remoteSub, out string sourceLabel)
        {
            letter = "G";
            remoteSub = "";
            sourceLabel = "";
            if (string.IsNullOrEmpty(cmd)) return false;
            Match m = Regex.Match(cmd, @"\bmount\s+(?:""([^""]+)""|(\S+))\s+([D-Zd-z]):", RegexOptions.IgnoreCase);
            if (!m.Success) return false;
            string src = !string.IsNullOrEmpty(m.Groups[1].Value) ? m.Groups[1].Value : m.Groups[2].Value;
            letter = m.Groups[3].Value.ToUpperInvariant();
            sourceLabel = src;
            int colon = src.IndexOf(':');
            if (colon >= 0 && colon + 1 < src.Length)
                remoteSub = src.Substring(colon + 1).Trim('/');
            return true;
        }

        private static void RefreshMountProcess(bool forceScan)
        {
            lock (MountLock)
            {
                if (_mountProcess != null)
                {
                    try
                    {
                        if (!_mountProcess.HasExited) return;
                        int code = 0;
                        try { code = _mountProcess.ExitCode; } catch { }
                        _mountProcess = null;
                        if (code != 0 && !_mountError)
                        {
                            _mountError = true;
                            _mountStatus = "Drive letter " + _mountLetter + ": stopped unexpectedly (exit code " + code + ").";
                        }
                        else if (code == 0 && _mountStatus.IndexOf("shows", StringComparison.OrdinalIgnoreCase) >= 0)
                        {
                            _mountError = false;
                            _mountStatus = "Drive letter is off.";
                        }
                    }
                    catch
                    {
                        _mountProcess = null;
                    }
                }

                if (!forceScan && (DateTime.UtcNow - _mountScanAt).TotalSeconds < 3) return;
                _mountScanAt = DateTime.UtcNow;

                Process[] anyRclone;
                try { anyRclone = Process.GetProcessesByName("rclone"); }
                catch { return; }
                if (anyRclone == null || anyRclone.Length == 0) return;

                foreach (var item in GetRcloneProcessesWithCmd())
                {
                    string letter, remoteSub, sourceLabel;
                    if (TryParseMountCommandLine(item.Value, out letter, out remoteSub, out sourceLabel))
                    {
                        _mountProcess = item.Key;
                        _mountLetter = letter;
                        _mountRemote = remoteSub;
                        _mountError = false;
                        _mountStatus = "Drive letter " + letter + ": shows " + (remoteSub.Length == 0 ? "all of Google Drive" : sourceLabel) + ". Pasting a file here uploads it. Copying a file out saves a copy on this PC. Files already on D: and the other disks stay where they are.";
                        break;
                    }
                }
            }
        }

        private static bool WinFspInstalled()
        {
            return File.Exists(@"C:\Program Files (x86)\WinFsp\bin\winfsp-x64.dll")
                || File.Exists(@"C:\Program Files\WinFsp\bin\winfsp-x64.dll");
        }

        private static string TryStartMount(string letter, string remoteSub)
        {
            if (!WinFspInstalled())
                return "A Drive letter needs WinFsp, and it is not installed. Upload and download work without it. Install WinFsp, then turn the drive letter on.";
            letter = (letter ?? "G").Trim().TrimEnd(':').ToUpperInvariant();
            if (letter.Length != 1 || letter[0] < 'D' || letter[0] > 'Z')
                return "Choose a drive letter from D to Z.";
            remoteSub = (remoteSub ?? "").Replace('\\', '/').Trim().Trim('/');
            if (remoteSub.IndexOf("..") >= 0 || remoteSub.IndexOf(':') >= 0)
                return "Enter a Drive folder, or leave it blank to mount the whole remote.";

            RefreshMountProcess(true);
            lock (MountLock)
            {
                if (_mountProcess != null && !_mountProcess.HasExited)
                    return "Drive letter " + _mountLetter + ": is already on. Turn it off first if you want to change it.";
            }

            if (Directory.Exists(letter + ":\\"))
                return "Drive letter " + letter + ": is already in use on this PC. Choose another letter.";

            string remote;
            lock (StateLock) { remote = string.IsNullOrEmpty(_config.remote) ? "gdrive" : _config.remote; }
            string source = remoteSub.Length == 0 ? remote + ":" : remote + ":" + remoteSub;
            try
            {
                Directory.CreateDirectory(Path.Combine(BaseDir, "vfs-cache"));
                string cache = Path.Combine(BaseDir, "vfs-cache");
                var psi = new ProcessStartInfo(_rclonePath, "mount \"" + source + "\" " + letter + ": --vfs-cache-mode writes --vfs-write-back 5s --drive-use-trash --dir-cache-time 30s --cache-dir \"" + cache + "\"");
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.RedirectStandardError = true;
                psi.WorkingDirectory = BaseDir;

                var errLines = new StringBuilder();
                var proc = new Process();
                proc.StartInfo = psi;
                proc.ErrorDataReceived += delegate(object sender, DataReceivedEventArgs e)
                {
                    if (!string.IsNullOrWhiteSpace(e.Data) && errLines.Length < 1000)
                    {
                        lock (errLines) { errLines.AppendLine(e.Data.Trim()); }
                    }
                };
                proc.Start();
                proc.BeginErrorReadLine();

                for (int i = 0; i < 15; i++)
                {
                    if (proc.HasExited) break;
                    if (Directory.Exists(letter + ":\\")) break;
                    Thread.Sleep(150);
                }

                if (proc.HasExited)
                {
                    string detail;
                    lock (errLines) { detail = errLines.ToString().Trim(); }
                    string firstLine = string.IsNullOrEmpty(detail) ? ("rclone exited with code " + proc.ExitCode) : detail.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries)[0];
                    lock (MountLock)
                    {
                        _mountProcess = null;
                        _mountError = true;
                        _mountStatus = "Could not start drive letter " + letter + ":. " + firstLine;
                    }
                    return "Could not start drive letter " + letter + ":. " + firstLine;
                }

                lock (MountLock)
                {
                    _mountProcess = proc;
                    _mountLetter = letter;
                    _mountRemote = remoteSub;
                    _mountError = false;
                    _mountStatus = "Drive letter " + letter + ": shows " + (remoteSub.Length == 0 ? "all of Google Drive" : source) + ". Pasting a file here uploads it. Copying a file out saves a copy on this PC. Files already on D: and the other disks stay where they are.";
                }
                return null;
            }
            catch (Exception ex)
            {
                lock (MountLock)
                {
                    _mountError = true;
                    _mountStatus = "Could not start the drive letter. " + ex.Message;
                }
                return "Could not start the drive letter. " + ex.Message;
            }
        }

        private static string TryStopMount()
        {
            RefreshMountProcess(true);
            string stoppedLetter = "G";
            lock (MountLock)
            {
                if (!string.IsNullOrEmpty(_mountLetter)) stoppedLetter = _mountLetter;
                try
                {
                    if (_mountProcess != null && !_mountProcess.HasExited)
                    {
                        _mountProcess.Kill();
                        _mountProcess.WaitForExit(3000);
                    }
                }
                catch { }
                _mountProcess = null;
            }

            foreach (var item in GetRcloneProcessesWithCmd())
            {
                string l, r, s;
                if (TryParseMountCommandLine(item.Value, out l, out r, out s))
                {
                    stoppedLetter = l;
                    try
                    {
                        item.Key.Kill();
                        item.Key.WaitForExit(3000);
                    }
                    catch { }
                }
            }

            lock (MountLock)
            {
                _mountProcess = null;
                _mountError = false;
                _mountStatus = "Drive letter " + stoppedLetter + ": is off.";
            }
            return null;
        }

        private static void RunRetryHost()
        {
            Directory.CreateDirectory(BaseDir);
            Directory.CreateDirectory(LogsDir);
            _rclonePath = ResolveRclonePath();
            LoadConfig();
            try { LoadCheckpoint(); } catch { }
            _retryHostMode = true;
            var listener = new HttpListener();
            listener.Prefixes.Add("http://127.0.0.1:48221/");
            try
            {
                listener.Start();
            }
            catch (Exception ex)
            {
                try { File.AppendAllText(Path.Combine(LogsDir, "retry-host.log"), DateTime.Now.ToString("s") + " HttpListener failed: " + ex.Message + Environment.NewLine); } catch { }
                return;
            }
            try { File.AppendAllText(Path.Combine(LogsDir, "retry-host.log"), DateTime.Now.ToString("s") + " listening on http://127.0.0.1:48221/" + Environment.NewLine); } catch { }
            while (listener.IsListening)
            {
                HttpListenerContext ctx = null;
                try { ctx = listener.GetContext(); }
                catch { break; }
                var req = ctx.Request;
                var res = ctx.Response;
                res.Headers["Access-Control-Allow-Origin"] = "*";
                res.Headers["Access-Control-Allow-Headers"] = "Content-Type";
                res.Headers["Access-Control-Allow-Methods"] = "POST, OPTIONS";
                try
                {
                    if (req.HttpMethod == "OPTIONS")
                    {
                        res.StatusCode = 204;
                        res.Close();
                        continue;
                    }
                    string reqPath = (req.Url.AbsolutePath ?? "/").TrimEnd('/');
                    var body = ReadJsonBody(req);
                    if (reqPath == "/backup")
                    {
                        string errB;
                        if (!StartBackup(GetStr(body, "remotePath", ""), GetStr(body, "localPath", ""), out errB))
                            WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", errB } });
                        else
                            WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "status", _backupStatus } });
                        continue;
                    }
                    if (reqPath == "/mount")
                    {
                        string errM = GetBool(body, "enabled", false)
                            ? TryStartMount(GetStr(body, "letter", "G"), GetStr(body, "remotePath", ""))
                            : TryStopMount();
                        if (!string.IsNullOrEmpty(errM))
                            WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", errM } });
                        else
                            WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "status", _mountStatus ?? "" } });
                        continue;
                    }
                    var paths = new List<string>();
                    object rawPaths;
                    if (body.TryGetValue("paths", out rawPaths) && rawPaths is System.Collections.ArrayList)
                    {
                        foreach (object item in (System.Collections.ArrayList)rawPaths)
                        {
                            if (item != null) paths.Add(Convert.ToString(item));
                        }
                    }
                    string err;
                    int started;
                    if (!StartReupload(paths, out started, out err))
                    {
                        WriteJson(res, 409, new Dictionary<string, object> { { "ok", false }, { "error", err ?? "Could not start" } });
                    }
                    else
                    {
                        WriteJson(res, 200, new Dictionary<string, object> { { "ok", true }, { "started", started }, { "status", _retryStatus ?? "" } });
                    }
                }
                catch (Exception ex)
                {
                    try { WriteJson(res, 500, new Dictionary<string, object> { { "ok", false }, { "error", ex.Message } }); }
                    catch { try { res.Close(); } catch { } }
                }
            }
        }

        private static bool StartRetryFailed()
        {
            string err;
            int started;
            return StartReupload(null, out started, out err);
        }

        private static bool AutoStartBlocked()
        {
            if (_shuttingDown || _userHold) return true;
            SyncCheckpoint c = _checkpoint;
            if (c == null) return false;
            if (c.userHold) return true;
            if (!c.resumable) return false;
            string reason = c.reason ?? "";
            return string.Equals(reason, "user", StringComparison.OrdinalIgnoreCase)
                || string.Equals(reason, "error", StringComparison.OrdinalIgnoreCase);
        }

        private static void RememberUserHold()
        {
            lock (StateLock)
            {
                if (_checkpoint == null) _checkpoint = new SyncCheckpoint();
                _checkpoint.userHold = true;
                if (_sync.running || _checkpoint.resumable)
                {
                    _checkpoint.reason = "user";
                    _checkpoint.phase = "paused";
                    _checkpoint.resumable = true;
                }
                SaveCheckpointUnsafe();
            }
        }

        private static bool IsFatalCopyFault(string msg)
        {
            if (string.IsNullOrEmpty(msg)) return false;
            return msg.IndexOf("invalid_grant", StringComparison.OrdinalIgnoreCase) >= 0
                || msg.IndexOf("token expired", StringComparison.OrdinalIgnoreCase) >= 0
                || msg.IndexOf("invalid_client", StringComparison.OrdinalIgnoreCase) >= 0
                || msg.IndexOf("unauthorized_client", StringComparison.OrdinalIgnoreCase) >= 0;
        }

        private static void StopSync()
        {
            if (!_shuttingDown)
            {
                _userHold = true;
                _holdNoted = true;
                _pauseReason = "user";
                _watchRestart = false;
                _stopRequested = true;
                try
                {
                    if (_watchTimer != null) { _watchTimer.Dispose(); _watchTimer = null; }
                }
                catch { }
                RememberUserHold();
            }
            if (!_sync.running && !_sync.waitingNetwork)
            {
                UpdateTrayText("DriveSync: Paused");
                return;
            }
            if (string.IsNullOrEmpty(_pauseReason)) _pauseReason = "user";
            _stopRequested = true;
            _watchRestart = false;
            PostRcQuit();
            try
            {
                var p = _activeRclone;
                if (p != null && !p.HasExited)
                {
                    if (!p.WaitForExit(1800)) p.Kill();
                }
            }
            catch { }
            try
            {
                var side = _sideRclone;
                if (side != null && !side.HasExited) side.Kill();
            }
            catch { }
        }

        private static bool LiveCopyIsRunning()
        {
            try
            {
                var req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + HttpPort + "/api/state");
                req.Method = "GET";
                req.Timeout = 4000;
                using (var resp = (HttpWebResponse)req.GetResponse())
                using (var sr = new StreamReader(resp.GetResponseStream(), Encoding.UTF8))
                {
                    var state = Json.Deserialize<Dictionary<string, object>>(sr.ReadToEnd());
                    object syncObj;
                    if (state == null || !state.TryGetValue("sync", out syncObj)) return false;
                    var sync = syncObj as Dictionary<string, object>;
                    return sync != null && GetBool(sync, "running", false);
                }
            }
            catch { return false; }
        }

        private static void ApplyLiveTransfers(int transfers, int checkers)
        {
            try
            {
                var req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + RcPort + "/options/set");
                req.Method = "POST";
                req.ContentType = "application/json";
                req.Timeout = 2000;
                byte[] payload = Encoding.UTF8.GetBytes("{\"main\":{\"Transfers\":" + transfers + ",\"Checkers\":" + checkers + "}}");
                req.ContentLength = payload.Length;
                using (var stream = req.GetRequestStream()) stream.Write(payload, 0, payload.Length);
                using (var resp = req.GetResponse()) { }
            }
            catch { }
        }

        private static void PostRcQuit()
        {
            try
            {
                var req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + RcPort + "/core/quit");
                req.Method = "POST";
                req.ContentLength = 0;
                req.Timeout = 1000;
                using (var resp = req.GetResponse()) { }
            }
            catch { }
        }

        private static void RunSyncLoop(bool dryRun)
        {
            string remote;
            int transfers, checkers, chunkMb, pacerMs, tpsLimit;
            List<FolderMapping> enabledFolders = new List<FolderMapping>();

            int minAge = 0;
            lock (StateLock)
            {
                remote = _config.remote;
                transfers = _config.transfers;
                checkers = _config.checkers;
                chunkMb = _config.chunkSizeMb;
                pacerMs = _config.pacerMinSleepMs;
                tpsLimit = _config.tpsLimit;
                minAge = _config.minAgeMinutes;
                if (_oneFolder != null)
                {
                    enabledFolders = _oneFolder;
                    _oneFolder = null;
                }
                else
                {
                    foreach (var f in _config.folders)
                    {
                        if (f.enabled && Directory.Exists(f.localPath)) enabledFolders.Add(f);
                    }
                }
                _sync.folderTotal = enabledFolders.Count;
            }

            if (enabledFolders.Count == 0)
            {
                lock (StateLock)
                {
                    _sync.running = false;
                    _sync.lastStatus = "No enabled existing folders to sync";
                }
                AddLog("notice", "No enabled local folders exist to sync.");
                UpdateTrayText("DriveSync: Idle (no folders)");
                _oneFolder = null;
                return;
            }

            long baseBytes, baseTotalBytes, baseTransfers, baseTotalTransfers, baseChecks, baseTotalChecks, baseErrors;
            lock (StateLock)
            {
                baseBytes = _sync.bytes;
                baseTotalBytes = _sync.totalBytes;
                baseTransfers = _sync.transfers;
                baseTotalTransfers = _sync.totalTransfers;
                baseChecks = _sync.checks;
                baseTotalChecks = _sync.totalChecks;
                baseErrors = _sync.errors;
            }
            string logFile = SessionLogPath;
            if (!_resumeThisRun)
            {
                try { if (File.Exists(logFile)) File.Delete(logFile); } catch { }
            }
            int chunkUsed = EffectiveChunkMb(transfers, chunkMb);
            int startIdx = 0;
            if (_resumeThisRun)
            {
                startIdx = enabledFolders.Count;
                for (int i = 0; i < enabledFolders.Count; i++)
                {
                    if (!DoneContains(FolderKey(enabledFolders[i]))) { startIdx = i; break; }
                }
                AddLog("info", "Resuming copy. " + startIdx + " folder(s) already finished. Continuing at folder " + Math.Min(startIdx + 1, enabledFolders.Count) + " of " + enabledFolders.Count + ".");
                if (_announceResume) MaybeNotifyBalloon("DriveSync", "Resuming the unfinished copy. Finished folders are not started again.");
                _announceResume = false;
            }
            else if (_trackCheckpoint)
            {
                lock (StateLock)
                {
                    _checkpoint.order = new List<string>();
                    foreach (var f in enabledFolders) _checkpoint.order.Add(FolderKey(f));
                    _checkpoint.done = new List<string>();
                    _checkpoint.failedFiles = new List<string>();
                    _checkpoint.folderTotal = enabledFolders.Count;
                    _checkpoint.folderIndex = 0;
                    _checkpoint.phase = "running";
                    _checkpoint.resumable = true;
                    _checkpoint.dryRun = false;
                    SaveCheckpointUnsafe();
                }
            }

            try
            {
                RotateLogs();
                for (int idx = startIdx; idx < enabledFolders.Count; idx++)
                {
                    if (_stopRequested || _shuttingDown) break;
                    FolderMapping fm = enabledFolders[idx];
                    string folderKey = FolderKey(fm);
                    if (DoneContains(folderKey))
                    {
                        AddLog("info", "Skipping finished folder " + fm.localPath);
                        continue;
                    }
                    WaitForSideFolder(folderKey);
                    if (DoneContains(folderKey))
                    {
                        AddLog("info", "Skipping finished folder " + fm.localPath);
                        continue;
                    }
                    if (fm.archiveUpload)
                    {
                        if (UploadFolderAsArchive(fm, remote, idx, enabledFolders.Count))
                        {
                            MarkFolderDone(folderKey, idx, enabledFolders.Count, fm);
                            AddLog("info", "Uploaded " + fm.localPath + " as one archive.");
                        }
                        continue;
                    }
                    MaybeStartNextFolder(enabledFolders, idx, remote, transfers, checkers, chunkMb, pacerMs, tpsLimit, minAge, dryRun);
                    _activeFolderIndex = idx;
                    string target = remote + ":" + fm.remotePath;
                    bool folderDone = false;
                    int attempt = 0;
                    while (!folderDone && !_stopRequested && !_shuttingDown)
                    {
                    _fatalCopyFault = false;
                    attempt++;
                    if (!WaitUntilOnline(fm.localPath, idx, enabledFolders.Count)) break;

                    lock (StateLock)
                    {
                        _sync.folderIndex = idx;
                        _sync.currentLocal = fm.localPath;
                        _sync.currentRemote = fm.remotePath;
                        _sync.transferring = new List<TransferItem>();
                        _sync.checking = new List<string>();
                    }

                    AddLog("info", string.Format("=== [{0}/{1}] COPY {2} -> {3}{4} ===",
                        idx + 1, enabledFolders.Count, fm.localPath, target, dryRun ? " (DRY RUN)" : ""));

                    long logOffset = File.Exists(logFile) ? new FileInfo(logFile).Length : 0;

                    // Always `copy`, never `sync`: rclone sync would delete Drive files that are gone locally.
                    // Compare mode uses CompareArg(): size+modtime (default), --checksum (MD5), or --size-only.
                    // Do not pass --ignore-existing (that would skip updates).
                    // Drive does not support multi-thread uploads (rclone: "multithread writing not supported"),
                    // so --multi-thread-streams is intentionally omitted.
                    // RAM: each transfer buffers one --drive-chunk-size plus --buffer-size 16M.
                    // EffectiveChunkMb keeps transfers * chunk <= 2048 MiB (16 x 128M, or 32 x 64M).
                    string args = BuildCopyArgs(fm.localPath, target, transfers, checkers, chunkUsed, pacerMs, tpsLimit, minAge, logFile, dryRun, null, true);
                    AddLog("info", "rclone " + args);

                    var psi = new ProcessStartInfo(_rclonePath, args);
                    psi.CreateNoWindow = true;
                    psi.UseShellExecute = false;
                    psi.RedirectStandardError = true;
                    psi.RedirectStandardOutput = true;

                    long folderBytes = 0, folderTotalBytes = 0, folderTransfers = 0, folderTotalTransfers = 0, folderChecks = 0, folderTotalChecks = 0, folderErrors = 0;
                    _logFolderBytes = 0; _logFolderTotalBytes = 0; _logFolderTransfers = 0; _logFolderTotalTransfers = 0;
                    _logFolderChecks = 0; _logFolderTotalChecks = 0; _logFolderErrors = 0; _logFolderSpeed = 0; _logFolderElapsed = 0;

                    using (var proc = Process.Start(psi))
                    {
                        _activeRclone = proc;
                        proc.BeginOutputReadLine();
                        proc.BeginErrorReadLine();

                        bool firstStats = true;
                        int progressTick = 0;
                        while (!proc.HasExited)
                        {
                            if (_stopRequested)
                            {
                                PostRcQuit();
                                Thread.Sleep(400);
                                if (!proc.HasExited) { try { proc.Kill(); } catch { } }
                                break;
                            }

                            if (firstStats)
                            {
                                Thread.Sleep(250);
                                firstStats = false;
                            }
                            logOffset = TailJsonLog(logFile, logOffset, fm.localPath);
                            Dictionary<string, object> stats = QueryRcStats();
                            if (stats != null)
                            {
                                folderBytes = GetLong(stats, "bytes");
                                folderTotalBytes = GetLong(stats, "totalBytes");
                                folderTransfers = GetLong(stats, "transfers");
                                folderTotalTransfers = GetLong(stats, "totalTransfers");
                                folderChecks = GetLong(stats, "checks");
                                folderTotalChecks = GetLong(stats, "totalChecks");
                                folderErrors = GetLong(stats, "errors");
                                double speed = GetDouble(stats, "speed");
                                double elapsed = GetDouble(stats, "elapsedTime");
                                double? eta = GetNullableDouble(stats, "eta");

                                var trList = ParseTransferring(stats);
                                var chkList = ParseChecking(stats);
                                long sessionBytes = baseBytes + _sideDoneBytes + folderBytes;
                                double current = UpdateCurrentSpeed(sessionBytes);

                                lock (StateLock)
                                {
                                    _sync.bytes = sessionBytes;
                                    _sync.totalBytes = baseTotalBytes + _sideDoneTotalBytes + folderTotalBytes;
                                    _sync.transfers = baseTransfers + _sideDoneTransfers + folderTransfers;
                                    _sync.totalTransfers = baseTotalTransfers + _sideDoneTotalTransfers + folderTotalTransfers;
                                    _sync.checks = baseChecks + _sideDoneChecks + folderChecks;
                                    _sync.totalChecks = baseTotalChecks + _sideDoneTotalChecks + folderTotalChecks;
                                    // rclone "checks" counts unchanged files. It does not include "transfers".
                                    _sync.skipped = _sync.checks;
                                    _sync.errors = baseErrors + _sideDoneErrors + folderErrors;
                                    _sync.speed = speed;
                                    _sync.averageSpeed = speed;
                                    _sync.currentSpeed = current;
                                    _sync.eta = eta;
                                    _sync.elapsedTime = elapsed;
                                    _sync.transferring = trList;
                                    _sync.checking = chkList;
                                    _sync.uploadingNow = trList.Count;
                                    _sync.parallelism = transfers;
                                    _sync.effectiveChunkMb = chunkUsed;
                                    if (_sync.speedHistory == null) _sync.speedHistory = new List<double>();
                                    _sync.speedHistory.Add(current);
                                    if (_sync.speedHistory.Count > 48) _sync.speedHistory.RemoveAt(0);
                                    progressTick++;
                                    if (_trackCheckpoint && (progressTick % 4) == 0)
                                    {
                                        RememberProgress(idx, enabledFolders.Count, fm.localPath, fm.remotePath);
                                    }
                                }

                                if (progressTick == 1 || (progressTick % 4) == 0)
                                {
                                    LogCompareProgress(fm.localPath, chkList, trList, baseChecks + _sideDoneChecks + folderChecks, baseTransfers + _sideDoneTransfers + folderTransfers);
                                }

                                double pct = (_sync.totalBytes > 0) ? Math.Min(100, (_sync.bytes * 100.0) / _sync.totalBytes) : 0;
                                UpdateTrayText(string.Format("DriveSync: {0:0.0}% ({1}/s)", pct, FormatBytesShort(current > 0 ? current : speed)));
                            }
                            Thread.Sleep(800);
                        }

                        proc.WaitForExit();
                        TailJsonLog(logFile, logOffset, fm.localPath);
                        if (_logFolderBytes > folderBytes) folderBytes = _logFolderBytes;
                        if (_logFolderTotalBytes > folderTotalBytes) folderTotalBytes = _logFolderTotalBytes;
                        if (_logFolderTransfers > folderTransfers) folderTransfers = _logFolderTransfers;
                        if (_logFolderTotalTransfers > folderTotalTransfers) folderTotalTransfers = _logFolderTotalTransfers;
                        if (_logFolderChecks > folderChecks) folderChecks = _logFolderChecks;
                        if (_logFolderTotalChecks > folderTotalChecks) folderTotalChecks = _logFolderTotalChecks;
                        if (_logFolderErrors > folderErrors) folderErrors = _logFolderErrors;
                        lock (StateLock)
                        {
                            _sync.bytes = baseBytes + _sideDoneBytes + folderBytes;
                            _sync.totalBytes = baseTotalBytes + _sideDoneTotalBytes + folderTotalBytes;
                            _sync.transfers = baseTransfers + _sideDoneTransfers + folderTransfers;
                            _sync.totalTransfers = baseTotalTransfers + _sideDoneTotalTransfers + folderTotalTransfers;
                            _sync.checks = baseChecks + _sideDoneChecks + folderChecks;
                            _sync.totalChecks = baseTotalChecks + _sideDoneTotalChecks + folderTotalChecks;
                            _sync.skipped = _sync.checks;
                            _sync.errors = baseErrors + _sideDoneErrors + folderErrors;
                            if (_logFolderElapsed > _sync.elapsedTime) _sync.elapsedTime = _logFolderElapsed;
                            if (_logFolderSpeed > 0 && _sync.averageSpeed <= 0) _sync.averageSpeed = _logFolderSpeed;
                        }
                        int exitCode = proc.ExitCode;
                        _activeRclone = null;
                        if (exitCode == 0 && !_stopRequested && !_shuttingDown)
                        {
                            folderDone = true;
                            MarkFolderDone(folderKey, idx, enabledFolders.Count, fm);
                            AddLog("info", "Finished folder " + fm.localPath + ". Later resumes skip it.");
                        }
                        else if (!_stopRequested && !_shuttingDown)
                        {
                            if (folderErrors == 0) folderErrors = 1;
                            bool giveUp = _fatalCopyFault || attempt >= 6;
                            AddLog("error", "Folder " + fm.localPath + " stopped with rclone exit code " + exitCode + " (attempt " + attempt + " of 6).");
                            if (giveUp)
                            {
                                _haltForError = true;
                                _pauseReason = "error";
                                _stopRequested = true;
                                _userHold = true;
                                _watchRestart = false;
                                if (_fatalCopyFault)
                                    AddLog("notice", "Paused because Google sign-in needs to be refreshed. It stays paused until you press Resume.");
                                else
                                    AddLog("notice", "Paused on " + fm.localPath + ". It stays paused until you press Resume. Earlier folders stay finished.");
                            }
                        }
                    }

                    baseBytes += folderBytes;
                    baseTotalBytes += folderTotalBytes;
                    baseTransfers += folderTransfers;
                    baseTotalTransfers += folderTotalTransfers;
                    baseChecks += folderChecks;
                    baseTotalChecks += folderTotalChecks;
                    baseErrors += folderErrors;

                    if (!folderDone && !_stopRequested && !_shuttingDown)
                    {
                        int waitSec = Math.Min(30, 5 * attempt);
                        AddLog("notice", "Retrying " + fm.localPath + " in " + waitSec + "s. Files already copied stay skipped.");
                        for (int s = 0; s < waitSec && !_stopRequested && !_shuttingDown; s++) Thread.Sleep(1000);
                    }
                    } // attempt
                    if (!folderDone) break;
                }
            }
            catch (Exception ex)
            {
                AddLog("error", "Sync failure: " + ex.Message);
            }
            finally
            {
                lock (StateLock)
                {
                    _sync.running = false;
                    _sync.transferring = new List<TransferItem>();
                    _sync.checking = new List<string>();
                    _sync.uploadingNow = 0;
                    _sync.speed = 0;
                    _sync.currentSpeed = 0;
                    _sync.eta = null;
                    _sync.skipped = _sync.checks;
                    _sync.summaryReady = true;
                    _sync.summaryStopped = _stopRequested;
                    _sync.summaryUploaded = _sync.transfers;
                    _sync.summarySkipped = _sync.checks;
                    _sync.summaryErrors = _sync.errors;
                    _sync.summaryBytes = _sync.bytes;
                    _sync.summarySkippedBytes = _sync.skippedBytes;
                    _sync.summaryText = string.Format(
                        "Uploaded {0}, skipped {1} (already on Drive), errors {2}, bytes sent {3}.",
                        _sync.transfers, _sync.checks, _sync.errors, FormatBytesShort(_sync.bytes));
                    bool allDone = !dryRun && enabledFolders.Count > 0 && !_stopRequested && !_shuttingDown && !_haltForError;
                    if (allDone)
                    {
                        foreach (var f in enabledFolders)
                        {
                            if (!DoneContains(FolderKey(f))) { allDone = false; break; }
                        }
                    }
                    if (dryRun)
                    {
                        _sync.lastCompleted = !_stopRequested && !_shuttingDown;
                        _sync.lastStatus = _sync.lastCompleted
                            ? ("Dry run finished. " + _sync.summaryText)
                            : ("Dry run paused. " + _sync.summaryText);
                    }
                    else if (_stopRequested || _shuttingDown || !allDone)
                    {
                        _sync.lastCompleted = false;
                        string why = _userHold ? "user" : (_shuttingDown ? "shutdown" : (_haltForError ? "error" : (_pauseReason == "network" ? "network" : "user")));
                        string place = _sync.currentLocal;
                        if (string.IsNullOrEmpty(place) && enabledFolders.Count > 0)
                        {
                            int at = Math.Max(0, Math.Min(_activeFolderIndex, enabledFolders.Count - 1));
                            place = enabledFolders[at].localPath;
                        }
                        if (why == "user" || why == "error")
                            _sync.lastStatus = "Paused at " + place + ". It stays paused until you press Resume. Finished folders are not copied again. " + _sync.summaryText;
                        else
                            _sync.lastStatus = "Paused at " + place + ". Resume continues here. Finished folders are not copied again. " + _sync.summaryText;
                        if (_trackCheckpoint) MarkPaused(why, place);
                    }
                    else
                    {
                        _sync.lastCompleted = true;
                        _sync.lastStatus = (_sync.errors > 0)
                            ? ("Completed with " + _sync.errors + " error(s). " + _sync.summaryText)
                            : ("Completed. " + _sync.summaryText);
                        if (_trackCheckpoint) MarkComplete();
                    }
                    _sync.summaryStopped = !_sync.lastCompleted;
                    SaveLastSummary(_sync);
                    if (_trackCheckpoint && !dryRun) PushHistory(_sync.lastCompleted ? "completed" : "paused", _sync.lastStatus, _sync.resumedRun);
                }
                AddLog("info", _sync.lastStatus);
                bool restartLater = _watchRestart && _sync.lastCompleted && !_stopRequested && !_userHold && !_shuttingDown && !dryRun && _config.watchFolders;
                _watchRestart = false;
                if (_sync.lastCompleted) MaybeNotifyBalloon("DriveSync", "Copy finished. " + _sync.summaryText);
                else if (!restartLater) MaybeNotifyBalloon("DriveSync", "Copy paused. It stays paused until you press Resume.");
                UpdateTrayText("DriveSync: " + (_sync.lastCompleted ? "Idle" : "Paused"));
                RefreshAccountsAndQuota();
                if (restartLater)
                {
                    ThreadPool.QueueUserWorkItem(delegate
                    {
                        Thread.Sleep(2000);
                        if (_shuttingDown || _stopRequested || AutoStartBlocked()) return;
                        StartSync(false, false, false);
                    });
                }
            }
        }

        private static bool NetworkUp()
        {
            try { return NetworkInterface.GetIsNetworkAvailable(); }
            catch { return true; }
        }

        private static bool WaitUntilOnline(string place, int index, int total)
        {
            while (!_stopRequested && !_shuttingDown)
            {
                bool online = NetworkUp();
                bool metered = online && _config.pauseOnMetered && IsMeteredConnection();
                if (online && !metered)
                {
                    lock (StateLock) { _sync.waitingNetwork = false; }
                    _networkAnnounced = false;
                    return true;
                }
                if (!_networkAnnounced)
                {
                    _networkAnnounced = true;
                    string why = metered
                        ? "This network is metered. The copy stays paused until an unmetered connection is available."
                        : "Network is down. The copy stays on " + place + " and continues when the connection returns.";
                    AddLog("notice", why);
                    MaybeNotifyBalloon("DriveSync", metered ? "Paused on a metered network." : "Network is down. The copy will continue at " + place + ".");
                }
                lock (StateLock)
                {
                    _sync.waitingNetwork = true;
                    _sync.lastStatus = metered
                        ? "Paused because this connection is metered. Will continue at " + place + "."
                        : "Waiting for network. Will continue at " + place + " (folder " + (index + 1) + " of " + total + ").";
                    if (_trackCheckpoint)
                    {
                        _pauseReason = metered ? "metered" : "network";
                        RememberProgress(index, total, place, _sync.currentRemote);
                        _checkpoint.phase = "interrupted";
                        _checkpoint.reason = _pauseReason;
                        _checkpoint.resumable = true;
                        _checkpoint.statusText = _sync.lastStatus;
                        SaveCheckpointUnsafe();
                    }
                }
                UpdateTrayText(metered ? "DriveSync: Paused on metered network" : "DriveSync: Waiting for network");
                for (int i = 0; i < 6 && !_stopRequested && !_shuttingDown; i++) Thread.Sleep(500);
            }
            return false;
        }

        private static string FolderKey(FolderMapping f)
        {
            string local = (f.localPath ?? "").Trim().TrimEnd('\\');
            string remote = (f.remotePath ?? "").Trim().Trim('/');
            return local + "|" + remote;
        }

        private static bool DoneContains(string key)
        {
            if (_checkpoint == null || _checkpoint.done == null) return false;
            foreach (string d in _checkpoint.done)
            {
                if (string.Equals(d, key, StringComparison.OrdinalIgnoreCase)) return true;
            }
            return false;
        }

        private static void RememberProgress(int index, int total, string local, string remote)
        {
            if (_checkpoint == null) _checkpoint = new SyncCheckpoint();
            _checkpoint.folderIndex = index;
            _checkpoint.folderTotal = total;
            _checkpoint.currentLocal = local ?? "";
            _checkpoint.currentRemote = remote ?? "";
            _checkpoint.bytes = _sync.bytes;
            _checkpoint.transfers = _sync.transfers;
            _checkpoint.checks = _sync.checks;
            _checkpoint.errors = _sync.errors;
            _checkpoint.skippedBytes = _sync.skippedBytes;
            _checkpoint.skippedListed = _sync.skippedListed;
            _checkpoint.skippedFiles = _sync.skippedFiles == null ? new List<string>() : new List<string>(_sync.skippedFiles);
            _checkpoint.phase = _checkpoint.phase == "interrupted" ? _checkpoint.phase : "running";
            _checkpoint.resumable = true;
            SaveCheckpointUnsafe();
        }

        private static void MarkFolderDone(string key, int index, int total, FolderMapping fm)
        {
            if (!_trackCheckpoint) return;
            lock (StateLock)
            {
                if (_checkpoint.done == null) _checkpoint.done = new List<string>();
                if (!DoneContains(key)) _checkpoint.done.Add(key);
                RememberProgress(index, total, fm.localPath, fm.remotePath);
                _checkpoint.phase = "running";
                SaveCheckpointUnsafe();
            }
        }

        private static void MarkSideFolderDone(string key)
        {
            if (!_trackCheckpoint) return;
            lock (StateLock)
            {
                if (_checkpoint.done == null) _checkpoint.done = new List<string>();
                if (!DoneContains(key)) _checkpoint.done.Add(key);
                SaveCheckpointUnsafe();
            }
        }

        private static void MarkPaused(string reason, string place)
        {
            if (_checkpoint == null) _checkpoint = new SyncCheckpoint();
            _checkpoint.resumable = true;
            _checkpoint.phase = reason == "shutdown" ? "interrupted" : "paused";
            _checkpoint.reason = reason ?? "user";
            bool hold = reason == "user" || reason == "error";
            _checkpoint.userHold = hold;
            if (hold) _userHold = true;
            _checkpoint.folderIndex = _activeFolderIndex;
            _checkpoint.currentLocal = place ?? _checkpoint.currentLocal;
            if (!string.IsNullOrEmpty(_sync.currentRemote)) _checkpoint.currentRemote = _sync.currentRemote;
            _checkpoint.statusText = _sync.lastStatus;
            _checkpoint.bytes = _sync.bytes;
            _checkpoint.transfers = _sync.transfers;
            _checkpoint.checks = _sync.checks;
            _checkpoint.errors = _sync.errors;
            _checkpoint.skippedBytes = _sync.skippedBytes;
            _checkpoint.skippedListed = _sync.skippedListed;
            _checkpoint.skippedFiles = _sync.skippedFiles == null ? new List<string>() : new List<string>(_sync.skippedFiles);
            _checkpoint.uploadedListed = _sync.uploadedListed;
            _checkpoint.uploadedFiles = _sync.uploadedFiles == null ? new List<string>() : new List<string>(_sync.uploadedFiles);
            SaveCheckpointUnsafe();
        }

        private static void MarkComplete()
        {
            if (_checkpoint == null) _checkpoint = new SyncCheckpoint();
            _checkpoint.resumable = false;
            _checkpoint.phase = "complete";
            _checkpoint.reason = "";
            _checkpoint.userHold = false;
            _userHold = false;
            _checkpoint.statusText = _sync.lastStatus;
            _checkpoint.bytes = _sync.bytes;
            _checkpoint.transfers = _sync.transfers;
            _checkpoint.checks = _sync.checks;
            _checkpoint.errors = _sync.errors;
            SaveCheckpointUnsafe();
        }

        private static void ClearCheckpointUnsafe()
        {
            _checkpoint = new SyncCheckpoint();
            _checkpoint.phase = "complete";
            _checkpoint.resumable = false;
            _checkpoint.userHold = false;
            SaveCheckpointUnsafe();
        }

        private static void SaveCheckpointUnsafe()
        {
            try
            {
                if (_checkpoint == null) _checkpoint = new SyncCheckpoint();
                _checkpoint.updatedAt = DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss");
                Directory.CreateDirectory(LogsDir);
                string tmp = CheckpointPath + ".tmp";
                File.WriteAllText(tmp, Json.Serialize(_checkpoint), Encoding.UTF8);
                if (File.Exists(CheckpointPath)) File.Delete(CheckpointPath);
                File.Move(tmp, CheckpointPath);
            }
            catch { }
        }

        private static void LoadCheckpoint()
        {
            if (!File.Exists(CheckpointPath)) return;
            try
            {
                var c = Json.Deserialize<SyncCheckpoint>(File.ReadAllText(CheckpointPath, Encoding.UTF8));
                if (c == null) return;
                if (c.done == null) c.done = new List<string>();
                if (c.order == null) c.order = new List<string>();
                if (c.skippedFiles == null) c.skippedFiles = new List<string>();
                if (c.failedFiles == null) c.failedFiles = new List<string>();
                if (c.uploadedFiles == null) c.uploadedFiles = new List<string>();
                if (c.phase == "running")
                {
                    c.phase = "interrupted";
                    c.reason = string.IsNullOrEmpty(c.reason) ? "shutdown" : c.reason;
                    c.resumable = true;
                    if (string.IsNullOrEmpty(c.statusText)) c.statusText = "The laptop stopped during the copy. Resume continues at " + c.currentLocal + ".";
                }
                if (c.phase == "paused" || c.phase == "interrupted") c.resumable = true;
                if (c.phase == "complete") c.resumable = false;
                _checkpoint = c;
                _userHold = c.userHold
                    || string.Equals(c.reason, "user", StringComparison.OrdinalIgnoreCase)
                    || string.Equals(c.reason, "error", StringComparison.OrdinalIgnoreCase);
                if (c.resumable)
                {
                    if (_userHold)
                    {
                        string place = string.IsNullOrEmpty(c.currentLocal) ? "the last folder" : c.currentLocal;
                        _sync.lastStatus = "Paused at " + place + ". It stays paused until you press Resume.";
                    }
                    else
                    {
                        _sync.lastStatus = string.IsNullOrEmpty(c.statusText)
                            ? ("Paused at " + c.currentLocal + ". Resume continues here.")
                            : c.statusText;
                    }
                    _sync.summaryReady = true;
                    _sync.summaryStopped = true;
                    _sync.summaryText = _sync.lastStatus;
                    _sync.bytes = c.bytes;
                    _sync.transfers = c.transfers;
                    _sync.checks = c.checks;
                    _sync.skipped = c.checks;
                    _sync.errors = c.errors;
                    _sync.skippedBytes = c.skippedBytes;
                    _sync.skippedListed = c.skippedListed;
                    _sync.skippedFiles = new List<string>(c.skippedFiles);
                    _sync.failedFiles = new List<string>(c.failedFiles);
                    _sync.folderIndex = c.folderIndex;
                    _sync.folderTotal = c.folderTotal;
                    _sync.currentLocal = c.currentLocal;
                    _sync.currentRemote = c.currentRemote;
                    AddLog("notice", _sync.lastStatus);
                }
            }
            catch { }
        }

        private static Dictionary<string, object> CheckpointObject()
        {
            var c = _checkpoint ?? new SyncCheckpoint();
            return new Dictionary<string, object> {
                { "resumable", c.resumable },
                { "phase", c.phase ?? "" },
                { "reason", c.reason ?? "" },
                { "folderIndex", c.folderIndex },
                { "folderTotal", c.folderTotal },
                { "currentLocal", c.currentLocal ?? "" },
                { "currentRemote", c.currentRemote ?? "" },
                { "done", c.done ?? new List<string>() },
                { "failedFiles", c.failedFiles ?? new List<string>() },
                { "statusText", c.statusText ?? "" },
                { "updatedAt", c.updatedAt ?? "" }
            };
        }

        private static void LoadHistory()
        {
            if (!File.Exists(HistoryPath)) return;
            try
            {
                var list = Json.Deserialize<List<RunRecord>>(File.ReadAllText(HistoryPath, Encoding.UTF8));
                if (list != null) _history = list;
            }
            catch { }
        }

        private static void PushHistory(string kind, string text, bool resumed)
        {
            if (_history == null) _history = new List<RunRecord>();
            _history.Insert(0, new RunRecord {
                at = DateTime.Now.ToString("yyyy-MM-dd HH:mm"),
                kind = kind ?? "",
                text = text ?? "",
                uploaded = _sync.transfers,
                skipped = _sync.checks,
                errors = _sync.errors,
                bytes = _sync.bytes,
                resumed = resumed
            });
            while (_history.Count > 20) _history.RemoveAt(_history.Count - 1);
            try { File.WriteAllText(HistoryPath, Json.Serialize(_history), Encoding.UTF8); } catch { }
        }

        private static void RecordFailure(string obj, string localRoot)
        {
            string rel = (obj ?? "").Trim();
            if (rel.Length == 0) return;
            try
            {
                if (Path.IsPathRooted(rel) && !string.IsNullOrEmpty(localRoot) && rel.StartsWith(localRoot, StringComparison.OrdinalIgnoreCase))
                {
                    rel = rel.Substring(localRoot.Length).TrimStart('\\', '/');
                }
            }
            catch { }
            rel = rel.Replace('\\', '/');
            string entry = (localRoot ?? "") + "|" + rel;
            lock (StateLock)
            {
                if (_checkpoint.failedFiles == null) _checkpoint.failedFiles = new List<string>();
                bool exists = false;
                foreach (string f in _checkpoint.failedFiles)
                {
                    if (string.Equals(f, entry, StringComparison.OrdinalIgnoreCase)) { exists = true; break; }
                }
                if (!exists && _checkpoint.failedFiles.Count < 200) _checkpoint.failedFiles.Add(entry);
                if (_sync.failedFiles == null) _sync.failedFiles = new List<string>();
                if (_sync.failedFiles.Count < 200) _sync.failedFiles.Add(rel);
            }
        }

        private static void NoteSessionEnding()
        {
            _shuttingDown = true;
            _stopRequested = true;
            _watchRestart = false;
            if (!_userHold) _pauseReason = "shutdown";
            lock (StateLock)
            {
                if (_userHold && _checkpoint != null)
                {
                    _checkpoint.userHold = true;
                    _checkpoint.reason = "user";
                    _checkpoint.phase = "paused";
                    _checkpoint.resumable = true;
                    SaveCheckpointUnsafe();
                }
                else if (_sync.running && _trackCheckpoint)
                {
                    _checkpoint.phase = "interrupted";
                    _checkpoint.reason = "shutdown";
                    _checkpoint.userHold = false;
                    _checkpoint.resumable = true;
                    _checkpoint.folderIndex = _activeFolderIndex;
                    if (string.IsNullOrEmpty(_checkpoint.currentLocal)) _checkpoint.currentLocal = _sync.currentLocal;
                    _checkpoint.statusText = "Laptop shut down during the copy. Resume continues at " + _checkpoint.currentLocal + ".";
                    _checkpoint.bytes = _sync.bytes;
                    _checkpoint.transfers = _sync.transfers;
                    _checkpoint.checks = _sync.checks;
                    _checkpoint.errors = _sync.errors;
                    SaveCheckpointUnsafe();
                }
            }
            PostRcQuit();
        }

        private static void MaybeNotifyBalloon(string title, string text)
        {
            bool enabled;
            lock (StateLock) { enabled = _config.notifyOnComplete; }
            if (!enabled || string.IsNullOrEmpty(text)) return;
            string key = (title ?? "") + "\n" + text;
            lock (BalloonLock)
            {
                DateTime now = DateTime.UtcNow;
                if ((now - _lastBalloonAt).TotalSeconds < 60) return;
                if (string.Equals(key, _lastBalloonKey, StringComparison.Ordinal) && (now - _lastBalloonAt).TotalSeconds < 180) return;
                _lastBalloonKey = key;
                _lastBalloonAt = now;
            }
            Balloon(title, text);
        }

        private static void Balloon(string title, string text)
        {
            try
            {
                if (_trayIcon != null && !string.IsNullOrEmpty(text))
                {
                    if (text.Length > 220) text = text.Substring(0, 220);
                    _trayIcon.ShowBalloonTip(4000, title, text, ToolTipIcon.Info);
                }
            }
            catch { }
        }

        private static Dictionary<string, object> QueryRcStats()
        {
            try
            {
                var req = (HttpWebRequest)WebRequest.Create("http://127.0.0.1:" + RcPort + "/core/stats");
                req.Method = "POST";
                req.ContentLength = 0;
                req.Timeout = 1500;
                using (var resp = (HttpWebResponse)req.GetResponse())
                using (var sr = new StreamReader(resp.GetResponseStream(), Encoding.UTF8))
                {
                    string json = sr.ReadToEnd();
                    return Json.Deserialize<Dictionary<string, object>>(json);
                }
            }
            catch
            {
                return null;
            }
        }

        private static List<TransferItem> ParseTransferring(Dictionary<string, object> stats)
        {
            var list = new List<TransferItem>();
            object raw;
            if (!stats.TryGetValue("transferring", out raw) || !(raw is System.Collections.ArrayList)) return list;
            foreach (object o in (System.Collections.ArrayList)raw)
            {
                var m = o as Dictionary<string, object>;
                if (m == null) continue;
                list.Add(new TransferItem {
                    name = GetStr(m, "name", ""),
                    size = GetLong(m, "size"),
                    bytes = GetLong(m, "bytes"),
                    percentage = GetDouble(m, "percentage"),
                    speed = GetDouble(m, "speed")
                });
            }
            return list;
        }

        private static List<string> ParseChecking(Dictionary<string, object> stats)
        {
            var list = new List<string>();
            object raw;
            if (!stats.TryGetValue("checking", out raw) || !(raw is System.Collections.ArrayList)) return list;
            foreach (object o in (System.Collections.ArrayList)raw)
            {
                if (o != null) list.Add(Convert.ToString(o));
            }
            return list;
        }

        private static long TailJsonLog(string path, long offset, string folderLabel)
        {
            if (!File.Exists(path)) return offset;
            try
            {
                using (var fs = new FileStream(path, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete))
                {
                    if (fs.Length <= offset) return fs.Length;
                    fs.Seek(offset, SeekOrigin.Begin);
                    int count = (int)Math.Min(fs.Length - offset, 1024 * 1024);
                    byte[] buf = new byte[count];
                    int n = fs.Read(buf, 0, count);
                    if (n <= 0) return offset;
                    int lastNl = -1;
                    for (int i = n - 1; i >= 0; i--)
                    {
                        if (buf[i] == (byte)'\n') { lastNl = i; break; }
                    }
                    if (lastNl < 0) return offset;
                    string chunk = Encoding.UTF8.GetString(buf, 0, lastNl + 1);
                    string[] lines = chunk.Split(new[] { '\n' }, StringSplitOptions.None);
                    foreach (string raw in lines)
                    {
                        string line = raw.TrimEnd('\r');
                        if (line.Length > 0) ParseAndAppendRcloneLog(line, folderLabel);
                    }
                    return offset + lastNl + 1;
                }
            }
            catch
            {
                return offset;
            }
        }

        private static string ShortenUserLog(string text)
        {
            if (string.IsNullOrEmpty(text)) return text;
            string file = text;
            int failed = text.IndexOf(": Failed to copy:", StringComparison.OrdinalIgnoreCase);
            if (failed > 0) file = text.Substring(0, failed);
            bool net = text.IndexOf("closed network connection", StringComparison.OrdinalIgnoreCase) >= 0
                || text.IndexOf("forcibly closed", StringComparison.OrdinalIgnoreCase) >= 0
                || text.IndexOf("wsasend", StringComparison.OrdinalIgnoreCase) >= 0
                || text.IndexOf("connection reset", StringComparison.OrdinalIgnoreCase) >= 0
                || text.IndexOf("broken pipe", StringComparison.OrdinalIgnoreCase) >= 0
                || text.IndexOf("i/o timeout", StringComparison.OrdinalIgnoreCase) >= 0
                || text.IndexOf("handshake timeout", StringComparison.OrdinalIgnoreCase) >= 0;
            if (net) return file + " — network dropped. This file will be tried again.";
            if (text.IndexOf("https://www.googleapis.com", StringComparison.OrdinalIgnoreCase) >= 0)
                return file + " — upload failed and will be tried again.";
            return text;
        }

        private static void ConsumeSideFolderLog(string path, string folderLabel)
        {
            if (!File.Exists(path)) return;
            long bytes = 0, totalBytes = 0, transfers = 0, totalTransfers = 0, checks = 0, totalChecks = 0, errors = 0;
            try
            {
                foreach (string raw in File.ReadAllLines(path, Encoding.UTF8))
                {
                    if (string.IsNullOrWhiteSpace(raw)) continue;
                    try
                    {
                        var m = Json.Deserialize<Dictionary<string, object>>(raw);
                        if (m == null) continue;
                        object statsObj;
                        if (m.TryGetValue("stats", out statsObj) && statsObj is Dictionary<string, object>)
                        {
                            var st = (Dictionary<string, object>)statsObj;
                            bytes = Math.Max(bytes, GetLong(st, "bytes"));
                            totalBytes = Math.Max(totalBytes, GetLong(st, "totalBytes"));
                            transfers = Math.Max(transfers, GetLong(st, "transfers"));
                            totalTransfers = Math.Max(totalTransfers, GetLong(st, "totalTransfers"));
                            checks = Math.Max(checks, GetLong(st, "checks"));
                            totalChecks = Math.Max(totalChecks, GetLong(st, "totalChecks"));
                            errors = Math.Max(errors, GetLong(st, "errors"));
                        }
                        string lvl = GetStr(m, "level", "info").ToLowerInvariant();
                        string msg = GetStr(m, "msg", "").Trim();
                        string obj = GetStr(m, "object", "").Trim();
                        if (lvl == "debug")
                        {
                            if (msg.IndexOf("Unchanged skipping", StringComparison.OrdinalIgnoreCase) >= 0)
                                RecordSkip(string.IsNullOrEmpty(obj) ? msg : obj, folderLabel);
                        }
                        else if (lvl == "notice" && msg.IndexOf("Skipped copy as --dry-run is set", StringComparison.OrdinalIgnoreCase) >= 0)
                        {
                            RecordUpload(obj, "Pending", GetLong(m, "size"), folderLabel);
                        }
                        else if (msg.StartsWith("Copied", StringComparison.OrdinalIgnoreCase) || msg.IndexOf("Copied (", StringComparison.OrdinalIgnoreCase) >= 0)
                        {
                            string tag = msg.IndexOf("replaced", StringComparison.OrdinalIgnoreCase) >= 0 ? "Updated" : "New";
                            string reason = msg.IndexOf("replaced", StringComparison.OrdinalIgnoreCase) >= 0 ? "changed — uploading update" : "new file — uploading";
                            RecordUpload(obj, tag, GetLong(m, "size"), folderLabel);
                            AddLog("upload", string.IsNullOrEmpty(obj) ? ("Uploading (" + reason + ")") : ("Uploading (" + reason + "): " + obj));
                        }
                    }
                    catch { }
                }
            }
            catch { }
            lock (StateLock)
            {
                _sideDoneBytes += bytes;
                _sideDoneTotalBytes += totalBytes;
                _sideDoneTransfers += transfers;
                _sideDoneTotalTransfers += totalTransfers;
                _sideDoneChecks += checks;
                _sideDoneTotalChecks += totalChecks;
                _sideDoneErrors += errors;
                _sync.bytes += bytes;
                _sync.totalBytes += totalBytes;
                _sync.transfers += transfers;
                _sync.totalTransfers += totalTransfers;
                _sync.checks += checks;
                _sync.totalChecks += totalChecks;
                _sync.skipped = _sync.checks;
                _sync.errors += errors;
            }
        }

        private static void ParseAndAppendRcloneLog(string line, string folderLabel)
        {
            if (string.IsNullOrWhiteSpace(line)) return;
            try
            {
                var m = Json.Deserialize<Dictionary<string, object>>(line);
                if (m == null) return;
                object statsObj;
                if (m.TryGetValue("stats", out statsObj) && statsObj is Dictionary<string, object>)
                {
                    var st = (Dictionary<string, object>)statsObj;
                    _logFolderBytes = Math.Max(_logFolderBytes, GetLong(st, "bytes"));
                    _logFolderTotalBytes = Math.Max(_logFolderTotalBytes, GetLong(st, "totalBytes"));
                    _logFolderTransfers = Math.Max(_logFolderTransfers, GetLong(st, "transfers"));
                    _logFolderTotalTransfers = Math.Max(_logFolderTotalTransfers, GetLong(st, "totalTransfers"));
                    _logFolderChecks = Math.Max(_logFolderChecks, GetLong(st, "checks"));
                    _logFolderTotalChecks = Math.Max(_logFolderTotalChecks, GetLong(st, "totalChecks"));
                    _logFolderErrors = Math.Max(_logFolderErrors, GetLong(st, "errors"));
                    _logFolderSpeed = Math.Max(_logFolderSpeed, GetDouble(st, "speed"));
                    _logFolderElapsed = Math.Max(_logFolderElapsed, GetDouble(st, "elapsedTime"));
                }
                string lvl = GetStr(m, "level", "info").ToLowerInvariant();
                string msg = GetStr(m, "msg", "").Trim();
                string obj = GetStr(m, "object", "").Trim();
                if (lvl == "debug")
                {
                    if (msg.IndexOf("Unchanged skipping", StringComparison.OrdinalIgnoreCase) >= 0)
                    {
                        RecordSkip(string.IsNullOrEmpty(obj) ? msg : obj, folderLabel);
                    }
                    return;
                }
                if (msg.IndexOf("Transferred:", StringComparison.OrdinalIgnoreCase) >= 0) return;
                if (msg.IndexOf("Elapsed time:", StringComparison.OrdinalIgnoreCase) >= 0 && msg.IndexOf("Checks:", StringComparison.OrdinalIgnoreCase) >= 0) return;

                string outLevel = "info";
                string text;
                if (lvl == "notice" && msg.IndexOf("Skipped copy as --dry-run is set", StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    RecordUpload(obj, "Pending", GetLong(m, "size"), folderLabel);
                    string dryText = string.IsNullOrEmpty(obj) ? msg : ("Would upload: " + obj);
                    AddLog("notice", ShortenUserLog(dryText));
                    return;
                }
                if (lvl == "error" || lvl == "critical") outLevel = "error";
                else if (lvl == "warning" || lvl == "notice") outLevel = "notice";
                else if (msg.StartsWith("Copied", StringComparison.OrdinalIgnoreCase) || msg.IndexOf("Copied (", StringComparison.OrdinalIgnoreCase) >= 0)
                {
                    outLevel = "upload";
                    string tag = msg.IndexOf("replaced", StringComparison.OrdinalIgnoreCase) >= 0 ? "Updated" : "New";
                    RecordUpload(obj, tag, GetLong(m, "size"), folderLabel);
                    string reason = "changed or new";
                    if (msg.IndexOf("replaced", StringComparison.OrdinalIgnoreCase) >= 0) reason = "changed — uploading update";
                    else if (msg.IndexOf("new", StringComparison.OrdinalIgnoreCase) >= 0) reason = "new file — uploading";
                    text = string.IsNullOrEmpty(obj)
                        ? ("Uploading (" + reason + ")")
                        : ("Uploading (" + reason + "): " + obj);
                    text = ShortenUserLog(text);
                    if (!string.IsNullOrEmpty(text)) AddLog(outLevel, text);
                    return;
                }

                if ((lvl == "error" || lvl == "critical") && IsFatalCopyFault(msg)) _fatalCopyFault = true;
                if ((lvl == "error" || lvl == "critical") && !string.IsNullOrEmpty(obj)) RecordFailure(obj, folderLabel);

                text = string.IsNullOrEmpty(obj) ? msg : (obj + ": " + msg);
                text = ShortenUserLog(text);
                if (!string.IsNullOrEmpty(text)) AddLog(outLevel, text);
            }
            catch
            {
                if (line.IndexOf("\"level\":\"debug\"", StringComparison.OrdinalIgnoreCase) >= 0) return;
                AddLog("info", line);
            }
        }

        private static void LogCompareProgress(string folder, List<string> checking, List<TransferItem> transferring, long checks, long transfers)
        {
            if (checks == _lastProgressLogChecks && transfers == _lastProgressLogTransfers
                && (checking == null || checking.Count == 0)
                && (transferring == null || transferring.Count == 0)) return;
            _lastProgressLogChecks = checks;
            _lastProgressLogTransfers = transfers;

            var parts = new List<string>();
            if (checking != null)
            {
                for (int i = 0; i < checking.Count && i < 4; i++)
                {
                    if (!string.IsNullOrEmpty(checking[i])) parts.Add("checking " + checking[i]);
                }
            }
            if (transferring != null)
            {
                for (int i = 0; i < transferring.Count && i < 3; i++)
                {
                    if (transferring[i] != null && !string.IsNullOrEmpty(transferring[i].name))
                        parts.Add("uploading " + transferring[i].name);
                }
            }
            string detail = parts.Count > 0 ? (" Now: " + string.Join("; ", parts.ToArray()) + ".") : "";
            AddLog("info", "Comparing " + (folder ?? "files") + " — already on Drive " + checks
                + ", uploaded " + transfers + "." + detail);
        }

        private static void RecordSkip(string obj, string localRoot)
        {
            string name = (obj ?? "").Trim();
            if (name.Length == 0) return;
            if (name.StartsWith("Unchanged skipping", StringComparison.OrdinalIgnoreCase))
            {
                name = name.Substring("Unchanged skipping".Length).Trim().Trim(':').Trim();
            }
            long size = 0;
            try
            {
                string full = name;
                if (!Path.IsPathRooted(full))
                {
                    full = Path.Combine(localRoot ?? "", name.Replace('/', Path.DirectorySeparatorChar));
                }
                if (File.Exists(full)) size = new FileInfo(full).Length;
            }
            catch { }
            bool sampleLog = false;
            lock (StateLock)
            {
                _sync.skippedListed++;
                _sync.skippedBytes += size;
                if (_sync.skippedFiles == null) _sync.skippedFiles = new List<string>();
                string label = size > 0
                    ? (name + "  [" + FormatBytesShort(size) + "]")
                    : name;
                _sync.skippedFiles.Add(label);
                if (_sync.skippedFiles.Count > SkipNameCap) _sync.skippedFiles.RemoveAt(0);
                long now = DateTime.UtcNow.Ticks;
                // Sample a few skips into the live log so the UI shows activity without flooding.
                if (_sync.skippedListed <= 8 || (now - _lastSkipLogAt) > TimeSpan.FromSeconds(2).Ticks)
                {
                    _lastSkipLogAt = now;
                    sampleLog = true;
                }
            }
            if (sampleLog) AddLog("skip", "Already on Drive (" + CompareLabel() + "): " + name);
        }

        private static void RecordUpload(string obj, string tag, long jsonSize, string localRoot)
        {
            string name = (obj ?? "").Replace('\\', '/').Trim();
            if (name.Length == 0) return;
            long size = jsonSize;
            if (size <= 0 && !string.IsNullOrEmpty(localRoot))
            {
                try
                {
                    string full = Path.IsPathRooted(name) ? name : Path.Combine(localRoot, name.Replace('/', Path.DirectorySeparatorChar));
                    if (File.Exists(full)) size = new FileInfo(full).Length;
                }
                catch { }
            }
            string kind = string.IsNullOrEmpty(tag) ? "New" : tag;
            string label = size > 0
                ? (kind + ": " + name + "  [" + FormatBytesShort(size) + "]")
                : (kind + ": " + name);
            lock (StateLock)
            {
                _sync.uploadedListed++;
                if (_sync.uploadedFiles == null) _sync.uploadedFiles = new List<string>();
                _sync.uploadedFiles.Add(label);
                if (_sync.uploadedFiles.Count > 300) _sync.uploadedFiles.RemoveAt(0);
            }
        }

        private static void AddLog(string level, string text)
        {
            lock (StateLock)
            {
                _logs.Add(new LogEntry {
                    id = _nextLogId++,
                    time = DateTime.Now.ToString("HH:mm:ss"),
                    level = level,
                    text = text
                });
                if (_logs.Count > 2000) _logs.RemoveRange(0, _logs.Count - 1500);
            }
        }

        private static void RefreshAccountsAndQuota()
        {
            string listOut = RunRcloneSimple("listremotes");
            var confInfo = InspectRcloneConf();
            var list = new List<RemoteInfo>();
            if (!string.IsNullOrWhiteSpace(listOut))
            {
                foreach (string raw in listOut.Split(new[] { '\r', '\n' }, StringSplitOptions.RemoveEmptyEntries))
                {
                    string name = raw.Trim().TrimEnd(':');
                    if (string.IsNullOrEmpty(name)) continue;
                    RemoteConfFlags f;
                    bool hasCustom = confInfo.TryGetValue(name, out f) && f.hasCustomClient;
                    bool hasToken = confInfo.TryGetValue(name, out f) && f.hasToken;
                    list.Add(new RemoteInfo { name = name, hasCustomClient = hasCustom, hasToken = hasToken });
                }
            }

            QuotaInfo q = new QuotaInfo();
            string active;
            lock (StateLock)
            {
                _remotes = list;
                active = _config.remote;
                if (list.Count > 0)
                {
                    bool found = false;
                    foreach (var r in list) if (string.Equals(r.name, active, StringComparison.OrdinalIgnoreCase)) found = true;
                    if (!found) { active = list[0].name; _config.remote = active; }
                }
            }

            bool isConnected = false;
            foreach (var r in list) if (string.Equals(r.name, active, StringComparison.OrdinalIgnoreCase) && r.hasToken) isConnected = true;

            if (isConnected)
            {
                string aboutOut = RunRcloneSimple("about \"" + active + ":\" --json");
                if (!string.IsNullOrWhiteSpace(aboutOut))
                {
                    try
                    {
                        int s = aboutOut.IndexOf('{');
                        int e = aboutOut.LastIndexOf('}');
                        if (s >= 0 && e > s) aboutOut = aboutOut.Substring(s, e - s + 1);
                        var m = Json.Deserialize<Dictionary<string, object>>(aboutOut);
                        if (m != null)
                        {
                            q.total = GetLong(m, "total");
                            q.used = GetLong(m, "used");
                            q.free = GetLong(m, "free");
                            q.trashed = GetLong(m, "trashed");
                            q.other = GetLong(m, "other");
                        }
                    }
                    catch { }
                }
            }

            lock (StateLock)
            {
                _quota = q;
            }
        }

        private class RemoteConfFlags
        {
            public bool hasCustomClient = false;
            public bool hasToken = false;
        }

        private static Dictionary<string, RemoteConfFlags> InspectRcloneConf()
        {
            var res = new Dictionary<string, RemoteConfFlags>(StringComparer.OrdinalIgnoreCase);
            string conf = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), @"rclone\rclone.conf");
            if (!File.Exists(conf)) return res;
            try
            {
                string cur = null;
                foreach (string line in File.ReadAllLines(conf))
                {
                    string t = line.Trim();
                    if (t.StartsWith("[") && t.EndsWith("]"))
                    {
                        cur = t.Substring(1, t.Length - 2).Trim();
                        if (!res.ContainsKey(cur)) res[cur] = new RemoteConfFlags();
                    }
                    else if (cur != null)
                    {
                        int eq = t.IndexOf('=');
                        if (eq > 0)
                        {
                            string key = t.Substring(0, eq).Trim();
                            string val = t.Substring(eq + 1).Trim();
                            if (string.Equals(key, "client_id", StringComparison.OrdinalIgnoreCase) && !string.IsNullOrWhiteSpace(val))
                            {
                                res[cur].hasCustomClient = true;
                            }
                            else if (string.Equals(key, "token", StringComparison.OrdinalIgnoreCase) && val.Contains("access_token"))
                            {
                                res[cur].hasToken = true;
                            }
                        }
                    }
                }
            }
            catch { }
            return res;
        }

        private static void KillActiveAuthProc()
        {
            try
            {
                var p = _activeAuthProc;
                if (p != null && !p.HasExited)
                {
                    p.Kill();
                    p.WaitForExit(1500);
                }
            }
            catch { }
            _activeAuthProc = null;
        }

        private static void RunRcloneAuthFlow(string name, bool useCustom, string cid, string csec, string rootId)
        {
            KillActiveAuthProc();
            Thread.Sleep(250);

            lock (StateLock)
            {
                _pendingAuthUrl = "";
                _authError = "";
            }

            if (useCustom && string.IsNullOrEmpty(csec))
            {
                AddLog("notice", "No Client Secret supplied; Google Desktop OAuth usually requires a Desktop Client ID and Client Secret.");
            }
            AddLog("info", "Configuring remote '" + name + "' (" + (useCustom ? "Custom Google Cloud OAuth Client" : "Shared rclone Client") + ") — check browser to authorize...");

            var sb = new StringBuilder();
            sb.Append("config create \"").Append(name).Append("\" drive scope=drive");
            if (!string.IsNullOrEmpty(cid)) sb.Append(" client_id=\"").Append(cid).Append("\"");
            if (!string.IsNullOrEmpty(csec)) sb.Append(" client_secret=\"").Append(csec).Append("\"");
            if (!string.IsNullOrEmpty(rootId)) sb.Append(" root_folder_id=\"").Append(rootId).Append("\"");

            try
            {
                var psi = new ProcessStartInfo(_rclonePath, sb.ToString());
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;

                using (var p = Process.Start(psi))
                {
                    _activeAuthProc = p;
                    var capturedOut = new StringBuilder();

                    p.OutputDataReceived += delegate(object sender, DataReceivedEventArgs e) {
                        if (string.IsNullOrEmpty(e.Data)) return;
                        capturedOut.AppendLine(e.Data);
                    };
                    p.ErrorDataReceived += delegate(object sender, DataReceivedEventArgs e) {
                        if (string.IsNullOrEmpty(e.Data)) return;
                        string line = e.Data.Trim();
                        var m = Regex.Match(line, @"(http://127\.0\.0\.1:\d+/auth\?state=\S+)");
                        if (m.Success)
                        {
                            string url = m.Groups[1].Value;
                            lock (StateLock) { _pendingAuthUrl = url; }
                            AddLog("notice", "Sign-in URL ready (open in InPrivate/Incognito if Google shows 400): " + url);
                        }
                        else if (line.IndexOf("Fatal error:", StringComparison.OrdinalIgnoreCase) >= 0 || line.StartsWith("Error:", StringComparison.OrdinalIgnoreCase))
                        {
                            lock (StateLock) { _authError = line; }
                            AddLog("error", line);
                        }
                    };

                    p.BeginOutputReadLine();
                    p.BeginErrorReadLine();
                    p.WaitForExit();

                    string cleanOut = RedactRcloneOutput(capturedOut.ToString());
                    if (!string.IsNullOrWhiteSpace(cleanOut) && cleanOut.IndexOf("access_token", StringComparison.OrdinalIgnoreCase) < 0)
                    {
                        AddLog("info", cleanOut.Trim());
                    }
                }
            }
            catch (Exception ex)
            {
                lock (StateLock) { _authError = ex.Message; }
                AddLog("error", "OAuth launch failed: " + ex.Message);
            }
            finally
            {
                _activeAuthProc = null;
                lock (StateLock) { _pendingAuthUrl = ""; }
                RefreshAccountsAndQuota();
            }
        }

        private static string RunRcloneSimple(string args)
        {
            try
            {
                var psi = new ProcessStartInfo(_rclonePath, args);
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;
                using (var p = Process.Start(psi))
                {
                    string stdout = p.StandardOutput.ReadToEnd();
                    string stderr = p.StandardError.ReadToEnd();
                    p.WaitForExit();
                    return string.IsNullOrWhiteSpace(stdout) ? stderr : stdout;
                }
            }
            catch (Exception ex)
            {
                return ex.Message;
            }
        }

        private static string ReadExcludeText()
        {
            if (!File.Exists(ExcludePath)) return "";
            try { return File.ReadAllText(ExcludePath, Encoding.UTF8); } catch { return ""; }
        }

        private static void EnsureExcludeFile()
        {
            string current = File.Exists(ExcludePath) ? ReadExcludeText() : "";
            string next = NormalizeExcludeText(current);
            if (!File.Exists(ExcludePath) || next != current.Replace("\r\n", "\n").Replace("\n", Environment.NewLine) && next != current)
            {
                File.WriteAllText(ExcludePath, next, Utf8NoBom);
            }
            else if (FileStartsWithBom(ExcludePath))
            {
                File.WriteAllText(ExcludePath, next, Utf8NoBom);
            }
        }

        private static void LoadConfig()
        {
            if (File.Exists(ConfigPath))
            {
                try
                {
                    string raw = File.ReadAllText(ConfigPath, Encoding.UTF8);
                    var cfg = Json.Deserialize<AppConfig>(raw);
                    if (cfg != null)
                    {
                        if (cfg.folders == null) cfg.folders = new List<FolderMapping>();
                        if (string.IsNullOrEmpty(cfg.remote)) cfg.remote = "gdrive";
                        cfg.mode = "copy";
                        if (cfg.transfers <= 0) cfg.transfers = 16;
                        if (cfg.checkers <= 0) cfg.checkers = 32;
                        if (cfg.chunkSizeMb <= 0) cfg.chunkSizeMb = 128;
                        if (cfg.pacerMinSleepMs <= 0) cfg.pacerMinSleepMs = 10;
                        if (string.IsNullOrEmpty(cfg.theme)) cfg.theme = "dark";
                        if (string.IsNullOrEmpty(cfg.orderBy)) cfg.orderBy = "size,descending";
                        cfg.compareMode = string.IsNullOrEmpty(cfg.compareMode) ? "modtime" : NormalizeCompare(cfg.compareMode);
                        if (cfg.quietStartHour < 0 || cfg.quietStartHour > 23) cfg.quietStartHour = 22;
                        if (cfg.quietEndHour < 0 || cfg.quietEndHour > 23) cfg.quietEndHour = 7;
                        _config = cfg;
                        return;
                    }
                }
                catch { }
            }
            _config = new AppConfig();
            SaveConfig();
        }

        private static void SaveConfig()
        {
            File.WriteAllText(ConfigPath, Json.Serialize(_config), Encoding.UTF8);
        }

        private static bool IsScheduledTaskEnabled()
        {
            try
            {
                var psi = new ProcessStartInfo("schtasks.exe", "/Query /TN \"" + TaskName + "\"");
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;
                using (var p = Process.Start(psi))
                {
                    p.WaitForExit();
                    return p.ExitCode == 0;
                }
            }
            catch { return false; }
        }

        private static void SetScheduledTask(bool enabled)
        {
            string exePath = Application.ExecutablePath;
            string arg = enabled
                ? "/Create /TN \"" + TaskName + "\" /TR \"\\\"" + exePath + "\\\" --minimized --sync-now\" /SC HOURLY /F"
                : "/Delete /TN \"" + TaskName + "\" /F";
            var psi = new ProcessStartInfo("schtasks.exe", arg);
            psi.CreateNoWindow = true;
            psi.UseShellExecute = false;
            try { using (var p = Process.Start(psi)) { p.WaitForExit(); } } catch { }
            if (enabled) AllowScheduledTaskOnBattery();
        }

        private static void AllowScheduledTaskOnBattery()
        {
            try
            {
                string cmd = "-NoProfile -Command \"Set-ScheduledTask -TaskName '" + TaskName + "' -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew)\"";
                var psi = new ProcessStartInfo("powershell.exe", cmd);
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                using (var p = Process.Start(psi))
                {
                    if (p != null) p.WaitForExit(8000);
                }
            }
            catch { }
        }

        private static bool IsAutostartEnabled()
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Run", false))
                {
                    return k != null && k.GetValue("DriveSync") != null;
                }
            }
            catch { return false; }
        }

        private static void SetAutostart(bool enabled)
        {
            try
            {
                using (var k = Registry.CurrentUser.OpenSubKey(@"Software\Microsoft\Windows\CurrentVersion\Run", true))
                {
                    if (k == null) return;
                    if (enabled) k.SetValue("DriveSync", "\"" + Application.ExecutablePath + "\" --minimized");
                    else k.DeleteValue("DriveSync", false);
                }
            }
            catch { }
        }

        private static long GetLong(Dictionary<string, object> d, string key)
        {
            object v;
            if (d != null && d.TryGetValue(key, out v) && v != null)
            {
                try { return Convert.ToInt64(v); } catch { }
            }
            return 0;
        }

        private static double GetDouble(Dictionary<string, object> d, string key)
        {
            object v;
            if (d != null && d.TryGetValue(key, out v) && v != null)
            {
                try { return Convert.ToDouble(v); } catch { }
            }
            return 0;
        }

        private static double? GetNullableDouble(Dictionary<string, object> d, string key)
        {
            object v;
            if (d != null && d.TryGetValue(key, out v) && v != null)
            {
                try { return Convert.ToDouble(v); } catch { }
            }
            return null;
        }

        private static string RedactRcloneOutput(string text)
        {
            if (string.IsNullOrEmpty(text)) return text;
            string clean = Regex.Replace(text, @"(?im)^(token|client_secret)\s*=.*$", "$1 = [REDACTED]");
            return clean;
        }

        private static string FormatBytesShort(double b)
        {
            if (b <= 0) return "0 B";
            string[] u = { "B", "KB", "MB", "GB", "TB" };
            int i = (int)Math.Floor(Math.Log(b) / Math.Log(1024));
            if (i >= u.Length) i = u.Length - 1;
            if (i < 0) i = 0;
            return string.Format("{0:0.0} {1}", b / Math.Pow(1024, i), u[i]);
        }

        // Each in-flight Drive upload buffers one chunk. Keep transfers * chunk <= 2048 MiB
        // (16 x 128 MiB, or 32 x 64 MiB). --buffer-size 16M is extra, about transfers * 16 MiB.
        // 32 transfers with a 256 MiB chunk would be 8 GiB and is clamped down.
        private static int EffectiveChunkMb(int transfers, int requestedMb)
        {
            int req = requestedMb;
            if (req < 32) req = 32;
            if (req > 256) req = 256;
            int chunk = 32;
            while (chunk * 2 <= req) chunk *= 2;
            if (transfers < 1) transfers = 1;
            while ((long)transfers * chunk > 2048L && chunk > 32) chunk /= 2;
            return chunk;
        }

        private static string BuildCopyArgs(string local, string target, int transfers, int checkers, int chunkMb, int pacerMs, int tpsLimit, int minAgeMinutes, string logFile, bool dryRun, string filesFrom, bool withRc)
        {
            var args = new StringBuilder();
            args.Append("copy \"").Append(local).Append("\" \"").Append(target).Append("\"");
            if (withRc) args.Append(" --rc --rc-addr 127.0.0.1:").Append(RcPort).Append(" --rc-no-auth");
            args.Append(CompareArg()).Append(" --fast-list").Append(BandwidthArg());
            args.Append(" --buffer-size ").Append(BufferMbFor(transfers)).Append("M --max-buffer-memory 2G");
            args.Append(" --retries 12 --retries-sleep 5s --low-level-retries 20 --timeout 10m --contimeout 60s");
            args.Append(" --transfers ").Append(transfers);
            args.Append(" --checkers ").Append(checkers);
            args.Append(OrderByArg());
            args.Append(" --drive-chunk-size ").Append(chunkMb).Append("M");
            args.Append(" --drive-upload-cutoff 8M");
            args.Append(" --drive-pacer-min-sleep ").Append(pacerMs).Append("ms --drive-pacer-burst 1000");
            if (tpsLimit > 0) args.Append(" --tpslimit ").Append(tpsLimit);
            if (minAgeMinutes > 0) args.Append(" --min-age ").Append(minAgeMinutes).Append("m");
            if (!string.IsNullOrEmpty(filesFrom)) args.Append(" --files-from \"").Append(filesFrom).Append("\"");
            if (string.IsNullOrEmpty(filesFrom) && File.Exists(ExcludePath)) args.Append(" --exclude-from \"").Append(ExcludePath).Append("\"");
            // DEBUG is required so rclone emits "Unchanged skipping" for the Already on Drive list.
            args.Append(" --use-json-log --stats 2s --log-level DEBUG --log-file \"").Append(logFile).Append("\"");
            if (dryRun) args.Append(" --dry-run");
            return args.ToString();
        }

        private static double UpdateCurrentSpeed(long sessionBytes)
        {
            DateTime now = DateTime.UtcNow;
            if (_rateBytes < 0)
            {
                _rateBytes = sessionBytes;
                _rateAt = now;
                _lastCurrentSpeed = 0;
                return 0;
            }
            double dt = (now - _rateAt).TotalSeconds;
            if (dt < 0.4) return _lastCurrentSpeed;
            long db = sessionBytes - _rateBytes;
            if (db < 0) db = 0;
            _lastCurrentSpeed = db / dt;
            _rateBytes = sessionBytes;
            _rateAt = now;
            return _lastCurrentSpeed;
        }

        private static void SaveLastSummary(SyncStatus s)
        {
            try
            {
                var d = new Dictionary<string, object> {
                    { "summaryReady", s.summaryReady },
                    { "summaryStopped", s.summaryStopped },
                    { "summaryUploaded", s.summaryUploaded },
                    { "summarySkipped", s.summarySkipped },
                    { "summaryErrors", s.summaryErrors },
                    { "summaryBytes", s.summaryBytes },
                    { "summarySkippedBytes", s.summarySkippedBytes },
                    { "summaryText", s.summaryText ?? "" },
                    { "lastStatus", s.lastStatus ?? "" },
                    { "transfers", s.transfers },
                    { "checks", s.checks },
                    { "skipped", s.skipped },
                    { "skippedBytes", s.skippedBytes },
                    { "bytes", s.bytes },
                    { "errors", s.errors },
                    { "speedHistory", s.speedHistory ?? new List<double>() },
                    { "skippedFiles", s.skippedFiles ?? new List<string>() },
                    { "skippedListed", s.skippedListed },
                    { "uploadedFiles", s.uploadedFiles ?? new List<string>() },
                    { "uploadedListed", s.uploadedListed },
                    { "parallelism", s.parallelism },
                    { "effectiveChunkMb", s.effectiveChunkMb }
                };
                File.WriteAllText(SummaryPath, Json.Serialize(d), Encoding.UTF8);
            }
            catch { }
        }

        private static void LoadLastSummary()
        {
            if (!File.Exists(SummaryPath)) return;
            try
            {
                var m = Json.Deserialize<Dictionary<string, object>>(File.ReadAllText(SummaryPath, Encoding.UTF8));
                if (m == null) return;
                lock (StateLock)
                {
                    _sync.summaryReady = GetBool(m, "summaryReady", false);
                    _sync.summaryStopped = GetBool(m, "summaryStopped", false);
                    _sync.summaryUploaded = GetLong(m, "summaryUploaded");
                    _sync.summarySkipped = GetLong(m, "summarySkipped");
                    _sync.summaryErrors = GetLong(m, "summaryErrors");
                    _sync.summaryBytes = GetLong(m, "summaryBytes");
                    _sync.summarySkippedBytes = GetLong(m, "summarySkippedBytes");
                    _sync.summaryText = GetStr(m, "summaryText", "");
                    _sync.lastStatus = GetStr(m, "lastStatus", _sync.lastStatus);
                    _sync.transfers = GetLong(m, "transfers");
                    _sync.checks = GetLong(m, "checks");
                    _sync.skipped = GetLong(m, "skipped");
                    _sync.skippedBytes = GetLong(m, "skippedBytes");
                    _sync.bytes = GetLong(m, "bytes");
                    _sync.errors = GetLong(m, "errors");
                    _sync.skippedListed = GetLong(m, "skippedListed");
                    _sync.parallelism = (int)GetLong(m, "parallelism");
                    _sync.effectiveChunkMb = (int)GetLong(m, "effectiveChunkMb");
                    _sync.speedHistory = ReadDoubleList(m, "speedHistory");
                    _sync.skippedFiles = ReadStringList(m, "skippedFiles");
                    _sync.uploadedListed = GetLong(m, "uploadedListed");
                    _sync.uploadedFiles = ReadStringList(m, "uploadedFiles");
                    _sync.lastCompleted = _sync.summaryReady && !_sync.summaryStopped;
                }
            }
            catch { }
        }

        private static List<double> ReadDoubleList(Dictionary<string, object> m, string key)
        {
            var list = new List<double>();
            object raw;
            if (m == null || !m.TryGetValue(key, out raw) || !(raw is System.Collections.ArrayList)) return list;
            foreach (object o in (System.Collections.ArrayList)raw)
            {
                try { list.Add(Convert.ToDouble(o)); } catch { }
            }
            return list;
        }

        private static List<string> ReadStringList(Dictionary<string, object> m, string key)
        {
            var list = new List<string>();
            object raw;
            if (m == null || !m.TryGetValue(key, out raw) || !(raw is System.Collections.ArrayList)) return list;
            foreach (object o in (System.Collections.ArrayList)raw)
            {
                if (o != null) list.Add(Convert.ToString(o));
            }
            return list;
        }

        private static Dictionary<string, object> ReviewStateObject()
        {
            return new Dictionary<string, object> {
                { "running", _review.running },
                { "deleting", _review.deleting },
                { "scanned", _review.scanned },
                { "error", _review.error ?? "" },
                { "status", _review.status ?? "" },
                { "warning", _review.warning ?? "" },
                { "count", _review.items == null ? 0 : _review.items.Count },
                { "truncated", _review.truncated },
                { "scannedAt", _review.scannedAt ?? "" },
                { "deleteStatus", _review.deleteStatus ?? "" },
                { "trashed", _review.trashed },
                { "deleteErrors", _review.deleteErrors ?? "" },
                { "restoring", _review.restoring },
                { "restoreStatus", _review.restoreStatus ?? "" },
                { "restored", _review.restored },
                { "restoreErrors", _review.restoreErrors ?? "" }
            };
        }

        private static Dictionary<string, object> ReviewPayload(bool includeItems)
        {
            lock (StateLock)
            {
                var d = ReviewStateObject();
                if (includeItems) d["items"] = _review.items ?? new List<ReviewItem>();
                return d;
            }
        }

        private static string StartReviewScan()
        {
            lock (StateLock)
            {
                if (_review.running) return "A Drive review is already running.";
                if (_review.deleting) return "Wait until the trash move finishes.";
                _review = new ReviewSnapshot();
                _review.running = true;
                _review.status = "Listing mapped Drive folders...";
            }
            ThreadPool.QueueUserWorkItem(delegate { RunReviewScan(); });
            return null;
        }

        private static void KillReviewRclone()
        {
            try
            {
                var p = _reviewRclone;
                if (p != null && !p.HasExited)
                {
                    p.Kill();
                    p.WaitForExit(1500);
                }
            }
            catch { }
            _reviewRclone = null;
        }

        private static void RunReviewScan()
        {
            try
            {
                string remote;
                List<FolderMapping> folders;
                lock (StateLock)
                {
                    remote = _config.remote;
                    folders = new List<FolderMapping>(_config.folders ?? new List<FolderMapping>());
                }
                var items = new List<ReviewItem>();
                var warnings = new List<string>();
                var errors = new List<string>();
                var patterns = LoadExcludePatterns();
                bool truncated = false;
                int mapped = 0;
                foreach (FolderMapping fm in folders)
                {
                    if (fm == null || !fm.enabled) continue;
                    string root = NormalizeSlashes(fm.remotePath);
                    if (root.Length == 0 || root.IndexOf("..", StringComparison.Ordinal) >= 0)
                    {
                        warnings.Add("Skipped a mapping with an empty or unsafe Drive path so the scan cannot target all of My Drive.");
                        continue;
                    }
                    mapped++;
                    lock (StateLock) { _review.status = "Reading files on this laptop for " + root; }
                    bool localMissing = string.IsNullOrEmpty(fm.localPath) || !Directory.Exists(fm.localPath);
                    if (localMissing) warnings.Add("Local folder is missing for " + root + ". Everything still on Drive under that path is listed.");
                    var local = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    if (!localMissing) CollectLocal(fm.localPath, fm.localPath, local, patterns);
                    DiffRemote(remote, root, fm.localPath ?? "", local, items, errors, ref truncated);
                    if (truncated) break;
                }
                var hard = new List<string>();
                foreach (string listingError in errors)
                {
                    if (IsSoftListingError(listingError)) warnings.Add(listingError);
                    else hard.Add(listingError);
                }
                string err = "";
                if (mapped == 0) err = "No mapped Drive folder to review. Add a folder with a Drive path first.";
                else if (hard.Count > 0 && items.Count == 0) err = string.Join(" ", hard.ToArray());
                else if (hard.Count > 0) warnings.Add(string.Join(" ", hard.ToArray()));
                string warn = string.Join(" ", warnings.ToArray());
                lock (StateLock)
                {
                    _review.running = false;
                    _review.scanned = err.Length == 0;
                    _review.error = err;
                    _review.warning = warn;
                    _review.truncated = truncated;
                    _review.items = items;
                    _review.scannedAt = DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss");
                    _review.status = err.Length > 0
                        ? "Review failed"
                        : (items.Count == 0 ? "Nothing on Drive is missing from this laptop." : ("Found " + items.Count + " Drive-only items."));
                }
                AddLog(err.Length > 0 ? "error" : "info", "Drive-only review: " + (err.Length > 0 ? err : _review.status));
            }
            catch (Exception ex)
            {
                lock (StateLock)
                {
                    _review.running = false;
                    _review.scanned = false;
                    _review.error = ex.Message;
                    _review.status = "Review failed";
                }
                AddLog("error", "Drive-only review failed: " + ex.Message);
            }
            finally
            {
                _reviewRclone = null;
            }
        }

        private static void DiffRemote(string remote, string root, string localRoot, HashSet<string> local, List<ReviewItem> items, List<string> errors, ref bool truncated)
        {
            if (truncated || items.Count >= ReviewItemCap)
            {
                truncated = true;
                return;
            }
            var sb = new StringBuilder();
            sb.Append("lsf \"").Append(remote).Append(":").Append(root).Append("\"");
            sb.Append(" --recursive --fast-list --format sp --separator \"|\" --dir-slash");
            if (File.Exists(ExcludePath)) sb.Append(" --exclude-from \"").Append(ExcludePath).Append("\"");
            try
            {
                var psi = new ProcessStartInfo(_rclonePath, sb.ToString());
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;
                psi.StandardOutputEncoding = Encoding.UTF8;
                psi.StandardErrorEncoding = Encoding.UTF8;
                lock (StateLock) { _review.status = "Listing " + root; }
                using (var p = Process.Start(psi))
                {
                    _reviewRclone = p;
                    var errBuf = new StringBuilder();
                    p.ErrorDataReceived += delegate(object sender, DataReceivedEventArgs e) {
                        if (!string.IsNullOrEmpty(e.Data)) errBuf.AppendLine(e.Data);
                    };
                    p.BeginErrorReadLine();
                    int countBefore = items.Count;
                    int published = items.Count;
                    try
                    {
                        string line;
                        while ((line = p.StandardOutput.ReadLine()) != null)
                        {
                            long size;
                            string rel;
                            bool isDir;
                            if (!TryParseLsfLine(line, out size, out rel, out isDir)) continue;
                            string key = isDir ? rel + "/" : rel;
                            if (local.Contains(key)) continue;
                            string mappedRoot = root;
                            string relative = rel;
                            string normalized = root + "/" + rel;
                            string a, b, c;
                            if (TryMapRemotePath(normalized, out a, out b, out c))
                            {
                                mappedRoot = a;
                                relative = b;
                                normalized = c;
                            }
                            items.Add(new ReviewItem {
                                path = normalized,
                                relative = relative,
                                mapping = mappedRoot,
                                localRoot = localRoot,
                                size = size,
                                isDir = isDir,
                                name = SafeName(relative)
                            });
                            if (items.Count - published >= 40)
                            {
                                published = items.Count;
                                PublishReviewSnapshot(items, "Found " + items.Count + " Drive-only items. Still listing " + root + ".", truncated);
                            }
                            if (items.Count >= ReviewItemCap)
                            {
                                truncated = true;
                                try { if (!p.HasExited) p.Kill(); } catch { }
                                break;
                            }
                        }
                    }
                    catch { }
                    if (items.Count > countBefore)
                        PublishReviewSnapshot(items, "Found " + items.Count + " Drive-only items.", truncated);
                    if (!p.HasExited) p.WaitForExit(15000);
                    if (!p.HasExited) { try { p.Kill(); } catch { } p.WaitForExit(1500); }
                    _reviewRclone = null;
                    if (!truncated && p.ExitCode != 0 && items.Count == countBefore)
                    {
                        string msg = errBuf.ToString().Trim();
                        if (msg.Length > 300) msg = msg.Substring(0, 300);
                        if (msg.Length == 0) msg = "rclone lsf exit " + p.ExitCode;
                        errors.Add(root + ": " + msg);
                    }
                }
            }
            catch (Exception ex)
            {
                errors.Add(root + ": " + ex.Message);
            }
        }

        private static bool TryParseLsfLine(string line, out long size, out string rel, out bool isDir)
        {
            size = 0;
            rel = "";
            isDir = false;
            if (string.IsNullOrWhiteSpace(line)) return false;
            string raw = line.Trim();
            int bar = raw.IndexOf('|');
            if (bar < 0) bar = raw.IndexOf(';');
            if (bar <= 0)
            {
                isDir = raw.EndsWith("/");
                rel = raw.Replace('\\', '/').Trim().Trim('/');
                return rel.Length > 0 && rel.IndexOf("..", StringComparison.Ordinal) < 0;
            }
            string left = raw.Substring(0, bar).Trim();
            string right = raw.Substring(bar + 1).Trim().TrimEnd('|', ';', ' ');
            long parsed;
            if (long.TryParse(left, out parsed))
            {
                size = parsed < 0 ? 0 : parsed;
                isDir = right.EndsWith("/");
                rel = right.Replace('\\', '/').Trim('/');
                return rel.Length > 0 && rel.IndexOf("..", StringComparison.Ordinal) < 0;
            }
            string maybeSize = right.TrimEnd('/');
            if (long.TryParse(maybeSize, out parsed))
            {
                size = parsed < 0 ? 0 : parsed;
                isDir = left.EndsWith("/") || right.EndsWith("/");
                rel = left.Replace('\\', '/').Trim('/');
                return rel.Length > 0 && rel.IndexOf("..", StringComparison.Ordinal) < 0;
            }
            isDir = raw.EndsWith("/");
            rel = raw.Replace('\\', '/').Trim('/');
            return rel.Length > 0 && rel.IndexOf("..", StringComparison.Ordinal) < 0;
        }

        private static void PublishReviewSnapshot(List<ReviewItem> items, string status, bool truncated)
        {
            var copy = new List<ReviewItem>(items);
            lock (StateLock)
            {
                _review.items = copy;
                _review.truncated = truncated;
                if (!string.IsNullOrEmpty(status)) _review.status = status;
                _review.scannedAt = DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss");
            }
        }

        private static bool IsSoftListingError(string msg)
        {
            if (string.IsNullOrEmpty(msg)) return false;
            string m = msg.ToLowerInvariant();
            return m.IndexOf("directory not found", StringComparison.Ordinal) >= 0
                || m.IndexOf("doesn't exist", StringComparison.Ordinal) >= 0
                || m.IndexOf("does not exist", StringComparison.Ordinal) >= 0
                || m.IndexOf("object not found", StringComparison.Ordinal) >= 0;
        }

        private static bool ValidateReviewSelectionLocked(List<string> requested, string actionVerb, out List<ReviewItem> jobs, out string error)
        {
            jobs = new List<ReviewItem>();
            error = null;
            if (_review.deleting || _review.restoring)
            {
                error = "A Drive-only file operation is already running.";
                return false;
            }
            if (_review.running)
            {
                error = "Wait for the review list to finish before " + actionVerb + ".";
                return false;
            }
            if (_review.items == null)
            {
                error = "Run a review first.";
                return false;
            }
            var byPath = new Dictionary<string, ReviewItem>(StringComparer.OrdinalIgnoreCase);
            foreach (ReviewItem it in _review.items)
            {
                if (it != null && !string.IsNullOrEmpty(it.path) && !byPath.ContainsKey(it.path)) byPath[it.path] = it;
            }
            var seen = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            foreach (string raw in requested)
            {
                string mappedRoot, relative, normalized;
                if (!TryMapRemotePath(raw, out mappedRoot, out relative, out normalized))
                {
                    error = "Refused a path outside the mapped Drive folders.";
                    return false;
                }
                if (!seen.Add(normalized)) continue;
                ReviewItem found;
                if (!byPath.TryGetValue(normalized, out found))
                {
                    error = "Refused a path that is not in the current review list.";
                    return false;
                }
                jobs.Add(found);
            }
            return true;
        }

        private static bool TryBeginReviewDelete(List<string> requested, int confirm, out int accepted, out string error)
        {
            accepted = 0;
            error = null;
            if (requested == null || requested.Count == 0)
            {
                error = "Select at least one item. Nothing was deleted.";
                return false;
            }
            if (confirm != requested.Count)
            {
                error = "Confirmation count does not match the selection. Nothing was deleted.";
                return false;
            }
            List<ReviewItem> jobs;
            lock (StateLock)
            {
                if (!ValidateReviewSelectionLocked(requested, "deleting", out jobs, out error))
                {
                    error += " Nothing was deleted.";
                    return false;
                }
                _review.deleting = true;
                _review.deleteErrors = "";
                _review.trashed = 0;
                _review.deleteStatus = "Moving " + jobs.Count + " items to Drive trash.";
            }
            accepted = jobs.Count;
            ThreadPool.QueueUserWorkItem(delegate { RunReviewDelete(jobs); });
            return true;
        }

        private static bool TryBeginReviewRestore(List<string> requested, out int accepted, out string error)
        {
            accepted = 0;
            error = null;
            if (requested == null || requested.Count == 0)
            {
                error = "Select at least one item to restore.";
                return false;
            }
            List<ReviewItem> jobs;
            lock (StateLock)
            {
                if (!ValidateReviewSelectionLocked(requested, "restoring", out jobs, out error))
                {
                    return false;
                }
                _review.restoring = true;
                _review.restoreErrors = "";
                _review.restored = 0;
                _review.restoreStatus = "Restoring " + jobs.Count + " item(s) to this PC…";
            }
            accepted = jobs.Count;
            ThreadPool.QueueUserWorkItem(delegate { RunReviewRestore(jobs); });
            return true;
        }

        private static bool IsPathUnderBase(string fullCandidate, string fullBase)
        {
            return string.Equals(fullCandidate, fullBase, StringComparison.OrdinalIgnoreCase)
                || fullCandidate.StartsWith(fullBase + "\\", StringComparison.OrdinalIgnoreCase);
        }

        private static string ResolveTrustedLocalRoot(string mappedRemoteRoot, string hintLocalRoot, Dictionary<string, string> rootMap, HashSet<string> knownLocals)
        {
            string matched;
            if (!string.IsNullOrEmpty(mappedRemoteRoot) && rootMap.TryGetValue(mappedRemoteRoot, out matched))
                return matched;
            if (!string.IsNullOrEmpty(hintLocalRoot))
            {
                try
                {
                    string normHint = Path.GetFullPath(hintLocalRoot).TrimEnd('\\');
                    if (knownLocals.Contains(normHint)) return normHint;
                }
                catch { }
            }
            return "";
        }

        private static void RunReviewRestore(List<ReviewItem> jobs)
        {
            int restored = 0;
            var errors = new List<string>();
            var remove = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            var covered = new List<string>();
            try
            {
                string remote;
                var rootMap = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                var knownLocals = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                lock (StateLock)
                {
                    remote = _config.remote;
                    if (_config.folders != null)
                    {
                        foreach (FolderMapping f in _config.folders)
                        {
                            if (f == null || !f.enabled || string.IsNullOrEmpty(f.localPath)) continue;
                            string rp = (f.remotePath ?? "").Replace('\\', '/').Trim().Trim('/');
                            if (!rootMap.ContainsKey(rp)) rootMap[rp] = f.localPath;
                            try { knownLocals.Add(Path.GetFullPath(f.localPath).TrimEnd('\\')); } catch { }
                        }
                    }
                }
                var dirs = new List<ReviewItem>();
                foreach (ReviewItem it in jobs) if (it != null && it.isDir) dirs.Add(it);
                dirs.Sort(delegate(ReviewItem a, ReviewItem b) { return Depth(a.path).CompareTo(Depth(b.path)); });

                foreach (ReviewItem d in dirs)
                {
                    if (IsUnderAny(d.path, covered)) continue;
                    string root, rel, norm;
                    if (!TryMapRemotePath(d.path, out root, out rel, out norm))
                    {
                        errors.Add("Skipped an unsafe folder.");
                        continue;
                    }
                    string localRoot = ResolveTrustedLocalRoot(root, d.localRoot, rootMap, knownLocals);
                    if (string.IsNullOrEmpty(localRoot))
                    {
                        errors.Add(norm + ": No matching mapped folder on this PC.");
                        continue;
                    }
                    string baseFull = Path.GetFullPath(localRoot).TrimEnd('\\');
                    string destFull = string.IsNullOrEmpty(rel)
                        ? baseFull
                        : Path.GetFullPath(Path.Combine(baseFull, rel.Replace('/', Path.DirectorySeparatorChar)));
                    if (!IsPathUnderBase(destFull, baseFull))
                    {
                        errors.Add("Skipped an unsafe local path.");
                        continue;
                    }
                    try { Directory.CreateDirectory(destFull); } catch { }
                    string output;
                    int code = RunRcloneExit("copy \"" + remote + ":" + norm + "\" \"" + destFull + "\" --ignore-existing --fast-list --transfers 4 --checkers 8", out output);
                    if (code == 0)
                    {
                        restored++;
                        covered.Add(norm);
                        remove.Add(d.path);
                    }
                    else errors.Add(norm + ": " + TrimErr(output, code));
                }

                var filesByRoot = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
                var itemsByRoot = new Dictionary<string, List<ReviewItem>>(StringComparer.OrdinalIgnoreCase);
                var localByRoot = new Dictionary<string, string>(StringComparer.OrdinalIgnoreCase);
                foreach (ReviewItem it in jobs)
                {
                    if (it == null || it.isDir) continue;
                    if (IsUnderAny(it.path, covered)) continue;
                    string root, rel, norm;
                    if (!TryMapRemotePath(it.path, out root, out rel, out norm))
                    {
                        errors.Add("Skipped an unsafe file.");
                        continue;
                    }
                    string localRoot = ResolveTrustedLocalRoot(root, it.localRoot, rootMap, knownLocals);
                    if (string.IsNullOrEmpty(localRoot))
                    {
                        errors.Add(norm + ": No matching mapped folder on this PC.");
                        continue;
                    }
                    string baseFull = Path.GetFullPath(localRoot).TrimEnd('\\');
                    string destFull = Path.GetFullPath(Path.Combine(baseFull, rel.Replace('/', Path.DirectorySeparatorChar)));
                    if (!IsPathUnderBase(destFull, baseFull))
                    {
                        errors.Add("Skipped an unsafe local path.");
                        continue;
                    }
                    string key = root + "|" + baseFull;
                    if (!filesByRoot.ContainsKey(key))
                    {
                        filesByRoot[key] = new List<string>();
                        itemsByRoot[key] = new List<ReviewItem>();
                        localByRoot[key] = baseFull;
                    }
                    filesByRoot[key].Add(rel);
                    itemsByRoot[key].Add(it);
                }

                foreach (KeyValuePair<string, List<string>> kv in filesByRoot)
                {
                    string remoteRoot = kv.Key.Substring(0, kv.Key.IndexOf('|'));
                    string baseFull = localByRoot[kv.Key];
                    string tmp = Path.Combine(LogsDir, "restore_" + Guid.NewGuid().ToString("N") + ".txt");
                    try
                    {
                        Directory.CreateDirectory(baseFull);
                        File.WriteAllLines(tmp, kv.Value.ToArray(), new UTF8Encoding(false));
                        string arg = "copy \"" + remote + ":" + remoteRoot + "\" \"" + baseFull + "\" --files-from-raw \"" + tmp + "\" --ignore-existing --fast-list --transfers 4 --checkers 8";
                        string output;
                        int code = RunRcloneExit(arg, out output);
                        if (code == 0)
                        {
                            restored += kv.Value.Count;
                            foreach (ReviewItem item in itemsByRoot[kv.Key]) remove.Add(item.path);
                        }
                        else errors.Add(remoteRoot + ": " + TrimErr(output, code));
                    }
                    catch (Exception ex)
                    {
                        errors.Add(remoteRoot + ": " + ex.Message);
                    }
                    finally
                    {
                        try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
                    }
                }

                lock (StateLock)
                {
                    if (remove.Count > 0 && _review.items != null)
                    {
                        var left = new List<ReviewItem>();
                        foreach (ReviewItem it in _review.items)
                        {
                            if (it == null || remove.Contains(it.path) || IsUnderAny(it.path, covered)) continue;
                            left.Add(it);
                        }
                        _review.items = left;
                    }
                    _review.restoring = false;
                    _review.restored = restored;
                    _review.restoreErrors = string.Join(" ", errors.ToArray());
                    _review.restoreStatus = errors.Count == 0
                        ? ("Restored " + restored + " item(s) to this PC (existing files kept safely).")
                        : ("Restore finished with problems. " + _review.restoreErrors);
                    if (remove.Count > 0) _review.scannedAt = DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss");
                }
                AddLog(errors.Count == 0 ? "info" : "error", _review.restoreStatus);
            }
            catch (Exception ex)
            {
                lock (StateLock)
                {
                    _review.restoring = false;
                    _review.restoreErrors = ex.Message;
                    _review.restoreStatus = "Restore failed. " + ex.Message;
                }
                AddLog("error", "Restore failed: " + ex.Message);
            }
        }

        private static void RunReviewDelete(List<ReviewItem> jobs)
        {
            int trashed = 0;
            var errors = new List<string>();
            var covered = new List<string>();
            try
            {
                string remote;
                lock (StateLock) { remote = _config.remote; }
                var selectedDirs = new List<ReviewItem>();
                foreach (ReviewItem it in jobs) if (it != null && it.isDir) selectedDirs.Add(it);
                selectedDirs.Sort(delegate(ReviewItem a, ReviewItem b) { return Depth(a.path).CompareTo(Depth(b.path)); });
                var purge = new List<ReviewItem>();
                foreach (ReviewItem d in selectedDirs)
                {
                    if (IsUnderAny(d.path, covered)) continue;
                    string root, rel, norm;
                    if (!TryMapRemotePath(d.path, out root, out rel, out norm))
                    {
                        errors.Add("Skipped an unsafe folder.");
                        continue;
                    }
                    purge.Add(d);
                    covered.Add(norm);
                }
                var filesByRoot = new Dictionary<string, List<string>>(StringComparer.OrdinalIgnoreCase);
                foreach (ReviewItem it in jobs)
                {
                    if (it == null || it.isDir) continue;
                    if (IsUnderAny(it.path, covered)) continue;
                    string root, rel, norm;
                    if (!TryMapRemotePath(it.path, out root, out rel, out norm))
                    {
                        errors.Add("Skipped an unsafe file.");
                        continue;
                    }
                    if (!filesByRoot.ContainsKey(root)) filesByRoot[root] = new List<string>();
                    filesByRoot[root].Add(rel);
                }
                foreach (KeyValuePair<string, List<string>> kv in filesByRoot)
                {
                    string tmp = Path.Combine(LogsDir, "trash_" + Guid.NewGuid().ToString("N") + ".txt");
                    try
                    {
                        File.WriteAllLines(tmp, kv.Value.ToArray(), new UTF8Encoding(false));
                        string arg = "delete \"" + remote + ":" + kv.Key + "\" --files-from-raw \"" + tmp + "\" --drive-use-trash";
                        string output;
                        int code = RunRcloneExit(arg, out output);
                        if (code == 0) trashed += kv.Value.Count;
                        else errors.Add(kv.Key + ": " + TrimErr(output, code));
                    }
                    catch (Exception ex)
                    {
                        errors.Add(kv.Key + ": " + ex.Message);
                    }
                    finally
                    {
                        try { if (File.Exists(tmp)) File.Delete(tmp); } catch { }
                    }
                }
                foreach (ReviewItem d in purge)
                {
                    string root, rel, norm;
                    if (!TryMapRemotePath(d.path, out root, out rel, out norm)) continue;
                    string output;
                    int code = RunRcloneExit("purge \"" + remote + ":" + norm + "\" --drive-use-trash", out output);
                    if (code == 0) trashed++;
                    else errors.Add(norm + ": " + TrimErr(output, code));
                }
                lock (StateLock)
                {
                    var remove = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
                    foreach (ReviewItem it in jobs) if (it != null && !string.IsNullOrEmpty(it.path)) remove.Add(it.path);
                    var left = new List<ReviewItem>();
                    if (_review.items != null)
                    {
                        foreach (ReviewItem it in _review.items)
                        {
                            if (it == null || remove.Contains(it.path) || IsUnderAny(it.path, covered)) continue;
                            left.Add(it);
                        }
                    }
                    _review.items = left;
                    _review.deleting = false;
                    _review.trashed = trashed;
                    _review.deleteErrors = string.Join(" ", errors.ToArray());
                    _review.deleteStatus = errors.Count == 0
                        ? ("Moved " + trashed + " items to Drive trash.")
                        : ("Trash move finished with problems. " + _review.deleteErrors);
                    _review.scannedAt = DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss");
                }
                AddLog(errors.Count == 0 ? "notice" : "error", _review.deleteStatus);
            }
            catch (Exception ex)
            {
                lock (StateLock)
                {
                    _review.deleting = false;
                    _review.deleteErrors = ex.Message;
                    _review.deleteStatus = "Trash move failed. " + ex.Message;
                }
                AddLog("error", "Trash move failed: " + ex.Message);
            }
        }

        private static bool IsUnderAny(string path, List<string> prefixes)
        {
            if (string.IsNullOrEmpty(path) || prefixes == null) return false;
            foreach (string c in prefixes)
            {
                if (!string.IsNullOrEmpty(c) && path.StartsWith(c + "/", StringComparison.OrdinalIgnoreCase)) return true;
            }
            return false;
        }

        private static string TrimErr(string output, int code)
        {
            string msg = (output ?? "").Trim();
            if (msg.Length > 240) msg = msg.Substring(0, 240);
            if (msg.Length == 0) msg = "rclone exit " + code;
            return msg;
        }

        private static int RunRcloneExit(string args, out string output)
        {
            output = "";
            try
            {
                var psi = new ProcessStartInfo(_rclonePath, args);
                psi.CreateNoWindow = true;
                psi.UseShellExecute = false;
                psi.RedirectStandardOutput = true;
                psi.RedirectStandardError = true;
                using (var p = Process.Start(psi))
                {
                    string stdout = p.StandardOutput.ReadToEnd();
                    string stderr = p.StandardError.ReadToEnd();
                    p.WaitForExit();
                    output = string.IsNullOrWhiteSpace(stderr) ? stdout : stderr;
                    return p.ExitCode;
                }
            }
            catch (Exception ex)
            {
                output = ex.Message;
                return -1;
            }
        }

        private static int Depth(string path)
        {
            if (string.IsNullOrEmpty(path)) return 0;
            int n = 1;
            foreach (char c in path) if (c == '/') n++;
            return n;
        }

        private static string NormalizeSlashes(string path)
        {
            if (string.IsNullOrWhiteSpace(path)) return "";
            string p = path.Replace('\\', '/').Trim();
            while (p.StartsWith("/")) p = p.Substring(1);
            while (p.EndsWith("/")) p = p.Substring(0, p.Length - 1);
            return p;
        }

        private static string SafeName(string rel)
        {
            string p = NormalizeSlashes(rel);
            int i = p.LastIndexOf('/');
            return i >= 0 ? p.Substring(i + 1) : p;
        }

        private static bool TryMapRemotePath(string candidate, out string root, out string relative, out string normalized)
        {
            root = null;
            relative = null;
            normalized = null;
            string path = NormalizeSlashes(candidate);
            if (path.Length == 0) return false;
            if (path.IndexOf('"') >= 0 || path.IndexOf('\n') >= 0 || path.IndexOf('\r') >= 0) return false;
            string[] segs = path.Split('/');
            foreach (string seg in segs)
            {
                if (seg.Length == 0 || seg == "." || seg == "..") return false;
            }
            List<FolderMapping> folders;
            lock (StateLock) { folders = _config.folders ?? new List<FolderMapping>(); }
            string bestRoot = null;
            foreach (FolderMapping f in folders)
            {
                if (f == null || !f.enabled) continue;
                string rp = NormalizeSlashes(f.remotePath);
                if (rp.Length == 0 || rp.IndexOf("..", StringComparison.Ordinal) >= 0) continue;
                string prefix = rp + "/";
                if (path.Length > prefix.Length && path.StartsWith(prefix, StringComparison.OrdinalIgnoreCase))
                {
                    if (bestRoot == null || rp.Length > bestRoot.Length) bestRoot = rp;
                }
            }
            if (bestRoot == null) return false;
            root = bestRoot;
            relative = path.Substring(bestRoot.Length + 1);
            if (relative.Length == 0 || relative.IndexOf("..", StringComparison.Ordinal) >= 0) return false;
            normalized = bestRoot + "/" + relative;
            return true;
        }

        private static List<string> LoadExcludePatterns()
        {
            var list = new List<string>();
            if (!File.Exists(ExcludePath)) return list;
            try
            {
                foreach (string line in File.ReadAllLines(ExcludePath))
                {
                    string t = (line ?? "").Trim();
                    if (t.Length == 0 || t.StartsWith("#")) continue;
                    list.Add(t);
                }
            }
            catch { }
            return list;
        }

        private static bool IsExcludedRel(string rel, List<string> patterns)
        {
            if (patterns == null || patterns.Count == 0) return false;
            string path = (rel ?? "").Replace('\\', '/').Trim().Trim('/');
            if (path.Length == 0) return false;
            string[] segs = path.Split('/');
            string file = segs[segs.Length - 1];
            foreach (string raw in patterns)
            {
                string pat = (raw ?? "").Trim().TrimStart('\uFEFF');
                if (pat.Length == 0 || pat.StartsWith("#")) continue;
                if (pat.StartsWith("**/")) pat = pat.Substring(3);
                if (pat.EndsWith("/**"))
                {
                    string dir = pat.Substring(0, pat.Length - 3).Trim('/');
                    if (dir.Length == 0) continue;
                    if (dir.IndexOf('/') < 0)
                    {
                        string prefix = dir.TrimEnd('*');
                        bool wild = dir.EndsWith("*");
                        foreach (string seg in segs)
                        {
                            if (wild)
                            {
                                if (seg.StartsWith(prefix, StringComparison.OrdinalIgnoreCase)) return true;
                            }
                            else if (string.Equals(seg, dir, StringComparison.OrdinalIgnoreCase)) return true;
                        }
                    }
                    else if (path.Equals(dir, StringComparison.OrdinalIgnoreCase) || path.StartsWith(dir + "/", StringComparison.OrdinalIgnoreCase))
                    {
                        return true;
                    }
                }
                else if (pat.StartsWith("*") && pat.IndexOf('/') < 0)
                {
                    string suf = pat.Substring(1);
                    if (file.EndsWith(suf, StringComparison.OrdinalIgnoreCase)) return true;
                }
                else if (pat.IndexOf('*') < 0 && pat.IndexOf('/') < 0)
                {
                    if (string.Equals(file, pat, StringComparison.OrdinalIgnoreCase)) return true;
                }
            }
            return false;
        }

        private static void CollectLocal(string root, string current, HashSet<string> set, List<string> patterns)
        {
            string relBase = "";
            string rootTrim = (root ?? "").TrimEnd('\\', '/');
            string curTrim = (current ?? "").TrimEnd('\\', '/');
            if (!string.Equals(rootTrim, curTrim, StringComparison.OrdinalIgnoreCase) && curTrim.Length > rootTrim.Length)
            {
                relBase = curTrim.Substring(rootTrim.Length).TrimStart('\\', '/').Replace('\\', '/');
            }
            string[] dirs;
            string[] files;
            try
            {
                dirs = Directory.GetDirectories(current);
                files = Directory.GetFiles(current);
            }
            catch { return; }
            foreach (string dir in dirs)
            {
                try
                {
                    var di = new DirectoryInfo(dir);
                    if ((di.Attributes & FileAttributes.ReparsePoint) != 0) continue;
                }
                catch { continue; }
                string name = Path.GetFileName(dir);
                string child = relBase.Length == 0 ? name : relBase + "/" + name;
                if (IsExcludedRel(child, patterns)) continue;
                set.Add(child + "/");
                CollectLocal(root, dir, set, patterns);
            }
            foreach (string file in files)
            {
                string name = Path.GetFileName(file);
                string child = relBase.Length == 0 ? name : relBase + "/" + name;
                if (IsExcludedRel(child, patterns)) continue;
                set.Add(child);
            }
        }
    }

    public class AppConfig
    {
        public string remote = "gdrive";
        public string mode = "copy";
        public int transfers = 16;
        public int checkers = 32;
        public int chunkSizeMb = 128;
        public int pacerMinSleepMs = 10;
        public int tpsLimit = 0;
        public string clientId = "";
        public string clientSecret = "";
        public bool useCustomClient = false;
        public string rootFolderId = "";
        public string theme = "dark";
        public bool resumeOnLaunch = true;
        public int minAgeMinutes = 0;
        public string orderBy = "size,descending";
        public string compareMode = "modtime";
        public int bwlimitMb = 0;
        public bool quietHours = false;
        public int quietStartHour = 22;
        public int quietEndHour = 7;
        public int quietBwlimitMb = 1;
        public bool pauseOnMetered = false;
        public bool verboseSkips = false;
        public bool watchFolders = false;
        public bool pipelineFolders = false;
        public bool notifyOnComplete = true;
        public bool mountOnLaunch = false;
        public string mountLetter = "G";
        public string mountRemote = "";
        public List<FolderMapping> folders = new List<FolderMapping>();
    }

    public class FolderMapping
    {
        public bool enabled = true;
        public string localPath = "";
        public string remotePath = "";
        public bool archiveUpload = false;
    }

    public class RemoteInfo
    {
        public string name = "";
        public bool hasCustomClient = false;
        public bool hasToken = false;
    }

    public class QuotaInfo
    {
        public long total = 0;
        public long used = 0;
        public long free = 0;
        public long trashed = 0;
        public long other = 0;
    }

    public class TransferItem
    {
        public string name = "";
        public long size = 0;
        public long bytes = 0;
        public double percentage = 0;
        public double speed = 0;
    }

    public class SyncStatus
    {
        public bool running = false;
        public bool dryRun = false;
        public int folderIndex = 0;
        public int folderTotal = 0;
        public string currentLocal = "";
        public string currentRemote = "";
        public long bytes = 0;
        public long totalBytes = 0;
        public long transfers = 0;
        public long totalTransfers = 0;
        public long checks = 0;
        public long totalChecks = 0;
        public double speed = 0;
        public double? eta = null;
        public double elapsedTime = 0;
        public long errors = 0;
        public long skipped = 0;
        public long skippedBytes = 0;
        public long skippedListed = 0;
        public int uploadingNow = 0;
        public double currentSpeed = 0;
        public double averageSpeed = 0;
        public List<double> speedHistory = new List<double>();
        public List<string> skippedFiles = new List<string>();
        public List<string> uploadedFiles = new List<string>();
        public long uploadedListed = 0;
        public bool summaryReady = false;
        public bool summaryStopped = false;
        public long summaryUploaded = 0;
        public long summarySkipped = 0;
        public long summaryErrors = 0;
        public long summaryBytes = 0;
        public long summarySkippedBytes = 0;
        public string summaryText = "";
        public int parallelism = 0;
        public int effectiveChunkMb = 0;
        public string compare = "size+modtime";
        public string uploadVerb = "copy";
        public string lastStatus = "Ready to sync";
        public bool lastCompleted = false;
        public bool waitingNetwork = false;
        public bool resumedRun = false;
        public List<string> failedFiles = new List<string>();
        public List<TransferItem> transferring = new List<TransferItem>();
        public List<string> checking = new List<string>();

        public SyncStatus Clone()
        {
            return new SyncStatus {
                running = running,
                dryRun = dryRun,
                folderIndex = folderIndex,
                folderTotal = folderTotal,
                currentLocal = currentLocal,
                currentRemote = currentRemote,
                bytes = bytes,
                totalBytes = totalBytes,
                transfers = transfers,
                totalTransfers = totalTransfers,
                checks = checks,
                totalChecks = totalChecks,
                speed = speed,
                eta = eta,
                elapsedTime = elapsedTime,
                errors = errors,
                skipped = skipped,
                skippedBytes = skippedBytes,
                skippedListed = skippedListed,
                uploadingNow = uploadingNow,
                currentSpeed = currentSpeed,
                averageSpeed = averageSpeed,
                speedHistory = speedHistory == null ? new List<double>() : new List<double>(speedHistory),
                skippedFiles = skippedFiles == null ? new List<string>() : new List<string>(skippedFiles),
                uploadedFiles = uploadedFiles == null ? new List<string>() : new List<string>(uploadedFiles),
                uploadedListed = uploadedListed,
                summaryReady = summaryReady,
                summaryStopped = summaryStopped,
                summaryUploaded = summaryUploaded,
                summarySkipped = summarySkipped,
                summaryErrors = summaryErrors,
                summaryBytes = summaryBytes,
                summarySkippedBytes = summarySkippedBytes,
                summaryText = summaryText,
                parallelism = parallelism,
                effectiveChunkMb = effectiveChunkMb,
                compare = compare,
                uploadVerb = uploadVerb,
                lastStatus = lastStatus,
                lastCompleted = lastCompleted,
                waitingNetwork = waitingNetwork,
                resumedRun = resumedRun,
                failedFiles = failedFiles == null ? new List<string>() : new List<string>(failedFiles),
                transferring = transferring == null ? new List<TransferItem>() : new List<TransferItem>(transferring),
                checking = checking == null ? new List<string>() : new List<string>(checking)
            };
        }
    }

    public class ReviewItem
    {
        public string path = "";
        public string relative = "";
        public string mapping = "";
        public string localRoot = "";
        public long size = 0;
        public bool isDir = false;
        public string name = "";
    }

    public class ReviewSnapshot
    {
        public bool running = false;
        public bool deleting = false;
        public bool restoring = false;
        public bool scanned = false;
        public bool truncated = false;
        public string error = "";
        public string status = "";
        public string warning = "";
        public string scannedAt = "";
        public string deleteStatus = "";
        public string deleteErrors = "";
        public int trashed = 0;
        public string restoreStatus = "";
        public string restoreErrors = "";
        public int restored = 0;
        public List<ReviewItem> items = new List<ReviewItem>();
    }

    public class LogEntry
    {
        public int id = 0;
        public string time = "";
        public string level = "info";
        public string text = "";
    }

    public class SyncCheckpoint
    {
        public bool resumable = false;
        public bool userHold = false;
        public bool dryRun = false;
        public string phase = "";
        public string reason = "";
        public int folderIndex = 0;
        public int folderTotal = 0;
        public string currentLocal = "";
        public string currentRemote = "";
        public List<string> order = new List<string>();
        public List<string> done = new List<string>();
        public long bytes = 0;
        public long transfers = 0;
        public long checks = 0;
        public long errors = 0;
        public long skippedBytes = 0;
        public long skippedListed = 0;
        public List<string> skippedFiles = new List<string>();
        public List<string> failedFiles = new List<string>();
        public long uploadedListed = 0;
        public List<string> uploadedFiles = new List<string>();
        public string updatedAt = "";
        public string statusText = "";
    }

    public class RunRecord
    {
        public string at = "";
        public string kind = "";
        public string text = "";
        public long uploaded = 0;
        public long skipped = 0;
        public long errors = 0;
        public long bytes = 0;
        public bool resumed = false;
    }
}
