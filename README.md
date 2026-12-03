# DriveSync

DriveSync is a lightweight, portable Windows desktop application for **safe, one-way Google Drive backups**. Built as a native .NET Framework tray & WebView2 host over `rclone`, it gives you a clean visual dashboard to back up local folders to Google Drive without risking accidental cloud deletions.

---

## What Problem It Solves

Standard cloud sync clients and raw CLI backup scripts each have painful trade-offs:

1. **Two-way sync tools can silently delete your cloud backups**
   - If you delete a file locally to free up disk space—or a folder is temporarily unavailable—standard sync clients propagate that deletion to Google Drive.
   - **DriveSync's solution:** Syncs are strictly **one-way copies** (`rclone copy`). Files with matching path and size (or size + modified time) are skipped, and Drive files are **never deleted during sync**. Removing remote-only files happens exclusively in the **Drive-only** review tab, where you explicitly inspect, select, and confirm moving chosen items to Google Drive Trash.

2. **Shared OAuth credentials hit Google Drive rate limits**
   - Public/shared OAuth apps share API quotas across all users, throttling large backups.
   - **DriveSync's solution:** Supports switching seamlessly between the shared `rclone` OAuth client and your own Google Cloud **Desktop** OAuth Client ID and Secret for dedicated quota and higher throughput.

3. **Laptop interruptions break long backups**
   - Sleep, shutdowns, Wi-Fi drops, or metered mobile hotspots normally force long uploads to start over or burn data.
   - **DriveSync's solution:** Writes session checkpoints (`logs/checkpoint.json`) so unfinished runs automatically resume on relaunch, pauses automatically on metered Windows networks, retries dropped connections, and collects any failed files so you can re-upload only what failed.

4. **Developer & cache folders bloat cloud storage**
   - Backing up project directories often uploads gigabytes of `node_modules`, `.venv`, `.git`, `.next`, or `__pycache__`.
   - **DriveSync's solution:** Ships with sensible exclusion patterns in [`exclude.txt`](exclude.txt) (using `**/` rules for nested directories), quick preset chips (`dist`, `build`, `cache`, `logs`), and a pre-upload **Preview** scan to inspect file counts before transferring anything.

5. **Raw `rclone` CLI flags are hard to tune and monitor**
   - Choosing safe `--transfers`, `--checkers`, `--drive-chunk-size`, and buffer limits without exhausting RAM or triggering API throttling takes trial and error.
   - **DriveSync's solution:** Provides curated speed presets, automatic chunk/buffer clamping (`transfers × chunk` safety cap), real-time upload speed graphs, per-file progress, and structured logs in a single-file portable executable.

---

## How It Works

```text
┌──────────────────────────────────────────────────────────────────────┐
│                         DriveSync.exe (WinForms)                     │
│  • Single-instance Mutex + System Tray host                          │
│  • Local HTTP API & UI server (http://127.0.0.1:48219)               │
│  • WebView2 dashboard (ui/index.html, app.js, app.css)               │
│  • Windows NetworkListManager check (metered network detection)      │
│  • FileSystemWatcher for auto-syncing modified mapped folders        │
└───────────────────────────────┬──────────────────────────────────────┘
                                │ spawns & monitors via --rc (port 5572)
                                ▼
┌──────────────────────────────────────────────────────────────────────┐
│                            rclone.exe                                │
│  • One-way copy: rclone copy (never deletes remote files)            │
│  • Dry-run preview, Drive-only diff scan, & trash-only cleanup       │
│  • Drive browsing (lsjson), folder downloads, & WinFsp mount         │
└──────────────────────────────────────────────────────────────────────┘
```

### Runtime & Portable Behavior
- When built with [`build-portable.ps1`](build-portable.ps1), `DriveSync.exe` embeds the `ui/` assets, WebView2 managed/native DLLs, and `rclone.exe` inside the executable.
- On first launch, it extracts the runtime files alongside `DriveSync.exe` and writes `portable.txt` so `config.json`, `exclude.txt`, and `logs/` remain portable in the same directory (otherwise falling back to `%LocalAppData%\DriveSync`).
- Credentials (`config.json`, OAuth client secrets) are **never** embedded in the compiled binary.

---

## Features by View

