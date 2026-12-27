use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct AppPaths {
    pub exe_dir: PathBuf,
    pub base_dir: PathBuf,
    pub logs_dir: PathBuf,
    pub config_path: PathBuf,
    pub exclude_path: PathBuf,
    pub summary_path: PathBuf,
    pub session_log_path: PathBuf,
    pub checkpoint_path: PathBuf,
    pub history_path: PathBuf,
    pub app_logs_path: PathBuf,
    pub staging_dir: PathBuf,
    pub vfs_cache_dir: PathBuf,
}

impl AppPaths {
    pub fn resolve() -> Self {
        let exe_path = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("."));
        let exe_dir = exe_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from("."));

        // Preserve exact portable detection from original DriveSync
        let portable = exe_dir.join("config.json").exists()
            || exe_dir.join("portable.txt").exists()
            || exe_dir.join("ui").is_dir();

        let local_app_data = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .unwrap_or_else(|| exe_dir.clone());

        let mut root = if portable {
            exe_dir.clone()
        } else {
            local_app_data.join("DriveSync")
        };

        if fs::create_dir_all(&root).is_err() {
            root = exe_dir.clone();
        }
        let logs_dir = root.join("logs");
        let _ = fs::create_dir_all(&logs_dir);

        Self {
            exe_dir,
            config_path: root.join("config.json"),
            exclude_path: root.join("exclude.txt"),
            summary_path: logs_dir.join("last_summary.json"),
            session_log_path: logs_dir.join("sync_session.jsonl"),
            checkpoint_path: logs_dir.join("checkpoint.json"),
            history_path: logs_dir.join("history.json"),
            app_logs_path: logs_dir.join("app_logs.json"),
            staging_dir: root.join("staging"),
            vfs_cache_dir: root.join("vfs-cache"),
            logs_dir,
            base_dir: root,
        }
    }
}

