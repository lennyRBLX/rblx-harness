//! Roblox logs of a test that did not start: which log file each Studio process writes, the load
//! errors of clients that never joined, and a lapsed sign-in.
use super::{rows, windows, ProcessControl, Tagged};
use regex::Regex;
use serde_json::{json, Value};
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Seek, SeekFrom},
    path::{Path, PathBuf},
    time::SystemTime,
};

/// Bytes read from the end of a log.
const TAIL: u64 = 1024 * 1024;
/// Error lines reported for each log, the last ones, and the characters kept of each.
const LINES: usize = 5;
const CHARACTERS: usize = 300;

/// The log file of each Studio process, by pid. Studio starts a crash handler beside each of its
/// processes, whose command line names the process and its log.
fn log_files(listing: &str) -> BTreeMap<u32, PathBuf> {
    let studio = Regex::new(r"--studioPid (\d+)").unwrap();
    let log = Regex::new(r"_last\.log=(\S.*?_last\.log)(?:\s--|\s*$)").unwrap();
    listing
        .lines()
        .filter(|line| line.contains("CrashHandler"))
        .filter_map(|line| {
            let pid = studio.captures(line)?[1].parse().ok()?;
            Some((pid, PathBuf::from(&log.captures(line)?[1])))
        })
        .collect()
}

/// Where Roblox writes its logs when no crash handler says so.
pub(super) fn default_folder() -> Option<PathBuf> {
    if cfg!(target_os = "windows") {
        Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Roblox/logs"))
    } else {
        Some(dirs::home_dir()?.join("Library/Logs/Roblox"))
    }
}

/// Studio logs in `folder` that were created after `since`.
fn new_logs(folder: &Path, since: SystemTime) -> Vec<PathBuf> {
    let created = |path: &Path| {
        let info = fs::metadata(path).ok()?;
        info.created().or_else(|_| info.modified()).ok()
    };
    let mut found: Vec<PathBuf> = fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            name.contains("_Studio_") && name.ends_with("_last.log") && created(path).is_some_and(|t| t >= since)
        })
        .collect();
    found.sort();
    found
}

/// The last lines of a log that report a failure to load, open or join, without their stamps.
fn load_errors(text: &str) -> Vec<String> {
    let failure = Regex::new(
        r"(?i)\b(error|fail(ed|ure|s)?|could not|couldn't|cannot|can't|unable|timed out|refused|disconnected)\b",
    )
    .unwrap();
    let loading = Regex::new(r"(?i)\b(place|open(ed|ing)?|load(ed|ing)?|join(ed|ing)?|connect(ion|ed|ing)?|download(ed|ing)?|server)\b").unwrap();
    let mut found: Vec<String> = Vec::new();
    for line in text.lines() {
        let message = line.find("[FLog::").map_or(line, |start| &line[start..]).trim();
        if !failure.is_match(message) || !loading.is_match(message) {
            continue;
        }
        let message: String = message.chars().take(CHARACTERS).collect();
        found.retain(|known| *known != message);
        found.push(message);
    }
    found.split_off(found.len().saturating_sub(LINES))
}

/// The log `edit` writes and its length now, to read what it adds from here on.
pub(super) fn mark(control: &ProcessControl, edit: &Tagged) -> Option<(PathBuf, u64)> {
    let log = log_files(&control.listing().ok()?).remove(&edit.pid)?;
    let length = fs::metadata(&log).map_or(0, |info| info.len());
    Some((log, length))
}

/// Whether Studio has had a request refused for want of a Roblox sign-in since `mark`. It asks for
/// the Team Create status about every 10 s.
pub(super) fn signed_out(mark: Option<&(PathBuf, u64)>) -> bool {
    mark.and_then(|(log, length)| tail(log, *length).ok())
        .is_some_and(|text| text.lines().any(|l| l.contains("TeamTestWorkflowManager") && l.contains("HTTP 401")))
}

