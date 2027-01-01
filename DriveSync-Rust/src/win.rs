use crate::config::AppPaths;
use std::ffi::c_void;
use std::fs::{self, File};
use std::io::Write;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use windows_sys::Win32::Foundation::{
    CloseHandle, GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, MAX_PATH,
};
use windows_sys::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute,
};
use windows_sys::Win32::Networking::WinInet::InternetGetConnectedState;
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS};
use windows_sys::Win32::System::Registry::{
    RegCloseKey, RegDeleteTreeW, RegDeleteValueW, RegSetKeyValueW, RegGetValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW, HKEY,
    HKEY_CURRENT_USER, KEY_READ, KEY_WRITE, REG_SZ, RRF_RT_REG_SZ,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, TerminateProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE, PROCESS_VM_READ,
};
use windows_sys::Win32::UI::Shell::ShellExecuteW;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    SetForegroundWindow, 
    ShowWindow, SW_RESTORE, SW_SHOWNORMAL,
};

pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub struct SingleInstanceGuard {
    handle: HANDLE,
}

impl SingleInstanceGuard {
    pub fn acquire(name: &str) -> Option<Self> {
        #[link(name = "kernel32")]
        extern "system" {
            fn CreateMutexW(
                lp_mutex_attributes: *const c_void,
                b_initial_owner: i32,
                lp_name: *const u16,
            ) -> HANDLE;
        }
        let wide = to_wide(name);
        unsafe {
            let h = CreateMutexW(std::ptr::null(), 1, wide.as_ptr());
            if h.is_null() {
                return Some(Self {
                    handle: std::ptr::null_mut(),
                });
            }
            if GetLastError() == ERROR_ALREADY_EXISTS {
                CloseHandle(h);
                return None;
            }
            Some(Self { handle: h })
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if !self.handle.is_null() {
            unsafe {
                CloseHandle(self.handle);
            }
        }
    }
}

fn to_wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// Colours the title bar to match the app, so the window reads as one surface.
pub fn style_window_frame(hwnd: isize, dark: bool, caption: egui::Color32, text: egui::Color32) {
    if hwnd == 0 {
        return;
    }
    const DARK_MODE: u32 = 20;
    const CAPTION_COLOR: u32 = 35;
    const TEXT_COLOR: u32 = 36;
    let bgr = |c: egui::Color32| u32::from_le_bytes([c.r(), c.g(), c.b(), 0]);
    for (attribute, value) in [
        (DARK_MODE, dark as u32),
        (CAPTION_COLOR, bgr(caption)),
        (TEXT_COLOR, bgr(text)),
    ] {
        // Windows 10 has no caption colour and simply refuses it.
        unsafe {
            DwmSetWindowAttribute(
                hwnd as HWND,
                attribute,
                &value as *const u32 as *const c_void,
                std::mem::size_of::<u32>() as u32,
            );
        }
    }
}

pub fn is_network_online() -> bool {
    unsafe {
        let mut flags: u32 = 0;
        InternetGetConnectedState(&mut flags, 0) != 0
    }
}

/// Checks Windows INetworkCostManager via raw COM vtable without heavy COM crate overhead.
pub fn is_metered_connection() -> bool {
    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const CLSID_NLM: Guid = Guid {
        data1: 0xDCB0_0C01,
        data2: 0x570F,
        data3: 0x4A9B,
        data4: [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B],
    };
    const IID_COST_MGR: Guid = Guid {
        data1: 0xDCB0_000A,
        data2: 0x570F,
        data3: 0x4A9B,
        data4: [0x8D, 0x69, 0x19, 0x9F, 0xDB, 0xA5, 0x72, 0x3B],
    };

    #[link(name = "ole32")]
    extern "system" {
        fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        fn CoCreateInstance(
            rclsid: *const Guid,
            p_unk_outer: *mut c_void,
            dw_cls_context: u32,
            riid: *const Guid,
            ppv: *mut *mut c_void,
        ) -> i32;
    }

    unsafe {
        let _ = CoInitializeEx(std::ptr::null_mut(), 0x0); // COINIT_MULTITHREADED
        let mut ptr: *mut c_void = std::ptr::null_mut();
        let hr = CoCreateInstance(&CLSID_NLM, std::ptr::null_mut(), 1 | 4, &IID_COST_MGR, &mut ptr);
        if hr < 0 || ptr.is_null() {
            return false;
        }
        let vtable = *(ptr as *const *const *const c_void);
        type GetCostFn = unsafe extern "system" fn(*mut c_void, *mut u32, *const c_void) -> i32;
        type ReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
        let get_cost: GetCostFn = std::mem::transmute(*vtable.add(3));
        let release: ReleaseFn = std::mem::transmute(*vtable.add(2));

        let mut cost: u32 = 0;
        let hr2 = get_cost(ptr, &mut cost, std::ptr::null());
        release(ptr);
        if hr2 < 0 {
            return false;
        }
        const METERED_FLAGS: u32 = 2 | 4 | 0x10000 | 0x40000 | 0x80000;
        (cost & METERED_FLAGS) != 0
    }
}

pub fn current_ram_mb() -> f64 {
    unsafe {
        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
        if GetProcessMemoryInfo(GetCurrentProcess(), &mut pmc, pmc.cb) != 0 {
            pmc.WorkingSetSize as f64 / (1024.0 * 1024.0)
        } else {
            0.0
        }
    }
}

/// Hands memory this window is not using back to Windows, for when it goes to the tray.
pub fn free_ram_mb() -> u64 {
    use windows_sys::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    unsafe {
        let mut m: MEMORYSTATUSEX = std::mem::zeroed();
        m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
        if GlobalMemoryStatusEx(&mut m) == 0 { 4096 } else { m.ullAvailPhys / (1024 * 1024) }
    }
}

pub fn trim_memory() {
    unsafe {
        windows_sys::Win32::System::ProcessStatus::K32EmptyWorkingSet(GetCurrentProcess());
    }
}

/// Stops Windows going to sleep by itself. Holds until the same thread calls it again.
pub fn keep_awake(on: bool) {
    use windows_sys::Win32::System::Power::{SetThreadExecutionState, ES_CONTINUOUS, ES_SYSTEM_REQUIRED};
    unsafe {
        SetThreadExecutionState(if on { ES_CONTINUOUS | ES_SYSTEM_REQUIRED } else { ES_CONTINUOUS });
    }
}

pub fn rclone_processes_ram_and_pids() -> (f64, Vec<u32>) {
    let mut total_bytes: usize = 0;
    let mut pids = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == -1isize as HANDLE {
            return (0.0, pids);
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        if Process32FirstW(snap, &mut entry) != 0 {
            loop {
                let exe = from_wide(&entry.szExeFile);
                if exe.eq_ignore_ascii_case("rclone.exe") {
                    pids.push(entry.th32ProcessID);
                    let proc_h = OpenProcess(
                        PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_VM_READ,
                        0,
                        entry.th32ProcessID,
                    );
                    if !proc_h.is_null() {
                        let mut pmc: PROCESS_MEMORY_COUNTERS = std::mem::zeroed();
                        pmc.cb = std::mem::size_of::<PROCESS_MEMORY_COUNTERS>() as u32;
                        if GetProcessMemoryInfo(proc_h, &mut pmc, pmc.cb) != 0 {
                            total_bytes += pmc.WorkingSetSize;
                        }
                        CloseHandle(proc_h);
                    }
                }
                if Process32NextW(snap, &mut entry) == 0 {
                    break;
                }
            }
        }
        CloseHandle(snap);
    }
    (total_bytes as f64 / (1024.0 * 1024.0), pids)
}

pub fn is_pid_alive(pid: u32) -> bool {
    let (_, pids) = rclone_processes_ram_and_pids();
    pids.contains(&pid)
}

pub fn kill_pid(pid: u32) {
    unsafe {
        let h = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if !h.is_null() {
            let _ = TerminateProcess(h, 1);
            CloseHandle(h);
        }
    }
}

pub fn list_rclone_commands() -> Vec<(u32, String)> {
    let (_, pids) = rclone_processes_ram_and_pids();
    pids.into_iter()
        .filter_map(|pid| process_command_line(pid).map(|cmd| (pid, cmd)))
        .collect()
}

/// Reads another process's command line from Windows directly. This runs every few
/// seconds, so it must not start a PowerShell each time.
fn process_command_line(pid: u32) -> Option<String> {
    #[repr(C)]
    struct UnicodeString {
        len_bytes: u16,
        max_bytes: u16,
        text: *const u16,
    }
    #[link(name = "ntdll")]
    extern "system" {
        fn NtQueryInformationProcess(
            process: HANDLE,
            class: i32,
            out: *mut c_void,
            out_len: u32,
            needed: *mut u32,
        ) -> i32;
    }
    const PROCESS_COMMAND_LINE: i32 = 60;
    // u64 elements keep the buffer aligned for UnicodeString; 72 KB holds the longest command line.
    let mut buf = vec![0u64; 9 * 1024];
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if h.is_null() {
            return None;
        }
        let mut needed = 0u32;
        let status = NtQueryInformationProcess(
            h,
            PROCESS_COMMAND_LINE,
            buf.as_mut_ptr() as *mut c_void,
            (buf.len() * 8) as u32,
            &mut needed,
        );
        CloseHandle(h);
        if status < 0 {
            return None;
        }
        let s = &*(buf.as_ptr() as *const UnicodeString);
        if s.text.is_null() {
            return None;
        }
        Some(String::from_utf16_lossy(std::slice::from_raw_parts(
            s.text,
            s.len_bytes as usize / 2,
        )))
    }
}

