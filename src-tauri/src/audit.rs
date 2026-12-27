//! Optional activity log: what was run and changed, one JSON object per line.
//!
//! It never leaves this Mac, and nothing is written until the user turns it on.
//! Entries hold names only: no parameter values, commands, arguments or output,
//! because those can contain secrets. `skills/script-dock/scripts/sm.rb` writes
//! to the same files; keep the paths and fields in step.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

#[derive(Serialize, Deserialize, Default)]
struct Settings {
    /// Missing until the user has answered the question at first launch.
    audit_log: Option<bool>,
    #[serde(flatten)]
    other: BTreeMap<String, Value>,
}

#[derive(Serialize)]
pub struct AuditStatus {
    /// None = not asked yet.
    enabled: Option<bool>,
    dir: String,
    has_logs: bool,
    /// Why the last entry could not be written, if it couldn't.
    error: Option<String>,
}

/// At most this many entries are shown; older ones stay in the files.
const MAX_ENTRIES: usize = 500;

#[derive(Serialize)]
pub struct AuditEntries {
    /// Newest first.
    entries: Vec<Value>,
    /// There are older matching entries that were left out.
    more: bool,
}

static LAST_ERROR: Mutex<Option<String>> = Mutex::new(None);

fn log_dir(home: &Path) -> PathBuf {
    home.join("Library/Logs/ScriptDock")
}

/// Kept apart from the logs, so the choice survives if those are cleaned up.
fn settings_path(home: &Path) -> PathBuf {
    home.join("Library/Application Support/ScriptDock/settings.json")
}

fn settings(home: &Path) -> Settings {
    fs::read(settings_path(home)).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn log_files(home: &Path) -> io::Result<Vec<PathBuf>> {
    let entries = match fs::read_dir(log_dir(home)) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        entries => entries?,
    };
    Ok(entries
        .flatten()
        .filter(|e| {
            let name = e.file_name();
            let name = name.to_string_lossy();
            name.starts_with("audit-") && name.ends_with(".jsonl")
        })
        .map(|e| e.path())
        .collect())
}

/// Local time with its UTC offset, like 2026-12-27T18:09:00+08:00.
fn now() -> String {
    // SAFETY: both calls only write to the values passed in.
    let tm = unsafe {
        let t = libc::time(std::ptr::null_mut());
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&t, &mut tm);
        tm
    };
    let offset = tm.tm_gmtoff / 60;
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}{}{:02}:{:02}",
        tm.tm_year + 1900,
        tm.tm_mon + 1,
        tm.tm_mday,
        tm.tm_hour,
        tm.tm_min,
        tm.tm_sec,
        if offset < 0 { '-' } else { '+' },
        offset.abs() / 60,
        offset.abs() % 60
    )
}

fn append(home: &Path, action: &str, details: Value) -> io::Result<()> {
    let time = now();
    let dir = log_dir(home);
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let mut entry = json!({ "time": time, "source": "app", "action": action });
    if let (Value::Object(entry), Value::Object(details)) = (&mut entry, details) {
        entry.extend(details.into_iter().filter(|(_, v)| !v.is_null()));
    }
    let mut file = fs::OpenOptions::new()
        .create(true)
        .append(true)
        .mode(0o600)
        .open(dir.join(format!("audit-{}.jsonl", &time[..7])))?;
    // One write per line, so entries of the app and the skill don't mix.
    file.write_all(format!("{entry}\n").as_bytes())
}

/// Add an entry if the log is on. A failure never blocks the action itself; it
/// is shown in the activity log dialog. Null details are left out.
pub fn record(action: &str, details: Value) {
    let home = crate::home();
    if settings(&home).audit_log == Some(true) {
        let error = append(&home, action, details).err().map(|e| e.to_string());
        *LAST_ERROR.lock().unwrap() = error;
    }
}

fn status(home: &Path) -> AuditStatus {
    AuditStatus {
        enabled: settings(home).audit_log,
        dir: log_dir(home).to_string_lossy().into_owned(),
        has_logs: log_files(home).is_ok_and(|f| !f.is_empty()),
        error: LAST_ERROR.lock().unwrap().clone(),
    }
}

fn set_enabled(home: &Path, enabled: bool) -> io::Result<()> {
    let path = settings_path(home);
    let mut new = settings(home);
    new.audit_log = Some(enabled);
    fs::create_dir_all(path.parent().unwrap())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(&new)?)?;
    fs::rename(&tmp, &path)
}

fn clear(home: &Path) -> io::Result<()> {
    log_files(home)?.iter().try_for_each(fs::remove_file)
}

