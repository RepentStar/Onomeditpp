use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::absolute_path::{self, DirectoryIdentity, Parent, Source, key};
use crate::journal::{CheckedSession, RenameLogger, RestoreEntryRef};
use crate::model::{PipelineError, RenamePair, RenameResult};
use crate::native_move::{self, Identity, entry_identity, occupied, rename_no_replace};
use crate::safe_name::numbered_path_for;

struct Move {
    row: usize,
    source: Source,
    target: PathBuf,
    parent: Parent,
    occupant: Option<Identity>,
    skipped: bool,
    case_only: bool,
    restore_entry: Option<RestoreEntryRef>,
}

impl Move {
    fn target_key(&self) -> PathBuf {
        self.parent.child_key(&self.target)
    }

    fn describe(&self, error: impl std::fmt::Display) -> String {
        absolute_path::row_error(self.row, &self.source.path, &self.target, error)
    }
}

struct LogProtection {
    path: PathBuf,
    parent: Parent,
    entries: Vec<Identity>,
}

impl LogProtection {
    fn read(logger: &RenameLogger) -> io::Result<Self> {
        let path = std::path::absolute(&logger.log_dir)?;
        check_log_dir(&path)?;
        let parent = Parent::read(&path)?;
        let mut log_entries = Vec::new();
        if parent.missing.is_empty() {
            let logger = RenameLogger::new(&parent.resolved);
            for path in [
                &logger.last_path,
                &logger.history_path,
                &logger.error_path,
                &logger.identity_path,
                &logger.undo_path,
                &logger.log_dir.join("operation.lock"),
            ] {
                if let Some(entry) = entry_identity(path)? {
                    log_entries.push(entry);
                    if native_move::is_redirect(&fs::symlink_metadata(path)?) {
                        match native_move::identity(path, true) {
                            Ok(referent) => log_entries.push(referent),
                            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                            Err(error) => return Err(error),
                        }
                    }
                }
            }
        }
        Ok(Self {
            path,
            parent,
            entries: log_entries,
        })
    }

    fn conflicts(&self, path: &Path, parent: &Parent, identity: Option<Identity>) -> bool {
        let entry_key = parent.child_key(path);
        let log_key = key(&self.parent.resolved);
        self.parent
            .ancestors(&self.path)
            .any(|ancestor| ancestor == entry_key)
            || parent
                .ancestors(parent_of(path))
                .any(|ancestor| ancestor == log_key)
            || identity.is_some_and(|id| self.entries.contains(&id))
    }
}

pub(crate) fn check_log_conflicts(pairs: &[RenamePair], logger: &RenameLogger) -> io::Result<()> {
    let protection = LogProtection::read(logger)?;
    let mut parents = HashMap::new();
    for (index, pair) in pairs.iter().enumerate() {
        if pair.old == pair.requested_new {
            continue;
        }
        for path in [&pair.old, &pair.requested_new] {
            let path = std::path::absolute(path)?;
            let Some(parent) = path.parent().filter(|_| path.file_name().is_some()) else {
                return Err(io::Error::other("根目录不能作为移动源"));
            };
            let parent = match parents.entry(parent.to_owned()) {
                std::collections::hash_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    match Parent::read(parent) {
                        Ok(parent) => entry.insert(parent),
                        // No entry can exist beneath a regular file. Leave that
                        // move to fail individually without cancelling its peers.
                        Err(error) if error.kind() == io::ErrorKind::NotADirectory => continue,
                        Err(error) => return Err(error),
                    }
                }
            };
            if protection.conflicts(&path, parent, entry_identity(&path)?) {
                return Err(io::Error::other(absolute_path::row_error(
                    index + 1,
                    &pair.old,
                    &pair.requested_new,
                    "路径与活动日志目录冲突",
                )));
            }
        }
    }
    Ok(())
}

pub(crate) struct MovePlan {
    moves: Vec<Move>,
    reserved: HashSet<PathBuf>,
    logs: Option<LogProtection>,
}

impl MovePlan {
    pub fn build(
        sources: Vec<Source>,
        pairs: &[RenamePair],
        logger: Option<&RenameLogger>,
    ) -> Result<Self, PipelineError> {
        Self::build_inner(sources, pairs, logger, None)
    }