fn default_remote() -> String {
    "gdrive".into()
}
fn default_mode() -> String {
    "copy".into()
}
fn default_transfers() -> i32 {
    16
}
fn default_checkers() -> i32 {
    32
}
fn default_chunk_mb() -> i32 {
    128
}
fn default_pacer_ms() -> i32 {
    10
}
fn default_theme() -> String {
    "glass-dark".into()
}
fn default_true() -> bool {
    true
}
fn default_order_by() -> String {
    "size,descending".into()
}
fn default_compare_mode() -> String {
    "modtime".into()
}
fn default_quiet_start() -> i32 {
    22
}
fn default_quiet_end() -> i32 {
    7
}
fn default_quiet_bw() -> i32 {
    1
}
fn default_mount_letter() -> String {
    "G".into()
}
fn default_glass_opacity() -> f32 {
    0.72
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FolderMapping {
    pub enabled: bool,
    pub local_path: String,
    pub remote_path: String,
    pub archive_upload: bool,
}

impl Default for FolderMapping {
    fn default() -> Self {
        Self {
            enabled: true,
            local_path: String::new(),
            remote_path: String::new(),
            archive_upload: false,
        }
    }
}

impl FolderMapping {
    pub fn key(&self) -> String {
        let l = self.local_path.trim().trim_end_matches(['\\', '/']);
        let r = self.remote_path.trim().trim_matches('/');
        format!("{l}|{r}")
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    #[serde(default = "default_remote")]
    pub remote: String,
    #[serde(default = "default_mode")]
    pub mode: String,
    #[serde(default = "default_transfers")]
    pub transfers: i32,
    #[serde(default = "default_checkers")]
    pub checkers: i32,
    #[serde(default = "default_chunk_mb")]
    pub chunk_size_mb: i32,
    #[serde(default = "default_pacer_ms")]
    pub pacer_min_sleep_ms: i32,
    pub tps_limit: i32,
    pub client_id: String,
    pub client_secret: String,
    #[serde(default = "default_true")]
    pub use_custom_client: bool,
    pub root_folder_id: String,
    #[serde(default = "default_theme")]
    pub theme: String,
    #[serde(default = "default_glass_opacity")]
    pub glass_opacity: f32,
    #[serde(default = "default_true")]
    pub resume_on_launch: bool,
    pub min_age_minutes: i32,
    #[serde(default = "default_order_by")]
    pub order_by: String,
    #[serde(default = "default_compare_mode")]
    pub compare_mode: String,
    pub bwlimit_mb: i32,
    pub quiet_hours: bool,
    #[serde(default = "default_quiet_start")]
    pub quiet_start_hour: i32,
    #[serde(default = "default_quiet_end")]
    pub quiet_end_hour: i32,
    #[serde(default = "default_quiet_bw")]
    pub quiet_bwlimit_mb: i32,
    pub pause_on_metered: bool,
    #[serde(default = "default_true")]
    pub verbose_skips: bool,
    pub watch_folders: bool,
    pub pipeline_folders: bool,
    #[serde(default = "default_true")]
    pub notify_on_complete: bool,
    pub mount_on_launch: bool,
    #[serde(default = "default_mount_letter")]
    pub mount_letter: String,
    pub mount_remote: String,
    pub backup_remote_path: String,
    pub backup_local_path: String,
    pub folders: Vec<FolderMapping>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            remote: default_remote(),
            mode: default_mode(),
            transfers: default_transfers(),
            checkers: default_checkers(),
            chunk_size_mb: default_chunk_mb(),
            pacer_min_sleep_ms: default_pacer_ms(),
            tps_limit: 0,
            client_id: String::new(),
            client_secret: String::new(),
            use_custom_client: true,
            root_folder_id: String::new(),
            theme: default_theme(),
            glass_opacity: default_glass_opacity(),
            resume_on_launch: true,
            min_age_minutes: 0,
            order_by: default_order_by(),
            compare_mode: default_compare_mode(),
            bwlimit_mb: 0,
            quiet_hours: false,
            quiet_start_hour: 22,
            quiet_end_hour: 7,
            quiet_bwlimit_mb: 1,
            pause_on_metered: false,
            verbose_skips: true,
            watch_folders: false,
            pipeline_folders: false,
            notify_on_complete: true,
            mount_on_launch: false,
            mount_letter: "G".into(),
            mount_remote: String::new(),
            backup_remote_path: String::new(),
            backup_local_path: String::new(),
            folders: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn load(path: &Path) -> Self {
        if let Ok(raw) = fs::read_to_string(path) {
            let trimmed = raw.trim_start_matches('\u{feff}');
            match serde_json::from_str::<AppConfig>(trimmed) {
                Ok(mut cfg) => {
                    cfg.sanitize();
                    return cfg;
                }
                // Never let the defaults below replace a folder list we could not read.
                Err(_) => {
                    let _ = fs::rename(path, path.with_extension("json.unreadable"));
                }
            }
        }
        let mut cfg = Self::default();
        cfg.sanitize();
        let _ = cfg.save(path);
        cfg
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)
            .map_err(|e| std::io::Error::new(std::io::ErrorKind::Other, e))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, json.as_bytes())?;
        if let Err(err) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            fs::write(path, json.as_bytes()).map_err(|_| err)?;
        }
        Ok(())
    }

    pub fn sanitize(&mut self) {
        if self.remote.trim().is_empty() {
            self.remote = "gdrive".into();
        }
        self.use_custom_client = true;
        self.mode = "copy".into();
        self.transfers = self.transfers.clamp(1, 64);
        self.checkers = self.checkers.clamp(1, 64);
        self.chunk_size_mb = effective_chunk_mb(self.transfers, self.chunk_size_mb);
        self.pacer_min_sleep_ms = self.pacer_min_sleep_ms.clamp(1, 1000);
        self.tps_limit = self.tps_limit.clamp(0, 100);
        self.min_age_minutes = self.min_age_minutes.clamp(0, 1440);
        self.bwlimit_mb = self.bwlimit_mb.clamp(0, 1024);
        self.quiet_bwlimit_mb = self.quiet_bwlimit_mb.clamp(0, 1024);
        self.quiet_start_hour = self.quiet_start_hour.clamp(0, 23);
        self.quiet_end_hour = self.quiet_end_hour.clamp(0, 23);
        self.order_by = normalize_order_by(&self.order_by);
        self.compare_mode = normalize_compare(&self.compare_mode);
        self.verbose_skips = true;
        self.glass_opacity = self.glass_opacity.clamp(0.55, 0.98);
        if self.theme.trim().is_empty() {
            self.theme = "glass-dark".into();
        }
        let letter = self.mount_letter.trim().trim_end_matches(':').to_uppercase();
        if letter.len() == 1 && matches!(letter.as_bytes()[0], b'D'..=b'Z') {
            self.mount_letter = letter;
        } else {
            self.mount_letter = "G".into();
        }
    }

    /// Value for `--bwlimit`. Quiet hours become a timetable, so rclone switches
    /// speed by itself when a long copy crosses the start or end hour.
    pub fn bwlimit_arg(&self) -> String {
        let rate = |mb: i32| if mb <= 0 { "off".to_string() } else { format!("{mb}M") };
        let day = self.bwlimit_mb.max(0);
        let quiet = match self.quiet_bwlimit_mb.max(0) {
            0 => day,
            q if day == 0 => q,
            q => q.min(day),
        };
        if !self.quiet_hours {
            rate(day)
        } else if self.quiet_start_hour == self.quiet_end_hour {
            rate(quiet)
        } else {
            format!(
                "{:02}:00,{} {:02}:00,{}",
                self.quiet_start_hour,
                rate(quiet),
                self.quiet_end_hour,
                rate(day)
            )
        }
    }
}

