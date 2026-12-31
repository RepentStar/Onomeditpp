use std::collections::HashSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::native_move::{
    Identity, LockedFile, check_log_file, entry_identity, lock_log, log_options, log_read_options,
};

pub const SEPARATOR: &str = "<-->";
pub const ROTATE_BYTES: u64 = 1024 * 1024;
pub const ROTATE_KEEP: usize = 5;
const UNDO_VERSION: u64 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UndoState {
    version: u64,
    next_session_id: u64,
    cursor: UndoCursor,
    sessions: Vec<UndoSession>,
}

impl Default for UndoState {
    fn default() -> Self {
        Self {
            version: UNDO_VERSION,
            next_session_id: 1,
            cursor: UndoCursor::Last,
            sessions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
enum UndoCursor {
    Last,
    Session(u64),
    Done,
}

fn is_false(value: &bool) -> bool {
    !*value
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UndoSession {
    id: u64,
    entries: Vec<UndoEntry>,
    #[serde(default, skip_serializing_if = "is_false")]
    legacy_history: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct UndoEntry {
    id: u64,
    old: PathBuf,
    new: PathBuf,
    #[serde(deserialize_with = "Deserialize::deserialize")]
    identity: Option<[u64; 4]>,
    #[serde(default)]
    legacy_identity: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    absolute_paths: Option<AbsolutePaths>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(try_from = "[PathBuf; 2]")]
struct AbsolutePaths([PathBuf; 2]);

impl TryFrom<[PathBuf; 2]> for AbsolutePaths {
    type Error = io::Error;

    fn try_from(paths: [PathBuf; 2]) -> io::Result<Self> {
        if !paths.iter().all(|path| path.is_absolute()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "身份记录格式无效",
            ));
        }
        check_source_log_safety(&paths[0])?;
        check_source_log_safety(&paths[1])?;
        Ok(Self(paths))
    }
}

fn restore_paths(old: &Path, new: &Path, saved: Option<&AbsolutePaths>) -> (PathBuf, PathBuf) {
    // Preserve relative spellings for partial selection when they still resolve as recorded.
    if let Some(AbsolutePaths([from, to])) = saved
        && (!std::path::absolute(old).is_ok_and(|path| path == *from)
            || !std::path::absolute(new).is_ok_and(|path| path == *to))
    {
        return (from.clone(), to.clone());
    }
    (old.to_owned(), new.to_owned())
}

#[derive(Debug, Clone, Default)]
struct RecordedIdentity {
    identity: Option<Identity>,
    absolute_paths: Option<AbsolutePaths>,
}

/// Return the original occurrences retained by an editor. Compare text exactly:
/// Path equality normalizes spellings that must count as edits here.
pub fn partial_indexes(pairs: &[(PathBuf, PathBuf)], lines: &[String]) -> io::Result<Vec<usize>> {
    let mut available =
        std::collections::HashMap::<String, std::collections::VecDeque<usize>>::new();
    for (index, (old, new)) in pairs.iter().enumerate() {
        available
            .entry(format!("{}{SEPARATOR}{}", old.display(), new.display()))
            .or_default()
            .push_back(index);
    }
    lines
        .iter()
        .map(|line| {
            available
                .get_mut(line)
                .and_then(std::collections::VecDeque::pop_front)
                .ok_or_else(|| {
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
    pub undo_path: PathBuf,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct RestoreEntryRef {
    pub(crate) session_id: u64,
    pub(crate) entry_id: u64,
}

#[derive(Debug, Clone, Copy)]
enum SnapshotEntryRef {
    Archived(RestoreEntryRef),
    Legacy(u64),
}

#[derive(Debug, Clone, Copy)]
enum LegacySource {
    Last,
    History,
}

/// Immutable input shared by confirmation, editor filtering and execution.
#[derive(Debug, Clone)]
pub struct RestoreSnapshot {
    entries: Vec<(PathBuf, PathBuf)>,
    relative_base: Option<PathBuf>,
    entry_refs: Vec<SnapshotEntryRef>,
    identities: Vec<Option<Identity>>,
    legacy_source: Option<LegacySource>,
    legacy_history_sessions: HashSet<u64>,
    last_bytes: Option<Vec<u8>>,
    history_bytes: Option<Vec<u8>>,
    identity_bytes: Option<Vec<u8>>,
    undo_bytes: Option<Vec<u8>>,
}

impl RestoreSnapshot {
    pub fn entries(&self) -> &[(PathBuf, PathBuf)] {
        &self.entries
    }

    pub(crate) fn import_legacy_for_restore(
        &self,
        logger: &RenameLogger,
    ) -> io::Result<Option<u64>> {
        match self.legacy_source {
            Some(LegacySource::Last) => logger.import_last_for_restore().map(Some),
            Some(LegacySource::History) => logger.import_history_for_restore().map(Some),
            None => Ok(None),
        }
    }

    pub(crate) fn entry_refs(
        &self,
        legacy_session: Option<u64>,
    ) -> io::Result<Vec<RestoreEntryRef>> {
        self.entry_refs
            .iter()
            .map(|entry| match *entry {
                SnapshotEntryRef::Archived(entry) => Ok(entry),
                SnapshotEntryRef::Legacy(entry_id) => legacy_session
                    .map(|session_id| RestoreEntryRef {
                        session_id,
                        entry_id,
                    })
                    .ok_or_else(|| io::Error::other("撤销状态缺少导入会话")),
            })
            .collect()
    }

    pub(crate) fn identities(&self) -> Vec<Option<Identity>> {
        self.identities.clone()
    }

    pub(crate) fn is_legacy_history_session(
        &self,
        session_id: u64,
        legacy_session: Option<u64>,
    ) -> bool {
        self.legacy_history_sessions.contains(&session_id)
            || (matches!(self.legacy_source, Some(LegacySource::History))
                && legacy_session == Some(session_id))
    }

    pub(crate) fn is_legacy_last_entry(&self, index: usize) -> bool {
        matches!(self.legacy_source, Some(LegacySource::Last))
            && matches!(
                self.entry_refs.get(index),
                Some(SnapshotEntryRef::Legacy(_))
            )
    }

    pub(crate) fn verify(&self, logger: &RenameLogger) -> io::Result<()> {
        if self
            .relative_base
            .as_ref()
            .is_some_and(|base| !std::env::current_dir().is_ok_and(|current| current == *base))
            || read_optional(&logger.last_path)? != self.last_bytes
            || read_optional(&logger.history_path)? != self.history_bytes
            || read_optional(&logger.identity_path)? != self.identity_bytes
            || logger.read_undo_bytes()? != self.undo_bytes
        {
            crate::debug_warn!(
                "core.journal",
                "verify status=mismatch dir={:?} entries={}",
                logger.log_dir.display(),
                self.entries.len()
            );
            return Err(io::Error::other(
                "Restore log changed; review the entries and confirm again",
            ));
        }
        crate::debug_event!(
            "core.journal",
            "verify status=ok dir={:?} entries={}",
            logger.log_dir.display(),
            self.entries.len()
        );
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
            undo_path: log_dir.join("undo.json"),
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
            session.record_legacy_paths(old, new)
        }
    }

    pub fn record_error(&self, message: &str) -> io::Result<()> {
        let _operation = self.lock_operation()?;
        let mut error = open_log(&self.error_path, true)?;
        write_line(&mut error, &format!("{}\n", message.trim_end_matches('\n')))
    }

    pub fn read_last(&self) -> Vec<(PathBuf, PathBuf)> {
        read_pairs(&self.last_path)
    }

    pub fn read_history(&self) -> Vec<(PathBuf, PathBuf)> {
        read_pairs(&self.history_path)
    }

    pub fn clear_history(&self) -> io::Result<()> {
        let _operation = self.lock_operation()?;
        let mut removed = 0usize;
        let mut missing = 0usize;
        for name in [
            "last.log",
            "history.log",
            "history.1.log",
            "history.2.log",
            "history.3.log",
            "history.4.log",
            "history.5.log",
            "error.log",
            "identity.jsonl",
            "undo.json",
        ] {
            let path = self.log_dir.join(name);
            match fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(error) if error.kind() == io::ErrorKind::NotFound => missing += 1,
                Err(error) => {
                    crate::debug_warn!(
                        "core.journal",
                        "clear_history status=failed path={:?} removed={} missing={} err={}",
                        path.display(),
                        removed,
                        missing,
                        error
                    );
                    return Err(io::Error::new(
                        error.kind(),
                        format!("{}: {error}", path.display()),
                    ));
                }
            }
        }
        crate::debug_event!(
            "core.journal",
            "clear_history status=ok dir={:?} removed={} missing={}",
            self.log_dir.display(),
            removed,
            missing
        );
        Ok(())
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
        let last_bytes = read_optional(&self.last_path)?;
        let history_bytes = read_optional(&self.history_path)?;
        let undo_bytes = self.read_undo_bytes()?;
        let undo_initialized = undo_bytes.as_ref().is_some_and(|bytes| !bytes.is_empty());
        let undo = parse_undo_state(undo_bytes.as_deref())?;
        let mut entries = Vec::new();
        let mut entry_refs = Vec::new();
        let mut identities = Vec::new();
        let mut legacy_source = None;
        let mut legacy_history_sessions = HashSet::new();

        let mut append_session = |session: &UndoSession| {
            if session.legacy_history {
                legacy_history_sessions.insert(session.id);
            }
            for entry in &session.entries {
                entries.push(restore_paths(
                    &entry.old,
                    &entry.new,
                    entry.absolute_paths.as_ref(),
                ));
                entry_refs.push(SnapshotEntryRef::Archived(RestoreEntryRef {
                    session_id: session.id,
                    entry_id: entry.id,
                }));
                identities.push(
                    entry
                        .identity
                        .and_then(|values| Identity::from_components(&values)),
                );
            }
        };

        if all_history && !undo_initialized {
            let mut history = parse_pairs_checked(history_bytes.as_deref().unwrap_or_default())?;
            if !history.is_empty() {
                entry_refs.extend((0..history.len() as u64).map(SnapshotEntryRef::Legacy));
                identities.extend(self.snapshot_identities(&mut history)?);
                entries.extend(history);
                legacy_source = Some(LegacySource::History);
            } else {
                let mut last = parse_pairs_checked(last_bytes.as_deref().unwrap_or_default())?;
                if !last.is_empty() {
                    entry_refs.extend((0..last.len() as u64).map(SnapshotEntryRef::Legacy));
                    identities.extend(self.snapshot_identities(&mut last)?);
                    entries.extend(last);
                    legacy_source = Some(LegacySource::Last);
                }
            }
        } else {
            if all_history {
                for session in &undo.sessions {
                    append_session(session);
                }
            }
            match undo.cursor {
                UndoCursor::Last => {
                    let mut last = parse_pairs_checked(last_bytes.as_deref().unwrap_or_default())?;
                    if !last.is_empty() {
                        entry_refs.extend((0..last.len() as u64).map(SnapshotEntryRef::Legacy));
                        identities.extend(self.snapshot_identities(&mut last)?);
                        entries.extend(last);
                        legacy_source = Some(LegacySource::Last);
                    } else if !all_history && let Some(session) = undo.sessions.last() {
                        append_session(session);
                    }
                }
                UndoCursor::Session(id) if !all_history => {
                    let session = undo
                        .sessions
                        .iter()
                        .find(|session| session.id == id)
                        .ok_or_else(|| {
                            io::Error::new(io::ErrorKind::InvalidData, "撤销状态缺少当前会话")
                        })?;
                    append_session(session);
                }
                UndoCursor::Session(_) | UndoCursor::Done => {}
            }
        }
        crate::debug_event!(
            "core.journal",
            "snapshot dir={:?} all_history={} cursor={:?} undo_initialized={} entries={} legacy_source={:?}",
            self.log_dir.display(),
            all_history,
            undo.cursor,
            undo_initialized,
            entries.len(),
            legacy_source
        );
        Ok(RestoreSnapshot {
            relative_base: entries
                .iter()
                .any(|(old, new)| old.is_relative() || new.is_relative())
                .then(std::env::current_dir)
                .transpose()?,
            entries,
            entry_refs,
            identities,
            legacy_source,
            legacy_history_sessions,
            last_bytes,
            history_bytes,
            identity_bytes: read_optional(&self.identity_path)?,
            undo_bytes,
        })
    }

    pub(crate) fn lock_operation(&self) -> io::Result<LockedFile> {
        if let Ok(metadata) = fs::symlink_metadata(&self.log_dir)
            && (!metadata.is_dir() || crate::native_move::is_redirect(&metadata))
        {
            crate::debug_warn!(
                "core.journal",
                "lock_operation status=rejected_non_dir dir={:?}",
                self.log_dir.display()
            );
            return Err(io::Error::other(
                "Log directory must be an ordinary directory",
            ));
        }
        fs::create_dir_all(&self.log_dir)?;
        let lock = open_log(&self.log_dir.join("operation.lock"), false)?;
        let locked = lock_log(lock)?;
        crate::debug_event!(
            "core.journal",
            "lock_operation status=acquired dir={:?}",
            self.log_dir.display()
        );
        Ok(locked)
    }

    fn read_undo_bytes(&self) -> io::Result<Option<Vec<u8>>> {
        read_optional(&self.undo_path)
    }

    fn read_undo_state(&self) -> io::Result<UndoState> {
        parse_undo_state(self.read_undo_bytes()?.as_deref())
    }

    fn push_session(
        state: &mut UndoState,
        pairs: Vec<(PathBuf, PathBuf)>,
        identities: Vec<RecordedIdentity>,
        legacy_history: bool,
    ) -> Option<u64> {
        if pairs.is_empty() {
            return None;
        }
        let id = state.next_session_id;
        state.next_session_id += 1;
        state.sessions.push(UndoSession {
            id,
            entries: pairs
                .into_iter()
                .zip(identities)
                .enumerate()
                .map(|(index, ((old, new), record))| UndoEntry {
                    id: index as u64,
                    old,
                    new,
                    identity: record.identity.map(Identity::components),
                    legacy_identity: Some(record.identity.is_none()),
                    absolute_paths: record.absolute_paths,
                })
                .collect(),
            legacy_history,
        });
        Some(id)
    }

    fn archive_last(
        &self,
        state: &mut UndoState,
        import_legacy_history: bool,
    ) -> io::Result<Option<u64>> {
        let pairs = read_pairs_checked(&self.last_path)?;
        if pairs.is_empty() {
            return Ok(None);
        }
        let history = if import_legacy_history {
            read_pairs_checked(&self.history_path)?
        } else {
            Vec::new()
        };
        let suffix_start = history.len().checked_sub(pairs.len());
        if let Some(start) = suffix_start.filter(|&start| history[start..] == pairs) {
            let identities = self.read_identities(&history)?.0;
            Self::push_session(
                state,
                history[..start].to_vec(),
                identities[..start].to_vec(),
                true,
            );
            Ok(Self::push_session(
                state,
                pairs,
                identities[start..].to_vec(),
                false,
            ))
        } else {
            if !history.is_empty() {
                let history_identities = self.read_identities(&history)?.0;
                Self::push_session(state, history, history_identities, true);
            }
            let identities = self.read_identities(&pairs)?.0;
            Ok(Self::push_session(state, pairs, identities, false))
        }
    }

    fn archive_history(&self, state: &mut UndoState) -> io::Result<Option<u64>> {
        let pairs = read_pairs_checked(&self.history_path)?;
        let identities = self.read_identities(&pairs)?.0;
        Ok(Self::push_session(state, pairs, identities, true))
    }

    fn prepare_new_session(&self) -> io::Result<Option<u64>> {
        let undo_bytes = self.read_undo_bytes()?;
        let import_legacy_history = undo_bytes.as_ref().is_none_or(|bytes| bytes.is_empty());
        let mut state = parse_undo_state(undo_bytes.as_deref())?;
        if state.cursor == UndoCursor::Last {
            let mut archived = self.archive_last(&mut state, import_legacy_history)?;
            if archived.is_none() && import_legacy_history {
                archived = self.archive_history(&mut state)?;
            }
            if let Some(id) = archived {
                state.cursor = UndoCursor::Session(id);
                write_undo_state(&self.log_dir, &self.undo_path, &state)?;
                return Ok(Some(id));
            }
        }
        Ok(None)
    }

    fn finish_new_session(&self) -> io::Result<()> {
        let mut state = self.read_undo_state()?;
        state.cursor = UndoCursor::Last;
        write_undo_state(&self.log_dir, &self.undo_path, &state)
    }

    pub(crate) fn import_last_for_restore(&self) -> io::Result<u64> {
        let undo_bytes = self.read_undo_bytes()?;
        let import_legacy_history = undo_bytes.as_ref().is_none_or(|bytes| bytes.is_empty());
        let mut state = parse_undo_state(undo_bytes.as_deref())?;
        if state.cursor != UndoCursor::Last {
            return Err(io::Error::other(
                "Restore log changed; review the entries and confirm again",
            ));
        }
        let id = self
            .archive_last(&mut state, import_legacy_history)?
            .ok_or_else(|| io::Error::other("没有可恢复的记录"))?;
        state.cursor = UndoCursor::Session(id);
        write_undo_state(&self.log_dir, &self.undo_path, &state)?;
        Ok(id)
    }

    pub(crate) fn import_history_for_restore(&self) -> io::Result<u64> {
        let undo_bytes = self.read_undo_bytes()?;
        if undo_bytes.as_ref().is_some_and(|bytes| !bytes.is_empty()) {
            return Err(io::Error::other(
                "Restore log changed; review the entries and confirm again",
            ));
        }
        let mut state = parse_undo_state(undo_bytes.as_deref())?;
        let id = self
            .archive_history(&mut state)?
            .ok_or_else(|| io::Error::other("没有可恢复的记录"))?;
        state.cursor = UndoCursor::Session(id);
        write_undo_state(&self.log_dir, &self.undo_path, &state)?;
        Ok(id)
    }

    fn snapshot_identities(
        &self,
        pairs: &mut [(PathBuf, PathBuf)],
    ) -> io::Result<Vec<Option<Identity>>> {
        let records = self.read_identities(pairs)?.0;
        Ok(pairs
            .iter_mut()
            .zip(records)
            .map(|(pair, record)| {
                if let Some(saved) = &record.absolute_paths {
                    *pair = restore_paths(&pair.0, &pair.1, Some(saved));
                }
                record.identity
            })
            .collect())
    }

    fn read_identities(
        &self,
        pairs: &[(PathBuf, PathBuf)],
    ) -> io::Result<(Vec<RecordedIdentity>, Vec<String>)> {
        self.parse_identities(pairs).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("身份校验失败，恢复已中止，文件移动数 0: {error}"),
            )
        })
    }

    fn parse_identities(
        &self,
        pairs: &[(PathBuf, PathBuf)],
    ) -> io::Result<(Vec<RecordedIdentity>, Vec<String>)> {
        let Some(bytes) = read_optional(&self.identity_path)
            .map_err(|error| io::Error::new(error.kind(), format!("身份侧车无法读取: {error}")))?
        else {
            return Ok((
                vec![RecordedIdentity::default(); pairs.len()],
                if pairs.is_empty() {
                    Vec::new()
                } else {
                    vec!["日志没有身份侧车，按路径兼容恢复".to_owned()]
                },
            ));
        };
        let contents = String::from_utf8(bytes).map_err(|error| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("身份侧车无法读取: {error}"),
            )
        })?;
        let mut records = Vec::new();
        for line in contents.lines().filter(|line| !line.is_empty()) {
            let parsed: io::Result<(PathBuf, PathBuf, RecordedIdentity)> = (|| {
                let value: serde_json::Value = serde_json::from_str(line)?;
                if value["version"].as_u64() != Some(1) {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "身份记录版本无法解释",
                    ));
                }
                let old = PathBuf::from(value["old"].as_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "身份记录缺少 old")
                })?);
                let new = PathBuf::from(value["new"].as_str().ok_or_else(|| {
                    io::Error::new(io::ErrorKind::InvalidData, "身份记录缺少 new")
                })?);
                let identity = if value["legacy"].as_bool() == Some(true)
                    && value.get("identity") == Some(&serde_json::Value::Null)
                {
                    None
                } else {
                    let values: Vec<u64> = serde_json::from_value(value["identity"].clone())?;
                    Some(Identity::from_components(&values).ok_or_else(|| {
                        io::Error::new(io::ErrorKind::InvalidData, "身份记录格式无效")
                    })?)
                };
                let absolute_paths = value
                    .get("absolute_paths")
                    .cloned()
                    .map(serde_json::from_value)
                    .transpose()?;
                Ok((
                    old,
                    new,
                    RecordedIdentity {
                        identity,
                        absolute_paths,
                    },
                ))
            })();
            match parsed {
                Ok(record) => records.push(record),
                Err(error) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        format!("身份侧车格式损坏: {error}"),
                    ));
                }
            }
        }
        let mut found = vec![RecordedIdentity::default(); pairs.len()];
        let mut matched = vec![false; pairs.len()];
        let mut cursor = records.len();
        for index in (0..pairs.len()).rev() {
            if let Some(position) = records[..cursor]
                .iter()
                .rposition(|(old, new, _)| (&pairs[index].0, &pairs[index].1) == (old, new))
            {
                found[index] = std::mem::take(&mut records[position].2);
                matched[index] = true;
                cursor = position;
            }
        }
        if matched.contains(&false) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "身份侧车缺少对应记录",
            ));
        }
        let warnings = if found.iter().any(|record| record.identity.is_none()) {
            vec!["旧日志兼容方式：缺少身份数据的记录按路径恢复".to_owned()]
        } else {
            Vec::new()
        };
        Ok((found, warnings))
    }

    pub(crate) fn begin_checked_session(&self, reset: bool) -> io::Result<CheckedSession> {
        self.begin_locked_session(reset, self.lock_operation()?)
    }

    pub(crate) fn begin_locked_session(
        &self,
        reset: bool,
        operation: LockedFile,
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
        let mut last = lock_log(open_log(&self.last_path, false)?)?;
        let error = Some(open_log(&self.error_path, true)?);
        let mut history = open_log(&self.history_path, true)?;
        // Validate existing undo state and identity sidecar before archiving, rotating, or resetting.
        drop(open_existing_log(&self.undo_path)?);
        let identity_exists = open_existing_log(&self.identity_path)?.is_some();
        let (legacy_history, legacy_last) = if identity_exists {
            (Vec::new(), Vec::new())
        } else {
            (
                read_pairs_checked(&self.history_path)?,
                read_pairs_checked(&self.last_path)?,
            )
        };
        let archived_session = if reset {
            self.prepare_new_session()?
        } else {
            None
        };
        let mut rotated = false;
        if history.metadata()?.len() > ROTATE_BYTES {
            drop(history);
            self.rotate()?;
            rotated = true;
            history = open_log(&self.history_path, true)?;
        }
        let mut identity = open_log(&self.identity_path, true)?;
        let mut legacy_backfilled = 0usize;
        if !identity_exists {
            let suffix = legacy_history
                .len()
                .checked_sub(legacy_last.len())
                .filter(|&start| legacy_history[start..] == legacy_last);
            for (old, new) in &legacy_history {
                write_legacy_identity(&mut identity, old, new)?;
                legacy_backfilled += 1;
            }
            if suffix.is_none() {
                for (old, new) in &legacy_last {
                    write_legacy_identity(&mut identity, old, new)?;
                    legacy_backfilled += 1;
                }
            }
        }
        if reset {
            last.file.set_len(0)?;
            self.finish_new_session()?;
        } else {
            last.file.seek(SeekFrom::End(0))?;
        }
        crate::debug_event!(
            "core.journal",
            "begin_locked_session status=ok dir={:?} reset={} archived_session={:?} rotated={} legacy_backfilled={}",
            self.log_dir.display(),
            reset,
            archived_session,
            rotated,
            legacy_backfilled
        );
        Ok(CheckedSession {
            _operation: operation,
            last: Some(last),
            history: Some(history),
            error,
            error_path: self.error_path.clone(),
            identity: Some(identity),
            restore: None,
        })
    }

    pub(crate) fn begin_restore_locked_session(
        &self,
        operation: LockedFile,
    ) -> io::Result<CheckedSession> {
        let state = self.read_undo_state()?;
        Ok(CheckedSession {
            _operation: operation,
            last: None,
            history: None,
            error: Some(open_log(&self.error_path, true)?),
            error_path: self.error_path.clone(),
            identity: None,
            restore: Some(RestoreLog {
                state,
                log_dir: self.log_dir.clone(),
                undo_path: self.undo_path.clone(),
            }),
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
    last: Option<LockedFile>,
    history: Option<File>,
    error: Option<File>,
    error_path: PathBuf,
    identity: Option<File>,
    restore: Option<RestoreLog>,
    // Release the operation lock only after all session files have closed.
    _operation: LockedFile,
}

struct RestoreLog {
    state: UndoState,
    log_dir: PathBuf,
    undo_path: PathBuf,
}

impl CheckedSession {
    #[cfg(test)]
    pub(crate) fn make_last_read_only_for_test(&mut self) {
        self.last = None;
        let file = File::open(self.error_path.with_file_name("last.log")).unwrap();
        self.last = Some(lock_log(file).unwrap());
    }

    #[cfg(test)]
    pub(crate) fn make_history_read_only_for_test(&mut self) {
        self.history = Some(File::open(self.error_path.with_file_name("history.log")).unwrap());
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
        let mut record = serde_json::json!({
            "version": 1,
            "old": old.to_str().expect("validated log path"),
            "new": actual.to_str().expect("validated log path"),
            "identity": identity.components(),
        });
        if old.is_relative() || actual.is_relative() {
            record["absolute_paths"] = serde_json::to_value(AbsolutePaths::try_from([
                std::path::absolute(old)?,
                std::path::absolute(actual)?,
            ])?)?;
        }
        write_line(
            self.identity
                .as_mut()
                .expect("forward identity log is open"),
            &format!("{}\n", record),
        )?;
        self.record_paths(old, actual)
    }

    fn record_paths(&mut self, old: &Path, actual: &Path) -> io::Result<()> {
        let line = record_line(old, actual)?;
        let mut errors = Vec::new();
        for (name, file) in [
            ("last.log", self.last.as_mut().map(|last| &mut last.file)),
            ("history.log", self.history.as_mut()),
        ] {
            if let Some(file) = file
                && let Err(error) = write_line(file, &line)
            {
                errors.push(format!("{name}: {error}"));
            }
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(io::Error::other(errors.join("; ")))
        }
    }

    fn record_legacy_paths(&mut self, old: &Path, new: &Path) -> io::Result<()> {
        record_line(old, new)?;
        write_legacy_identity(
            self.identity
                .as_mut()
                .expect("forward identity log is open"),
            old,
            new,
        )?;
        self.record_paths(old, new)
    }

    pub(crate) fn is_restore(&self) -> bool {
        self.restore.is_some()
    }

    pub(crate) fn record_restore(&mut self, entry: RestoreEntryRef) -> io::Result<()> {
        let restore = self.restore.as_mut().expect("restore state is present");
        let position = restore
            .state
            .sessions
            .iter()
            .position(|session| session.id == entry.session_id)
            .ok_or_else(|| io::Error::other("撤销状态缺少当前会话"))?;
        let entries = &mut restore.state.sessions[position].entries;
        let previous_len = entries.len();
        entries.retain(|candidate| candidate.id != entry.entry_id);
        if entries.len() == previous_len {
            return Err(io::Error::other("恢复记录与撤销状态不匹配"));
        }
        if entries.is_empty() {
            restore.state.sessions.remove(position);
        }
        restore.state.cursor = restore
            .state
            .sessions
            .last()
            .map_or(UndoCursor::Done, |session| UndoCursor::Session(session.id));
        write_undo_state(&restore.log_dir, &restore.undo_path, &restore.state)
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

fn write_legacy_identity(file: &mut File, old: &Path, new: &Path) -> io::Result<()> {
    let record = serde_json::json!({
        "version": 1, "old": old, "new": new, "identity": null, "legacy": true,
    });
    write_line(file, &format!("{record}\n"))
}

fn parse_undo_state(bytes: Option<&[u8]>) -> io::Result<UndoState> {
    let Some(bytes) = bytes else {
        return Ok(UndoState::default());
    };
    let state: UndoState = serde_json::from_slice(bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("撤销身份数据校验失败，恢复已中止，文件移动数 0: {error}"),
        )
    })?;
    if state.version != UNDO_VERSION
        || state.next_session_id == 0
        || state
            .sessions
            .iter()
            .any(|session| session.id >= state.next_session_id)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "撤销身份数据校验失败，恢复已中止，文件移动数 0: 撤销状态版本或会话编号无效",
        ));
    }
    if state
        .sessions
        .iter()
        .flat_map(|session| &session.entries)
        .any(|entry| {
            entry
                .identity
                .is_some_and(|values| Identity::from_components(&values).is_none())
                || (entry.identity.is_none() && entry.legacy_identity == Some(false))
        })
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "撤销身份数据校验失败，恢复已中止，文件移动数 0: 身份记录格式无效",
        ));
    }
    Ok(state)
}

