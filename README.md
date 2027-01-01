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
   - Uses [`exclude.txt`](exclude.txt) rules (`node_modules/**`, `.venv*/**`, `.git/**`, etc.), matched at every depth and whatever the capitals, one tick for all code caches, and a pre-upload **Preview** scan showing file counts, largest subfolders, and busiest subfolders.

5. **An edited file stayed old on Drive until the next full copy**
   - With **Send changes as they happen**, a saved file replaces its copy on Drive a few seconds later. Contents are compared, so an edit that keeps the size and date still counts. A full copy remembers the checksum of each file for a week, so it does not read files again whose size and date are the same. Edits made while DriveSync was closed are found at the next start.

6. **Files pasted into the drive letter seemed stuck**
   - Every file still on its way from the drive letter is listed with its progress, and counts in the speed and its chart, like edited files and folder copies. DriveSync asks before turning the letter off while files are unsent, and closing the app leaves those uploads running.

---

## Sharing it

Get [`DriveSync-Setup.exe`](https://github.com/dikshantchitara/DriveSync/releases/latest/download/DriveSync-Setup.exe). It installs DriveSync for the current user, without administrator rights, with shortcuts in the start menu and on the desktop. A copy that is already used is updated where it is, with its settings. Remove it under **Installed apps**: settings and logs only go if you tick them, and files that have not reached Drive yet always stay. Running the setup again offers to repair or uninstall DriveSync, and **Check for updates** in Settings installs a newer version. `DriveSync.exe` is the same program without installing it.

Either file is all that is needed. It carries `rclone` and unpacks it at the first start, and it holds no account, client or setting of the person who built it. Its files go to `%LOCALAPPDATA%\DriveSync`.

- **Signing in:** each person makes their own Google client once. The **Account** page shows the steps. `rclone`'s public client stops working during 2026, so it cannot be used instead.
- **Drive letter (optional):** needs the WinFsp driver. **Set up** on that page installs it. Copying works without it.
- Windows may warn about an unknown publisher, because the file is not code-signed: **More info**, then **Run anyway**.

---

## The app

- **Dashboard**: one lane per folder, from this laptop to Google Drive, with the files on the way, the speed, and past runs.
- **Folders**: choose, order and zip folders, and choose what to leave out by picking a folder or typing its name. Everything is checked with `rclone` before it is saved.
- **Drive letter**: show Google Drive as a disk (needs WinFsp), browse Drive, and bring a folder back.
- **Only on Drive**: files Drive has and the laptop does not. Restore them or move them to the Drive trash.
- **Logs**, **Account** and **Settings**.
- The laptop is kept awake while files are on their way (can be switched off).
- `Ctrl+K` finds any page or action. There is a night and a day look. Motion follows the Windows animation setting.

### Command-Line Flags
- `--uninstall` — Remove the installed app. Settings and files stay.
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
- **`rclone.exe`** in the root of the repository. Release builds pack it into `DriveSync.exe`; without it, the app downloads it at first start.
- **WinFsp** *(optional, runtime only)* for Drive letter mounting

### Build Command
```powershell
.\build-portable.ps1
```

This runs `cargo test`, compiles `target\release\DriveSync.exe`, and outputs:
```text
dist\DriveSync.exe
```

The setup is built by GitHub: pushing a tag such as `v2.2.0` wraps `dist\DriveSync.exe` in a setup, installs, starts, repairs, updates and removes it on a clean Windows, and publishes both files with the text in `RELEASE.md`. A change in `installer` alone renews the setup of the latest release.

---

## Repository Structure

```text
├── Cargo.toml           # Rust package manifest & dependencies
├── build.rs             # Multi-res .ico logo generator & Windows resource compiler
├── src/
│   ├── main.rs          # Entry point, CLI flags, mutex, startup orchestration
│   ├── config.rs        # Portable paths, config.json compatibility, exclude rules
│   ├── state.rs         # Shared state, checkpoints, history, summary, logs
│   ├── update.rs        # Looks for a newer version and starts its setup
│   ├── install.rs       # Installs, updates and removes the app
│   ├── win.rs           # Window frame colours, metered network, processes, registry, tasks
│   ├── logo.rs          # Custom geometric DriveSync vector & raster logo
│   ├── tray.rs          # Native Windows system tray icon & context menu
│   ├── theme.rs         # Night and Day colours, shared controls, motion, speed chart
│   ├── rclone.rs        # Sync loop, --rc live stats, JSON log tailer, pipeline, zip, retry
│   ├── review.rs        # Drive-only diff scan, safe restore, Drive trash
│   ├── library.rs       # Drive browser, folder/file download, WinFsp mount & VFS cache
│   ├── watcher.rs       # Notices edited files in the copied folders
│   ├── changes.rs       # Sends edited files on their own, and catches up at start
│   ├── ipc.rs           # Local 127.0.0.1:48219 single-instance IPC server
│   ├── fonts.rs         # Fonts that ship with Windows
│   ├── ui.rs            # Window, navigation, dialogs, Ctrl+K
│   ├── ui/              # One file per page
│   └── sync_tests.rs    # End-to-end sync tests with a real rclone.exe
├── RELEASE.md           # What is new, for the next release
├── installer/           # Setup and uninstaller (NSIS), and their test
├── build-portable.ps1   # Test & release packager outputting dist\DriveSync.exe
└── exclude.txt          # Default rclone exclusion patterns
```

---

## Speed

Google Drive takes each file over one connection, so **Files at once** in Settings is the number of connections. Two limits lie outside the app: the upload speed of the line, and Drive's own pace for creating files, which many tiny files run into long before the API quota. The **Large and small together** order keeps big files moving beside the tiny ones, so the line stays full.

---

## License

DriveSync is free to use, and is not open source. Copyright (c) 2026 DC27 (Dikshant Chitara), all rights reserved. It may not be copied, changed, republished or sold. See [`LICENSE`](LICENSE). Software by others inside the app keeps its own licenses, listed in [`THIRD-PARTY.txt`](THIRD-PARTY.txt).

---

## Security & Privacy Notes

- `config.json`, `client_secret_*.json`, and SSH keys (`dc`, `dc.pub`) are never embedded in the binary and remain excluded by [`.gitignore`](.gitignore).
