//! The exe is its own installer: named "DriveSync-Setup.exe", it installs itself when it is opened.
//! Everything is for the current user only, so no administrator is needed.
use crate::win::{create_shortcuts, delete_user_key, kill_pid, process_paths, set_autostart_for, shortcut_target, write_user_text};
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const EXE: &str = "DriveSync.exe";
const ENTRY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\DriveSync";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Whether this exe is the one that Windows lists as installed.
pub fn is_installed() -> bool {
    let place = crate::win::read_user_text(ENTRY, "InstallLocation");
    let own = std::env::current_exe().ok().and_then(|e| Some(e.parent()?.to_string_lossy().into_owned()));
    place.zip(own).is_some_and(|(p, o)| p.trim_end_matches('\\').eq_ignore_ascii_case(&o))
}

/// Whether the exe has the name of an installer. Browsers number a file that was downloaded twice.
pub fn is_setup() -> bool {
    std::env::current_exe().is_ok_and(|p| names_a_setup(&p))
}

fn names_a_setup(exe: &Path) -> bool {
    let stem = exe.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
    stem.split(" (").next().is_some_and(|n| n.ends_with("setup"))
}

/// The copy that is used already keeps its place, because its settings can be beside it.
fn place() -> PathBuf {
    let used = shortcut_target().filter(|p| p.is_file() && p.file_name().is_some_and(|n| n.eq_ignore_ascii_case(EXE)));
    used.unwrap_or_else(|| {
        let root = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default();
        root.join("Programs").join("DriveSync").join(EXE)
    })
}

/// Puts `new` in the place of `exe`, which may be running: Windows lets it be renamed, not replaced.
fn swap(new: &Path, exe: &Path) -> std::io::Result<()> {
    let (part, old) = (exe.with_extension("part"), exe.with_extension("old.exe"));
    fs::create_dir_all(exe.parent().unwrap_or(exe))?;
    fs::copy(new, &part)?;
    let _ = fs::remove_file(&old);
    if exe.exists() {
        fs::rename(exe, &old)?;
    }
    fs::rename(&part, exe).inspect_err(|_| {
        // The old one has to work again.
        let _ = fs::rename(&old, exe);
    })
}

/// Ends the app at `exe`. The rclone copies it started go on, and the next start finds them.
fn stop(exe: &Path) {
    for (pid, path) in process_paths("DriveSync.exe") {
        if path.to_string_lossy().eq_ignore_ascii_case(&exe.to_string_lossy()) {
            kill_pid(pid);
        }
    }
    std::thread::sleep(Duration::from_millis(500));
}

fn install(exe: &Path) -> Result<(), String> {
    let own = std::env::current_exe().map_err(|e| e.to_string())?;
    let was_on = crate::win::is_autostart_enabled();
    stop(exe);
    swap(&own, exe).map_err(|e| format!("Cannot write {}. {e}", exe.display()))?;
    let _ = fs::remove_file(exe.with_extension("old.exe"));
    create_shortcuts(exe)?;
    if was_on {
        set_autostart_for(true, exe);
    }
    let quoted = format!("\"{}\"", exe.display());
    for (name, text) in [
        ("DisplayName", "DriveSync".to_string()),
        ("DisplayVersion", VERSION.into()),
        ("Publisher", "Dikshant Chitara (DC27)".into()),
        ("DisplayIcon", quoted.clone()),
        ("InstallLocation", exe.parent().unwrap_or(exe).display().to_string()),
        ("UninstallString", format!("{quoted} --uninstall")),
    ] {
        write_user_text(ENTRY, name, &text);
    }
    Ok(())
}

fn ask(text: &str) -> bool {
    let answer = rfd::MessageDialog::new().set_title("DriveSync").set_description(text).set_buttons(rfd::MessageButtons::YesNo).show();
    answer == rfd::MessageDialogResult::Yes
}

fn tell(text: &str) {
    rfd::MessageDialog::new().set_title("DriveSync").set_description(text).show();
}

/// `--quiet` asks nothing.
pub fn set_up() {
    let exe = place();
    let quiet = std::env::args().any(|a| a == "--quiet");
    let what = if exe.exists() { "Update" } else { "Install" };
    let text = format!(
        "{what} DriveSync {VERSION}?\n\nIt goes to {}, with shortcuts in the start menu and on the desktop. \
         You can remove it under Installed apps at any time.",
        exe.parent().unwrap_or(&exe).display()
    );
    if !quiet && !ask(&text) {
        return;
    }
    let started = install(&exe).and_then(|()| Command::new(&exe).spawn().map_err(|e| format!("It is installed, but does not start. {e}")));
    if let Err(e) = started {
        if !quiet {
            tell(&format!("DriveSync could not be installed. {e}"));
        }
        std::process::exit(1);
    }
}

/// Takes the app away and leaves the settings, the sign-in and everything on Drive alone.
pub fn uninstall() {
    let Ok(exe) = std::env::current_exe() else { return };
    if !ask("Remove DriveSync from this PC?\n\nYour files, your settings and everything on Google Drive stay where they are.") {
        return;
    }
    let own = std::process::id();
    for (pid, path) in process_paths("DriveSync.exe") {
        if pid != own && path == exe {
            kill_pid(pid);
        }
    }
    if shortcut_target().is_some_and(|t| t.to_string_lossy().eq_ignore_ascii_case(&exe.to_string_lossy())) {
        crate::win::remove_shortcuts();
    }
    set_autostart_for(false, &exe);
    crate::win::set_scheduled_task(false);
    delete_user_key(ENTRY);
    // A program cannot delete itself while it runs. The folder only goes if nothing else is in it.
    let folder = exe.parent().unwrap_or(&exe).display().to_string();
    let later = format!("/D /C ping -n 4 127.0.0.1 >nul & del \"{0}\" & del \"{1}\" & rd \"{folder}\"", exe.display(), exe.with_extension("old.exe").display());
    let _ = Command::new("cmd").raw_arg(later).creation_flags(CREATE_NO_WINDOW).current_dir("C:\\").spawn();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn setup_names() {
        for (name, yes) in [("DriveSync-Setup.exe", true), ("DriveSync-Setup (1).exe", true), ("DriveSync.exe", false)] {
            assert_eq!(names_a_setup(Path::new(name)), yes, "{name}");
        }
    }

    #[test]
    fn a_new_exe_takes_the_place_of_the_old_one() {
        let dir = std::env::temp_dir().join(format!("drivesync-install-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (new, exe) = (dir.join("new.exe"), dir.join("in").join(EXE));
        for text in ["one", "two", "three"] {
            fs::write(&new, text).unwrap();
            swap(&new, &exe).unwrap();
            assert_eq!(fs::read_to_string(&exe).unwrap(), text);
        }
        assert_eq!(fs::read_to_string(exe.with_extension("old.exe")).unwrap(), "two");
        fs::remove_dir_all(&dir).unwrap();
    }
}
