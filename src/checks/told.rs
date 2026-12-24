//! What the edit hook has told one agent session: the notices and advisories it returned, and
//! whether the check is stopped by a cause that has not gone. One JSON file per session under
//! `~/.cache/harness/hook/` holds hashes and a time, never script text.
use anyhow::{Context, Result};
use fs2::FileExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

/// Session files untouched for this long are removed when a new session writes its first one.
const KEEP: Duration = Duration::from_secs(7 * 24 * 3600);
/// Least time between two rechecks of a stopped check: each reads the whole place.
const RECHECK_SECONDS: u64 = 60;

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct State {
    /// Hashes of the rows this session has been told.
    returned: BTreeSet<String>,
    /// While the check cannot run: Unix seconds of the last recheck, 0 before the first.
    stopped: Option<u64>,
}

/// One session's memory in one project, as it was when opened.
pub(super) struct Told {
    path: PathBuf,
    state: State,
}

fn hash(text: &str) -> String {
    hex::encode(Sha256::digest(text.as_bytes()))[..16].to_string()
}

impl Told {
    /// The memory of `session` in `project`, created when absent.
    pub(super) fn open(home: &Path, project: &Path, session: &str) -> Result<Self> {
        let project = project
            .canonicalize()
            .unwrap_or_else(|_| project.to_path_buf());
        let dir = home.join(".cache/harness/hook");
        fs::create_dir_all(&dir).with_context(|| format!("cannot create {}", dir.display()))?;
        let path = dir.join(format!(
            "{}.json",
            hash(&format!("{}\n{session}", project.display()))
        ));
        if !path.exists() {
            for entry in fs::read_dir(&dir)?.filter_map(|e| e.ok()) {
                let old = entry
                    .metadata()
                    .and_then(|m| m.modified())
                    .is_ok_and(|at| at.elapsed().is_ok_and(|age| age > KEEP));
                if old {
                    let _ = fs::remove_file(entry.path());
                }
            }
        }
        let mut told = Self {
            path,
            state: State::default(),
        };
        told.update(|_| ())?;
        Ok(told)
    }

    /// Reads, changes and writes the state while holding the file's lock.
    fn update<T>(&mut self, change: impl FnOnce(&mut State) -> T) -> Result<T> {
        let mut file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&self.path)?;
        file.lock_exclusive()?;
        let mut text = String::new();
        file.read_to_string(&mut text)?;
        self.state = serde_json::from_str(&text).unwrap_or_default();
        let out = change(&mut self.state);
        file.set_len(0)?;
        file.seek(SeekFrom::Start(0))?;
        file.write_all(serde_json::to_string(&self.state)?.as_bytes())?;
        Ok(out)
    }

    /// Whether the check is stopped.
    pub(super) fn stopped(&self) -> bool {
        self.state.stopped.is_some()
    }

    /// Records that the check cannot run, or that it can again.
    pub(super) fn set_stopped(&mut self, stopped: bool) -> Result<()> {
        self.update(|state| match stopped {
            true => state.stopped = state.stopped.or(Some(0)),
            false => state.stopped = None,
        })
    }

    /// Whether a recheck is due now; a true answer counts as its start.
    pub(super) fn recheck_due(&mut self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.update(|state| match &mut state.stopped {
            Some(last) if now.saturating_sub(*last) >= RECHECK_SECONDS => {
                *last = now;
                true
            }
            _ => false,
        })
        .unwrap_or(false)
    }

    /// Whether this session has been told the row `key` names.
    pub(super) fn knows(&self, key: &str) -> bool {
        self.state.returned.contains(&hash(key))
    }

    /// Records the rows `keys` name as told.
    pub(super) fn tell(&mut self, keys: &[String]) -> Result<()> {
        self.update(|state| state.returned.extend(keys.iter().map(|key| hash(key))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_remembers_rows_and_spaces_its_rechecks() {
        let home = tempfile::tempdir().unwrap();
        let open = |session| Told::open(home.path(), Path::new("/game"), session).unwrap();
        let mut told = open("a");
        assert!(!told.knows("row") && !told.stopped() && !told.recheck_due());
        told.tell(&["row".into()]).unwrap();
        told.set_stopped(true).unwrap();
        let mut again = open("a");
        assert!(again.knows("row") && again.stopped());
        assert!(again.recheck_due() && !again.recheck_due());
        again.set_stopped(true).unwrap();
        assert!(
            !again.recheck_due(),
            "a second failure keeps the last recheck time"
        );
        again.set_stopped(false).unwrap();
        assert!(!open("a").stopped());
        assert!(!open("b").knows("row"));
        let text = fs::read_to_string(&told.path).unwrap();
        assert!(!text.contains("row"), "{text}");
    }
}