- **Dashboard**: Live upload speed chart, overall progress bar, active parallel file transfers, failed-file retry controls, recent run history, skipped-file list, mapped folder overview, and Drive storage quota.
- **Accounts**: Connect multiple Google accounts, inspect storage usage, switch active remotes, set a custom Drive root folder ID, and toggle between the shared `rclone` OAuth client and a custom Google Cloud Desktop OAuth client.
- **Folders**: Add, enable/disable, reorder, or run single-folder syncs; manage `exclude.txt` patterns and preview upload counts before syncing.
- **Drive-only**: Compare mapped folders against Google Drive to list files that exist on Drive but not locally, filter by name/path, keep items, or move selected items to Google Drive Trash.
- **Library**:
  - **Download a Drive folder** locally without deleting anything (skips same-size matches).
  - **Browse Google Drive** directly in the app without needing a mounted drive.
  - **Drive letter mount** (optional, requires [WinFsp](https://winfsp.dev/)): mount My Drive or a subfolder as a Windows drive letter (e.g., `G:`) with VFS cache management.
- **Logs**: Filterable real-time stream (`All`, `Uploaded`, `Errors`, `Notices`), text search, and one-click access to the `logs/` folder.
- **Speed & Automation**:
  - Speed presets: **Balanced** (`12` transfers, `128 MB` chunk), **Large files** (`8`, `256 MB`), **High concurrency** (`24`, `64 MB`), plus custom `checkers`, `pacer` sleep, TPS limit, upload order, and comparison mode (`size` or `size + modtime`).
  - Bandwidth cap & **Quiet hours** schedule.
  - Pause automatically on metered connections.
  - Watch folders for changes, pipeline the next folder, run hourly via Windows Task Scheduler (`DriveSync_Hourly`), start minimized in tray at login, and resume unfinished runs on launch.

### Command-Line Flags
`DriveSync.exe` supports the following startup arguments:
- `--headless` — Start the background host without opening the dashboard window.
- `--minimized` — Start minimized in the system tray.
- `--sync-now` — Trigger a sync immediately on startup (or signal the already-running instance to start syncing).

---

## Building from Source

### Prerequisites
- **Windows 10 or 11** (includes .NET Framework 4.x `csc.exe` at `C:\Windows\Microsoft.NET\Framework64\v4.0.30319\csc.exe`)
- **Microsoft Edge WebView2 Runtime** (pre-installed on most Windows 10/11 systems)
- **WebView2 SDK binaries** placed under `webview2-sdk\pkg\lib\net462\` (`Microsoft.Web.WebView2.Core.dll`, `Microsoft.Web.WebView2.WinForms.dll`) and `WebView2Loader.dll`
- **`rclone.exe`** (optional locally — `build-portable.ps1` automatically checks WinGet packages or downloads the latest Windows amd64 release if missing)
- **WinFsp** *(optional, runtime only)* — Only needed if you want to mount Google Drive as a Windows drive letter.

### Build Command
Run from PowerShell in the repository root:

```powershell
.\build-portable.ps1
```

This compiles `src\DriveSync.cs` and `src\DriveSync.Extra.cs`, embeds the UI and runtime dependencies, verifies all manifest resources, and outputs a standalone portable executable to:

```text
dist\DriveSync.exe
```

---

## Repository Structure

```text
├── src/
│   ├── DriveSync.cs          # Main WinForms/tray host, HTTP API, sync engine, rclone runner
│   └── DriveSync.Extra.cs    # Portable extraction, network cost check, watchers, Drive browser/download
├── ui/
│   ├── index.html            # Dashboard & tab views
│   ├── app.js                # Frontend state polling & UI interactions
│   ├── app.css               # Component & layout styles
│   ├── base.css              # Base styles
│   └── tokens.css            # Design tokens (light & dark themes)
├── build-portable.ps1        # Single-file portable executable builder
├── exclude.txt               # Default rclone exclusion patterns
└── .gitignore                # Excludes secrets, keys, builds, SDKs, and runtime logs/profiles
```

---

## Security & Privacy Notes

- Never commit `config.json`, `client_secret_*.json`, or SSH keys (`dc`, `dc.pub`) — these are excluded by [`.gitignore`](.gitignore).
- Each user authenticates with their own Google account (and optionally their own Google Cloud Desktop OAuth credentials) at runtime.