/// The newest entries, only those of one source ("app" or "agent") if given.
/// Lines that aren't valid entries, such as a half-written one, are skipped.
fn entries(home: &Path, source: Option<&str>, max: usize) -> io::Result<AuditEntries> {
    let mut files = log_files(home)?;
    files.sort(); // the month is in the name
    let mut entries = Vec::new();
    for file in files.iter().rev() {
        let bytes = fs::read(file)?;
        for line in String::from_utf8_lossy(&bytes).lines().rev() {
            let Ok(entry) = serde_json::from_str::<Value>(line) else { continue };
            if !entry.is_object() || source.is_some_and(|s| entry["source"] != s) {
                continue;
            }
            if entries.len() == max {
                return Ok(AuditEntries { entries, more: true });
            }
            entries.push(entry);
        }
    }
    Ok(AuditEntries { entries, more: false })
}

#[tauri::command(async)]
pub fn audit_entries(source: Option<String>) -> Result<AuditEntries, String> {
    entries(&crate::home(), source.as_deref(), MAX_ENTRIES).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn audit_status() -> AuditStatus {
    status(&crate::home())
}

#[tauri::command]
pub fn set_audit(enabled: bool) -> Result<AuditStatus, String> {
    let home = crate::home();
    set_enabled(&home, enabled).map_err(|e| e.to_string())?;
    *LAST_ERROR.lock().unwrap() = None;
    Ok(status(&home))
}

/// Delete all log files. The setting stays as it is.
#[tauri::command]
pub fn clear_audit() -> Result<AuditStatus, String> {
    let home = crate::home();
    clear(&home).map_err(|e| e.to_string())?;
    Ok(status(&home))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn lists_newest_first_by_source() {
        let home = std::env::temp_dir().join(format!("script-dock-audit-list-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        assert!(entries(&home, None, 10).unwrap().entries.is_empty()); // no folder yet

        fs::create_dir_all(log_dir(&home)).unwrap();
        let write = |month: &str, text: &str| fs::write(log_dir(&home).join(format!("audit-{month}.jsonl")), text).unwrap();
        write("2026-12", "{\"source\":\"app\",\"pid\":3}\n{\"source\":\"agent\",\"pid\":4}\n42\n{\"source\":\"ap");
        write("2026-11", "{\"source\":\"agent\",\"pid\":1}\n{\"source\":\"app\",\"pid\":2}\n");
        let list = |source, max| {
            let found = entries(&home, source, max).unwrap();
            (found.entries.iter().map(|e| e["pid"].as_i64().unwrap()).collect::<Vec<_>>(), found.more)
        };
        assert_eq!(list(None, 10), (vec![4, 3, 2, 1], false));
        assert_eq!(list(Some("app"), 10), (vec![3, 2], false));
        assert_eq!(list(Some("agent"), 10), (vec![4, 1], false));
        // The limit counts matching entries only.
        assert_eq!(list(Some("agent"), 2), (vec![4, 1], false));
        assert_eq!(list(Some("agent"), 1), (vec![4], true));
        fs::remove_dir_all(&home).unwrap();
    }

    #[test]
    fn asks_then_logs_then_clears() {
        let home = std::env::temp_dir().join(format!("script-dock-audit-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        assert_eq!(status(&home).enabled, None);

        fs::create_dir_all(settings_path(&home).parent().unwrap()).unwrap();
        fs::write(settings_path(&home), r#"{"future": 1}"#).unwrap();
        assert_eq!(status(&home).enabled, None);
        set_enabled(&home, true).unwrap();
        assert_eq!(status(&home).enabled, Some(true));
        assert!(fs::read_to_string(settings_path(&home)).unwrap().contains("future")); // unknown settings stay
        assert!(!status(&home).has_logs);

        append(&home, "script.start", json!({ "script": "a\nb", "environment": null })).unwrap();
        append(&home, "script.exit", json!({ "code": 0 })).unwrap();
        let files = log_files(&home).unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!(fs::metadata(&files[0]).unwrap().permissions().mode() & 0o777, 0o600);
        let text = fs::read_to_string(&files[0]).unwrap();
        let lines: Vec<Value> = text.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0]["script"], "a\nb");
        assert!(lines[0].get("environment").is_none());
        assert_eq!(lines[0]["time"].as_str().unwrap().len(), 25);

        let other = log_dir(&home).join("notes.txt");
        fs::write(&other, "").unwrap();
        clear(&home).unwrap();
        assert!(!status(&home).has_logs);
        assert!(other.exists()); // only our own files are deleted
        assert_eq!(status(&home).enabled, Some(true));

        // Cleaning up the whole log folder doesn't bring the question back.
        fs::remove_dir_all(log_dir(&home)).unwrap();
        clear(&home).unwrap();
        assert_eq!(status(&home).enabled, Some(true));
        append(&home, "script.stop", json!({})).unwrap();
        assert!(status(&home).has_logs);
        fs::remove_dir_all(&home).unwrap();
    }
}