/// False when the user turned off animation effects in Windows settings.
pub fn animations_enabled() -> bool {
    const SPI_GETCLIENTAREAANIMATION: u32 = 0x1042;
    let mut on: i32 = 1;
    unsafe {
        windows_sys::Win32::UI::WindowsAndMessaging::SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            &mut on as *mut i32 as *mut c_void,
            0,
        );
    }
    on != 0
}

pub fn show_and_focus_hwnd(hwnd_raw: isize) {
    if hwnd_raw == 0 {
        return;
    }
    let hwnd = hwnd_raw as HWND;
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNORMAL);
        let _ = ShowWindow(hwnd, SW_RESTORE);
        let _ = SetForegroundWindow(hwnd);
    }
}

pub fn open_shell(target: &str) {
    let owned = target.trim().to_string();
    if owned.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        #[link(name = "ole32")]
        extern "system" {
            fn CoInitializeEx(pv_reserved: *mut c_void, dw_co_init: u32) -> i32;
        }
        let op = to_wide("open");
        let t = to_wide(&owned);
        unsafe {
            let _ = CoInitializeEx(std::ptr::null_mut(), 0x2); // COINIT_APARTMENTTHREADED
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                t.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    });
}

pub fn is_autostart_enabled() -> bool {
    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let val_name = to_wide("DriveSync");
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_READ, &mut hkey) != 0 {
            return false;
        }
        let res = RegQueryValueExW(
            hkey,
            val_name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        );
        RegCloseKey(hkey);
        res == 0
    }
}

