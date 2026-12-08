use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::absolute_path::{self, Source};
use crate::absolute_rename::MovePlan;
use crate::collection::{self, path_key};
use crate::config::Config;
use crate::diff::{diff_text, levenshtein};
use crate::edit_file::{EditFile, EditFileError};
use crate::journal::{
    CheckedSession, RenameLogger, RestoreEntryRef, RestoreSnapshot, partial_indexes,
};
use crate::native_move::{Identity, entry_identity, occupied, rename_no_replace};
use crate::path::{PathItem, PathType};
use crate::rules;
use crate::safe_name::{sanitize_name, unique_path};
use crate::template::{EnvContext, EnvVars};

pub use crate::model::{DuplicateTargetError, PipelineError, RenamePair, RenameResult};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreviewRow {
    pub old: PathBuf,
    pub new: PathBuf,
    pub diff: String,
    pub distance: usize,
}

#[derive(Debug, Clone, Default)]
pub struct PipelineOutcome {
    pub result: RenameResult,
    pub pairs: Vec<RenamePair>,
    pub preview: Option<Vec<PreviewRow>>,
    pub dry_run: bool,
    pub temp_path: PathBuf,
}

pub struct PlanSession {
    pub items: Vec<PathItem>,
    edit_file: Option<EditFile>,
    absolute_sources: Option<Vec<Source>>,
    source_identities: Option<HashMap<PathBuf, Identity>>,
}

#[derive(Debug, Clone, Default)]
pub struct IdentitySnapshot(HashMap<PathBuf, Identity>);

impl IdentitySnapshot {
    pub fn for_pairs(&self, pairs: &[RenamePair]) -> Self {
        Self(
            pairs
                .iter()
                .filter_map(|pair| {
                    self.0
                        .get(&pair.old)
                        .copied()
                        .map(|identity| (pair.old.clone(), identity))
                })
                .collect(),
        )
    }
}

impl PlanSession {
    pub fn edit_path(&self) -> &Path {
        self.edit_file
            .as_ref()
            .map_or_else(|| Path::new(""), EditFile::path)
    }

    pub fn signature(&self) -> Result<crate::edit_file::Signature, EditFileError> {
        self.edit_file
            .as_ref()
            .ok_or_else(|| io::Error::other("未创建编辑文件"))?
            .signature()
    }

    pub fn identity_snapshot(&self) -> IdentitySnapshot {
        IdentitySnapshot(self.source_identities.clone().unwrap_or_default())
    }
}

pub struct RenamePipeline {
    pub config: Config,
    pub clipboard_text: Option<String>,
    pub recursive: bool,
    absolute: bool,
}

impl RenamePipeline {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            clipboard_text: None,
            recursive: false,
            absolute: false,
        }
    }

    pub fn with_clipboard_text(mut self, clipboard_text: Option<String>) -> Self {
        self.clipboard_text = clipboard_text;
        self
    }

    pub fn with_recursive(mut self, recursive: bool) -> Self {
        self.recursive = recursive;
        self
    }

    pub fn with_absolute(mut self, absolute: bool) -> Self {
        self.absolute = absolute;
        self
    }

    pub fn prepare(&self, raw_paths: &[String]) -> Result<PlanSession, PipelineError> {
        let cwd = if self.absolute {
            if self.config.path_type != PathType::Full {
                return Err(PipelineError::AbsoluteRequiresFull);
            }
            for (index, raw) in raw_paths.iter().enumerate() {
                let path = Path::new(raw);
                absolute_path::check_source_input(path).map_err(|error| {
                    PipelineError::Absolute(absolute_path::row_error(
                        index + 1,
                        path,
                        Path::new(""),
                        error,
                    ))
                })?;
            }
            Some(std::env::current_dir()?)
        } else {
            None
        };
        let paths = if self.absolute {
            collection::collect_absolute_paths(raw_paths, self.recursive)
        } else {
            collection::collect_paths(raw_paths, self.recursive)
        };
        if paths.is_empty() {
            return Err(PipelineError::NoFiles);
        }
        if paths.iter().any(|path| path.to_str().is_none()) {
            return Err(PipelineError::NonUtf8Path);
        }
        let mut items: Vec<PathItem> = paths.into_iter().map(PathItem::new).collect();
        if self.config.expand_subdirs {
            items = collection::expand(items, self.config.subdirs_depth, self.absolute);
        }
        if items.iter().any(|item| item.full().to_str().is_none()) {
            return Err(PipelineError::NonUtf8Path);
        }
        items = collection::filter(items, &self.config.exclude, self.absolute);
        let mut sources = HashMap::new();
        if let Some(cwd) = cwd {
            let mut seen = HashSet::new();
            let mut absolute_items = Vec::new();
            for (index, item) in items.into_iter().enumerate() {
                let source = Source::read(item.full(), &cwd).map_err(|error| {
                    PipelineError::Absolute(absolute_path::row_error(
                        index + 1,
                        item.full(),
                        Path::new(""),
                        error,
                    ))
                })?;
                if seen.insert(source.key()) {
                    absolute_items.push(PathItem::with_directory_hint(&source.path, item.is_dir()));
                    sources.insert(source.path.clone(), source);
                }
            }
            items = absolute_items;
        } else {
            items = collection::dedupe_items(items);
        }
        items = collection::filter_overlapping_directories(items);
        items = collection::sort_items(items, &self.config.sort_by, self.config.sort_reverse);
        if items.is_empty() {
            return Err(PipelineError::NoFilesAfterExclude);
        }
        let source_identities = if self.absolute {
            None
        } else {
            Some(
                items
                    .iter()
                    .map(|item| {
                        entry_identity(item.full())?
                            .map(|identity| (item.full().to_owned(), identity))
                            .ok_or_else(|| {
                                io::Error::new(io::ErrorKind::NotFound, "源目录项不存在")
                            })
                    })
                    .collect::<io::Result<HashMap<_, _>>>()?,
            )
        };
        let temp_dir = (!self.config.temp_dir.is_empty()).then(|| Path::new(&self.config.temp_dir));
        let edit_file = if self.absolute && !self.config.open_editor {
            None
        } else {
            Some(EditFile::create(&items, self.config.path_type, temp_dir)?)
        };
        let absolute_sources = self.absolute.then(|| {
            items
                .iter()
                .map(|item| {
                    sources
                        .remove(item.full())
                        .expect("snapshot for each selected entry")
                })
                .collect()
        });
        Ok(PlanSession {
            items,
            edit_file,
            absolute_sources,
            source_identities,
        })
    }

    pub fn finish_plan(&self, session: &PlanSession) -> Result<Vec<RenamePair>, PipelineError> {
        let absolute = session.absolute_sources.is_some();
        let path_type = if absolute {
            PathType::Full
        } else {
            self.config.path_type
        };
        let lines = if let Some(edit_file) = &session.edit_file {
            edit_file.read_lines(session.items.len())?
        } else {
            session
                .items
                .iter()
                .map(|item| item.serialize(PathType::Full))
                .collect()
        };
        let edited: Vec<PathBuf> = session
            .items
            .iter()
            .zip(lines)
            .map(|(item, line)| item.with_field(path_type, &line))
            .collect();
        if absolute {
            self.plan_absolute(&session.items, &edited)
        } else {
            Ok(self.plan(&session.items, &edited))
        }
    }

    fn plan_absolute(
        &self,
        items: &[PathItem],
        edited: &[PathBuf],
    ) -> Result<Vec<RenamePair>, PipelineError> {
        let mut environment = EnvVars::default();
        items
            .iter()
            .zip(edited)
            .enumerate()
            .map(|(index, (item, edited))| {
                let mut full = edited.clone();
                let operation = (|| {
                    absolute_path::target(&full, false)?;
                    if self.config.apply_rules && self.config.enable_auto_rules {
                        for rule in &self.config.auto_rules {
                            let current = PathItem::with_directory_hint(&full, item.is_dir());
                            let value = rules::apply(&current.field(rule.scope), rule);
                            if rule.scope != PathType::Full {
                                absolute_path::check_name_segment(&value)?;
                                if cfg!(windows) && value.contains(':') {
                                    return Err(io::Error::other(
                                        "路径包含 Windows 备用数据流分隔符",
                                    ));
                                }
                            }
                            full = current.with_field(rule.scope, &value);
                            absolute_path::target(&full, false)?;
                        }
                    }
                    let current = PathItem::with_directory_hint(&full, item.is_dir());
                    let mut name = current.name();
                    if self.config.apply_rules && self.config.enable_envvars {
                        let context = EnvContext {
                            file: item.serialize(PathType::Full),
                            clip_text: self.clipboard_text.clone(),
                        };
                        name = environment.expand(&name, Some(&context));
                        absolute_path::check_name_segment(&name)?;
                        if matches!(name.as_str(), "" | "." | "..") {
                            return Err(io::Error::other("请填写完整的绝对路径和名称"));
                        }
                    }
                    if self.config.safety.sanitize {
                        name = sanitize_name(&name, "_");
                    } else if cfg!(windows) && name.contains(':') {
                        return Err(io::Error::other("路径包含 Windows 备用数据流分隔符"));
                    }
                    full = current.directory().join(name);
                    absolute_path::target(&full, true)
                })();
                operation
                    .map(|new| RenamePair::new(item.full(), new))
                    .map_err(|error| {
                        PipelineError::Absolute(absolute_path::row_error(
                            index + 1,
                            item.full(),
                            &full,
                            error,
                        ))
                    })
            })
            .collect()
    }

    pub fn plan(&self, items: &[PathItem], edited: &[PathBuf]) -> Vec<RenamePair> {
        let mut environment = EnvVars::default();
        items
            .iter()
            .zip(edited)
            .map(|(item, edited)| {
                let mut full = edited.clone();
                if self.config.apply_rules {
                    if self.config.enable_auto_rules {
                        for rule in &self.config.auto_rules {
                            let current =
                                PathItem::with_directory_hint(&full, item.full().is_dir());
                            let value = rules::apply(&current.field(rule.scope), rule);
                            full = current.with_field(rule.scope, &value);
                        }
                    }
                    if self.config.enable_envvars {
                        let current = PathItem::with_directory_hint(&full, item.full().is_dir());
                        let context = EnvContext {
                            file: item.full().to_string_lossy().into_owned(),
                            clip_text: self.clipboard_text.clone(),
                        };
                        let name = environment.expand(&current.name(), Some(&context));
                        full = current.directory().join(name);
                    }
                }
                if self.config.safety.sanitize {
                    let current = PathItem::with_directory_hint(&full, item.full().is_dir());
                    let name = if self.config.path_type == PathType::Stem {
                        let stem = sanitize_name(&current.stem(), "_");
                        sanitize_name(&format!("{stem}{}", current.ext()), "_")
                    } else {
                        sanitize_name(&current.name(), "_")
                    };
                    full = current.directory().join(name);
                }
                RenamePair::new(item.full(), full)
            })
            .collect()
    }

    pub fn run_direct(
        &self,
        raw_paths: &[String],
        dry_run: bool,
        logger: Option<RenameLogger>,
    ) -> Result<PipelineOutcome, PipelineError> {
        let session = self.prepare(raw_paths)?;
        self.complete(session, dry_run, logger)
    }

    pub fn complete(
        &self,
        mut session: PlanSession,
        dry_run: bool,
        logger: Option<RenameLogger>,
    ) -> Result<PipelineOutcome, PipelineError> {
        let temp_path = session.edit_path().to_owned();
        let pairs = self.finish_plan(&session)?;
        check_duplicate_targets(&pairs)?;
        let absolute_plan = session
            .absolute_sources
            .take()
            .map(|sources| MovePlan::build(sources, &pairs, logger.as_ref()))
            .transpose()?;
        let source_identities = session.source_identities.take();
        drop(session);
        if dry_run {
            let preview = (self.config.preview.diff || self.config.preview.distance)
                .then(|| preview_rows(&pairs, &self.config));
            return Ok(PipelineOutcome {
                pairs,
                preview,
                dry_run: true,
                temp_path,
                ..PipelineOutcome::default()
            });
        }
        let result = if let Some(plan) = absolute_plan {
            plan.execute(true)?
        } else {
            let checked = logger
                .as_ref()
                .map(|log| log.begin_checked_session(true))
                .transpose()?;
            Renamer::run_checked_with_snapshot_and_log(
                pairs.as_slice(),
                checked,
                source_identities,
            )?
        };
        Ok(PipelineOutcome {
            result,
            pairs,
            temp_path,
            ..PipelineOutcome::default()
        })
    }
}

