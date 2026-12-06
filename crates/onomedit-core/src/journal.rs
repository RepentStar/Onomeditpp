use std::fs::{self, File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use crate::native_move::{Identity, check_log_file, entry_identity, lock_log, log_options};

pub const SEPARATOR: &str = "<-->";
pub const ROTATE_BYTES: u64 = 1024 * 1024;
pub const ROTATE_KEEP: usize = 5;

/// Return the original occurrences retained by an editor. Compare text exactly:
/// Path equality normalizes spellings that must count as edits here.
pub fn partial_indexes(pairs: &[(PathBuf, PathBuf)], lines: &[String]) -> io::Result<Vec<usize>> {
    let mut available = std::collections::HashMap::<String, Vec<usize>>::new();
    for (index, (old, new)) in pairs.iter().enumerate() {
        available
            .entry(format!("{}{SEPARATOR}{}", old.display(), new.display()))
            .or_default()
            .push(index);
    }
    lines
        .iter()
        .map(|line| {
            available.get_mut(line).and_then(Vec::pop).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    "部分恢复只能删除原始记录整行，已中止",
                )
            })
        })
        .collect()
}

#[derive(Debug, Clone)]
pub struct RenameLogger {
    pub log_dir: PathBuf,
    pub history_path: PathBuf,
    pub last_path: PathBuf,
    pub error_path: PathBuf,
    pub identity_path: PathBuf,
}

/// Immutable input shared by confirmation, editor filtering and execution.
#[derive(Debug, Clone)]
pub struct RestoreSnapshot {
    entries: Vec<(PathBuf, PathBuf)>,
    all_history: bool,
    journal_bytes: Option<Vec<u8>>,
    identity_bytes: Option<Vec<u8>>,
}

impl RestoreSnapshot {
    pub fn entries(&self) -> &[(PathBuf, PathBuf)] {
        &self.entries
    }
    pub fn all_history(&self) -> bool {
        self.all_history
    }

    pub(crate) fn verify(&self, logger: &RenameLogger) -> io::Result<()> {
        let path = if self.all_history {
            &logger.history_path
        } else {
            &logger.last_path
        };
        if read_optional(path)? != self.journal_bytes
            || read_optional(&logger.identity_path)? != self.identity_bytes
        {
            return Err(io::Error::other(
                "Restore log changed; review the entries and confirm again",
            ));
        }
        Ok(())
    }
}

impl RenameLogger {
    pub fn new(log_dir: impl Into<PathBuf>) -> Self {
        let log_dir = log_dir.into();
        Self {
            history_path: log_dir.join("history.log"),
            last_path: log_dir.join("last.log"),
            error_path: log_dir.join("error.log"),
            identity_path: log_dir.join("identity.jsonl"),
            log_dir,
        }
    }

    pub fn begin_session(&self) -> io::Result<()> {
        self.begin_checked_session(true).map(drop)
    }

    pub fn record(&self, old: &Path, new: &Path) -> io::Result<()> {
        let mut session = self.begin_checked_session(false)?;
        if entry_identity(new)?.is_some() {
            session.record(old, new)
        } else {
            // Legacy callers also import path-only records whose entries no longer exist.
            session.record_paths(old, new)
        }
    }

    pub fn record_error(&self, message: &str) -> io::Result<()> {
        self.begin_checked_session(false)?
            .record_error(message.trim_end_matches('\n'))
    }

    pub fn read_last(&self) -> Vec<(PathBuf, PathBuf)> {
        read_pairs(&self.last_path)
    }

    pub fn read_history(&self) -> Vec<(PathBuf, PathBuf)> {
        read_pairs(&self.history_path)
    }

    pub fn read_checked(&self, all: bool) -> io::Result<Vec<(PathBuf, PathBuf)>> {
        read_pairs_checked(if all {
            &self.history_path
        } else {
            &self.last_path
        })
    }

    pub fn snapshot(&self, all_history: bool) -> io::Result<RestoreSnapshot> {
        let _lock = self.lock_operation()?;
        let journal_bytes = read_optional(if all_history {
            &self.history_path
        } else {
            &self.last_path
        })?;
        let entries = parse_pairs_checked(journal_bytes.as_deref().unwrap_or_default())?;
        Ok(RestoreSnapshot {
            entries,
            all_history,
            journal_bytes,
            identity_bytes: read_optional(&self.identity_path)?,
        })
    }

    pub(crate) fn lock_operation(&self) -> io::Result<File> {
        if let Ok(metadata) = fs::symlink_metadata(&self.log_dir) {
            if !metadata.is_dir() || crate::native_move::is_redirect(&metadata) {
                return Err(io::Error::other(
                    "Log directory must be an ordinary directory",
                ));
            }
        }
        fs::create_dir_all(&self.log_dir)?;
        let lock = open_log(&self.log_dir.join("operation.lock"), false)?;
        lock_log(&lock)?;
        Ok(lock)
    }