/// The end of a log, from `start` on.
fn tail(path: &Path, start: u64) -> std::io::Result<String> {
    let mut file = fs::File::open(path)?;
    let length = file.metadata()?.len();
    file.seek(SeekFrom::Start(length.saturating_sub(TAIL).max(start)))?;
    let mut bytes = Vec::new();
    file.take(TAIL).read_to_end(&mut bytes)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

/// The clients of `edit`'s test that did not join, each with its log and the load errors found
/// there. `joined` holds the Studio IDs of the clients that did. A client that already closed is
/// known only by a log made since `began` that no living Studio process writes.
pub(super) fn lost_clients(
    control: &ProcessControl,
    edit: &Tagged,
    joined: &[&str],
    began: SystemTime,
) -> Vec<Value> {
    let Ok(listing) = control.listing() else {
        return Vec::new();
    };
    let logs = log_files(&listing);
    let known = windows(None).unwrap_or(Value::Null);
    let window = |pid: u32| rows(&known).iter().find(|r| r["pid"] == pid);
    let mut lost: Vec<(Value, Option<PathBuf>)> = super::parse_ps(&listing)
        .into_iter()
        .filter(|p| p.role == "client" && p.editpid == Some(edit.pid))
        .filter(|p| {
            let id = window(p.pid).and_then(|r| r["studio_id"].as_str());
            !id.is_some_and(|id| joined.contains(&id))
        })
        .map(|p| {
            let tag = window(p.pid).map_or(Value::Null, |r| r["tag"].clone());
            (json!({"pid": p.pid, "tag": tag}), logs.get(&p.pid).cloned())
        })
        .collect();
    let folder = logs
        .get(&edit.pid)
        .and_then(|log| log.parent().map(Path::to_path_buf))
        .or_else(default_folder);
    for log in folder.map(|folder| new_logs(&folder, began)).unwrap_or_default() {
        if !logs.values().any(|living| *living == log) {
            lost.push((json!({"pid": null, "tag": null}), Some(log)));
        }
    }
    lost.into_iter()
        .map(|(mut row, log)| {
            let text = log.as_deref().and_then(|path| tail(path, 0).ok());
            row["log"] = json!(log.map(|path| path.display().to_string()));
            row["errors"] = json!(text.map(|text| load_errors(&text)).unwrap_or_default());
            row
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crash_handler_names_the_log_of_its_studio() {
        let listing = "26952 Wed Dec 23 13:39:54 2026 11:11:37 /Applications/RobloxStudio.app/Contents/MacOS/RobloxCrashHandler --no-rate-limit --studioPid 26945 --sequential-dual-upload --attachment=attachment_0.751.0_1543b_last.log=/Users/a b/Library/Logs/Roblox/0.751.0_1543b_last.log --attachment=attachment_log_0.751.0_1543b_csg3.log=/Users/a b/x_csg3.log\n\
                       26945 Wed Dec 23 13:39:54 2026 11:11:37 /Applications/RobloxStudio.app/Contents/MacOS/RobloxStudio\n";
        let expected = PathBuf::from("/Users/a b/Library/Logs/Roblox/0.751.0_1543b_last.log");
        assert_eq!(log_files(listing), BTreeMap::from([(26945, expected)]));
    }

    #[test]
    fn load_errors_are_the_last_failures_to_load() {
        let line = |text: &str| format!("2026-12-23T18:39:54.1Z,1.0,1f0,6 {text}\n");
        let mut text = line("[FLog::Output] Player joined the server");
        text.push_str(&line("[FLog::Error] Unable to open the place file"));
        text.push_str(&line("[FLog::Error] Unable to open the place file"));
        text.push_str(&line("[FLog::Output] texture failed"));
        assert_eq!(load_errors(&text), ["[FLog::Error] Unable to open the place file"]);
        assert!(load_errors("").is_empty());
    }
}