pub fn set_autostart(enabled: bool) {
    if let Ok(exe) = std::env::current_exe() {
        set_autostart_for(enabled, &exe);
    }
}

pub fn set_autostart_for(enabled: bool, exe: &Path) {
    let subkey = to_wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let val_name = to_wide("DriveSync");
    unsafe {
        let mut hkey: HKEY = std::ptr::null_mut();
        if RegOpenKeyExW(HKEY_CURRENT_USER, subkey.as_ptr(), 0, KEY_WRITE, &mut hkey) != 0 {
            return;
        }
        if enabled {
            let wide_val = to_wide(&format!("\"{}\" --minimized", exe.display()));
            let byte_len = (wide_val.len() * 2) as u32;
            let _ = RegSetValueExW(hkey, val_name.as_ptr(), 0, REG_SZ, wide_val.as_ptr() as *const u8, byte_len);
        } else {
            let _ = RegDeleteValueW(hkey, val_name.as_ptr());
        }
        RegCloseKey(hkey);
    }
}

const SHORTCUTS: &str = "$all = 'Desktop', 'Programs' | % { Join-Path ([Environment]::GetFolderPath($_)) 'DriveSync.lnk' }; \
     $ws = New-Object -ComObject WScript.Shell; ";

/// Runs a script on `$all`, the shortcuts on the desktop and in the start menu.
fn with_shortcuts(script: &str) -> Result<String, String> {
    let out = Command::new("powershell.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-Command", &format!("$ErrorActionPreference = 'Stop'; {SHORTCUTS}{script}")])
        .output()
        .map_err(|e| format!("Failed to run PowerShell: {e}"))?;
    let text = |b: &[u8]| String::from_utf8_lossy(b).trim().to_string();
    match (out.status.success(), text(&out.stderr)) {
        (true, _) => Ok(text(&out.stdout)),
        (false, e) if e.is_empty() => Err("Shortcut creation failed.".into()),
        (false, e) => Err(e),
    }
}