    pub(crate) fn read_identities(
        &self,
        pairs: &[(PathBuf, PathBuf)],
    ) -> (Vec<Option<Identity>>, Vec<String>) {
        let contents = match fs::read_to_string(&self.identity_path) {
            Ok(contents) => contents,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return (
                    vec![None; pairs.len()],
                    if pairs.is_empty() {
                        Vec::new()
                    } else {
                        vec!["日志没有身份侧车，按路径兼容恢复".to_owned()]
                    },
                );
            }
            Err(error) => {
                return (
                    vec![None; pairs.len()],
                    vec![format!("身份侧车无法读取，按路径兼容恢复: {error}")],
                );
            }
        };
        let mut records = Vec::<(PathBuf, PathBuf, Identity)>::new();
        for line in contents.lines().filter(|line| !line.is_empty()) {
            let parsed: io::Result<Option<(PathBuf, PathBuf, Identity)>> = (|| {
                let value: serde_json::Value = serde_json::from_str(line)?;
                if value["version"].as_u64() != Some(1) {
                    return Ok(None);
                }
                let old = PathBuf::from(value["old"].as_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "身份记录缺少 old")
                })?);
                let new = PathBuf::from(value["new"].as_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "身份记录缺少 new")
                })?);
                let values: Vec<u64> = serde_json::from_value(value["identity"].clone())?;
                let identity = Identity::from_components(&values).ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "身份记录格式无效")
                })?;
                Ok(Some((old, new, identity)))
            })();
            match parsed {
                Ok(Some(record)) => records.push(record),
                Ok(None) => {}
                Err(error) => {
                    return (
                        vec![None; pairs.len()],
                        vec![format!("身份侧车格式损坏，按路径兼容恢复: {error}")],
                    );
                }
            }
        }
        let mut found = vec![None; pairs.len()];
        let mut cursor = records.len();
        for index in (0..pairs.len()).rev() {
            if let Some(position) = records[..cursor]
                .iter()
                .rposition(|(old, new, _)| (&pairs[index].0, &pairs[index].1) == (old, new))
            {
                found[index] = Some(records[position].2);
                cursor = position;
            }
        }
        let warnings = if found.iter().any(Option::is_none) {
            vec!["部分日志记录没有身份数据，缺失项按路径兼容恢复".to_owned()]
        } else {
            Vec::new()
        };
        (found, warnings)
    }

    pub(crate) fn begin_checked_session(&self, reset: bool) -> io::Result<CheckedSession> {
        self.begin_locked_session(reset, self.lock_operation()?)
    }

    pub(crate) fn begin_locked_session(
        &self,
        reset: bool,
        operation: File,
    ) -> io::Result<CheckedSession> {
        match fs::symlink_metadata(&self.log_dir) {
            Ok(directory) if !directory.is_dir() || crate::native_move::is_redirect(&directory) => {
                return Err(io::Error::other(
                    "日志目录必须是普通目录，不能是符号链接或重解析点",
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir_all(&self.log_dir)?;
            }
            Err(error) => return Err(error),
        }
        let mut last = open_log(&self.last_path, false)?;
        lock_log(&last)?;
        let error = Some(open_log(&self.error_path, true)?);
        let mut history = open_log(&self.history_path, true)?;
        let identity = open_log(&self.identity_path, true)?;
        if history.metadata()?.len() > ROTATE_BYTES {
            drop(history);
            self.rotate()?;
            history = open_log(&self.history_path, true)?;
        }
        if reset {
            last.set_len(0)?;
        } else {
            last.seek(SeekFrom::End(0))?;
        }
        Ok(CheckedSession {
            _operation: operation,
            last,
            history,
            error,
            error_path: self.error_path.clone(),
            identity,
        })
    }

    fn rotate(&self) -> io::Result<()> {
        for index in (1..ROTATE_KEEP).rev() {
            let source = self.log_dir.join(format!("history.{index}.log"));
            let target = self.log_dir.join(format!("history.{}.log", index + 1));
            if fs::symlink_metadata(&source).is_ok() {
                match fs::remove_file(&target) {
                    Ok(()) => {}
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
                fs::rename(source, target)?;
            }
        }
        fs::rename(&self.history_path, self.log_dir.join("history.1.log"))
    }
}

pub(crate) struct CheckedSession {
    _operation: File,
    last: File,
    history: File,
    error: Option<File>,
    error_path: PathBuf,
    identity: File,
}

impl CheckedSession {
    #[cfg(test)]
    pub(crate) fn make_last_read_only_for_test(&mut self) {
        self.last = File::open(self.error_path.with_file_name("last.log")).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn make_history_read_only_for_test(&mut self) {
        self.history = File::open(self.error_path.with_file_name("history.log")).unwrap();
    }

    #[cfg(test)]
    pub(crate) fn make_error_read_only_for_test(&mut self) {
        self.error = Some(File::open(&self.error_path).unwrap());
    }

    pub fn record(&mut self, old: &Path, actual: &Path) -> io::Result<()> {
        record_line(old, actual)?;
        let Some(identity) = entry_identity(actual)? else {
            return Err(io::Error::other("移动后的目录项不存在，无法记录身份"));
        };
        let record = serde_json::json!({
            "version": 1,
            "old": old.to_str().expect("validated log path"),
            "new": actual.to_str().expect("validated log path"),
            "identity": identity.components(),
        });
        write_line(&mut self.identity, &format!("{}\n", record))?;
        self.record_paths(old, actual)
    }

    fn record_paths(&mut self, old: &Path, actual: &Path) -> io::Result<()> {
        let line = record_line(old, actual)?;
        let mut errors = Vec::new();
        for (name, file) in [
            ("last.log", &mut self.last),
            ("history.log", &mut self.history),
        ] {
            if let Err(error) = write_line(file, &line) {
                errors.push(format!("{name}: {error}"));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(errors.join("; ")))
        }
    }

    pub fn record_error(&mut self, message: &str) -> io::Result<()> {
        if self.error.is_none() {
            self.error = Some(open_log(&self.error_path, true)?);
        }
        write_line(
            self.error.as_mut().expect("error log is open"),
            &format!("{message}\n"),
        )
    }
}

fn open_log(path: &Path, append: bool) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).create(true);
    if append {
        options.append(true);
    } else {
        options.write(true);
    }
    log_options(&mut options);
    let file = options.open(path)?;
    check_log_file(&file)?;
    Ok(file)
}

fn record_line(old: &Path, new: &Path) -> io::Result<String> {
    let old = old
        .to_str()
        .ok_or_else(|| io::Error::other("路径无法编码为 UTF-8"))?;
    let new = new
        .to_str()
        .ok_or_else(|| io::Error::other("路径无法编码为 UTF-8"))?;
    Ok(format!("{old}{SEPARATOR}{new}\n"))
}

fn write_line(file: &mut File, text: &str) -> io::Result<()> {
    if cfg!(windows) {
        file.write_all(text.replace('\n', "\r\n").as_bytes())
    } else {
        file.write_all(text.as_bytes())
    }
}

pub fn parse_line(line: &str) -> io::Result<(PathBuf, PathBuf)> {
    line.trim_end_matches('\n')
        .rsplit_once(SEPARATOR)
        .map(|(old, new)| (PathBuf::from(old), PathBuf::from(new)))
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("无法解析日志行: {line:?}"),
            )
        })
}