fn write_undo_state(log_dir: &Path, path: &Path, state: &UndoState) -> io::Result<()> {
    drop(open_existing_log(path)?);
    let mut json = serde_json::to_vec_pretty(state)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    json.push(b'\n');
    let mut temporary = tempfile::Builder::new()
        .prefix(".onomedit-undo-")
        .tempfile_in(log_dir)?;
    temporary.write_all(&json)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn open_existing_log(path: &Path) -> io::Result<Option<File>> {
    let mut options = OpenOptions::new();
    options.read(true);
    log_read_options(&mut options);
    match options.open(path) {
        Ok(file) => {
            check_log_file(&file)?;
            Ok(Some(file))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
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

pub(crate) fn check_source_log_safety(source: &Path) -> io::Result<()> {
    check_source_text(source)?;
    if source.is_relative() {
        check_source_text(&std::path::absolute(source)?)?;
    }
    Ok(())
}

fn check_source_text(source: &Path) -> io::Result<()> {
    let text = source
        .to_str()
        .ok_or_else(|| io::Error::other("路径无法编码为 UTF-8"))?;
    if text.contains(['\0', '\r', '\n']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "源路径包含换行符或 NUL，无法安全写入日志",
        ));
    }
    Ok(())
}

pub(crate) fn check_target_log_safety(target: &Path) -> io::Result<()> {
    let text = target
        .to_str()
        .ok_or_else(|| io::Error::other("路径无法编码为 UTF-8"))?;
    if text.contains(['\0', '\r', '\n']) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "目标路径包含换行符或 NUL，无法安全写入日志",
        ));
    }
    if text.contains(SEPARATOR) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("目标路径包含日志分隔符 {SEPARATOR}，无法安全写入日志"),
        ));
    }
    if target.is_relative() {
        check_source_text(&std::path::absolute(target)?)?;
    }
    Ok(())
}