/// Returns the one on the desktop.
pub fn create_shortcuts(exe: &Path) -> Result<PathBuf, String> {
    let quoted = |p: &Path| p.to_string_lossy().replace('\'', "''");
    let (exe, dir) = (quoted(exe), quoted(exe.parent().unwrap_or(exe)));
    with_shortcuts(&format!(
        "foreach ($lnk in $all) {{ $sc = $ws.CreateShortcut($lnk); $sc.TargetPath = '{exe}'; \
         $sc.WorkingDirectory = '{dir}'; $sc.IconLocation = '{exe},0'; \
         $sc.Description = 'DriveSync - One-Way Google Drive Backup'; $sc.Save() }}; $all[0]"
    ))
    .map(PathBuf::from)
}

/// The exe that a shortcut on this PC opens.
pub fn shortcut_target() -> Option<PathBuf> {
    let found = with_shortcuts("$all | ? { Test-Path $_ } | select -First 1 | % { $ws.CreateShortcut($_).TargetPath }").ok()?;
    (!found.is_empty()).then(|| found.into())
}

pub fn remove_shortcuts() {
    let _ = with_shortcuts("$all | ? { Test-Path $_ } | Remove-Item");
}

/// Writes a text below the current user's part of the registry, and makes the key if needed.
pub fn write_user_text(key: &str, name: &str, text: &str) {
    let value = to_wide(text);
    unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, to_wide(key).as_ptr(), to_wide(name).as_ptr(), REG_SZ, value.as_ptr().cast(), (value.len() * 2) as u32);
    }
}

pub fn read_user_text(key: &str, name: &str) -> Option<String> {
    let mut text = [0u16; 1024];
    let mut size = std::mem::size_of_val(&text) as u32;
    let code = unsafe {
        RegGetValueW(HKEY_CURRENT_USER, to_wide(key).as_ptr(), to_wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), text.as_mut_ptr().cast(), &mut size)
    };
    (code == 0).then(|| from_wide(&text))
}

pub fn delete_user_key(key: &str) {
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, to_wide(key).as_ptr()) };
}

/// The running programs with this file name, and where each one is.
pub fn process_paths(name: &str) -> Vec<(u32, PathBuf)> {
    use windows_sys::Win32::System::Threading::QueryFullProcessImageNameW;
    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap == -1isize as HANDLE {
            return out;
        }
        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(snap, &mut entry);
        while more != 0 {
            if from_wide(&entry.szExeFile).eq_ignore_ascii_case(name) {
                let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, entry.th32ProcessID);
                if !h.is_null() {
                    let (mut path, mut len) = ([0u16; 1024], 1024u32);
                    if QueryFullProcessImageNameW(h, 0, path.as_mut_ptr(), &mut len) != 0 {
                        out.push((entry.th32ProcessID, from_wide(&path).into()));
                    }
                    CloseHandle(h);
                }
            }
            more = Process32NextW(snap, &mut entry);
        }
        CloseHandle(snap);
    }
    out
}

const TASK_NAME: &str = "DriveSync_Hourly";