pub fn preview_rows(pairs: &[RenamePair], config: &Config) -> Vec<PreviewRow> {
    pairs
        .iter()
        .map(|pair| {
            let old = pair.old.to_string_lossy();
            let new = pair.requested_new.to_string_lossy();
            PreviewRow {
                old: pair.old.clone(),
                new: pair.requested_new.clone(),
                diff: if config.preview.diff {
                    diff_text(&old, &new)
                } else {
                    String::new()
                },
                distance: if config.preview.distance {
                    levenshtein(&old, &new)
                } else {
                    0
                },
            }
        })
        .collect()
}

pub fn find_duplicate_targets(pairs: &[RenamePair]) -> Vec<(PathBuf, Vec<PathBuf>)> {
    let mut groups: Vec<(PathBuf, Vec<PathBuf>)> = Vec::new();
    let mut indexes = HashMap::new();
    for pair in pairs {
        if pair.old == pair.requested_new {
            continue;
        }
        let key = path_key(&pair.requested_new);
        let index = *indexes.entry(key).or_insert_with(|| {
            groups.push((pair.requested_new.clone(), Vec::new()));
            groups.len() - 1
        });
        groups[index].1.push(pair.old.clone());
    }
    groups.retain(|(_, sources)| sources.len() > 1);
    groups
}

pub struct Renamer {
    logger: Option<RenameLogger>,
    checked_log: Option<crate::journal::CheckedSession>,
    expected_identities: Option<HashMap<PathBuf, Identity>>,
    restore_identities: Option<Vec<Option<Identity>>>,
    restore_entry_refs: Option<Vec<RestoreEntryRef>>,
    temp_sequence: usize,
}

impl Renamer {
    pub fn new(logger: Option<RenameLogger>) -> Self {
        Self {
            logger,
            checked_log: None,
            expected_identities: None,
            restore_identities: None,
            restore_entry_refs: None,
            temp_sequence: 0,
        }
    }

    pub(crate) fn with_checked_log(log: Option<crate::journal::CheckedSession>) -> Self {
        Self {
            logger: None,
            checked_log: log,
            expected_identities: None,
            restore_identities: None,
            restore_entry_refs: None,
            temp_sequence: 0,
        }
    }

    fn with_checked_log_and_identities(
        log: Option<crate::journal::CheckedSession>,
        expected_identities: Option<HashMap<PathBuf, Identity>>,
    ) -> Self {
        Self {
            logger: None,
            checked_log: log,
            expected_identities,
            restore_identities: None,
            restore_entry_refs: None,
            temp_sequence: 0,
        }
    }

    pub fn run(self, pairs: &[RenamePair]) -> Result<RenameResult, DuplicateTargetError> {
        self.run_with_move(pairs, rename_ensure_parent)
    }

    fn run_with_move(
        mut self,
        pairs: &[RenamePair],
        move_entry: impl FnMut(&Path, &Path) -> io::Result<()>,
    ) -> Result<RenameResult, DuplicateTargetError> {
        check_duplicate_targets(pairs)?;
        if let Some(logger) = self.logger.take() {
            match logger.begin_checked_session(false) {
                Ok(log) => self.checked_log = Some(log),
                Err(error) => {
                    let mut result = RenameResult::default();
                    for pair in pairs {
                        result.failed.push((
                            pair.old.clone(),
                            pair.requested_new.clone(),
                            format!("日志初始化失败，未移动: {error}"),
                        ));
                    }
                    return Ok(result);
                }
            }
        }
        let mut log = self.checked_log.take();
        Ok(self.run_pairs(pairs, move_entry, log.as_mut()))
    }