fn read_pairs(path: &Path) -> Vec<(PathBuf, PathBuf)> {
    let Ok(contents) = fs::read_to_string(path) else {
        return Vec::new();
    };
    let contents = contents.replace("\r\n", "\n").replace('\r', "\n");
    contents
        .split('\n')
        .filter(|line| !line.is_empty())
        .filter_map(|line| parse_line(line).ok())
        .collect()
}

fn read_optional(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_pairs_checked(path: &Path) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    parse_pairs_checked(read_optional(path)?.as_deref().unwrap_or_default())
}

fn parse_pairs_checked(bytes: &[u8]) -> io::Result<Vec<(PathBuf, PathBuf)>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    text.replace("\r\n", "\n")
        .replace('\r', "\n")
        .lines()
        .filter(|line| !line.is_empty())
        .map(parse_line)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn journal_round_trip_uses_last_separator() {
        let dir = tempfile::tempdir().unwrap();
        let log = RenameLogger::new(dir.path());
        log.begin_session().unwrap();
        log.record(Path::new("旧<-->.txt"), Path::new("新.txt"))
            .unwrap();
        assert_eq!(
            log.read_last(),
            vec![(PathBuf::from("旧<-->.txt"), PathBuf::from("新.txt"))]
        );
        assert_eq!(
            parse_line("a<-->b<-->c").unwrap(),
            (PathBuf::from("a<-->b"), PathBuf::from("c"))
        );
    }

    #[test]
    fn checked_records_write_compatible_identity_sidecar() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        fs::write(&source, "payload").unwrap();
        fs::rename(&source, &target).unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let mut session = logger.begin_checked_session(true).unwrap();
        session.record(&source, &target).unwrap();
        let (identities, warnings) = logger.read_identities(&logger.read_last());
        assert!(warnings.is_empty());
        assert!(identities[0].is_some());
        let record: serde_json::Value =
            serde_json::from_str(fs::read_to_string(&logger.identity_path).unwrap().trim())
                .unwrap();
        assert_eq!(record["version"], 1);
        assert_eq!(record["old"], source.to_string_lossy().as_ref());
        assert_eq!(record["new"], target.to_string_lossy().as_ref());
    }

    #[cfg(unix)]
    #[test]
    fn checked_session_rejects_redirected_log_files_without_touching_referents() {
        use std::os::unix::fs::symlink;

        for redirected_name in ["last.log", "history.log", "error.log", "identity.jsonl"] {
            let dir = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            let referent = dir.path().join("outside.log");
            fs::write(&referent, "preserve\n").unwrap();
            symlink(&referent, logger.log_dir.join(redirected_name)).unwrap();
            assert!(logger.begin_checked_session(true).is_err());
            assert_eq!(fs::read_to_string(&referent).unwrap(), "preserve\n");
        }

        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        let referent = dir.path().join("outside.log");
        fs::write(&referent, "preserve\n").unwrap();
        fs::hard_link(&referent, &logger.last_path).unwrap();
        assert!(logger.begin_checked_session(true).is_err());
        assert_eq!(fs::read_to_string(&referent).unwrap(), "preserve\n");
    }

    #[test]
    fn corrupted_identity_sidecar_is_an_explicit_path_fallback_warning() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path());
        let pair = (PathBuf::from("old"), PathBuf::from("new"));
        fs::write(&logger.identity_path, "{broken json}\n").unwrap();
        let (identities, warnings) = logger.read_identities(std::slice::from_ref(&pair));
        assert_eq!(identities, [None]);
        assert!(warnings[0].contains("格式损坏"));
    }

    #[test]
    fn duplicate_path_records_match_identity_occurrences_from_newest_to_oldest() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let old = dir.path().join("old.txt");
        let new = dir.path().join("new.txt");
        let replacement = dir.path().join("replacement.txt");
        fs::write(&new, "first").unwrap();
        fs::write(&replacement, "second").unwrap();
        let mut session = logger.begin_checked_session(true).unwrap();
        session.record(&old, &new).unwrap();
        fs::remove_file(&new).unwrap();
        fs::rename(&replacement, &new).unwrap();
        session.record(&old, &new).unwrap();
        let (identities, warnings) = logger.read_identities(&logger.read_last());
        assert!(warnings.is_empty());
        assert_eq!(identities.len(), 2);
        assert_ne!(identities[0], identities[1]);
    }

    #[test]
    fn unsafe_logs_reject_directories_and_hard_links_before_resetting_last() {
        for name in ["last.log", "history.log", "error.log", "identity.jsonl"] {
            for hard_link in [false, true] {
                let root = tempfile::tempdir().unwrap();
                let logger = RenameLogger::new(root.path().join("logs"));
                fs::create_dir_all(&logger.log_dir).unwrap();
                let external = root.path().join("external");
                fs::write(&external, "preserved").unwrap();
                if name != "last.log" {
                    fs::write(&logger.last_path, "previous session").unwrap();
                }
                let unsafe_log = logger.log_dir.join(name);
                if hard_link {
                    fs::hard_link(&external, &unsafe_log).unwrap();
                } else {
                    fs::create_dir(&unsafe_log).unwrap();
                }
                assert!(logger.begin_checked_session(true).is_err(), "{name}");
                assert_eq!(fs::read(&external).unwrap(), b"preserved");
                if name != "last.log" {
                    assert_eq!(fs::read(&logger.last_path).unwrap(), b"previous session");
                }
            }
        }
    }

    #[test]
    fn identity_write_failure_never_creates_a_path_only_recovery_record() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let target = dir.path().join("target");
        fs::write(&target, "payload").unwrap();
        let mut log = logger.begin_checked_session(true).unwrap();
        log.identity = File::open(&logger.identity_path).unwrap();
        assert!(log.record(Path::new("old"), &target).is_err());
        drop(log);
        assert!(logger.read_last().is_empty());
        assert!(logger.read_history().is_empty());
    }

    #[test]
    fn history_rotation_preserves_last_session_identity_matching() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::write(&b, "payload").unwrap();
        {
            let mut session = logger.begin_checked_session(true).unwrap();
            session.record(&a, &b).unwrap();
        }
        fs::write(&logger.history_path, vec![b'x'; ROTATE_BYTES as usize + 1]).unwrap();
        let session = logger.begin_checked_session(false).unwrap();
        drop(session);
        let (identities, warnings) = logger.read_identities(&logger.read_last());
        assert!(warnings.is_empty());
        assert_eq!(identities, [entry_identity(&b).unwrap()]);
        assert!(logger.log_dir.join("history.1.log").exists());
    }
}