fn record_line(old: &Path, new: &Path) -> io::Result<String> {
    check_source_log_safety(old)?;
    check_target_log_safety(new)?;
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
    let Some(mut file) = open_existing_log(path)? else {
        return Ok(None);
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(Some(bytes))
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

    #[cfg(unix)]
    #[test]
    fn session_unlocks_even_when_descriptors_are_inherited() {
        let dir = tempfile::tempdir().unwrap();
        let log = RenameLogger::new(dir.path());
        let session = log.begin_checked_session(true).unwrap();
        // Duplicates share the same flock as descriptors inherited across fork.
        let _operation = session._operation.file.try_clone().unwrap();
        let _last = session.last.as_ref().unwrap().file.try_clone().unwrap();
        assert!(matches!(
            log.lock_operation(),
            Err(error) if error.kind() == io::ErrorKind::WouldBlock
        ));
        drop(session);
        log.begin_checked_session(false).unwrap();
    }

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
        let (identities, warnings) = logger.read_identities(&logger.read_last()).unwrap();
        assert!(warnings.is_empty());
        assert!(identities[0].identity.is_some());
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

        for redirected_name in [
            "last.log",
            "history.log",
            "error.log",
            "identity.jsonl",
            "undo.json",
        ] {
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
    fn relative_undo_rejects_invalid_absolute_paths_and_changed_confirmation_base() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let relative = dir
            .path()
            .strip_prefix(std::env::current_dir().unwrap())
            .unwrap();
        let logger = RenameLogger::new(dir.path().join("log"));
        let old = relative.join("before");
        let new = relative.join("after");
        fs::write(&old, "payload").unwrap();
        crate::Renamer::run_checked(&[crate::RenamePair::new(&old, &new)], Some(logger.clone()))
            .unwrap();
        let mut snapshot = logger.snapshot(false).unwrap();
        assert_eq!(
            snapshot.relative_base.as_deref(),
            Some(std::env::current_dir().unwrap().as_path())
        );
        // Simulate a different working directory without changing the test process.
        snapshot.relative_base = Some(dir.path().to_owned());
        assert!(crate::pipeline::restore_snapshot(&logger, &snapshot, None).is_err());
        let mut record: serde_json::Value =
            serde_json::from_slice(&fs::read(&logger.identity_path).unwrap()).unwrap();
        record["absolute_paths"][0] = serde_json::json!("relative");
        fs::write(&logger.identity_path, serde_json::to_vec(&record).unwrap()).unwrap();
        assert!(logger.snapshot(false).is_err());
        assert!(!old.exists());
        assert_eq!(fs::read(&new).unwrap(), b"payload");
        assert_eq!(logger.read_last(), [(old, new)]);
    }

    #[test]
    fn corrupted_identity_sidecar_aborts_validation() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path());
        let pair = (PathBuf::from("old"), PathBuf::from("new"));
        fs::write(&logger.identity_path, "{broken json}\n").unwrap();
        let error = logger
            .read_identities(std::slice::from_ref(&pair))
            .unwrap_err();
        assert!(error.to_string().contains("格式损坏"));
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
        let (identities, warnings) = logger.read_identities(&logger.read_last()).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(identities.len(), 2);
        assert_ne!(identities[0].identity, identities[1].identity);
    }

    #[test]
    fn unsafe_logs_reject_directories_and_hard_links_before_resetting_last() {
        for name in [
            "last.log",
            "history.log",
            "error.log",
            "identity.jsonl",
            "undo.json",
        ] {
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
        log.identity = Some(File::open(&logger.identity_path).unwrap());
        assert!(log.record(Path::new("old"), &target).is_err());
        drop(log);
        assert!(logger.read_last().is_empty());
        assert!(logger.read_history().is_empty());
    }

    #[test]
    fn new_session_archive_is_idempotent_across_interruptions() {
        for clear_before_retry in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(&logger.last_path, "a<-->b\n").unwrap();

            logger.prepare_new_session().unwrap();
            let state = logger.read_undo_state().unwrap();
            assert_eq!(state.sessions.len(), 1);
            assert_eq!(state.cursor, UndoCursor::Session(1));

            if clear_before_retry {
                fs::write(&logger.last_path, "").unwrap();
            }
            logger.prepare_new_session().unwrap();
            let state = logger.read_undo_state().unwrap();
            assert_eq!(state.sessions.len(), 1);
            assert_eq!(state.next_session_id, 2);

            fs::write(&logger.last_path, "").unwrap();
            logger.finish_new_session().unwrap();
            assert_eq!(logger.read_undo_state().unwrap().cursor, UndoCursor::Last);
        }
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
        let (identities, warnings) = logger.read_identities(&logger.read_last()).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(identities.len(), 1);
        assert_eq!(identities[0].identity, entry_identity(&b).unwrap());
        assert!(logger.log_dir.join("history.1.log").exists());
    }

    #[test]
    fn clear_history_removes_only_history_targets_and_preserves_lock_and_directory() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        let targets = [
            "last.log",
            "history.log",
            "history.1.log",
            "history.2.log",
            "history.3.log",
            "history.4.log",
            "history.5.log",
            "error.log",
            "identity.jsonl",
            "undo.json",
        ];
        for name in targets {
            fs::write(logger.log_dir.join(name), "data").unwrap();
        }
        let lock = logger.log_dir.join("operation.lock");
        fs::write(&lock, "lock-data").unwrap();
        fs::write(logger.log_dir.join("unrelated.txt"), "keep").unwrap();

        logger.clear_history().unwrap();

        for name in targets {
            assert!(!logger.log_dir.join(name).exists(), "{name} remains");
        }
        assert_eq!(fs::read(&lock).unwrap(), b"lock-data");
        assert_eq!(
            fs::read(logger.log_dir.join("unrelated.txt")).unwrap(),
            b"keep"
        );
        assert!(logger.log_dir.is_dir());
    }

    #[test]
    fn clear_history_succeeds_when_targets_are_missing() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        logger.clear_history().unwrap();
        assert!(logger.log_dir.is_dir());
        assert!(logger.log_dir.join("operation.lock").is_file());
    }

    #[test]
    fn clear_history_error_names_failing_target_path() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::create_dir(logger.log_dir.join("last.log")).unwrap();
        let error = logger.clear_history().unwrap_err();
        assert!(
            error
                .to_string()
                .contains(&logger.last_path.display().to_string())
        );
    }

    #[test]
    fn write_undo_state_does_not_create_empty_file_on_write_failure() {
        let root = tempfile::tempdir().unwrap();
        let missing_dir = root.path().join("missing-dir");
        let undo_path = root.path().join("undo.json");
        let error = write_undo_state(&missing_dir, &undo_path, &UndoState::default()).unwrap_err();
        assert_eq!(error.kind(), io::ErrorKind::NotFound);
        assert!(
            !undo_path.exists(),
            "failed undo write must not leave a 0-byte undo.json"
        );
    }

    #[test]
    fn legacy_history_larger_than_rotate_bytes_is_archived_before_rotation() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        let mut content = String::new();
        let mut expected_count = 0usize;
        while content.len() <= ROTATE_BYTES as usize {
            content.push_str(&format!(
                "old_{expected_count:06}_padding_text.txt<-->new_{expected_count:06}_padding_text.txt\n"
            ));
            expected_count += 1;
        }
        fs::write(&logger.history_path, &content).unwrap();

        let session = logger.begin_checked_session(true).unwrap();
        drop(session);

        assert!(logger.log_dir.join("history.1.log").exists());
        let snapshot = logger.snapshot(true).unwrap();
        assert_eq!(snapshot.entries().len(), expected_count);
        assert_eq!(
            snapshot.entries().first().unwrap(),
            &(
                PathBuf::from("old_000000_padding_text.txt"),
                PathBuf::from("new_000000_padding_text.txt")
            )
        );
    }

    #[test]
    fn record_line_rejects_separator_in_target_and_newlines() {
        assert!(record_line(Path::new("old<-->.txt"), Path::new("new.txt")).is_ok());
        assert!(record_line(Path::new("old.txt"), Path::new("bad<-->target.txt")).is_err());
        assert!(record_line(Path::new("old.txt"), Path::new("bad\ntarget.txt")).is_err());
        assert!(record_line(Path::new("old.txt"), Path::new("bad\rtarget.txt")).is_err());
        assert!(record_line(Path::new("bad\nold.txt"), Path::new("new.txt")).is_err());
    }

    #[test]
    fn snapshot_rejects_hard_linked_log_files() {
        for name in ["last.log", "history.log", "identity.jsonl", "undo.json"] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            let external = root.path().join("external");
            fs::write(&external, "a<-->b\n").unwrap();
            fs::hard_link(&external, logger.log_dir.join(name)).unwrap();
            assert!(logger.snapshot(true).is_err(), "{name}");
        }
    }

    #[test]
    fn partial_indexes_preserves_ascending_order_for_duplicate_lines() {
        let pairs = vec![
            (PathBuf::from("a.txt"), PathBuf::from("b.txt")),
            (PathBuf::from("c.txt"), PathBuf::from("d.txt")),
            (PathBuf::from("a.txt"), PathBuf::from("b.txt")),
        ];
        let lines = vec![
            format!("a.txt{SEPARATOR}b.txt"),
            format!("a.txt{SEPARATOR}b.txt"),
        ];
        assert_eq!(partial_indexes(&pairs, &lines).unwrap(), vec![0, 2]);
    }

    #[test]
    fn snapshot_all_history_falls_back_to_last_log_when_history_is_empty() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(&logger.last_path, format!("a.txt{SEPARATOR}b.txt\n")).unwrap();

        let snapshot = logger.snapshot(true).unwrap();
        assert_eq!(
            snapshot.entries(),
            &[(PathBuf::from("a.txt"), PathBuf::from("b.txt"))]
        );
    }

    #[test]
    fn archive_last_preserves_non_suffix_legacy_history_before_last() {
        for via_begin_session in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(
                &logger.history_path,
                format!("old1.txt{SEPARATOR}mid1.txt\nold2.txt{SEPARATOR}mid2.txt\n"),
            )
            .unwrap();
            fs::write(
                &logger.last_path,
                format!("latest.txt{SEPARATOR}final.txt\n"),
            )
            .unwrap();

            if via_begin_session {
                let session = logger.begin_checked_session(true).unwrap();
                drop(session);
            } else {
                let id = logger.import_last_for_restore().unwrap();
                assert_eq!(id, 2);
            }

            let state = logger.read_undo_state().unwrap();
            assert_eq!(state.sessions.len(), 2);
            assert!(state.sessions[0].legacy_history);
            assert!(!state.sessions[1].legacy_history);
            assert_eq!(
                state.sessions[0]
                    .entries
                    .iter()
                    .map(|e| (e.old.clone(), e.new.clone()))
                    .collect::<Vec<_>>(),
                vec![
                    (PathBuf::from("old1.txt"), PathBuf::from("mid1.txt")),
                    (PathBuf::from("old2.txt"), PathBuf::from("mid2.txt")),
                ]
            );
            assert_eq!(
                state.sessions[1]
                    .entries
                    .iter()
                    .map(|e| (e.old.clone(), e.new.clone()))
                    .collect::<Vec<_>>(),
                vec![(PathBuf::from("latest.txt"), PathBuf::from("final.txt"))]
            );

            // Non-legacy session omits `legacy_history` in undo.json.
            let raw: serde_json::Value =
                serde_json::from_slice(&fs::read(&logger.undo_path).unwrap()).unwrap();
            assert_eq!(raw["sessions"][0]["legacy_history"], true);
            assert!(raw["sessions"][1].get("legacy_history").is_none());

            let snapshot = logger.snapshot(true).unwrap();
            assert_eq!(snapshot.entries().len(), 3);
            assert!(snapshot.is_legacy_history_session(1, None));
            assert!(!snapshot.is_legacy_history_session(2, None));
        }
    }

    #[test]
    fn check_source_log_safety_rejects_newlines_and_nul_but_allows_separator() {
        assert!(check_source_log_safety(Path::new("normal.txt")).is_ok());
        assert!(check_source_log_safety(Path::new("old<-->.txt")).is_ok());
        for bad in ["Icon\r", "bad\nname.txt", "bad\0name.txt"] {
            let error = check_source_log_safety(Path::new(bad)).unwrap_err();
            assert_eq!(error.kind(), io::ErrorKind::InvalidInput, "{bad:?}");
            assert_eq!(
                error.to_string(),
                "源路径包含换行符或 NUL，无法安全写入日志",
                "{bad:?}"
            );
        }
        #[cfg(unix)]
        {
            use std::os::unix::ffi::OsStrExt;
            let raw = std::ffi::OsStr::from_bytes(b"bad\xffname");
            let error = check_source_log_safety(Path::new(raw)).unwrap_err();
            assert_eq!(error.to_string(), "路径无法编码为 UTF-8");
        }
    }
}