pub fn buffer_mb_for(transfers: i32) -> i32 {
    if transfers > 16 {
        8
    } else {
        16
    }
}

/// Each in-flight Drive upload buffers one chunk. Keep transfers * chunk <= 2048 MiB.
pub fn effective_chunk_mb(transfers: i32, requested_mb: i32) -> i32 {
    let req = requested_mb.clamp(32, 256);
    let mut chunk = 32;
    while chunk * 2 <= req {
        chunk *= 2;
    }
    let t = transfers.max(1) as i64;
    while t * (chunk as i64) > 2048 && chunk > 32 {
        chunk /= 2;
    }
    chunk
}

pub fn normalize_order_by(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "none" => "none".into(),
        "mixed" | "size,mixed" => "mixed".into(),
        "size,ascending" | "ascending" => "size,ascending".into(),
        _ => "size,descending".into(),
    }
}

pub fn order_by_arg(value: &str) -> &'static str {
    match normalize_order_by(value).as_str() {
        "none" => "",
        "mixed" => "--order-by size,mixed",
        "size,ascending" => "--order-by size,ascending",
        _ => "--order-by size,descending",
    }
}

pub fn normalize_compare(value: &str) -> String {
    match value.trim().to_ascii_lowercase().as_str() {
        "size" | "size-only" | "sizeonly" => "size".into(),
        "checksum" | "md5" | "hash" | "size+checksum" | "size+md5" => "checksum".into(),
        _ => "modtime".into(),
    }
}

pub fn compare_label(mode: &str) -> &'static str {
    match normalize_compare(mode).as_str() {
        "checksum" => "size+md5",
        "size" => "size-only",
        _ => "size+modtime",
    }
}

pub fn compare_arg(mode: &str) -> &'static str {
    match normalize_compare(mode).as_str() {
        "checksum" => "--checksum",
        "size" => "--size-only",
        _ => "",
    }
}

pub fn sanitize_remote_name(name: &str) -> String {
    let cleaned: String = name
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    if cleaned.is_empty() {
        "gdrive".into()
    } else {
        cleaned
    }
}

pub fn format_bytes_short(b: f64) -> String {
    if b <= 0.0 || !b.is_finite() {
        return "0 B".into();
    }
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut idx = (b.ln() / 1024_f64.ln()).floor() as isize;
    idx = idx.clamp(0, (UNITS.len() - 1) as isize);
    let val = b / 1024_f64.powi(idx as i32);
    if idx == 0 {
        format!("{:.0} {}", val, UNITS[idx as usize])
    } else {
        format!("{:.1} {}", val, UNITS[idx as usize])
    }
}