pub fn is_scheduled_task_enabled() -> bool {
    Command::new("schtasks.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["/Query", "/TN", TASK_NAME])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

pub fn set_scheduled_task(enabled: bool) {
    let exe = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|_| "DriveSync.exe".into());
    if enabled {
        let tr = format!("\"{}\" --minimized --sync-now", exe);
        let _ = Command::new("schtasks.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/Create", "/TN", TASK_NAME, "/TR", &tr, "/SC", "HOURLY", "/F"])
            .output();
        let ps_cmd = format!(
            "Set-ScheduledTask -TaskName '{}' -Settings (New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -MultipleInstances IgnoreNew)",
            TASK_NAME
        );
        let _ = Command::new("powershell.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["-NoProfile", "-Command", &ps_cmd])
            .output();
    } else {
        let _ = Command::new("schtasks.exe")
            .creation_flags(CREATE_NO_WINDOW)
            .args(["/Delete", "/TN", TASK_NAME, "/F"])
            .output();
    }
}

pub fn winfsp_installed() -> bool {
    Path::new(r"C:\Program Files (x86)\WinFsp\bin\winfsp-x64.dll").exists()
        || Path::new(r"C:\Program Files\WinFsp\bin\winfsp-x64.dll").exists()
}

pub fn resolve_rclone_path(paths: &AppPaths) -> String {
    let beside_exe = paths.exe_dir.join("rclone.exe");
    if beside_exe.exists() {
        return beside_exe.to_string_lossy().into_owned();
    }
    let beside_base = paths.base_dir.join("rclone.exe");
    if beside_base.exists() {
        return beside_base.to_string_lossy().into_owned();
    }
    if let Some(own) = unpack_rclone(&paths.base_dir) {
        return own;
    }
    if let Some(local_app) = std::env::var_os("LOCALAPPDATA") {
        let winget = PathBuf::from(local_app)
            .join("Microsoft")
            .join("WinGet")
            .join("Packages");
        if let Some(found) = find_file_recursive(&winget, "rclone.exe", 3) {
            return found.to_string_lossy().into_owned();
        }
    }
    if let Ok(out) = Command::new("where.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .arg("rclone.exe")
        .output()
    {
        if out.status.success() {
            if let Some(line) = String::from_utf8_lossy(&out.stdout).lines().next() {
                let p = line.trim();
                if !p.is_empty() && Path::new(p).exists() {
                    return p.to_string();
                }
            }
        }
    }
    if let Some(dl) = try_download_rclone(&paths.base_dir) {
        return dl;
    }
    let _ = MAX_PATH;
    "rclone.exe".into()
}

/// Takes out the rclone.exe that release builds carry. It gets its real name only once
/// it is whole, so a cut-off first start does not leave half a program behind.
fn unpack_rclone(base_dir: &Path) -> Option<String> {
    const PACKED: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/rclone.exe.gz"));
    if PACKED.is_empty() {
        return None;
    }
    let (part, dest) = (base_dir.join("rclone.unpacking"), base_dir.join("rclone.exe"));
    let mut out = File::create(&part).ok()?;
    let whole = std::io::copy(&mut flate2::read::GzDecoder::new(PACKED), &mut out).is_ok() && out.sync_all().is_ok();
    drop(out);
    if !whole || fs::rename(&part, &dest).is_err() {
        let _ = fs::remove_file(&part);
        return None;
    }
    Some(dest.to_string_lossy().into_owned())
}

/// Installs WinFsp, the driver a Drive letter needs. Windows asks for permission.
pub fn install_winfsp() -> bool {
    Command::new("winget.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args(["install", "--id", "WinFsp.WinFsp", "--exact", "--silent"])
        .args(["--accept-package-agreements", "--accept-source-agreements"])
        .status()
        .is_ok_and(|s| s.success())
        && winfsp_installed()
}

fn find_file_recursive(dir: &Path, target: &str, depth: usize) -> Option<PathBuf> {
    if depth == 0 || !dir.is_dir() {
        return None;
    }
    let entries = fs::read_dir(dir).ok()?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_file()
            && path
                .file_name()
                .and_then(|n| n.to_str())
                .map(|n| n.eq_ignore_ascii_case(target))
                .unwrap_or(false)
        {
            return Some(path);
        }
        if path.is_dir() {
            if let Some(hit) = find_file_recursive(&path, target, depth - 1) {
                return Some(hit);
            }
        }
    }
    None
}

fn try_download_rclone(base_dir: &Path) -> Option<String> {
    let dest = base_dir.join("rclone.exe");
    if dest.exists() {
        return Some(dest.to_string_lossy().into_owned());
    }
    let tmp_zip = std::env::temp_dir().join("drivesync-rclone.zip");
    let status = Command::new("curl.exe")
        .creation_flags(CREATE_NO_WINDOW)
        .args([
            "-fsSL",
            "https://downloads.rclone.org/rclone-current-windows-amd64.zip",
            "-o",
        ])
        .arg(&tmp_zip)
        .status()
        .ok()?;
    if !status.success() {
        return None;
    }
    let bytes = fs::read(&tmp_zip).ok()?;
    let _ = fs::remove_file(&tmp_zip);
    let cursor = std::io::Cursor::new(bytes);
    let mut archive = zip::ZipArchive::new(cursor).ok()?;
    for i in 0..archive.len() {
        let mut file = archive.by_index(i).ok()?;
        if file.name().to_ascii_lowercase().ends_with("rclone.exe") {
            let mut out = File::create(&dest).ok()?;
            std::io::copy(&mut file, &mut out).ok()?;
            out.flush().ok()?;
            return Some(dest.to_string_lossy().into_owned());
        }
    }
    None
}