    pub(crate) fn build_with_restore_entries(
        sources: Vec<Source>,
        pairs: &[RenamePair],
        logger: Option<&RenameLogger>,
        entry_refs: Vec<RestoreEntryRef>,
    ) -> Result<Self, PipelineError> {
        Self::build_inner(sources, pairs, logger, Some(entry_refs))
    }

    fn build_inner(
        sources: Vec<Source>,
        pairs: &[RenamePair],
        logger: Option<&RenameLogger>,
        entry_refs: Option<Vec<RestoreEntryRef>>,
    ) -> Result<Self, PipelineError> {
        if sources.len() != pairs.len()
            || entry_refs
                .as_ref()
                .is_some_and(|refs| refs.len() != pairs.len())
            || sources
                .iter()
                .zip(pairs)
                .any(|(source, pair)| source.path != pair.old)
        {
            return Err(PipelineError::Absolute("源目录项与编辑计划不匹配".into()));
        }
        let logs = logger.map(LogProtection::read).transpose()?;

        let mut moves = Vec::<Move>::with_capacity(pairs.len());
        let mut goals = HashMap::<PathBuf, usize>::new();
        let mut ancestors = HashSet::new();
        let mut reserved = HashSet::new();
        for (index, (source, pair)) in sources.into_iter().zip(pairs).enumerate() {
            let mut movement =
                Self::check_move(index + 1, source, &pair.requested_new).map_err(|error| {
                    PipelineError::Absolute(absolute_path::row_error(
                        index + 1,
                        &pair.old,
                        &pair.requested_new,
                        error,
                    ))
                })?;
            movement.restore_entry = entry_refs.as_ref().map(|refs| refs[index]);
            let source_key = movement.source.key();
            let target_key = movement.target_key();
            let source_parent = parent_of(&movement.source.path);
            let target_parent = parent_of(&movement.target);
            if let Some(log) = &logs
                && (log.conflicts(
                    &movement.source.path,
                    &movement.source.parent,
                    Some(movement.source.identity),
                ) || log.conflicts(&movement.target, &movement.parent, movement.occupant))
            {
                crate::debug_warn!(
                    "core.absolute_rename",
                    "build active_log_conflict row={} source={:?} target={:?}",
                    movement.row,
                    movement.source.path.display(),
                    movement.target.display()
                );
                return Err(PipelineError::Absolute(
                    movement.describe("路径与活动日志目录冲突"),
                ));
            }
            ancestors.extend(movement.source.parent.ancestors(source_parent));
            if !movement.skipped {
                if let Some(previous) = goals.insert(target_key.clone(), index) {
                    crate::debug_warn!(
                        "core.absolute_rename",
                        "build duplicate_target row={} prev_row={} target={:?}",
                        movement.row,
                        moves[previous].row,
                        movement.target.display()
                    );
                    let reason = "检测到目标重名";
                    return Err(PipelineError::Absolute(format!(
                        "{}\n{}",
                        moves[previous].describe(reason),
                        movement.describe(reason),
                    )));
                }
                ancestors.extend(movement.parent.ancestors(target_parent));
            }
            reserved.extend([source_key, target_key]);
            moves.push(movement);
        }
        for movement in moves.iter().filter(|movement| !movement.skipped) {
            if ancestors.contains(&movement.source.key())
                || ancestors.contains(&movement.target_key())
            {
                crate::debug_warn!(
                    "core.absolute_rename",
                    "build directory_dependency row={} source={:?} target={:?}",
                    movement.row,
                    movement.source.path.display(),
                    movement.target.display()
                );
                return Err(PipelineError::Absolute(
                    movement.describe("存在目录依赖，请拆成多次执行"),
                ));
            }
        }
        reserved.extend(ancestors);
        crate::debug_event!(
            "core.absolute_rename",
            "build status=ok moves={} skipped={} log_protection={} protected_log_entries={}",
            moves.len(),
            moves.iter().filter(|m| m.skipped).count(),
            logs.is_some(),
            logs.as_ref().map_or(0, |log| log.entries.len())
        );
        Ok(Self {
            moves,
            reserved,
            logs,
        })
    }