pub fn format_eta(sec_opt: Option<f64>) -> String {
    match sec_opt {
        Some(sec) if sec.is_finite() && sec >= 0.0 => {
            if sec < 60.0 {
                format!("{:.0}s", sec.round())
            } else {
                let whole = sec.round() as u64;
                let (m, s) = (whole / 60, whole % 60);
                if m < 60 {
                    format!("{m}m {s}s")
                } else {
                    let h = m / 60;
                    format!("{h}h {}m", m % 60)
                }
            }
        }
        _ => "Calculating".into(),
    }
}

// --- Exclusions ---

pub fn canonical_exclude_rule(line: &str) -> String {
    let t = line.trim().trim_start_matches('\u{feff}');
    if t.is_empty() || t.starts_with('#') {
        return t.to_string();
    }
    // rclone reads a backslash as an escape and refuses to start on `\\V`. Windows
    // paths are what people paste, so treat backslashes as separators unless every
    // one of them escapes a bracket (the only escapes a Windows file name can need).
    let escapes_only = t
        .match_indices('\\')
        .all(|(i, _)| matches!(t.as_bytes().get(i + 1), Some(b'[' | b']' | b'{' | b'}')));
    let slashed = t.replace('\\', "/");
    let t = if escapes_only { t } else { slashed.as_str() };
    if t.eq_ignore_ascii_case("**/.venv/**") {
        return "**/.venv*/**".into();
    }
    if t.starts_with("**/") {
        return t.to_string();
    }
    let body = t.strip_suffix("/**").unwrap_or(t);
    match body.to_ascii_lowercase().as_str() {
        "node_modules" => "**/node_modules/**".into(),
        ".venv" => "**/.venv*/**".into(),
        "venv" => "**/venv/**".into(),
        ".git" => "**/.git/**".into(),
        ".next" => "**/.next/**".into(),
        "__pycache__" => "**/__pycache__/**".into(),
        ".tmp.driveupload" => "**/.tmp.driveupload/**".into(),
        _ => t.to_string(),
    }
}

pub fn normalize_exclude_text(text: &str) -> String {
    let fresh = text.trim().is_empty();
    let mut seen = HashSet::new();
    let mut lines = Vec::new();
    if !fresh {
        for raw in text.replace("\r\n", "\n").replace('\r', "\n").split('\n') {
            let line = canonical_exclude_rule(raw);
            if line.is_empty() {
                continue;
            }
            if seen.insert(line.to_ascii_lowercase()) {
                lines.push(line);
            }
        }
    } else {
        let defaults = [
            "**/node_modules/**",
            "**/.venv*/**",
            "**/venv/**",
            "**/.git/**",
            "**/.next/**",
            "**/__pycache__/**",
            "**/.tmp.driveupload/**",
            "Thumbs.db",
            "desktop.ini",
        ];
        for d in defaults {
            if seen.insert(d.to_ascii_lowercase()) {
                lines.push(d.to_string());
            }
        }
    }
    format!("{}\r\n", lines.join("\r\n"))
}

pub fn ensure_exclude_file(path: &Path) {
    let current = fs::read_to_string(path).unwrap_or_default();
    let next = normalize_exclude_text(&current);
    let has_bom = fs::read(path)
        .map(|b| b.starts_with(&[0xEF, 0xBB, 0xBF]))
        .unwrap_or(false);
    if !path.exists() || has_bom || next.replace("\r\n", "\n") != current.replace("\r\n", "\n") {
        let _ = fs::write(path, next.as_bytes());
    }
}