    fn run_pairs(
        mut self,
        pairs: &[RenamePair],
        mut move_entry: impl FnMut(&Path, &Path) -> io::Result<()>,
        mut log: Option<&mut CheckedSession>,
    ) -> RenameResult {
        let mut result = RenameResult::default();
        let identities: Vec<_> = self.restore_identities.take().unwrap_or_else(|| {
            pairs
                .iter()
                .map(|pair| {
                    self.expected_identities
                        .as_ref()
                        .and_then(|snapshot| snapshot.get(&pair.old))
                        .copied()
                })
                .collect()
        });
        let mut pending: HashMap<String, usize> = pairs
            .iter()
            .enumerate()
            .map(|(index, pair)| (path_key(&pair.old), index))
            .collect();
        let mut removed = HashSet::new();
        let mut moved: Vec<(PathBuf, usize)> = Vec::new();

        for (index, pair) in pairs.iter().enumerate() {
            let old_key = path_key(&pair.old);
            if removed.contains(&index) {
                continue;
            }
            if pair.old == pair.requested_new {
                pending.remove(&old_key);
                result.skipped.push(pair.old.clone());
                if log.as_ref().is_some_and(|log| log.is_restore()) {
                    self.record(
                        log.as_deref_mut(),
                        index,
                        &pair.old,
                        &pair.requested_new,
                        &mut result,
                    );
                }
                continue;
            }
            let mut actual_new = pair.requested_new.clone();
            let operation = (|| -> io::Result<()> {
                check_identity(&pair.old, identities[index])?;
                if pair.old.to_str().is_none() || actual_new.to_str().is_none() {
                    return Err(io::Error::other(PipelineError::NonUtf8Path));
                }
                let new_key = path_key(&actual_new);
                if entry_identity(&actual_new)?.is_some() && pending.contains_key(&new_key) {
                    let displaced = pending.remove(&new_key).expect("checked pending key");
                    let mut temporary = self.temp_name(&actual_new);
                    loop {
                        check_identity(&actual_new, identities[displaced])?;
                        match move_entry(&actual_new, &temporary) {
                            Ok(()) => break,
                            Err(error) if occupied(&error) => {
                                temporary = self.temp_name(&actual_new);
                            }
                            Err(error) => return Err(error),
                        }
                    }
                    removed.insert(displaced);
                    moved.push((temporary, displaced));
                    if displaced == index {
                        // Case-only moves stage this source; finalize and record it below.
                        return Ok(());
                    }
                }
                loop {
                    if entry_identity(&actual_new)?.is_some() {
                        actual_new = unique_path(&pair.requested_new);
                    }
                    check_identity(&pair.old, identities[index])?;
                    match move_entry(&pair.old, &actual_new) {
                        Ok(()) => return Ok(()),
                        Err(error) if occupied(&error) => {
                            actual_new = unique_path(&pair.requested_new);
                        }
                        Err(error) => return Err(error),
                    }
                }
            })();
            pending.remove(&old_key);
            match operation {
                Ok(()) if removed.contains(&index) => {}
                Ok(()) => {
                    result.success.push((pair.old.clone(), actual_new.clone()));
                    self.record(
                        log.as_deref_mut(),
                        index,
                        &pair.old,
                        &actual_new,
                        &mut result,
                    );
                }
                Err(error) => {
                    result
                        .failed
                        .push((pair.old.clone(), actual_new.clone(), error.to_string()));
                    Self::record_error(
                        log.as_deref_mut(),
                        &format!(
                            "{} -> {}: {error}",
                            pair.old.display(),
                            actual_new.display()
                        ),
                        &mut result,
                    );
                }
            }
        }

        for (temporary, index) in moved {
            let old = pairs[index].old.clone();
            let requested = &pairs[index].requested_new;
            let mut target = requested.clone();
            let operation = loop {
                if fs::symlink_metadata(&target).is_ok() {
                    target = unique_path(requested);
                }
                let checked = check_identity(&temporary, identities[index]);
                if let Err(error) = checked {
                    break Err(error);
                }
                match move_entry(&temporary, &target) {
                    Ok(()) => break Ok(()),
                    Err(error) if occupied(&error) => target = unique_path(requested),
                    Err(error) => break Err(error),
                }
            };
            match operation {
                Ok(()) => {
                    result.success.push((old.clone(), target.clone()));
                    self.record(log.as_deref_mut(), index, &old, &target, &mut result);
                }
                Err(error) => {
                    let reason = format!("{error}；暂存项保留在: {}", temporary.display());
                    result
                        .failed
                        .push((old.clone(), target.clone(), reason.clone()));
                    Self::record_error(
                        log.as_deref_mut(),
                        &format!("{} -> {}: {reason}", old.display(), target.display()),
                        &mut result,
                    );
                }
            }
        }
        result
    }

    pub fn run_checked(
        pairs: &[RenamePair],
        logger: Option<RenameLogger>,
    ) -> Result<RenameResult, PipelineError> {
        check_duplicate_targets(pairs)?;
        let checked = logger
            .as_ref()
            .map(|log| log.begin_checked_session(true))
            .transpose()?;
        Ok(Self::with_checked_log(checked).run(pairs)?)
    }

    pub fn run_checked_with_snapshot(
        pairs: &[RenamePair],
        logger: Option<RenameLogger>,
        snapshot: IdentitySnapshot,
    ) -> Result<RenameResult, PipelineError> {
        check_duplicate_targets(pairs)?;
        let checked = logger
            .as_ref()
            .map(|log| log.begin_checked_session(true))
            .transpose()?;
        Self::run_checked_with_snapshot_and_log(pairs, checked, Some(snapshot.0))
    }

    fn run_checked_with_snapshot_and_log(
        pairs: &[RenamePair],
        checked: Option<crate::journal::CheckedSession>,
        snapshot: Option<HashMap<PathBuf, Identity>>,
    ) -> Result<RenameResult, PipelineError> {
        Ok(Self::with_checked_log_and_identities(checked, snapshot).run(pairs)?)
    }

    fn temp_name(&mut self, target: &Path) -> PathBuf {
        let parent = target.parent().unwrap_or_else(|| Path::new(""));
        let stem = target
            .file_stem()
            .map(|v| v.to_string_lossy())
            .unwrap_or_default();
        let extension = target
            .extension()
            .map(|v| format!(".{}", v.to_string_lossy()))
            .unwrap_or_default();
        loop {
            self.temp_sequence += 1;
            let candidate = parent.join(format!(
                ".__onomedit_tmp_{}_{}_{}{}",
                std::process::id(),
                self.temp_sequence,
                stem,
                extension
            ));
            if entry_identity(&candidate).ok().flatten().is_none() {
                return candidate;
            }
        }
    }

    fn record(
        &self,
        log: Option<&mut CheckedSession>,
        index: usize,
        old: &Path,
        new: &Path,
        result: &mut RenameResult,
    ) {
        if let Some(log) = log {
            let recorded = if log.is_restore() {
                let entry = self
                    .restore_entry_refs
                    .as_ref()
                    .expect("restore entry refs")[index];
                log.record_restore(entry)
            } else {
                log.record(old, new)
            };
            if let Err(error) = recorded {
                let errors = if log.is_restore() {
                    &mut result.state_errors
                } else {
                    &mut result.log_errors
                };
                errors.push(format!(
                    "项目已移动至 \"{}\"，写入恢复日志失败: {error}",
                    new.display()
                ));
            }
        }
    }

    fn record_error(log: Option<&mut CheckedSession>, message: &str, result: &mut RenameResult) {
        if let Some(log) = log {
            if let Err(error) = log.record_error(message) {
                result.log_errors.push(format!("写入错误日志失败: {error}"));
            }
        }
    }
}

fn check_identity(path: &Path, expected: Option<Identity>) -> io::Result<()> {
    if let Some(expected) = expected {
        if entry_identity(path)? != Some(expected) {
            return Err(io::Error::other("源目录项身份已变化，已跳过"));
        }
    }
    Ok(())
}

fn check_duplicate_targets(pairs: &[RenamePair]) -> Result<(), DuplicateTargetError> {
    let conflicts = find_duplicate_targets(pairs);
    if conflicts.is_empty() {
        Ok(())
    } else {
        Err(DuplicateTargetError { conflicts })
    }
}

