# DriveSync

DriveSync copies folders from a Windows laptop to Google Drive, one way. It is a small native Rust app (`eframe`/`egui`) that drives `rclone`, with no .NET or WebView2.

---

## Signature & Author

- **~DC27 (Dikshant Chitara)**
- **GitHub Profile:** [https://github.com/dikshantchitara](https://github.com/dikshantchitara)
- **Repository:** [https://github.com/dikshantchitara/DriveSync](https://github.com/dikshantchitara/DriveSync)

---

## What Problem It Solves

1. **Two-way sync tools can silently delete your cloud backups**
   - Syncs are strictly **one-way copies** (`rclone copy`). Matching files are skipped, and Drive files are **never deleted during sync**. Removing remote-only files happens exclusively in the **Only on Drive** tab after explicit selection and confirmation.

2. **Shared OAuth credentials hit Google Drive rate limits**
   - Uses your own Google Cloud **Desktop** OAuth client ID and secret, kept in `config.json` on your laptop.

3. **Laptop interruptions break long backups**
   - Finished folders are remembered (`logs/checkpoint.json`), so Resume carries on where the copy stopped.
   - A lost connection is waited out, however long it takes. A setting `rclone` rejects stops the copy once and names the cause. A few files that fail do not hold up the other folders; **Retry failed** sends them again.

4. **Developer & cache folders bloat cloud storage**
   - Uses [`exclude.txt`](exclude.txt) rules (`**/node_modules/**`, `**/.venv*/**`, `**/.git/**`, etc.), quick preset chips, and a pre-upload **Preview** scan showing file counts, largest subfolders, and busiest subfolders.

5. **Files pasted into the drive letter seemed stuck**
   - Every file still on its way from the drive letter is listed with its progress. DriveSync asks before turning the letter off while files are unsent, and closing the app leaves those uploads running.

---

## The app

- **Dashboard**: one lane per folder, from this laptop to Google Drive, with the files on the way, the speed, and past runs.
- **Folders**: choose, order and zip folders, and edit the exclude rules. Rules are checked with `rclone` before they are saved.
- **Drive letter**: show Google Drive as a disk (needs WinFsp), browse Drive, and bring a folder back.
- **Only on Drive**: files Drive has and the laptop does not. Restore them or move them to the Drive trash.
- **Logs**, **Account** and **Settings**.
- `Ctrl+K` finds any page or action. There is a night and a day look. Motion follows the Windows animation setting.

### Command-Line Flags
- `--headless` — Start the background host & tray without opening the GUI window.
- `--minimized` — Start minimized in the system tray.
- `--sync-now` — Trigger a sync immediately (or signal the running instance).
- `--preview-ui` — Open the UI beside a running copy of DriveSync without touching it.
- `--tab <name>` — Open on a given page, for example `--tab Folders`.

---

## Building from Source

### Prerequisites
- **Rust** (`stable-x86_64-pc-windows-gnu`)
- **WinLibs MinGW-w64 (MSVCRT)** (`gcc.exe`, `dlltool.exe`, `windres.exe`)
- **`rclone.exe`** beside `DriveSync.exe` (auto-downloaded if missing)
- **WinFsp** *(optional, runtime only)* for Drive letter mounting

### Build Command
```powershell
.\build-portable.ps1
```

This runs `cargo test`, compiles `target\release\DriveSync.exe`, and outputs:
```text
dist\DriveSync.exe
```

---

## Repository Structure

```text
├── Cargo.toml           # Rust package manifest & dependencies
├── build.rs             # Multi-res .ico logo generator & Windows resource compiler
├── src/
│   ├── main.rs          # Entry point, CLI flags, mutex, startup orchestration
│   ├── config.rs        # Portable paths, config.json compatibility, exclude rules
│   ├── state.rs         # Shared state, checkpoints, history, summary, logs
│   ├── win.rs           # Window frame colours, metered network, processes, registry, tasks
│   ├── logo.rs          # Custom geometric DriveSync vector & raster logo
│   ├── tray.rs          # Native Windows system tray icon & context menu
│   ├── theme.rs         # Night and Day colours, shared controls, motion, speed chart
│   ├── rclone.rs        # Sync loop, --rc live stats, JSON log tailer, pipeline, zip, retry
│   ├── review.rs        # Drive-only diff scan, safe restore, Drive trash
│   ├── library.rs       # Drive browser, folder/file download, WinFsp mount & VFS cache
│   ├── watcher.rs       # Recursive folder watcher with 12s debounce
│   ├── ipc.rs           # Local 127.0.0.1:48219 single-instance IPC server
│   ├── fonts.rs         # Fonts that ship with Windows
│   ├── ui.rs            # Window, navigation, dialogs, Ctrl+K
│   ├── ui/              # One file per page
│   └── sync_tests.rs    # End-to-end sync tests with a real rclone.exe
├── build-portable.ps1   # Test & release packager outputting dist\DriveSync.exe
└── exclude.txt          # Default rclone exclusion patterns
```

---

## Security & Privacy Notes

- `config.json`, `client_secret_*.json`, and SSH keys (`dc`, `dc.pub`) are never embedded in the binary and remain excluded by [`.gitignore`](.gitignore).