pub fn load_exclude_patterns(path: &Path) -> Vec<String> {
    let Ok(text) = fs::read_to_string(path) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| l.trim().trim_start_matches('\u{feff}').to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

pub fn is_excluded_rel(rel: &str, patterns: &[String]) -> bool {
    if patterns.is_empty() {
        return false;
    }
    let path = rel.replace('\\', "/");
    let path = path.trim().trim_matches('/');
    if path.is_empty() {
        return false;
    }
    let segs: Vec<&str> = path.split('/').collect();
    let file = *segs.last().unwrap_or(&"");

    for raw in patterns {
        let mut pat = raw.trim().trim_start_matches('\u{feff}');
        if pat.is_empty() || pat.starts_with('#') {
            continue;
        }
        if let Some(stripped) = pat.strip_prefix("**/") {
            pat = stripped;
        }
        if let Some(dir_raw) = pat.strip_suffix("/**") {
            let dir = dir_raw.trim_matches('/');
            if dir.is_empty() {
                continue;
            }
            if !dir.contains('/') {
                let wild = dir.ends_with('*');
                let prefix = dir.trim_end_matches('*');
                for seg in &segs {
                    if wild {
                        if seg.to_ascii_lowercase().starts_with(&prefix.to_ascii_lowercase()) {
                            return true;
                        }
                    } else if seg.eq_ignore_ascii_case(dir) {
                        return true;
                    }
                }
            } else if path.eq_ignore_ascii_case(dir)
                || path
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}/", dir.to_ascii_lowercase()))
            {
                return true;
            }
        } else if pat.starts_with('*') && !pat.contains('/') {
            let suf = &pat[1..];
            if file.to_ascii_lowercase().ends_with(&suf.to_ascii_lowercase()) {
                return true;
            }
        } else if !pat.contains('*') && !pat.contains('/') && file.eq_ignore_ascii_case(pat) {
            return true;
        }
    }
    false
}