pub fn rename_ensure_parent(old: &Path, new: &Path) -> io::Result<()> {
    match rename_no_replace(old, new) {
        Ok(()) => Ok(()),
        Err(error)
            if error.kind() == io::ErrorKind::NotFound && fs::symlink_metadata(old).is_ok() =>
        {
            let Some(parent) = new.parent() else {
                return Err(error);
            };
            if parent.as_os_str().is_empty() {
                return Err(error);
            }
            fs::create_dir_all(parent)?;
            rename_no_replace(old, new)
        }
        Err(error) => Err(error),
    }
}

pub fn restore(
    logger: &RenameLogger,
    all_history: bool,
    partial_lines: Option<&[String]>,
) -> Result<RenameResult, PipelineError> {
    let all_history = all_history && partial_lines.is_none();
    let snapshot = logger.snapshot(all_history)?;
    restore_snapshot(logger, &snapshot, partial_lines)
}

pub fn restore_snapshot(
    logger: &RenameLogger,
    snapshot: &RestoreSnapshot,
    partial_lines: Option<&[String]>,
) -> Result<RenameResult, PipelineError> {
    let operation = logger.lock_operation()?;
    snapshot.verify(logger)?;
    let original = snapshot.entries();
    let indexes = if let Some(lines) = partial_lines {
        partial_indexes(original, lines)?
    } else {
        (0..original.len()).collect()
    };
    if indexes.is_empty() {
        return Ok(RenameResult::default());
    }
    let legacy_session = snapshot.import_legacy_for_restore(logger)?;
    let original_refs = snapshot.entry_refs(legacy_session)?;
    let original_identities = snapshot.identities();
    let mut checked = logger.begin_restore_locked_session(operation)?;
    let mut result = RenameResult::default();
    for session in indexes
        .chunk_by(|&left, &right| original_refs[left].session_id == original_refs[right].session_id)
        .rev()
    {
        let mut pairs = Vec::with_capacity(session.len());
        let mut identities = Vec::with_capacity(session.len());
        let mut entry_refs = Vec::with_capacity(session.len());
        for &index in session.iter().rev() {
            let (old, new) = &original[index];
            pairs.push(RenamePair::new(new, old));
            identities.push(original_identities[index]);
            entry_refs.push(original_refs[index]);
        }
        if result.identity_warnings.is_empty() && identities.iter().any(Option::is_none) {
            result
                .identity_warnings
                .push("部分日志记录没有身份数据，缺失项按路径兼容恢复".to_owned());
        }
        let current = restore_session(logger, &mut checked, &pairs, identities, entry_refs)?;
        result.success.extend(current.success);
        result.skipped.extend(current.skipped);
        result.failed.extend(current.failed);
        result.log_errors.extend(current.log_errors);
        result.state_errors.extend(current.state_errors);
        if !result.failed.is_empty()
            || !result.log_errors.is_empty()
            || !result.state_errors.is_empty()
        {
            break;
        }
    }
    Ok(result)
}