    fn check_move(row: usize, source: Source, target: &Path) -> io::Result<Move> {
        let target = absolute_path::target(target, true)?;
        if Parent::read(parent_of(&source.path))? != source.parent {
            return Err(io::Error::other("源父目录已变化"));
        }
        source.check_entry(&source.path)?;
        let parent = Parent::read(parent_of(&target))?;
        let occupant = if parent.missing.is_empty() {
            entry_identity(&target)?
        } else {
            None
        };
        let (skipped, case_only) = same_entry(&source, &target, &parent, occupant)?;
        if !skipped {
            if source.parent.device() != parent.device() {
                crate::debug_warn!(
                    "core.absolute_rename",
                    "check_move cross_volume row={} source_dev={} target_dev={}",
                    row,
                    source.parent.device(),
                    parent.device()
                );
                return Err(io::Error::other("跨卷移动需要在同一卷内执行"));
            }
            absolute_path::target(&physical_entry(&source.parent, &source.path), true)?;
            absolute_path::target(&physical_entry(&parent, &target), true)?;
        }
        Ok(Move {
            row,
            source,
            target,
            parent,
            occupant,
            skipped,
            case_only,
            restore_entry: None,
        })
    }

    pub fn execute(self, reset_log: bool) -> Result<RenameResult, PipelineError> {
        self.execute_inner(reset_log, None, false)
    }

    pub(crate) fn execute_exact(self, reset_log: bool) -> Result<RenameResult, PipelineError> {
        self.execute_inner(reset_log, None, true)
    }

    pub(crate) fn execute_with_log(
        self,
        reset_log: bool,
        checked: Option<&mut CheckedSession>,
    ) -> Result<RenameResult, PipelineError> {
        self.execute_inner(reset_log, checked, false)
    }

    fn execute_inner(
        self,
        reset_log: bool,
        checked: Option<&mut CheckedSession>,
        exact_targets: bool,
    ) -> Result<RenameResult, PipelineError> {
        let Self {
            moves,
            reserved,
            logs,
        } = self;
        if moves.iter().any(|movement| !movement.skipped) {
            native_move::check_support()?;
        }
        let mut runner = Runner {
            reserved,
            created: HashMap::new(),
            exact_targets,
        };
        let mut opened_log;
        let log = if checked.is_some() {
            checked
        } else {
            opened_log = logs
                .map(|LogProtection { path, parent, .. }| {
                    check_log_dir(&path)?;
                    runner.check_parent(&path, &parent, true)?;
                    check_log_dir(&path)?;
                    RenameLogger::new(parent.resolved).begin_checked_session(reset_log)
                })
                .transpose()?;
            opened_log.as_mut()
        };
        Ok(runner.run(moves, log))
    }
}

fn check_log_dir(path: &Path) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if !metadata.is_dir() || native_move::is_redirect(&metadata) => Err(
            io::Error::other("日志目录必须是普通目录，不能是符号链接或重解析点"),
        ),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

fn parent_of(path: &Path) -> &Path {
    path.parent().expect("validated absolute path")
}

fn physical_entry(parent: &Parent, path: &Path) -> PathBuf {
    parent
        .resolved
        .join(path.file_name().expect("validated name"))
}

fn same_entry(
    source: &Source,
    target: &Path,
    parent: &Parent,
    occupant: Option<Identity>,
) -> io::Result<(bool, bool)> {
    if key(&source.parent.resolved) != key(&parent.resolved) || occupant != Some(source.identity) {
        return Ok((false, false));
    }
    let old = source.path.file_name().expect("source name");
    let new = target.file_name().expect("target name");
    if old == new {
        return Ok((true, false));
    }
    if old.to_string_lossy().to_lowercase() != new.to_string_lossy().to_lowercase() {
        return Ok((false, false));
    }
    let mut old_is_name = false;
    let mut new_is_name = false;
    for entry in fs::read_dir(&parent.resolved)? {
        let name = entry?.file_name();
        old_is_name |= name == old;
        new_is_name |= name == new;
    }
    // Hard links appear as separate names. An alias for an existing spelling is a no-op.
    // Only a requested spelling absent from the directory needs a temporary name.
    let same = !old_is_name || !new_is_name;
    Ok((same && new_is_name, same && !new_is_name))
}

struct Runner {
    reserved: HashSet<PathBuf>,
    created: HashMap<PathBuf, DirectoryIdentity>,
    exact_targets: bool,
}