/// Parses a Google Cloud OAuth credentials JSON file (`installed`, `web`, or flat object)
/// into `(client_id, client_secret, optional_warning)`.
pub fn parse_google_oauth_json(raw: &str) -> Result<(String, String, Option<String>), String> {
    let trimmed = raw.trim_start_matches('\u{feff}').trim();
    if trimmed.is_empty() {
        return Err("The selected JSON file is empty.".into());
    }
    let val: serde_json::Value =
        serde_json::from_str(trimmed).map_err(|e| format!("Invalid JSON file: {e}"))?;

    let (obj, warning) = if let Some(inst) = val.get("installed").and_then(|v| v.as_object()) {
        (inst, None)
    } else if let Some(web) = val.get("web").and_then(|v| v.as_object()) {
        (
            web,
            Some("This JSON is a Web OAuth client. If Google blocks localhost redirect, create a Desktop app OAuth client JSON.".to_string()),
        )
    } else if let Some(root) = val.as_object() {
        (root, None)
    } else {
        return Err("JSON does not contain an OAuth credentials object.".into());
    };

    let get_str = |keys: &[&str]| -> String {
        for k in keys {
            if let Some(s) = obj.get(*k).and_then(|v| v.as_str()) {
                let t = s.trim();
                if !t.is_empty() {
                    return t.to_string();
                }
            }
        }
        String::new()
    };

    let client_id = get_str(&["client_id", "clientId"]);
    let client_secret = get_str(&["client_secret", "clientSecret"]);
    if client_id.is_empty() {
        return Err("Could not find 'client_id' inside the JSON file.".into());
    }
    Ok((client_id, client_secret, warning))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_google_oauth_json() {
        let desktop = r#"{"installed":{"client_id":"123-abc.apps.googleusercontent.com","client_secret":"GOCSPX-xyz","redirect_uris":["http://localhost"]}}"#;
        let (cid, csec, warn) = parse_google_oauth_json(desktop).unwrap();
        assert_eq!(cid, "123-abc.apps.googleusercontent.com");
        assert_eq!(csec, "GOCSPX-xyz");
        assert!(warn.is_none());

        let web = r#"{"web":{"client_id":"456-def.apps.googleusercontent.com","client_secret":"GOCSPX-web"}}"#;
        let (cid2, csec2, warn2) = parse_google_oauth_json(web).unwrap();
        assert_eq!(cid2, "456-def.apps.googleusercontent.com");
        assert_eq!(csec2, "GOCSPX-web");
        assert!(warn2.is_some());

        let flat = "\u{feff}{\"clientId\":\"789-ghi\",\"clientSecret\":\"sec-789\"}";
        let (cid3, csec3, _) = parse_google_oauth_json(flat).unwrap();
        assert_eq!(cid3, "789-ghi");
        assert_eq!(csec3, "sec-789");

        assert!(parse_google_oauth_json(r#"{"installed":{}}"#).is_err());
    }

    #[test]
    fn test_effective_chunk_clamping() {
        assert_eq!(effective_chunk_mb(8, 256), 256);
        assert_eq!(effective_chunk_mb(16, 128), 128);
        assert_eq!(effective_chunk_mb(24, 128), 64);
        assert_eq!(effective_chunk_mb(48, 128), 32);
        assert_eq!(effective_chunk_mb(64, 256), 32);
    }

    #[test]
    fn windows_paths_in_exclude_rules_become_rclone_paths() {
        assert_eq!(
            canonical_exclude_rule(r"\Video-Automation\storage\**"),
            "/Video-Automation/storage/**"
        );
        assert_eq!(canonical_exclude_rule(r"node_modules\**"), "**/node_modules/**");
        assert_eq!(canonical_exclude_rule(r"notes \[old\].txt"), r"notes \[old\].txt");
        // The user's file held both spellings: one line is left.
        let text = normalize_exclude_text("\\Video-Automation\\storage\\**\n/Video-Automation/storage/**");
        assert_eq!(text, "/Video-Automation/storage/**\r\n");
    }

    #[test]
    fn quiet_hours_become_a_timetable() {
        let mut c = AppConfig { bwlimit_mb: 0, quiet_bwlimit_mb: 2, ..Default::default() };
        assert_eq!(c.bwlimit_arg(), "off");
        c.quiet_hours = true;
        assert_eq!(c.bwlimit_arg(), "22:00,2M 07:00,off");
        c.bwlimit_mb = 1;
        assert_eq!(c.bwlimit_arg(), "22:00,1M 07:00,1M");
    }

    #[test]
    fn an_unreadable_config_is_kept_aside() {
        let dir = std::env::temp_dir().join(format!("drivesync-cfg-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("config.json");
        fs::write(&path, "{ \"folders\": [").unwrap();
        assert!(AppConfig::load(&path).folders.is_empty());
        assert_eq!(fs::read_to_string(dir.join("config.json.unreadable")).unwrap(), "{ \"folders\": [");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn test_exclude_matching() {
        let pats = vec![
            "**/node_modules/**".to_string(),
            "**/.venv*/**".to_string(),
            "*.tmp".to_string(),
            "Thumbs.db".to_string(),
        ];
        assert!(is_excluded_rel("frontend/node_modules/pkg/index.js", &pats));
        assert!(is_excluded_rel(".venv312/Lib/site.py", &pats));
        assert!(is_excluded_rel("docs/draft.tmp", &pats));
        assert!(is_excluded_rel("Thumbs.db", &pats));
        assert!(!is_excluded_rel("src/main.rs", &pats));
    }

    #[test]
    fn test_config_roundtrip_compat() {
        let legacy = r#"{"remote":"gdrive2","transfers":48,"chunkSizeMb":32,"theme":"light","folders":[{"enabled":true,"localPath":"D:\\Docs","remotePath":"LaptopSync/Docs","archiveUpload":false}]}"#;
        let mut cfg: AppConfig = serde_json::from_str(legacy).unwrap();
        cfg.sanitize();
        assert_eq!(cfg.remote, "gdrive2");
        assert_eq!(cfg.transfers, 48);
        assert_eq!(cfg.chunk_size_mb, 32);
        assert_eq!(cfg.theme, "light");
        assert_eq!(cfg.folders.len(), 1);
        assert!((cfg.glass_opacity - 0.72).abs() < 0.001);
    }
}