fn restore_session(
    logger: &RenameLogger,
    checked: &mut CheckedSession,
    reverse_pairs: &[RenamePair],
    expected: Vec<Option<Identity>>,
    entry_refs: Vec<RestoreEntryRef>,
) -> Result<RenameResult, PipelineError> {
    let absolute_identities_match = reverse_pairs.iter().zip(&expected).all(|(pair, expected)| {
        expected.is_none_or(|expected| entry_identity(&pair.old).ok().flatten() == Some(expected))
    });
    if absolute_identities_match
        && reverse_pairs.iter().all(|pair| {
            absolute_path::target(&pair.old, true).is_ok()
                && absolute_path::target(&pair.requested_new, true).is_ok()
        })
    {
        let cwd = std::env::current_dir()?;
        let mut seen = HashSet::new();
        let mut sources = Vec::new();
        for (pair, expected) in reverse_pairs.iter().zip(&expected) {
            let mut source = match Source::read(&pair.old, &cwd) {
                Ok(source) => source,
                Err(error) if error.kind() == io::ErrorKind::NotFound => break,
                Err(error) => return Err(error.into()),
            };
            if !seen.insert(source.key()) {
                break;
            }
            if let Some(expected) = expected {
                source.identity = *expected;
            }
            sources.push(source);
        }
        if sources.len() == reverse_pairs.len() {
            let reverse: Vec<_> = sources
                .iter()
                .zip(reverse_pairs)
                .map(|(source, pair)| RenamePair::new(&source.path, &pair.requested_new))
                .collect();
            let plan =
                MovePlan::build_with_restore_entries(sources, &reverse, Some(logger), entry_refs)?;
            return plan.execute_with_log(false, Some(checked));
        }
    }
    check_duplicate_targets(reverse_pairs)?;
    let renamer = Renamer {
        restore_identities: Some(expected),
        restore_entry_refs: Some(entry_refs),
        ..Renamer::new(None)
    };
    Ok(renamer.run_pairs(reverse_pairs, rename_ensure_parent, Some(checked)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::journal::SEPARATOR;
    use crate::path::PathType;
    use crate::rules::Rule;

    fn pair(old: &Path, new: &Path) -> RenamePair {
        RenamePair::new(old, new)
    }

    #[cfg(windows)]
    #[test]
    fn case_only_rename_and_restore_report_each_entry_once() {
        for directory in [false, true] {
            // Relative paths also exercise the ordinary executor during restore.
            let dir = tempfile::tempdir_in(".").unwrap();
            let relative = dir
                .path()
                .strip_prefix(std::env::current_dir().unwrap())
                .unwrap();
            let old = relative.join("PHOTO.jpg");
            let new = relative.join("photo.jpg");
            if directory {
                fs::create_dir(&old).unwrap();
                fs::write(old.join("content.txt"), "payload").unwrap();
            } else {
                fs::write(&old, "payload").unwrap();
            }
            let logger = RenameLogger::new(dir.path().join("logs"));
            let pipeline = RenamePipeline::new(Config {
                open_editor: false,
                expand_subdirs: false,
                auto_rules: vec![Rule {
                    scope: PathType::Stem,
                    kind: "convert".into(),
                    convert: "lower".into(),
                    ..Rule::default()
                }],
                ..Config::default()
            });
            let outcome = pipeline
                .run_direct(&[old.to_str().unwrap().into()], false, Some(logger.clone()))
                .unwrap();
            assert!(outcome.result.failed.is_empty(), "{:?}", outcome.result);
            assert_eq!(outcome.result.success, [(old.clone(), new.clone())]);
            assert!(outcome.result.skipped.is_empty());
            assert!(outcome.result.log_errors.is_empty());
            assert_eq!(logger.read_last(), [(old.clone(), new.clone())]);
            assert!(
                fs::read_dir(dir.path())
                    .unwrap()
                    .any(|entry| { entry.unwrap().file_name() == "photo.jpg" })
            );

            let restored = restore(&logger, false, None).unwrap();
            assert!(restored.failed.is_empty(), "{restored:?}");
            assert_eq!(restored.success, [(new, old.clone())]);
            assert!(restored.skipped.is_empty());
            assert!(restored.log_errors.is_empty() && restored.state_errors.is_empty());
            assert!(logger.snapshot(false).unwrap().entries().is_empty());
            let entries: Vec<_> = fs::read_dir(dir.path())
                .unwrap()
                .map(|entry| entry.unwrap().file_name())
                .collect();
            assert!(entries.iter().any(|name| name == "PHOTO.jpg"));
            assert!(
                !entries
                    .iter()
                    .any(|name| name.to_string_lossy().starts_with(".__onomedit_tmp_"))
            );
            let content = if directory {
                old.join("content.txt")
            } else {
                old
            };
            assert_eq!(fs::read(content).unwrap(), b"payload");
        }
    }

    #[test]
    fn recursive_rename_preserves_parents_extensions_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("subdir");
        fs::create_dir(&sub).unwrap();
        let reports = [dir.path().join("report1.docx"), sub.join("report1.docx")];
        let unrelated = sub.join("other.docx");
        for path in reports.iter().chain([&unrelated]) {
            fs::write(path, "content").unwrap();
        }
        let config = Config {
            open_editor: false,
            subdirs_depth: 0,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "report".into(),
                replace: "renamed".into(),
                ..Rule::default()
            }],
            ..Config::default()
        };
        let pipeline = RenamePipeline::new(config).with_recursive(true);
        let patterns: Vec<_> = [
            dir.path().join("report*.docx"),
            sub.join("*.docx"),
            reports[1].clone(),
        ]
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
        let outcome = pipeline.run_direct(&patterns, false, None).unwrap();
        assert_eq!(outcome.result.success.len(), reports.len());
        for path in reports {
            let target = path.with_file_name("renamed1.docx");
            assert!(
                outcome
                    .result
                    .success
                    .contains(&(path.clone(), target.clone()))
            );
            assert!(!path.exists());
            assert_eq!(fs::read_to_string(target).unwrap(), "content");
        }
        assert_eq!(outcome.result.skipped, vec![unrelated.clone()]);
        assert!(outcome.result.failed.is_empty());
        assert_eq!(fs::read_to_string(unrelated).unwrap(), "content");
    }

    #[test]
    fn duplicate_target_aborts_before_changes() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let same = dir.path().join("same.txt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let error = Renamer::new(None)
            .run(&[pair(&a, &same), pair(&b, &same)])
            .unwrap_err();
        assert_eq!(
            error.summary(),
            "检测到目标重名，已中止（未执行任何重命名）: 1 组目标、涉及 2 个文件"
        );
        assert!(a.exists() && b.exists() && !same.exists());
    }

    #[test]
    fn duplicate_targets_abort_dry_run_before_reporting_success() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                kind: "regex".into(),
                find: "^[ab]$".into(),
                replace: "same".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let result = pipeline.run_direct(
            &[a.to_str().unwrap().into(), b.to_str().unwrap().into()],
            true,
            None,
        );
        assert!(matches!(result, Err(PipelineError::DuplicateTarget(_))));
        assert_eq!(fs::read(a).unwrap(), b"A");
        assert_eq!(fs::read(b).unwrap(), b"B");
    }

    #[test]
    fn resolves_swap_cycle_without_temp_names_in_log() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "AAA").unwrap();
        fs::write(&b, "BBB").unwrap();
        let logger = RenameLogger::new(dir.path().join("log"));
        logger.begin_session().unwrap();
        let result = Renamer::new(Some(logger.clone()))
            .run(&[pair(&a, &b), pair(&b, &a)])
            .unwrap();
        assert_eq!(result.success.len(), 2);
        assert_eq!(fs::read_to_string(&a).unwrap(), "BBB");
        assert_eq!(fs::read_to_string(&b).unwrap(), "AAA");
        assert!(
            !fs::read_to_string(logger.last_path)
                .unwrap()
                .contains("__onomedit_tmp_")
        );
    }

    #[test]
    fn numbers_real_conflicts_and_creates_parent() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "existing").unwrap();
        let result = Renamer::new(None).run(&[pair(&a, &b)]).unwrap();
        assert_eq!(result.success[0].1.file_name().unwrap(), "b (1).txt");
        let source = dir.path().join("source.txt");
        let target = dir.path().join("new/nested/target.txt");
        fs::write(&source, "x").unwrap();
        Renamer::new(None).run(&[pair(&source, &target)]).unwrap();
        assert!(target.exists());
    }

    #[test]
    fn stem_rule_preserves_dotted_directory_name() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("sample.part1.part2");
        fs::create_dir(&source).unwrap();
        let config = Config {
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "sample".into(),
                replace: "folder".into(),
                ..Rule::default()
            }],
            ..Config::default()
        };
        let pipeline = RenamePipeline::new(config);
        let pairs = pipeline.plan(
            &[PathItem::new(&source)],
            &[dir.path().join("sample.part1.part2")],
        );
        assert_eq!(
            pairs[0].requested_new,
            dir.path().join("folder.part1.part2")
        );
    }

    #[test]
    fn checked_pipeline_rejects_unsafe_last_log_before_moving_files() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        let log_dir = dir.path().join("log");
        fs::write(&source, "payload").unwrap();
        fs::create_dir(&log_dir).unwrap();
        fs::create_dir(log_dir.join("last.log")).unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "source".into(),
                replace: "target".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        let result = pipeline.complete(session, false, Some(RenameLogger::new(&log_dir)));
        assert!(result.is_err());
        assert!(source.exists());
        assert!(!target.exists());
        assert!(log_dir.join("last.log").is_dir());
    }

    #[test]
    fn ordinary_move_never_replaces_an_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        fs::write(&source, "source").unwrap();
        fs::write(&target, "target").unwrap();
        assert!(rename_ensure_parent(&source, &target).is_err());
        assert_eq!(fs::read_to_string(source).unwrap(), "source");
        assert_eq!(fs::read_to_string(target).unwrap(), "target");
    }

    #[test]
    fn ordinary_move_accepts_relative_paths() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("nested/target.txt");
        fs::write(&source, "payload").unwrap();
        rename_ensure_parent(&source, &target).unwrap();
        assert_eq!(fs::read(target).unwrap(), b"payload");
    }

    #[test]
    fn ordinary_late_collisions_retry_numbering_without_overwriting() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        fs::write(&source, "source").unwrap();
        let mut arrivals = 0;
        let result = Renamer::new(None)
            .run_with_move(&[pair(&source, &target)], |old, new| {
                if arrivals < 2 {
                    // Insert after the executor's availability check and before the real syscall.
                    fs::write(new, "arrival").unwrap();
                    arrivals += 1;
                }
                rename_ensure_parent(old, new)
            })
            .unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(result.success[0].1, dir.path().join("target (2).txt"));
        assert_eq!(fs::read(target).unwrap(), b"arrival");
        assert_eq!(
            fs::read(dir.path().join("target (1).txt")).unwrap(),
            b"arrival"
        );
    }

    #[test]
    fn staged_source_snapshot_survives_a_late_temp_collision_and_detects_replacement() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let replacement = dir.path().join("replacement.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&replacement, "replacement").unwrap();
        let snapshot = HashMap::from([
            (a.clone(), entry_identity(&a).unwrap().unwrap()),
            (b.clone(), entry_identity(&b).unwrap().unwrap()),
        ]);
        let mut collision = None;
        let mut replaced = None;
        let result = Renamer::with_checked_log_and_identities(None, Some(snapshot))
            .run_with_move(&[pair(&a, &b), pair(&b, &a)], |old, new| {
                if new
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".__onomedit_tmp_")
                {
                    if collision.is_none() {
                        fs::write(new, "arrival").unwrap();
                        collision = Some(new.to_owned());
                    } else {
                        rename_ensure_parent(old, new)?;
                        fs::rename(new, dir.path().join("saved-original")).unwrap();
                        fs::rename(&replacement, new).unwrap();
                        replaced = Some(new.to_owned());
                        return Ok(());
                    }
                }
                rename_ensure_parent(old, new)
            })
            .unwrap();
        assert_eq!(result.success.len(), 1);
        assert_eq!(result.failed.len(), 1);
        assert!(result.failed[0].2.contains("身份已变化"));
        assert_eq!(fs::read(collision.unwrap()).unwrap(), b"arrival");
        assert_eq!(fs::read(replaced.unwrap()).unwrap(), b"replacement");
        assert_eq!(fs::read(dir.path().join("saved-original")).unwrap(), b"B");
    }

    #[test]
    fn history_restore_checks_identity_when_each_link_becomes_available() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::write(&a, "payload").unwrap();
        Renamer::run_checked(&[pair(&a, &b)], Some(logger.clone())).unwrap();
        Renamer::run_checked(&[pair(&b, &c)], Some(logger.clone())).unwrap();
        let result = restore(&logger, true, None).unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(result.success.len(), 2);
        assert_eq!(fs::read(a).unwrap(), b"payload");
        assert!(!b.exists() && !c.exists());
    }

    #[test]
    fn consecutive_restores_consume_sessions_without_rewriting_forward_logs() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        let p = dir.path().join("p.txt");
        let q = dir.path().join("q.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(&[pair(&a, &x), pair(&b, &y)], Some(logger.clone())).unwrap();
        Renamer::run_checked(&[pair(&x, &p), pair(&y, &q)], Some(logger.clone())).unwrap();
        let last = fs::read(&logger.last_path).unwrap();
        let history = fs::read(&logger.history_path).unwrap();

        let first = restore(&logger, false, None).unwrap();
        assert_eq!(first.success.len(), 2, "{first:?}");
        assert_eq!(fs::read(&x).unwrap(), b"A");
        assert_eq!(fs::read(&y).unwrap(), b"B");
        assert!(!p.exists() && !q.exists());

        let second = restore(&logger, false, None).unwrap();
        assert_eq!(second.success.len(), 2, "{second:?}");
        assert_eq!(fs::read(&a).unwrap(), b"A");
        assert_eq!(fs::read(&b).unwrap(), b"B");
        assert!(!x.exists() && !y.exists());
        assert!(logger.snapshot(false).unwrap().entries().is_empty());
        assert_eq!(fs::read(&logger.last_path).unwrap(), last);
        assert_eq!(fs::read(&logger.history_path).unwrap(), history);
    }

    #[test]
    fn empty_rename_sessions_do_not_hide_previous_undo_session() {
        for fail_empty_session in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("source.txt");
            let target = dir.path().join("target.txt");
            fs::write(&source, "payload").unwrap();
            let logger = RenameLogger::new(dir.path().join("logs"));
            Renamer::run_checked(&[pair(&source, &target)], Some(logger.clone())).unwrap();

            let empty = if fail_empty_session {
                pair(
                    &dir.path().join("missing.txt"),
                    &dir.path().join("failed.txt"),
                )
            } else {
                pair(&target, &target)
            };
            Renamer::run_checked(&[empty], Some(logger.clone())).unwrap();
            assert!(logger.read_last().is_empty());
            assert_eq!(
                logger.snapshot(false).unwrap().entries(),
                &[(source.clone(), target.clone())]
            );

            let restored = restore(&logger, false, None).unwrap();
            assert_eq!(restored.success, [(target, source.clone())]);
            assert_eq!(fs::read_to_string(source).unwrap(), "payload");
            assert!(logger.snapshot(false).unwrap().entries().is_empty());
        }
    }

    #[test]
    fn history_restore_stops_at_failed_session_and_resumes_remaining_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        let z = dir.path().join("z.txt");
        let saved = dir.path().join("saved.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(&[pair(&a, &x)], Some(logger.clone())).unwrap();
        Renamer::run_checked(&[pair(&b, &y), pair(&c, &z)], Some(logger.clone())).unwrap();
        fs::rename(&z, &saved).unwrap();
        fs::write(&z, "replacement").unwrap();

        let first = restore(&logger, true, None).unwrap();
        assert_eq!(first.success, [(y, b)], "{first:?}");
        assert_eq!(first.failed.len(), 1);
        assert!(!a.exists() && x.exists());
        assert_eq!(fs::read(&z).unwrap(), b"replacement");
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[(c.clone(), z.clone())]
        );
        assert_eq!(
            logger.snapshot(true).unwrap().entries(),
            &[(a.clone(), x.clone()), (c.clone(), z.clone())]
        );

        fs::remove_file(&z).unwrap();
        fs::rename(&saved, &z).unwrap();
        let second = restore(&logger, true, None).unwrap();
        assert_eq!(second.success, [(z, c), (x, a)]);
        assert!(logger.snapshot(true).unwrap().entries().is_empty());
        assert!(restore(&logger, true, None).unwrap().success.is_empty());
    }

    #[test]
    fn default_restore_then_history_restore_does_not_replay_consumed_sessions() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(&[pair(&a, &x)], Some(logger.clone())).unwrap();
        Renamer::run_checked(&[pair(&b, &y)], Some(logger.clone())).unwrap();

        assert_eq!(restore(&logger, false, None).unwrap().success.len(), 1);
        assert_eq!(
            logger.snapshot(true).unwrap().entries(),
            &[(a.clone(), x.clone())]
        );
        assert_eq!(restore(&logger, true, None).unwrap().success.len(), 1);
        assert!(a.exists() && b.exists() && !x.exists() && !y.exists());
        assert!(logger.snapshot(true).unwrap().entries().is_empty());
    }

    #[test]
    fn duplicate_restore_sources_consume_the_completed_entry_id() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let x = dir.path().join("x.txt");
        fs::write(&x, "payload").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        let log = format!(
            "{}<-->{}\n{}<-->{}\n",
            a.display(),
            x.display(),
            b.display(),
            x.display()
        );
        fs::write(&logger.last_path, &log).unwrap();
        fs::write(&logger.history_path, &log).unwrap();

        let result = restore(&logger, false, None).unwrap();
        assert_eq!(result.success, [(x.clone(), b)]);
        assert_eq!(result.failed.len(), 1);
        assert_eq!(logger.snapshot(false).unwrap().entries(), &[(a, x)]);
    }

    #[test]
    fn legacy_last_import_preserves_the_matching_history_prefix() {
        let dir = tempfile::tempdir().unwrap();
        let older = dir.path().join("older.txt");
        let latest = dir.path().join("latest.txt");
        let p = dir.path().join("p.txt");
        let x = dir.path().join("x.txt");
        fs::write(&p, "older").unwrap();
        fs::write(&x, "latest").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(
            &logger.last_path,
            format!("{}<-->{}\n", latest.display(), x.display()),
        )
        .unwrap();
        fs::write(
            &logger.history_path,
            format!(
                "{}<-->{}\n{}<-->{}\n",
                older.display(),
                p.display(),
                latest.display(),
                x.display()
            ),
        )
        .unwrap();

        assert_eq!(restore(&logger, false, None).unwrap().success.len(), 1);
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[(older.clone(), p.clone())]
        );
        assert_eq!(restore(&logger, false, None).unwrap().success.len(), 1);
        assert!(older.exists() && latest.exists());
        assert!(logger.snapshot(false).unwrap().entries().is_empty());
    }

    #[test]
    fn partial_restore_keeps_unselected_entries_in_the_current_session() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(&[pair(&a, &x), pair(&b, &y)], Some(logger.clone())).unwrap();
        let snapshot = logger.snapshot(false).unwrap();
        let selected = vec![format!("{}{SEPARATOR}{}", a.display(), x.display())];
        let first = restore_snapshot(&logger, &snapshot, Some(&selected)).unwrap();
        assert_eq!(first.success.len(), 1, "{first:?}");
        assert!(a.exists() && !x.exists() && y.exists());

        let remaining = logger.snapshot(false).unwrap();
        assert_eq!(remaining.entries(), &[(b.clone(), y.clone())]);
        let second = restore_snapshot(&logger, &remaining, None).unwrap();
        assert_eq!(second.success.len(), 1, "{second:?}");
        assert!(b.exists() && !y.exists());
        assert!(logger.snapshot(false).unwrap().entries().is_empty());
    }

    #[test]
    fn new_rename_after_partial_restore_preserves_the_remaining_session() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        let z = dir.path().join("z.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(&[pair(&a, &x), pair(&b, &y)], Some(logger.clone())).unwrap();

        let snapshot = logger.snapshot(false).unwrap();
        let selected = vec![format!("{}{SEPARATOR}{}", a.display(), x.display())];
        restore_snapshot(&logger, &snapshot, Some(&selected)).unwrap();
        Renamer::run_checked(&[pair(&c, &z)], Some(logger.clone())).unwrap();

        assert_eq!(restore(&logger, false, None).unwrap().success.len(), 1);
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[(b.clone(), y.clone())]
        );
        assert_eq!(restore(&logger, false, None).unwrap().success.len(), 1);
        assert!(a.exists() && b.exists() && c.exists());
        assert!(logger.snapshot(false).unwrap().entries().is_empty());
    }

    #[test]
    fn legacy_empty_last_survives_noop_and_first_successful_rename() {
        for successful_new_session in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let old = dir.path().join("old.txt");
            let target = dir.path().join("target.txt");
            let new_source = dir.path().join("new-source.txt");
            let new_target = dir.path().join("new-target.txt");
            fs::write(&target, "old").unwrap();
            fs::write(&new_source, "new").unwrap();
            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(&logger.last_path, "").unwrap();
            fs::write(
                &logger.history_path,
                format!("{}<-->{}\n", old.display(), target.display()),
            )
            .unwrap();

            let new_pair = if successful_new_session {
                pair(&new_source, &new_target)
            } else {
                pair(&new_source, &new_source)
            };
            Renamer::run_checked(&[new_pair], Some(logger.clone())).unwrap();
            let restored = restore(&logger, true, None).unwrap();
            assert_eq!(
                restored.success.len(),
                if successful_new_session { 2 } else { 1 },
                "{restored:?}"
            );
            assert!(old.exists() && new_source.exists());
            assert!(!target.exists() && !new_target.exists());
            assert!(logger.snapshot(true).unwrap().entries().is_empty());
        }
    }

    #[test]
    fn legacy_history_partial_failure_is_not_imported_twice() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        fs::write(&x, "A").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(
            &logger.history_path,
            format!(
                "{}<-->{}\n{}<-->{}\n",
                a.display(),
                x.display(),
                b.display(),
                y.display()
            ),
        )
        .unwrap();

        let first = restore(&logger, true, None).unwrap();
        assert_eq!(first.success, [(x, a)]);
        assert_eq!(first.failed.len(), 1);
        assert_eq!(
            logger.snapshot(true).unwrap().entries(),
            &[(b.clone(), y.clone())]
        );

        fs::write(&y, "B").unwrap();
        let second = restore(&logger, true, None).unwrap();
        assert_eq!(second.success, [(y, b)]);
        assert!(logger.snapshot(true).unwrap().entries().is_empty());
    }

    #[test]
    fn failed_restore_entries_stay_current_while_successful_entries_are_consumed() {
        let dir = tempfile::tempdir().unwrap();
        let origin = dir.path().join("origin.txt");
        let older = dir.path().join("older.txt");
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        let saved = dir.path().join("saved.txt");
        fs::write(&origin, "origin").unwrap();
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(&[pair(&origin, &older)], Some(logger.clone())).unwrap();
        Renamer::run_checked(&[pair(&a, &x), pair(&b, &y)], Some(logger.clone())).unwrap();
        fs::rename(&y, &saved).unwrap();
        fs::write(&y, "replacement").unwrap();

        let first = restore(&logger, false, None).unwrap();
        assert_eq!(first.success, vec![(x.clone(), a.clone())]);
        assert_eq!(first.failed.len(), 1);
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[(b.clone(), y.clone())]
        );

        fs::remove_file(&y).unwrap();
        fs::rename(&saved, &y).unwrap();
        let second = restore(&logger, false, None).unwrap();
        assert_eq!(second.success, vec![(y.clone(), b.clone())]);
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[(origin.clone(), older.clone())]
        );
    }

    #[test]
    fn restore_skips_replaced_directories_and_preserves_hard_link_entries() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("directory");
        let target = root.path().join("renamed-directory");
        let replacement = root.path().join("replacement");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&replacement).unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        Renamer::run_checked(&[pair(&source, &target)], Some(logger.clone())).unwrap();
        fs::remove_dir(&target).unwrap();
        fs::rename(&replacement, &target).unwrap();
        let result = restore(&logger, false, None).unwrap();
        assert_eq!(result.failed.len(), 1);
        assert!(target.is_dir() && !source.exists());

        let file = root.path().join("file");
        let alias = root.path().join("alias");
        let renamed = root.path().join("renamed");
        fs::write(&file, "payload").unwrap();
        fs::hard_link(&file, &alias).unwrap();
        Renamer::run_checked(&[pair(&file, &renamed)], Some(logger.clone())).unwrap();
        let result = restore(&logger, false, None).unwrap();
        assert_eq!(result.success.len(), 1);
        assert_eq!(
            entry_identity(&file).unwrap(),
            entry_identity(&alias).unwrap()
        );
    }

    #[cfg(unix)]
    #[test]
    fn planned_symlink_replacement_is_not_followed_or_moved() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let referent = root.path().join("referent");
        let source = root.path().join("link");
        let replacement = root.path().join("replacement-link");
        let target = root.path().join("target");
        fs::write(&referent, "payload").unwrap();
        symlink(&referent, &source).unwrap();
        symlink(&referent, &replacement).unwrap();
        let mut config = Config {
            expand_subdirs: false,
            ..Config::default()
        };
        config.exclude.symlinks = false;
        let pipeline = RenamePipeline::new(config);
        let session = pipeline
            .prepare(&[source.to_str().unwrap().into()])
            .unwrap();
        fs::remove_file(&source).unwrap();
        fs::rename(replacement, &source).unwrap();
        let result = Renamer::run_checked_with_snapshot(
            &[pair(&source, &target)],
            None,
            session.identity_snapshot(),
        )
        .unwrap();
        assert_eq!(result.failed.len(), 1);
        assert!(source.is_symlink());
        assert!(!target.exists());
        assert_eq!(fs::read(&referent).unwrap(), b"payload");
    }

    #[test]
    fn cycle_staging_skips_an_occupied_temporary_name() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let occupied_temp = dir
            .path()
            .join(format!(".__onomedit_tmp_{}_1_b.txt", std::process::id()));
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&occupied_temp, "preserve").unwrap();
        let result = Renamer::new(None)
            .run(&[pair(&a, &b), pair(&b, &a)])
            .unwrap();
        assert_eq!(result.success.len(), 2);
        assert_eq!(fs::read_to_string(a).unwrap(), "B");
        assert_eq!(fs::read_to_string(b).unwrap(), "A");
        assert_eq!(fs::read_to_string(occupied_temp).unwrap(), "preserve");
    }

    #[test]
    fn prepared_plan_does_not_move_a_replacement_source() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        let replacement = dir.path().join("replacement.txt");
        fs::write(&source, "original").unwrap();
        fs::write(&replacement, "replacement").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "source".into(),
                replace: "target".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        let expected = session.source_identities.as_ref().unwrap()[&source];
        fs::remove_file(&source).unwrap();
        fs::rename(&replacement, &source).unwrap();
        assert_ne!(entry_identity(&source).unwrap(), Some(expected));
        let outcome = pipeline.complete(session, false, None).unwrap();
        assert!(outcome.result.success.is_empty());
        assert_eq!(outcome.result.failed.len(), 1);
        assert!(outcome.result.failed[0].2.contains("源目录项身份已变化"));
        assert_eq!(fs::read_to_string(&source).unwrap(), "replacement");
        assert!(!target.exists());
    }

    #[test]
    fn restore_skips_a_replacement_at_the_recorded_target_path() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        let replacement = dir.path().join("replacement.txt");
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::write(&source, "original").unwrap();
        fs::write(&replacement, "replacement").unwrap();
        Renamer::run_checked(&[RenamePair::new(&source, &target)], Some(logger.clone())).unwrap();
        fs::remove_file(&target).unwrap();
        fs::rename(&replacement, &target).unwrap();
        let result = restore(&logger, false, None).unwrap();
        assert!(result.success.is_empty());
        assert_eq!(result.failed.len(), 1);
        assert!(result.failed[0].2.contains("身份已变化"));
        assert_eq!(fs::read_to_string(&target).unwrap(), "replacement");
        assert!(!source.exists());
    }

    #[test]
    fn restore_keeps_legacy_logs_usable_and_warns_when_identity_is_missing() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("source.txt");
        let target = dir.path().join("target.txt");
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(&target, "payload").unwrap();
        fs::write(
            &logger.last_path,
            format!("{}<-->{}\n", source.display(), target.display()),
        )
        .unwrap();
        let result = restore(&logger, false, None).unwrap();
        assert_eq!(result.success, [(target.clone(), source.clone())]);
        assert!(!result.identity_warnings.is_empty());
        assert_eq!(fs::read_to_string(source).unwrap(), "payload");
    }

    #[test]
    fn post_move_last_and_history_write_errors_keep_the_moved_result_visible() {
        for fail_history in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let source = dir.path().join("source.txt");
            let target = dir.path().join("target.txt");
            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::write(&source, "payload").unwrap();
            let mut checked = logger.begin_checked_session(true).unwrap();
            if fail_history {
                checked.make_history_read_only_for_test();
            } else {
                checked.make_last_read_only_for_test();
            }
            let result = Renamer::with_checked_log(Some(checked))
                .run(&[RenamePair::new(&source, &target)])
                .unwrap();
            assert_eq!(result.success, [(source.clone(), target.clone())]);
            assert!(!result.log_errors.is_empty());
            assert!(!source.exists());
            assert_eq!(fs::read_to_string(target).unwrap(), "payload");
        }
    }

    #[test]
    fn restore_state_failure_after_real_moves_preserves_success_and_other_failures() {
        for (count, fail_after, missing) in [(1, 1, false), (3, 2, false), (2, 1, true)] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("log"));
            let forward: Vec<_> = (0..count + usize::from(missing))
                .map(|index| {
                    let old = root.path().join(format!("old-{index}"));
                    let new = root.path().join(format!("new-{index}"));
                    fs::write(&old, format!("payload-{index}")).unwrap();
                    pair(&old, &new)
                })
                .collect();
            Renamer::run_checked(&forward, Some(logger.clone())).unwrap();
            let snapshot = logger.snapshot(false).unwrap();
            let operation = logger.lock_operation().unwrap();
            let imported = snapshot.import_legacy_for_restore(&logger).unwrap();
            let refs = snapshot.entry_refs(imported).unwrap();
            let expected = snapshot.identities();
            let mut checked = logger.begin_restore_locked_session(operation).unwrap();
            if missing {
                fs::remove_file(&forward[count].requested_new).unwrap();
            }
            let reverse: Vec<_> = forward
                .iter()
                .map(|entry| pair(&entry.requested_new, &entry.old))
                .collect();
            let saved_state = root.path().join("saved-undo.json");
            let mut moved = 0;
            let renamer = Renamer {
                restore_identities: Some(expected),
                restore_entry_refs: Some(refs),
                ..Renamer::new(None)
            };
            let result = renamer.run_pairs(
                &reverse,
                |old, new| {
                    rename_ensure_parent(old, new)?;
                    moved += 1;
                    if moved == fail_after {
                        fs::rename(&logger.undo_path, &saved_state).unwrap();
                        fs::create_dir(&logger.undo_path).unwrap();
                    }
                    Ok(())
                },
                Some(&mut checked),
            );
            assert_eq!(result.success.len(), count);
            assert_eq!(result.failed.len(), usize::from(missing));
            assert_eq!(result.state_errors.len(), count - fail_after + 1);
            assert!(result.log_errors.is_empty());
            for entry in &forward[..count] {
                assert!(
                    result
                        .success
                        .contains(&(entry.requested_new.clone(), entry.old.clone()))
                );
                assert!(entry.old.is_file() && !entry.requested_new.exists());
            }
            let state: serde_json::Value =
                serde_json::from_slice(&fs::read(&saved_state).unwrap()).unwrap();
            assert_eq!(
                state["sessions"][0]["entries"].as_array().unwrap().len(),
                forward.len() - fail_after + 1
            );
            assert!(logger.undo_path.is_dir());
        }
    }

    #[test]
    fn error_log_write_failure_is_retained_in_result_diagnostics() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("missing.txt");
        let target = dir.path().join("target.txt");
        let logger = RenameLogger::new(dir.path().join("logs"));
        let mut checked = logger.begin_checked_session(true).unwrap();
        checked.make_error_read_only_for_test();
        let result = Renamer::with_checked_log(Some(checked))
            .run(&[RenamePair::new(&source, &target)])
            .unwrap();
        assert_eq!(result.failed.len(), 1);
        assert!(
            result
                .log_errors
                .iter()
                .any(|error| error.contains("写入错误日志失败"))
        );
    }

    #[cfg(unix)]
    fn write_non_utf8_fixture(path: &Path) -> bool {
        match fs::write(path, "payload") {
            Ok(()) => true,
            Err(error)
                if cfg!(target_os = "macos") && error.raw_os_error() == Some(libc::EILSEQ) =>
            {
                eprintln!("skipping test: filesystem rejected non-UTF-8 fixture {path:?}: {error}");
                false
            }
            Err(error) => panic!("failed to write non-UTF-8 fixture {path:?}: {error}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn ordinary_executor_rejects_non_utf8_names_before_moving() {
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        let invalid = dir.path().join(std::ffi::OsString::from_vec(vec![
            b'f', b'i', b'l', b'e', 0xff,
        ]));
        if !write_non_utf8_fixture(&invalid) {
            return;
        }
        let target = dir.path().join("target");
        let result = Renamer::new(None).run(&[pair(&invalid, &target)]).unwrap();
        assert_eq!(result.failed.len(), 1);
        assert!(result.failed[0].2.contains("非 UTF-8"));
        assert!(!target.exists());
        assert_eq!(fs::read(&invalid).unwrap(), b"payload");
    }

    #[cfg(unix)]
    #[test]
    fn prepare_rejects_non_utf8_children_discovered_by_directory_expansion() {
        use std::os::unix::ffi::OsStringExt;

        let dir = tempfile::tempdir().unwrap();
        let child = dir
            .path()
            .join(std::ffi::OsString::from_vec(vec![b'b', b'a', b'd', 0xfe]));
        if !write_non_utf8_fixture(&child) {
            return;
        }
        let pipeline = RenamePipeline::new(Config {
            expand_subdirs: true,
            subdirs_depth: 1,
            ..Config::default()
        });
        let result = pipeline.prepare(&[dir.path().to_string_lossy().into_owned()]);
        assert!(matches!(result, Err(PipelineError::NonUtf8Path)));
        assert_eq!(fs::read(&child).unwrap(), b"payload");
    }

    #[test]
    fn prepare_filters_directories_with_selected_descendants_at_each_depth() {
        let dir = tempfile::tempdir().unwrap();
        let album = dir.path().join("album");
        fs::create_dir_all(album.join("trip/raw")).unwrap();
        for relative in ["cover.jpg", "trip/day1.jpg", "trip/raw/image.tif"] {
            fs::write(album.join(relative), relative).unwrap();
        }
        let expected = [
            vec!["album"],
            vec!["album/trip", "album/cover.jpg"],
            vec!["album/trip/raw", "album/trip/day1.jpg", "album/cover.jpg"],
            vec![
                "album/cover.jpg",
                "album/trip/day1.jpg",
                "album/trip/raw/image.tif",
            ],
        ];

        for (depth, expected) in expected.iter().enumerate() {
            let pipeline = RenamePipeline::new(Config {
                open_editor: false,
                expand_subdirs: true,
                subdirs_depth: depth as i32,
                ..Config::default()
            });
            let session = pipeline
                .prepare(&[album.to_string_lossy().into_owned()])
                .unwrap();
            let actual: HashSet<_> = session
                .items
                .iter()
                .map(|item| {
                    item.full()
                        .strip_prefix(dir.path())
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/")
                })
                .collect();
            assert_eq!(
                actual,
                expected.iter().map(|path| path.to_string()).collect()
            );
        }
    }

    #[test]
    fn excluded_descendant_does_not_suppress_its_directory() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let child = root.join("child");
        fs::create_dir_all(&child).unwrap();
        fs::write(child.join("excluded.txt"), "content").unwrap();
        let mut config = Config {
            open_editor: false,
            expand_subdirs: true,
            subdirs_depth: 2,
            ..Config::default()
        };
        config.exclude.files = true;

        let session = RenamePipeline::new(config)
            .prepare(&[root.to_string_lossy().into_owned()])
            .unwrap();

        assert_eq!(session.items.len(), 1);
        assert_eq!(session.items[0].full(), child);
    }

    #[test]
    fn execution_plan_keeps_children_when_parent_directory_is_filtered() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("album");
        let child = root.join("trip");
        fs::create_dir_all(&child).unwrap();
        let cover = root.join("cover.txt");
        let photo = child.join("photo.txt");
        fs::write(&cover, "cover").unwrap();
        fs::write(&photo, "photo").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            expand_subdirs: true,
            subdirs_depth: 2,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                kind: "replace".into(),
                find: "photo".into(),
                replace: "renamed-photo".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });

        let outcome = pipeline
            .run_direct(
                &[
                    root.to_string_lossy().into_owned(),
                    child.to_string_lossy().into_owned(),
                ],
                false,
                None,
            )
            .unwrap();

        let old_paths: HashSet<_> = outcome.pairs.iter().map(|pair| pair.old.clone()).collect();
        assert_eq!(old_paths, HashSet::from([cover, photo.clone()]));
        let renamed = child.join("renamed-photo.txt");
        assert_eq!(outcome.result.success, [(photo.clone(), renamed.clone())]);
        assert!(child.is_dir() && !photo.exists());
        assert_eq!(fs::read(renamed).unwrap(), b"photo");
    }
}