impl Runner {
    fn run(&mut self, moves: Vec<Move>, mut log: Option<&mut CheckedSession>) -> RenameResult {
        let started = crate::debug_log::is_enabled().then(Instant::now);
        let mut result = RenameResult::default();
        let moving: HashMap<_, _> = moves
            .iter()
            .enumerate()
            .filter(|(_, movement)| !movement.skipped)
            .map(|(index, movement)| (movement.source.key(), index))
            .collect();
        let dependencies: Vec<_> = moves
            .iter()
            .enumerate()
            .map(|(index, movement)| {
                if movement.skipped {
                    return None;
                }
                let occupant = if movement.case_only {
                    Some(index)
                } else {
                    moving.get(&movement.target_key()).copied()
                };
                occupant.filter(|&index| movement.occupant == Some(moves[index].source.identity))
            })
            .collect();
        let stage_indices: HashSet<_> = dependencies.iter().flatten().copied().collect();
        let mut staged = HashMap::new();
        let mut stage_failures = HashSet::new();
        for (index, movement) in moves.iter().enumerate() {
            if stage_indices.contains(&index) {
                match self.stage(movement) {
                    Ok(path) => {
                        crate::debug_event!(
                            "core.absolute_rename",
                            "run stage_ok row={} from={:?} to={:?}",
                            movement.row,
                            movement.source.path.display(),
                            path.display()
                        );
                        staged.insert(index, path);
                    }
                    Err(error) => {
                        crate::debug_warn!(
                            "core.absolute_rename",
                            "run stage_failed row={} path={:?} err={}",
                            movement.row,
                            movement.source.path.display(),
                            error
                        );
                        stage_failures.insert(index);
                        report_failure(
                            &mut result,
                            log.as_deref_mut(),
                            movement,
                            error.to_string(),
                        );
                    }
                }
            }
        }
        crate::debug_event!(
            "core.absolute_rename",
            "run stage_summary total_moves={} to_stage={} staged_ok={} stage_failed={}",
            moves.len(),
            stage_indices.len(),
            staged.len(),
            stage_failures.len()
        );

        let mut done = vec![false; moves.len()];
        let mut failed_dependencies = stage_failures.clone();

        for start in 0..moves.len() {
            if done[start] {
                continue;
            }
            if moves[start].skipped {
                done[start] = true;
                crate::debug_event!(
                    "core.absolute_rename",
                    "run skip row={} path={:?}",
                    moves[start].row,
                    moves[start].source.path.display()
                );
                result.skipped.push(moves[start].source.path.clone());
                if let Some(log) = log.as_deref_mut()
                    && log.is_restore()
                {
                    let recorded = log.record_restore(
                        moves[start]
                            .restore_entry
                            .expect("absolute restore entry ref"),
                    );
                    if let Err(error) = recorded {
                        result
                            .state_errors
                            .push(format!("无变化项目的撤销状态更新失败: {error}"));
                    }
                }
                continue;
            }
            if stage_failures.contains(&start) {
                done[start] = true;
                continue;
            }

            let mut chain = Vec::new();
            let mut visited = HashMap::new();
            let mut current = start;
            let mut cycle_start = None;
            while !done[current] && !moves[current].skipped && !stage_failures.contains(&current) {
                if let Some(&pos) = visited.get(&current) {
                    cycle_start = Some(pos);
                    break;
                }
                visited.insert(current, chain.len());
                chain.push(current);
                if let Some(dep) = dependencies[current] {
                    current = dep;
                } else {
                    break;
                }
            }

            if let Some(pos) = cycle_start {
                let cycle = &chain[pos..];
                crate::debug_event!(
                    "core.absolute_rename",
                    "run cycle_detected cycle_len={} prefix_len={}",
                    cycle.len(),
                    pos
                );
                for &idx in cycle {
                    done[idx] = true;
                }
                self.run_cycle(
                    cycle,
                    &moves,
                    &mut staged,
                    &mut failed_dependencies,
                    &mut result,
                    log.as_deref_mut(),
                );
                for &idx in chain[..pos].iter().rev() {
                    done[idx] = true;
                    self.run_single(
                        idx,
                        &moves,
                        &dependencies,
                        &mut staged,
                        &mut failed_dependencies,
                        &mut result,
                        log.as_deref_mut(),
                    );
                }
            } else {
                if chain.len() > 1 {
                    crate::debug_event!(
                        "core.absolute_rename",
                        "run chain_detected chain_len={}",
                        chain.len()
                    );
                }
                for &idx in chain.iter().rev() {
                    done[idx] = true;
                    self.run_single(
                        idx,
                        &moves,
                        &dependencies,
                        &mut staged,
                        &mut failed_dependencies,
                        &mut result,
                        log.as_deref_mut(),
                    );
                }
            }
        }
        crate::debug_event!(
            "core.absolute_rename",
            "run done moves={} exact_targets={} success={} skipped={} failed={} log_errors={} state_errors={} elapsed_ms={}",
            moves.len(),
            self.exact_targets,
            result.success.len(),
            result.skipped.len(),
            result.failed.len(),
            result.log_errors.len(),
            result.state_errors.len(),
            started.map_or(0, |t| t.elapsed().as_millis())
        );
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn run_single(
        &mut self,
        index: usize,
        moves: &[Move],
        dependencies: &[Option<usize>],
        staged: &mut HashMap<usize, PathBuf>,
        failed_dependencies: &mut HashSet<usize>,
        result: &mut RenameResult,
        log: Option<&mut CheckedSession>,
    ) {
        let movement = &moves[index];
        let temp = staged.remove(&index);
        let source_path = temp
            .clone()
            .unwrap_or_else(|| physical_entry(&movement.source.parent, &movement.source.path));
        let dependency = dependencies[index];
        let operation = if dependency.is_some_and(|dep| failed_dependencies.contains(&dep)) {
            Err(io::Error::other("待移动的目标占用项暂存或放置失败"))
        } else {
            self.place(movement, &source_path, dependency.is_some())
        };
        match operation {
            Ok(actual) => {
                crate::debug_event!(
                    "core.absolute_rename",
                    "run move_ok row={} old={:?} actual={:?}",
                    movement.row,
                    movement.source.path.display(),
                    actual.display()
                );
                record_success(result, log, movement, actual);
            }
            Err(error) => {
                failed_dependencies.insert(index);
                let mut reason = format_move_error(error);
                if let Some(temp) = temp {
                    self.rollback_staged(movement, &temp, &mut reason);
                }
                crate::debug_warn!(
                    "core.absolute_rename",
                    "run move_failed row={} old={:?} target={:?} err={}",
                    movement.row,
                    movement.source.path.display(),
                    movement.target.display(),
                    reason
                );
                report_failure(result, log, movement, reason);
            }
        }
    }

    fn run_cycle(
        &mut self,
        cycle: &[usize],
        moves: &[Move],
        staged: &mut HashMap<usize, PathBuf>,
        failed_dependencies: &mut HashSet<usize>,
        result: &mut RenameResult,
        mut log: Option<&mut CheckedSession>,
    ) {
        let temps: Vec<(usize, PathBuf)> = cycle
            .iter()
            .map(|&idx| (idx, staged.remove(&idx).expect("cycle member is staged")))
            .collect();

        // Pre-validate every cycle member before placing any member so all source
        // slots remain free for clean rollback if any member cannot be placed.
        let mut precheck_failure: Option<(usize, io::Error)> = None;
        for &(idx, ref temp) in &temps {
            let movement = &moves[idx];
            let check = (|| -> io::Result<()> {
                self.check_source(movement, temp)?;
                let parent = parent_of(&movement.target);
                self.check_parent(parent, &movement.parent, true)?;
                let actual = physical_entry(&movement.parent, &movement.target);
                let actual = absolute_path::target(&actual, true)?;
                if entry_identity(&actual)?.is_some() {
                    return Err(io::Error::other("待移动的目标占用项已变化"));
                }
                Ok(())
            })();
            if let Err(error) = check {
                precheck_failure = Some((idx, error));
                break;
            }
        }

        if let Some((failed_idx, error)) = precheck_failure {
            let failed_message = format_move_error(error);
            crate::debug_warn!(
                "core.absolute_rename",
                "run cycle_precheck_failed failed_row={} cycle_len={} err={}",
                moves[failed_idx].row,
                temps.len(),
                failed_message
            );
            for (idx, temp) in temps {
                failed_dependencies.insert(idx);
                let movement = &moves[idx];
                let mut reason = if idx == failed_idx {
                    failed_message.clone()
                } else {
                    "交换环中其他项目验证失败，已回滚".into()
                };
                self.rollback_staged(movement, &temp, &mut reason);
                report_failure(result, log.as_deref_mut(), movement, reason);
            }
            return;
        }

        let mut placed: Vec<(usize, PathBuf, PathBuf)> = Vec::with_capacity(temps.len());
        let mut placement_failure: Option<(usize, io::Error)> = None;
        for &(idx, ref temp) in &temps {
            let movement = &moves[idx];
            match self.place(movement, temp, true) {
                Ok(actual) => placed.push((idx, actual, temp.clone())),
                Err(error) => {
                    placement_failure = Some((idx, error));
                    break;
                }
            }
        }

        if let Some((failed_idx, error)) = placement_failure {
            // Move already-placed members back to their temporary paths first so
            // all original source slots are free for full cycle rollback.
            let failed_message = format_move_error(error);
            crate::debug_warn!(
                "core.absolute_rename",
                "run cycle_place_failed failed_row={} placed_before_fail={} cycle_len={} err={}",
                moves[failed_idx].row,
                placed.len(),
                temps.len(),
                failed_message
            );
            let mut undo_errors: HashMap<usize, String> = HashMap::new();
            for (idx, candidate, temp) in placed.into_iter().rev() {
                let movement = &moves[idx];
                let actual = physical_entry(&movement.parent, &candidate);
                let undone = self
                    .check_source(movement, &actual)
                    .and_then(|()| rename_no_replace(&actual, &temp));
                if let Err(undo_error) = undone {
                    undo_errors.insert(
                        idx,
                        format!(
                            "回滚已放置项失败，当前路径: \"{}\"；{undo_error}",
                            actual.display()
                        ),
                    );
                }
            }
            for (idx, temp) in temps {
                failed_dependencies.insert(idx);
                let movement = &moves[idx];
                let mut reason = if idx == failed_idx {
                    failed_message.clone()
                } else {
                    "交换环中其他项目放置失败，已尝试回滚".into()
                };
                if let Some(undo_error) = undo_errors.get(&idx) {
                    reason.push('\n');
                    reason.push_str(undo_error);
                } else {
                    self.rollback_staged(movement, &temp, &mut reason);
                }
                report_failure(result, log.as_deref_mut(), movement, reason);
            }
            return;
        }

        crate::debug_event!(
            "core.absolute_rename",
            "run cycle_ok cycle_len={}",
            placed.len()
        );
        for (idx, actual, _) in placed {
            crate::debug_event!(
                "core.absolute_rename",
                "run move_ok row={} old={:?} actual={:?}",
                moves[idx].row,
                moves[idx].source.path.display(),
                actual.display()
            );
            record_success(result, log.as_deref_mut(), &moves[idx], actual);
        }
    }

    fn rollback_staged(&mut self, movement: &Move, temp: &Path, reason: &mut String) {
        let restore = self.check_source(movement, temp).and_then(|()| {
            rename_no_replace(
                temp,
                &physical_entry(&movement.source.parent, &movement.source.path),
            )
        });
        if let Err(error) = restore {
            reason.push_str(&format!(
                "\n暂存恢复失败，恢复路径: \"{}\"；{error}",
                temp.display()
            ));
        }
    }

    fn check_parent(&mut self, path: &Path, expected: &Parent, create: bool) -> io::Result<()> {
        loop {
            let current = Parent::read(path)?;
            let changed = || io::Error::other(format!("父目录已变化: {path:?}"));
            let Some(extra) = current.existing.strip_prefix(expected.existing.as_slice()) else {
                return Err(changed());
            };
            if key(&current.resolved) != key(&expected.resolved) {
                return Err(changed());
            }
            for (directory, identity) in extra {
                if self.created.get(&key(&absolute_path::physical(directory)?)) != Some(identity) {
                    return Err(changed());
                }
            }
            if !create || current.missing.is_empty() {
                return Ok(());
            }
            let (anchor, _) = current.existing.last().expect("parent root exists");
            let physical_anchor = absolute_path::physical(anchor)?;
            let missing = physical_anchor.join(&current.missing[0]);
            if self.created.contains_key(&key(&missing)) {
                return Err(changed());
            }
            fs::create_dir(&missing)?;
            let new = Parent::read(&missing)?;
            let metadata = fs::symlink_metadata(&missing)?;
            if native_move::is_redirect(&metadata)
                || !new.missing.is_empty()
                || key(&new.resolved) != key(&missing)
            {
                return Err(changed());
            }
            let (_, identity) = new.existing.last().expect("created directory");
            self.created.insert(key(&missing), *identity);
        }
    }

    fn check_source(&mut self, movement: &Move, actual: &Path) -> io::Result<()> {
        self.check_parent(
            parent_of(&movement.source.path),
            &movement.source.parent,
            false,
        )?;
        movement.source.check_entry(actual)
    }

    fn stage(&mut self, movement: &Move) -> io::Result<PathBuf> {
        self.check_parent(parent_of(&movement.target), &movement.parent, false)?;
        let source = physical_entry(&movement.source.parent, &movement.source.path);
        loop {
            let temporary =
                source.with_file_name(format!(".__onomedit_tmp_{}", uuid::Uuid::new_v4().simple()));
            let temporary = absolute_path::target(&temporary, true)?;
            let name = key(&temporary);
            if self.reserved.contains(&name) {
                continue;
            }
            self.check_source(movement, &source)?;
            match rename_no_replace(&source, &temporary) {
                Ok(()) => {
                    self.reserved.insert(name);
                    return Ok(temporary);
                }
                Err(error) if occupied(&error) => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn place(
        &mut self,
        movement: &Move,
        source_path: &Path,
        has_dependency: bool,
    ) -> io::Result<PathBuf> {
        self.check_source(movement, source_path)?;
        let parent = parent_of(&movement.target);
        self.check_parent(parent, &movement.parent, true)?;
        for index in 0.. {
            let candidate = if index == 0 {
                movement.target.clone()
            } else {
                numbered_path_for(&movement.target, index, movement.source.identity.is_dir())
            };
            let candidate = absolute_path::target(&candidate, true)?;
            let candidate_key = movement.parent.child_key(&candidate);
            if index != 0 && self.reserved.contains(&candidate_key) {
                continue;
            }
            let actual = physical_entry(&movement.parent, &candidate);
            let actual = absolute_path::target(&actual, true)?;
            self.check_source(movement, source_path)?;
            self.check_parent(parent, &movement.parent, false)?;
            if entry_identity(&actual)?.is_none() {
                match rename_no_replace(source_path, &actual) {
                    Ok(()) => {
                        self.reserved.insert(candidate_key);
                        return Ok(candidate);
                    }
                    Err(error)
                        if occupied(&error)
                            || entry_identity(&actual).is_ok_and(|entry| entry.is_some()) => {}
                    Err(error) => return Err(error),
                }
            }
            if has_dependency {
                return Err(io::Error::other("待移动的目标占用项已变化"));
            }
            if self.exact_targets {
                return Err(io::Error::other("预览目标已被占用，请重新生成计划"));
            }
        }
        unreachable!()
    }
}

fn format_move_error(error: io::Error) -> String {
    if error.kind() == io::ErrorKind::CrossesDevices {
        format!("跨卷移动需要在同一卷内执行 ({error})")
    } else {
        error.to_string()
    }
}

fn record_success(
    result: &mut RenameResult,
    mut log: Option<&mut CheckedSession>,
    movement: &Move,
    actual: PathBuf,
) {
    let recorded = log.as_deref_mut().map_or(Ok(()), |log| {
        if log.is_restore() {
            log.record_restore(movement.restore_entry.expect("absolute restore entry ref"))
        } else {
            log.record(&movement.source.path, &actual)
        }
    });
    if let Err(error) = recorded {
        let errors = if log.as_ref().is_some_and(|log| log.is_restore()) {
            &mut result.state_errors
        } else {
            &mut result.log_errors
        };
        errors.push(format!(
            "项目已移动至 \"{}\"，写入恢复日志失败: {error}",
            actual.display()
        ));
    }
    result.success.push((movement.source.path.clone(), actual));
}

fn report_failure(
    result: &mut RenameResult,
    log: Option<&mut CheckedSession>,
    movement: &Move,
    mut reason: String,
) {
    if let Some(log) = log
        && let Err(error) = log.record_error(&movement.describe(&reason))
    {
        reason.push_str(&format!("\n写入错误日志失败: {error}"));
        result.log_errors.push(format!("写入错误日志失败: {error}"));
    }
    result.failed.push((
        movement.source.path.clone(),
        movement.target.clone(),
        format!("第 {} 行: {reason}", movement.row),
    ));
}

#[cfg(all(test, any(windows, target_os = "linux", target_os = "macos")))]
mod tests {
    use super::*;

    fn plan(pairs: &[RenamePair]) -> MovePlan {
        let cwd = std::env::current_dir().unwrap();
        let sources = pairs
            .iter()
            .map(|pair| Source::read(&pair.old, &cwd).unwrap())
            .collect();
        MovePlan::build(sources, pairs, None).unwrap()
    }

    #[test]
    fn absolute_native_move_rejects_existing_files() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.txt");
        let target = root.path().join("target.txt");
        fs::write(&source, "source").unwrap();
        fs::write(&target, "target").unwrap();
        assert!(rename_no_replace(&source, &target).is_err());
        assert_eq!(fs::read_to_string(&source).unwrap(), "source");
        assert_eq!(fs::read_to_string(&target).unwrap(), "target");
    }

    #[test]
    fn absolute_move_numbers_late_collision_but_rejects_a_new_parent() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.txt");
        let second = root.path().join("second.txt");
        let target = root.path().join("target.txt");
        let parent = root.path().join("parent");
        fs::write(&source, "source").unwrap();
        fs::write(&second, "second").unwrap();
        let movement = plan(&[
            RenamePair::new(&source, &target),
            RenamePair::new(&second, parent.join("target.txt")),
        ]);
        fs::create_dir(&parent).unwrap();
        fs::write(&target, "late arrival").unwrap();
        let result = movement.execute(true).unwrap();
        assert_eq!(
            result.success,
            [(source, root.path().join("target (1).txt"))]
        );
        assert_eq!(result.failed.len(), 1);
        assert!(result.failed[0].2.contains("父目录已变化"));
        assert_eq!(fs::read_to_string(&second).unwrap(), "second");
        assert_eq!(fs::read_to_string(&target).unwrap(), "late arrival");
        assert!(!parent.join("target.txt").exists());
    }

    #[test]
    fn absolute_move_rolls_back_if_a_staged_dependency_changes() {
        let root = tempfile::tempdir().unwrap();
        let first = root.path().join("first.txt");
        let second = root.path().join("second.txt");
        fs::write(&first, "first").unwrap();
        fs::write(&second, "second").unwrap();
        let movement = plan(&[
            RenamePair::new(&first, &second),
            RenamePair::new(&second, &first),
        ]);
        fs::rename(&second, root.path().join("original-second.txt")).unwrap();
        fs::write(&second, "replacement").unwrap();
        let result = movement.execute(true).unwrap();
        assert_eq!(result.failed.len(), 2);
        assert!(result.success.is_empty());
        assert_eq!(fs::read_to_string(&first).unwrap(), "first");
        assert_eq!(fs::read_to_string(&second).unwrap(), "replacement");
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
    }

    #[test]
    fn absolute_chain_failure_rolls_back_staged_entries_without_stranding_temps() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a.txt");
        let b = root.path().join("b.txt");
        let c = root.path().join("c.txt");
        let missing_parent = root.path().join("future-parent");
        let d = missing_parent.join("d.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();

        let movement = plan(&[
            RenamePair::new(&a, &b),
            RenamePair::new(&b, &c),
            RenamePair::new(&c, &d),
        ]);
        // Externally create missing_parent after MovePlan::build so step 2 fails parent check.
        fs::create_dir(&missing_parent).unwrap();

        let result = movement.execute(true).unwrap();
        assert!(result.success.is_empty(), "{result:?}");
        assert_eq!(result.failed.len(), 3, "{result:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(fs::read_to_string(&c).unwrap(), "C");
        assert!(!d.exists());
        assert!(
            !fs::read_dir(root.path()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".__onomedit_tmp_")),
            "no temporary staged files may be stranded"
        );
    }

    #[test]
    fn absolute_move_numbers_colliding_dotted_directories_as_directories() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("old.dir");
        let occupied = root.path().join("v1.2");
        fs::create_dir(&source).unwrap();
        fs::write(source.join("inside.txt"), "payload").unwrap();
        fs::create_dir(&occupied).unwrap();

        let movement = plan(&[RenamePair::new(&source, &occupied)]);
        let result = movement.execute(true).unwrap();
        let expected = root.path().join("v1.2 (1)");
        assert_eq!(result.success, [(source, expected.clone())]);
        assert!(result.failed.is_empty());
        assert_eq!(
            fs::read_to_string(expected.join("inside.txt")).unwrap(),
            "payload"
        );
        assert!(occupied.is_dir());
    }
}
