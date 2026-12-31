use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

use crate::absolute_path::{self, Source};
use crate::absolute_rename::{MovePlan, check_log_conflicts};
use crate::collection::{self, path_key};
use crate::config::Config;
use crate::diff::{diff_text, levenshtein};
use crate::edit_file::{EditFile, EditFileError};
use crate::journal::{
    CheckedSession, RenameLogger, RestoreEntryRef, RestoreSnapshot, check_source_log_safety,
    check_target_log_safety, partial_indexes,
};
use crate::native_move::{Identity, entry_identity, occupied, rename_no_replace};
use crate::path::{PathItem, PathType};
use crate::rules;
use crate::safe_name::{numbered_path_for, sanitize_name, sanitize_non_empty};
use crate::template::{
    BatchContext, CompiledBatch, ProjectContext, RandomSource, compile_batch,
    has_template_expression, photo,
};
use chrono::{DateTime, FixedOffset, Local};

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
    pub pending_template: Option<TemplatePlan>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TemplateDisplayRow {
    pub original: String,
    pub edited: String,
    pub requested_target: PathBuf,
    pub actual_target: PathBuf,
    pub status: String,
}

#[derive(Debug, Clone)]
pub struct TemplatePlan {
    pub rows: Vec<TemplateDisplayRow>,
    pub pairs: Vec<RenamePair>,
    pub source_identities: IdentitySnapshot,
    pub project_contexts: Vec<ProjectContext>,
    pub batch_context: BatchContext,
    pub results: Vec<String>,
    target_parent_identities: Vec<Vec<(PathBuf, Option<Identity>)>>,
    absolute_target_parents: Option<Vec<absolute_path::Parent>>,
    absolute_sources: Option<Vec<Source>>,
}

pub enum PlanOutcome {
    Ordinary(Vec<RenamePair>),
    Template(Box<TemplatePlan>),
}

type ClipboardLoader = std::sync::Arc<dyn Fn() -> Option<String> + Send + Sync>;

pub struct PlanSession {
    pub items: Vec<PathItem>,
    edit_file: Option<EditFile>,
    absolute_sources: Option<Vec<Source>>,
    source_identities: Option<HashMap<PathBuf, Identity>>,
    batch_now: DateTime<FixedOffset>,
    metadata: Vec<(DateTime<FixedOffset>, DateTime<FixedOffset>, i64)>,
    clipboard_text: Option<String>,
    clipboard_loader: Option<ClipboardLoader>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct IdentitySnapshot(HashMap<PathBuf, Identity>);

impl IdentitySnapshot {
    pub fn capture<'a>(paths: impl IntoIterator<Item = &'a Path>) -> io::Result<Self> {
        paths
            .into_iter()
            .map(|path| {
                entry_identity(path)?
                    .map(|identity| (path.to_owned(), identity))
                    .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "源目录项不存在"))
            })
            .collect::<io::Result<HashMap<_, _>>>()
            .map(Self)
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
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
    clipboard_loader: Option<ClipboardLoader>,
    pub recursive: bool,
    absolute: bool,
}

impl RenamePipeline {
    pub fn new(config: Config) -> Self {
        Self {
            config,
            clipboard_text: None,
            clipboard_loader: None,
            recursive: false,
            absolute: false,
        }
    }

    pub fn with_clipboard_text(mut self, clipboard_text: Option<String>) -> Self {
        self.clipboard_text = clipboard_text;
        self
    }

    pub fn with_clipboard_loader<F>(mut self, loader: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        self.clipboard_loader = Some(std::sync::Arc::new(loader));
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
        self.prepare_with_source(raw_paths, collection::PathSource::Patterns)
    }

    pub fn prepare_with_source(
        &self,
        raw_paths: &[String],
        source: collection::PathSource,
    ) -> Result<PlanSession, PipelineError> {
        let started = crate::debug_log::is_enabled().then(Instant::now);
        let cwd = if self.absolute {
            if self.config.path_type != PathType::Full {
                crate::debug_warn!(
                    "core.pipeline",
                    "prepare rejected reason=absolute_requires_full path_type={:?}",
                    self.config.path_type
                );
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
        let paths = collection::collect(raw_paths, self.recursive, self.absolute, source);
        if paths.is_empty() {
            crate::debug_warn!(
                "core.pipeline",
                "prepare status=no_files raw_paths={} absolute={} recursive={}",
                raw_paths.len(),
                self.absolute,
                self.recursive
            );
            return Err(PipelineError::NoFiles);
        }
        if paths.iter().any(|path| path.to_str().is_none()) {
            crate::debug_warn!(
                "core.pipeline",
                "prepare status=non_utf8_path stage=collect"
            );
            return Err(PipelineError::NonUtf8Path);
        }
        let collected_count = paths.len();
        let mut items: Vec<PathItem> = paths.into_iter().map(PathItem::new).collect();
        if self.config.expand_subdirs {
            items = collection::expand(items, self.config.subdirs_depth, self.absolute);
        }
        if self.config.respect_gitignore {
            items = collection::filter_gitignored(items);
        }
        if items.iter().any(|item| item.full().to_str().is_none()) {
            crate::debug_warn!("core.pipeline", "prepare status=non_utf8_path stage=expand");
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
            crate::debug_warn!(
                "core.pipeline",
                "prepare status=no_files_after_exclude collected={} absolute={}",
                collected_count,
                self.absolute
            );
            return Err(PipelineError::NoFilesAfterExclude);
        }
        let snapshot_started = crate::debug_log::is_enabled().then(Instant::now);
        let source_identities = if self.absolute {
            None
        } else {
            Some(IdentitySnapshot::capture(items.iter().map(PathItem::full))?.0)
        };
        let batch_now = Local::now().fixed_offset();
        let metadata = items
            .iter()
            .map(|item| {
                let metadata = fs::symlink_metadata(item.full())?;
                let modified = metadata
                    .modified()
                    .unwrap_or(std::time::SystemTime::UNIX_EPOCH);
                let created = metadata
                    .created()
                    .or_else(|_| metadata.modified())
                    .unwrap_or(modified);
                Ok((
                    DateTime::<Local>::from(modified).fixed_offset(),
                    DateTime::<Local>::from(created).fixed_offset(),
                    metadata.len().min(i64::MAX as u64) as i64,
                ))
            })
            .collect::<io::Result<Vec<_>>>()?;
        let snapshot_ms = snapshot_started.map_or(0, |t| t.elapsed().as_millis());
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
        crate::debug_event!(
            "core.pipeline",
            "prepare status=ok raw_paths={} collected={} items={} absolute={} recursive={} path_type={:?} snapshot_ms={} edit_file={:?} elapsed_ms={}",
            raw_paths.len(),
            collected_count,
            items.len(),
            self.absolute,
            self.recursive,
            self.config.path_type,
            snapshot_ms,
            edit_file
                .as_ref()
                .map(|f| f.path().display().to_string())
                .unwrap_or_else(|| "none".to_owned()),
            started.map_or(0, |t| t.elapsed().as_millis())
        );
        Ok(PlanSession {
            items,
            edit_file,
            absolute_sources,
            source_identities,
            batch_now,
            metadata,
            clipboard_text: self.clipboard_text.clone(),
            clipboard_loader: self.clipboard_loader.clone(),
        })
    }

    pub fn finish_plan(&self, session: &PlanSession) -> Result<Vec<RenamePair>, PipelineError> {
        match self.finish_plan_outcome(session)? {
            PlanOutcome::Ordinary(pairs) => Ok(pairs),
            PlanOutcome::Template(plan) => Ok(plan.pairs),
        }
    }

    pub fn finish_plan_outcome(&self, session: &PlanSession) -> Result<PlanOutcome, PipelineError> {
        self.finish_plan_outcome_with_logger(session, None)
    }

    pub fn finish_plan_outcome_with_logger(
        &self,
        session: &PlanSession,
        logger: Option<&RenameLogger>,
    ) -> Result<PlanOutcome, PipelineError> {
        let absolute = session.absolute_sources.is_some();
        let path_type = if absolute {
            PathType::Full
        } else {
            self.config.path_type
        };
        let lines = if let Some(edit_file) = &session.edit_file {
            edit_file.read_lines_for_path_type(session.items.len(), path_type)?
        } else {
            session
                .items
                .iter()
                .map(|item| item.serialize(PathType::Full))
                .collect()
        };
        let enabled_rules: Vec<rules::CompiledRule> =
            if self.config.apply_rules && self.config.enable_auto_rules {
                rules::compile_rules(&self.config.auto_rules)
            } else {
                Vec::new()
            };
        let active_auto_rules = enabled_rules.len();
        let edited_rows =
            build_edited_rows(&session.items, &lines, path_type, absolute, &enabled_rules)?;
        let mut compile_eval_ms = 0u128;
        let ordinary_lines = if self.config.apply_rules {
            let eval_started = crate::debug_log::is_enabled().then(Instant::now);
            // An empty literal extension removes the suffix. In ordinary mode (no template
            // expressions), empty Name/Stem literals are also passed through so safety
            // sanitization or explicit non-empty validation handles them cleanly.
            let has_any_expression = edited_rows
                .iter()
                .any(|row| has_template_expression(&row.compile_text));
            let compile_lines: Vec<_> = edited_rows
                .iter()
                .map(|row| {
                    if row.compile_text.is_empty()
                        && (row.eval_mode == RowEvalMode::Ext || !has_any_expression)
                    {
                        "\u{e000}".to_owned()
                    } else {
                        row.compile_text.clone()
                    }
                })
                .collect();
            let compiled = compile_batch(&compile_lines)
                .map_err(|error| PipelineError::Template(error.to_string()))?;
            let original_values: Vec<_> = session
                .items
                .iter()
                .map(|item| item.serialize(path_type))
                .collect();
            let projects = template_projects(
                &session.items,
                &original_values,
                &session.metadata,
                &compiled,
            )?;
            let batch = if let Some(text) = session.clipboard_text.clone() {
                BatchContext::new(session.batch_now, Some(text))
            } else if let Some(loader) = session.clipboard_loader.clone() {
                BatchContext::from_shared_clipboard_loader(session.batch_now, loader)
            } else {
                BatchContext::new(session.batch_now, None)
            };
            let mut random = PipelineRandom;
            let mut results = compiled
                .evaluate(&projects, &batch, &mut random)
                .map_err(|error| PipelineError::Template(error.to_string()))?;
            compile_eval_ms = eval_started.map_or(0, |t| t.elapsed().as_millis());
            for (row, result) in edited_rows.iter().zip(&mut results) {
                if row.compile_text.is_empty()
                    && (row.eval_mode == RowEvalMode::Ext || !compiled.has_expressions())
                {
                    result.clear();
                }
            }
            if compiled.has_expressions() {
                let targets = template_targets(
                    self,
                    session,
                    path_type,
                    &edited_rows,
                    &results,
                    projects,
                    batch,
                    logger,
                )?;
                if crate::debug_log::is_enabled() {
                    let mut ready = 0usize;
                    let mut numbered = 0usize;
                    let mut unchanged = 0usize;
                    for row in &targets.rows {
                        match row.status.as_str() {
                            "ready" => ready += 1,
                            "unchanged" => unchanged += 1,
                            _ => numbered += 1,
                        }
                    }
                    crate::debug_event!(
                        "core.pipeline",
                        "finish_plan template=true absolute={} path_type={:?} auto_rules={} rows={} ready={} numbered={} unchanged={} compile_eval_ms={}",
                        absolute,
                        path_type,
                        active_auto_rules,
                        targets.rows.len(),
                        ready,
                        numbered,
                        unchanged,
                        compile_eval_ms
                    );
                }
                return Ok(PlanOutcome::Template(Box::new(targets)));
            }
            results
        } else {
            edited_rows
                .iter()
                .map(|row| row.compile_text.clone())
                .collect()
        };
        if absolute {
            let edited: Vec<PathBuf> = ordinary_lines.into_iter().map(PathBuf::from).collect();
            let mut ordinary_config = self.config.clone();
            ordinary_config.apply_rules = false;
            ordinary_config.enable_auto_rules = false;
            let ordinary_pipeline = RenamePipeline {
                config: ordinary_config,
                clipboard_text: self.clipboard_text.clone(),
                clipboard_loader: self.clipboard_loader.clone(),
                recursive: self.recursive,
                absolute: self.absolute,
            };
            let pairs = ordinary_pipeline.plan_absolute(&session.items, &edited)?;
            crate::debug_event!(
                "core.pipeline",
                "finish_plan template=false absolute=true path_type={:?} auto_rules={} pairs={} compile_eval_ms={}",
                path_type,
                active_auto_rules,
                pairs.len(),
                compile_eval_ms
            );
            Ok(PlanOutcome::Ordinary(pairs))
        } else {
            let pairs = session
                .items
                .iter()
                .zip(&edited_rows)
                .zip(&ordinary_lines)
                .map(|((item, row), value)| {
                    let target =
                        materialize_ordinary_target(row, value, self.config.safety.sanitize)?;
                    if item.full() != target {
                        check_source_log_safety(item.full())?;
                        check_target_log_safety(&target)?;
                    }
                    Ok(RenamePair::new(item.full(), target))
                })
                .collect::<Result<Vec<_>, PipelineError>>()?;
            crate::debug_event!(
                "core.pipeline",
                "finish_plan template=false absolute=false path_type={:?} auto_rules={} pairs={} compile_eval_ms={}",
                path_type,
                active_auto_rules,
                pairs.len(),
                compile_eval_ms
            );
            check_ordinary_plan(&pairs, logger)?;
            Ok(PlanOutcome::Ordinary(pairs))
        }
    }

    fn plan_absolute(
        &self,
        items: &[PathItem],
        edited: &[PathBuf],
    ) -> Result<Vec<RenamePair>, PipelineError> {
        let compiled_rules = if self.config.apply_rules && self.config.enable_auto_rules {
            rules::compile_rules(&self.config.auto_rules)
        } else {
            Vec::new()
        };
        items
            .iter()
            .zip(edited)
            .enumerate()
            .map(|(index, (item, edited))| {
                let mut full = edited.clone();
                let operation = (|| {
                    absolute_path::target(&full, false)?;
                    for rule in &compiled_rules {
                        apply_absolute_rule(&mut full, item.is_dir(), rule, false)?;
                    }
                    let current = PathItem::with_directory_hint(&full, item.is_dir());
                    let mut name = current.name();
                    if self.config.safety.sanitize {
                        name = sanitize_name(&name, "_");
                    } else if cfg!(windows) && name.contains(':') {
                        return Err(io::Error::other("路径包含 Windows 备用数据流分隔符"));
                    }
                    full = current.directory().join(name);
                    let target = absolute_path::target(&full, true)?;
                    if item.full() != target {
                        check_source_log_safety(item.full())?;
                    }
                    Ok(target)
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
        let compiled_rules = if self.config.apply_rules && self.config.enable_auto_rules {
            rules::compile_rules(&self.config.auto_rules)
        } else {
            Vec::new()
        };
        items
            .iter()
            .zip(edited)
            .map(|(item, edited)| {
                let mut full = edited.clone();
                let is_dir = item.is_dir();
                for rule in &compiled_rules {
                    let current = PathItem::with_directory_hint(&full, is_dir);
                    let value = rule.apply(&current.field(rule.scope()));
                    full = current.with_field(rule.scope(), &value);
                }
                if self.config.safety.sanitize {
                    if self.config.path_type == PathType::Full {
                        if let Ok(sanitized) =
                            crate::path::sanitize_full_target(&full.to_string_lossy())
                        {
                            full = sanitized;
                        } else {
                            let current = PathItem::with_directory_hint(&full, is_dir);
                            let name = sanitize_non_empty(&current.name(), "_");
                            full = current.directory().join(name);
                        }
                    } else if full == item.directory() {
                        full = item.directory().join("_");
                    } else if full.parent() == Some(item.directory()) {
                        let current = PathItem::with_directory_hint(&full, is_dir);
                        let name = if self.config.path_type == PathType::Stem {
                            let stem = sanitize_name(&current.stem(), "_");
                            sanitize_non_empty(&format!("{stem}{}", current.ext()), "_")
                        } else {
                            sanitize_non_empty(&current.name(), "_")
                        };
                        full = item.directory().join(name);
                    } else {
                        let raw = full
                            .strip_prefix(item.directory())
                            .unwrap_or(&full)
                            .to_string_lossy();
                        let name = if self.config.path_type == PathType::Stem
                            && !item.ext().is_empty()
                            && let Some(stem_part) = raw.strip_suffix(&item.ext())
                        {
                            let stem = sanitize_name(stem_part, "_");
                            sanitize_non_empty(&format!("{stem}{}", item.ext()), "_")
                        } else {
                            sanitize_non_empty(&raw, "_")
                        };
                        full = item.directory().join(name);
                    }
                } else if self.config.path_type != PathType::Full && full == item.directory() {
                    full = item.full().to_owned();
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
        let outcome = self.finish_plan_outcome_with_logger(&session, logger.as_ref())?;
        if let PlanOutcome::Template(plan) = outcome {
            crate::debug_event!(
                "core.pipeline",
                "complete mode=template_pending dry_run=true pairs={} duplicate_check=ok",
                plan.pairs.len()
            );
            return Ok(PipelineOutcome {
                pairs: plan.pairs.clone(),
                pending_template: Some(*plan),
                dry_run: true,
                temp_path,
                ..PipelineOutcome::default()
            });
        }
        let PlanOutcome::Ordinary(pairs) = outcome else {
            unreachable!()
        };
        let mode = if session.absolute_sources.is_some() {
            "absolute"
        } else {
            "ordinary"
        };
        if let Err(error) = check_duplicate_targets(&pairs) {
            crate::debug_warn!(
                "core.pipeline",
                "complete mode={} dry_run={} pairs={} duplicate_check=conflicts({})",
                mode,
                dry_run,
                pairs.len(),
                error.conflicts.len()
            );
            return Err(error.into());
        }
        crate::debug_event!(
            "core.pipeline",
            "complete mode={} dry_run={} pairs={} duplicate_check=ok",
            mode,
            dry_run,
            pairs.len()
        );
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

impl RenamePipeline {
    pub fn execute_template_plan(
        &self,
        plan: &TemplatePlan,
        selected_indexes: &[usize],
        logger: Option<RenameLogger>,
    ) -> Result<RenameResult, PipelineError> {
        let mut indexes = selected_indexes.to_vec();
        indexes.sort_unstable();
        indexes.dedup();
        if indexes.iter().any(|index| *index >= plan.pairs.len()) {
            return Err(PipelineError::Template("模板计划选择包含无效行".into()));
        }
        let pairs: Vec<_> = indexes
            .iter()
            .map(|index| plan.pairs[*index].clone())
            .collect();
        let mode = if plan.absolute_sources.is_some() {
            "template_exact_absolute"
        } else {
            "template_exact"
        };
        if let Err(error) = check_duplicate_targets(&pairs) {
            crate::debug_warn!(
                "core.pipeline",
                "execute_template_plan mode={} dry_run=false selected={} duplicate_check=conflicts({})",
                mode,
                pairs.len(),
                error.conflicts.len()
            );
            return Err(error.into());
        }
        crate::debug_event!(
            "core.pipeline",
            "execute_template_plan mode={} dry_run=false selected={} duplicate_check=ok",
            mode,
            pairs.len()
        );
        let snapshot = plan.source_identities.for_pairs(&pairs);
        for pair in &pairs {
            let expected = snapshot
                .0
                .get(&pair.old)
                .copied()
                .ok_or_else(|| PipelineError::Template("缺少计划源身份快照".into()))?;
            if entry_identity(&pair.old)? != Some(expected) {
                return Err(PipelineError::Template(format!(
                    "源项目已变化，请重新生成计划: {}",
                    pair.old.display()
                )));
            }
        }
        if let Some(sources) = &plan.absolute_sources {
            let selected_sources: Vec<Source> = indexes
                .iter()
                .map(|&index| sources[index].clone())
                .collect();
            for source in &selected_sources {
                if absolute_path::Parent::read(source.path.parent().expect("absolute source"))?
                    != source.parent
                {
                    return Err(PipelineError::Template(format!(
                        "source parent changed; create a new plan: {}",
                        source.path.display()
                    )));
                }
                source.check_entry(&source.path).map_err(|error| {
                    PipelineError::Template(format!("source changed; create a new plan: {error}"))
                })?;
            }
            if let Some(expected_parents) = &plan.absolute_target_parents {
                for &index in &indexes {
                    let target_parent = plan.pairs[index]
                        .requested_new
                        .parent()
                        .expect("absolute target parent");
                    let current = absolute_path::Parent::read(target_parent)?;
                    if current != expected_parents[index] {
                        return Err(PipelineError::Template(format!(
                            "target parent changed; create a new plan: {}",
                            target_parent.display()
                        )));
                    }
                }
            }
            let source_keys: HashSet<_> = pairs.iter().map(|pair| path_key(&pair.old)).collect();
            for pair in &pairs {
                if let Some(ancestor) = pair.requested_new.ancestors().skip(1).find(|path| {
                    source_keys.contains(&path_key(path))
                        && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
                }) {
                    return Err(PipelineError::Template(format!(
                        "target depends on a selected source directory: {}",
                        ancestor.display()
                    )));
                }
                if entry_identity(&pair.requested_new)?.is_some()
                    && !source_keys.contains(&path_key(&pair.requested_new))
                {
                    return Err(PipelineError::Template(format!(
                        "预览目标已被占用，请重新生成计划: {}",
                        pair.requested_new.display()
                    )));
                }
            }
            let move_plan = MovePlan::build(selected_sources, &pairs, logger.as_ref())?;
            return move_plan.execute_exact(true);
        }
        let source_keys: HashSet<_> = pairs.iter().map(|pair| path_key(&pair.old)).collect();
        let mut checked_parents = HashSet::new();
        for &index in &indexes {
            for (parent, expected) in &plan.target_parent_identities[index] {
                if checked_parents.insert(parent.clone()) && entry_identity(parent)? != *expected {
                    return Err(PipelineError::Template(format!(
                        "target parent changed; create a new plan: {}",
                        parent.display()
                    )));
                }
            }
        }
        for pair in &pairs {
            if let Some(ancestor) = pair.requested_new.ancestors().skip(1).find(|path| {
                source_keys.contains(&path_key(path))
                    && fs::symlink_metadata(path).is_ok_and(|metadata| metadata.is_dir())
            }) {
                return Err(PipelineError::Template(format!(
                    "target depends on a selected source directory: {}",
                    ancestor.display()
                )));
            }
            if entry_identity(&pair.requested_new)?.is_some()
                && !source_keys.contains(&path_key(&pair.requested_new))
            {
                return Err(PipelineError::Template(format!(
                    "预览目标已被占用，请重新生成计划: {}",
                    pair.requested_new.display()
                )));
            }
        }
        if let Some(log) = &logger {
            check_log_conflicts(&pairs, log)?;
        }
        let checked = logger
            .as_ref()
            .map(|log| log.begin_checked_session(true))
            .transpose()?;
        let mut renamer = Renamer::with_checked_log_and_identities(checked, Some(snapshot.0));
        renamer.exact_targets = true;
        Ok(renamer.run(&pairs)?)
    }
}

struct PipelineRandom;
impl RandomSource for PipelineRandom {
    fn random_digits(&mut self, length: usize) -> String {
        use rand::Rng;
        (0..length)
            .map(|_| char::from(b'0' + rand::rng().random_range(0..10)))
            .collect()
    }
    fn uuid(&mut self) -> String {
        uuid::Uuid::new_v4().to_string()
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum RowEvalMode {
    Full,
    Name,
    Stem,
    Ext,
}

struct EditedRow {
    dir: PathBuf,
    stem: String,
    ext: String,
    eval_mode: RowEvalMode,
    compile_text: String,
    display_edited: String,
}

fn has_template_syntax(text: &str) -> bool {
    text.contains("${") || text.contains("$$")
}

// Mask expression bytes so literal dots and separators retain their original offsets.
// The strict compiler handles malformed expressions and reports their row and column.
fn strip_template_expressions(text: &str) -> String {
    let mut literals = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut depth = 0;
    let mut quoted = false;
    while let Some(ch) = chars.next() {
        if !quoted && ch == '$' && chars.peek() == Some(&'{') {
            chars.next();
            depth += 1;
            literals.push_str("__");
        } else if depth == 0 {
            literals.push(ch);
            if ch == '$' && chars.next_if_eq(&'$').is_some() {
                literals.push('$');
            }
        } else {
            literals.extend(std::iter::repeat_n('_', ch.len_utf8()));
            match ch {
                '\\' if quoted => {
                    if let Some(escaped) = chars.next() {
                        literals.extend(std::iter::repeat_n('_', escaped.len_utf8()));
                    }
                }
                '"' => quoted = !quoted,
                '}' if !quoted => depth -= 1,
                _ => {}
            }
        }
    }
    literals
}

fn split_name_parts_preserving_templates(name: &str, is_dir: bool) -> (String, String) {
    if is_dir || name.is_empty() {
        return (name.to_owned(), String::new());
    }
    let literals = name
        .contains("${")
        .then(|| strip_template_expressions(name));
    if let Some(dot) = literals.as_deref().unwrap_or(name).rfind('.')
        && dot > 0
    {
        return (name[..dot].to_owned(), name[dot..].to_owned());
    }
    (name.to_owned(), String::new())
}

fn split_template_path(text: &str) -> (&str, &str) {
    let literals = has_template_syntax(text).then(|| strip_template_expressions(text));
    let start = literals
        .as_deref()
        .unwrap_or(text)
        .rfind(std::path::is_separator)
        .map_or(0, |index| index + 1);
    text.split_at(start)
}

fn apply_leaf_rule(name: &str, is_dir: bool, rule: &rules::CompiledRule) -> String {
    if rule.scope() == PathType::Name {
        return rule.apply(name);
    }
    let (stem, ext) = split_name_parts_preserving_templates(name, is_dir);
    match rule.scope() {
        PathType::Stem => format!("{}{ext}", rule.apply(&stem)),
        PathType::Ext => format!("{stem}{}", rule.apply(&ext)),
        _ => unreachable!("expected a stem or extension rule"),
    }
}

fn validate_absolute_intermediate(path: &Path, allow_templates: bool) -> io::Result<()> {
    if !allow_templates || !has_template_syntax(&path.to_string_lossy()) {
        absolute_path::target(path, false)?;
    }
    Ok(())
}

fn check_absolute_leaf(name: &str) -> io::Result<()> {
    if matches!(name, "" | "." | "..") {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "目标文件名不能为空或指向目录",
        ));
    }
    Ok(())
}

fn apply_absolute_rule(
    full: &mut PathBuf,
    is_dir: bool,
    rule: &rules::CompiledRule,
    allow_templates: bool,
) -> io::Result<()> {
    let text = full.to_string_lossy();
    *full = if rule.scope() == PathType::Full {
        PathBuf::from(rule.apply(&text))
    } else {
        let (parent, name) = split_template_path(&text);
        check_absolute_leaf(name)?;
        let new_name = apply_leaf_rule(name, is_dir, rule);
        check_absolute_leaf(&new_name)?;
        let literals = (allow_templates && has_template_syntax(&new_name))
            .then(|| strip_template_expressions(&new_name));
        let literal_name = literals.as_deref().unwrap_or(&new_name);
        absolute_path::check_name_segment(literal_name)?;
        if literals.is_some() && literal_name.contains('\\') {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "名称段包含路径分隔符",
            ));
        }
        if cfg!(windows) && literal_name.contains(':') {
            return Err(io::Error::other("路径包含 Windows 备用数据流分隔符"));
        }
        PathBuf::from(format!("{parent}{new_name}"))
    };
    validate_absolute_intermediate(full, allow_templates)
}

fn build_edited_rows(
    items: &[PathItem],
    lines: &[String],
    path_type: PathType,
    absolute: bool,
    enabled_rules: &[rules::CompiledRule],
) -> Result<Vec<EditedRow>, PipelineError> {
    if enabled_rules.is_empty() {
        let eval_mode = match path_type {
            PathType::Full => RowEvalMode::Full,
            PathType::Name => RowEvalMode::Name,
            PathType::Stem => RowEvalMode::Stem,
            PathType::Ext => RowEvalMode::Ext,
        };
        return Ok(items
            .iter()
            .zip(lines)
            .map(|(item, line)| EditedRow {
                dir: item.directory().to_owned(),
                stem: item.stem(),
                ext: item.ext(),
                eval_mode,
                compile_text: line.clone(),
                display_edited: line.clone(),
            })
            .collect());
    }

    if absolute {
        return items
            .iter()
            .zip(lines)
            .enumerate()
            .map(
                |(index, (item, line))| -> Result<EditedRow, PipelineError> {
                    let mut full = PathBuf::from(line);
                    let operation = (|| -> io::Result<()> {
                        validate_absolute_intermediate(&full, true)?;
                        for rule in enabled_rules {
                            apply_absolute_rule(&mut full, item.is_dir(), rule, true)?;
                        }
                        Ok(())
                    })();
                    operation.map_err(|error| {
                        PipelineError::Absolute(absolute_path::row_error(
                            index + 1,
                            item.full(),
                            &full,
                            error,
                        ))
                    })?;
                    let text = full.to_string_lossy().into_owned();
                    Ok(EditedRow {
                        dir: item.directory().to_owned(),
                        stem: item.stem(),
                        ext: item.ext(),
                        eval_mode: RowEvalMode::Full,
                        compile_text: text.clone(),
                        display_edited: text,
                    })
                },
            )
            .collect();
    }

    if enabled_rules.iter().all(|rule| rule.scope() == path_type) {
        let eval_mode = match path_type {
            PathType::Full => RowEvalMode::Full,
            PathType::Name => RowEvalMode::Name,
            PathType::Stem => RowEvalMode::Stem,
            PathType::Ext => RowEvalMode::Ext,
        };
        return Ok(items
            .iter()
            .zip(lines)
            .map(|(item, line)| {
                let mut value = line.clone();
                for rule in enabled_rules {
                    value = rule.apply(&value);
                }
                EditedRow {
                    dir: item.directory().to_owned(),
                    stem: item.stem(),
                    ext: item.ext(),
                    eval_mode,
                    compile_text: value.clone(),
                    display_edited: value,
                }
            })
            .collect());
    }

    items
        .iter()
        .zip(lines)
        .map(|(item, line)| {
            let dir = item.directory().to_owned();
            let is_dir = item.is_dir();
            let mut full_override = match path_type {
                PathType::Full => Some(PathBuf::from(line)),
                _ => None,
            };
            let (mut stem, mut ext) = match path_type {
                PathType::Full => (item.stem(), item.ext()),
                PathType::Name => split_name_parts_preserving_templates(line, is_dir),
                PathType::Stem => (line.clone(), item.ext()),
                PathType::Ext => (item.stem(), line.clone()),
            };
            let mut stem_touched = matches!(path_type, PathType::Stem | PathType::Name);
            let mut ext_touched = matches!(path_type, PathType::Ext | PathType::Name);

            for rule in enabled_rules {
                if let Some(full) = &mut full_override {
                    let text = full.to_string_lossy();
                    *full = if rule.scope() == PathType::Full {
                        PathBuf::from(rule.apply(&text))
                    } else if has_template_syntax(&text) {
                        let (parent, name) = split_template_path(&text);
                        let updated = apply_leaf_rule(name, is_dir, rule);
                        PathBuf::from(format!("{parent}{updated}"))
                    } else {
                        let current = PathItem::with_directory_hint(&full, is_dir);
                        let updated = rule.apply(&current.field(rule.scope()));
                        current.with_field(rule.scope(), &updated)
                    };
                    continue;
                }
                match rule.scope() {
                    PathType::Full => {
                        let current_full = dir.join(format!("{stem}{ext}"));
                        let current_text = current_full.to_string_lossy();
                        let updated = rule.apply(&current_text);
                        if updated != current_text {
                            full_override = Some(PathBuf::from(updated));
                        }
                    }
                    PathType::Name => {
                        let combined = format!("{stem}{ext}");
                        let updated = rule.apply(&combined);
                        if updated != combined {
                            stem_touched = true;
                            ext_touched = true;
                            (stem, ext) = split_name_parts_preserving_templates(&updated, is_dir);
                        }
                    }
                    PathType::Stem => {
                        let updated = rule.apply(&stem);
                        if updated != stem {
                            stem_touched = true;
                            stem = updated;
                        }
                    }
                    PathType::Ext => {
                        if !is_dir {
                            let updated = rule.apply(&ext);
                            if updated != ext {
                                ext_touched = true;
                                ext = updated;
                            }
                        }
                    }
                }
            }

            if let Some(full) = full_override {
                let text = full.to_string_lossy().into_owned();
                return Ok(EditedRow {
                    dir,
                    stem,
                    ext,
                    eval_mode: RowEvalMode::Full,
                    compile_text: text.clone(),
                    display_edited: text,
                });
            }

            let (eval_mode, compile_text) = match path_type {
                PathType::Full => unreachable!("full path_type sets full_override"),
                PathType::Name => (RowEvalMode::Name, format!("{stem}{ext}")),
                PathType::Stem => {
                    if ext_touched && has_template_syntax(&ext) {
                        (RowEvalMode::Name, format!("{stem}{ext}"))
                    } else {
                        (RowEvalMode::Stem, stem.clone())
                    }
                }
                PathType::Ext => {
                    if stem_touched && has_template_syntax(&stem) {
                        (RowEvalMode::Name, format!("{stem}{ext}"))
                    } else {
                        (RowEvalMode::Ext, ext.clone())
                    }
                }
            };
            let display_edited = compile_text.clone();
            Ok(EditedRow {
                dir,
                stem,
                ext,
                eval_mode,
                compile_text,
                display_edited,
            })
        })
        .collect()
}

fn materialize_ordinary_target(
    row: &EditedRow,
    value: &str,
    sanitize: bool,
) -> Result<PathBuf, PipelineError> {
    match row.eval_mode {
        RowEvalMode::Full => {
            if sanitize {
                Ok(crate::path::sanitize_full_target(value)?)
            } else {
                Ok(crate::path::validate_unsanitized_target(value)?)
            }
        }
        RowEvalMode::Name => Ok(crate::path::join_name_target(&row.dir, value, sanitize)?),
        RowEvalMode::Stem => {
            if sanitize {
                let stem = sanitize_name(value, "_");
                Ok(crate::path::join_name_target(
                    &row.dir,
                    &format!("{stem}{}", row.ext),
                    true,
                )?)
            } else {
                Ok(crate::path::join_name_target(
                    &row.dir,
                    &format!("{value}{}", row.ext),
                    false,
                )?)
            }
        }
        RowEvalMode::Ext => Ok(crate::path::join_name_target(
            &row.dir,
            &format!("{}{value}", row.stem),
            sanitize,
        )?),
    }
}

// A later move must not relocate a previous result or claim a directory
// created for another row. Reserve those directories for suffix allocation too.
fn ordinary_ancestors(pairs: &[RenamePair]) -> HashSet<String> {
    let mut parents = HashSet::new();
    for pair in pairs.iter().filter(|pair| pair.old != pair.requested_new) {
        for path in [&pair.old, &pair.requested_new] {
            let key = path_key(path);
            for parent in Path::new(&key).ancestors().skip(1) {
                if !parents.insert(parent.to_string_lossy().into_owned()) {
                    break;
                }
            }
        }
    }
    parents
}

fn check_ordinary_plan(pairs: &[RenamePair], logger: Option<&RenameLogger>) -> io::Result<()> {
    let parents = ordinary_ancestors(pairs);
    for (index, pair) in pairs.iter().enumerate() {
        if pair.old != pair.requested_new
            && (parents.contains(&path_key(&pair.old))
                || parents.contains(&path_key(&pair.requested_new)))
        {
            return Err(io::Error::other(absolute_path::row_error(
                index + 1,
                &pair.old,
                &pair.requested_new,
                "存在目录依赖，请拆成多次执行",
            )));
        }
    }
    if let Some(logger) = logger {
        for pair in pairs.iter().filter(|pair| pair.old != pair.requested_new) {
            check_source_log_safety(&pair.old)?;
            check_target_log_safety(&pair.requested_new)?;
        }
        check_log_conflicts(pairs, logger)?;
    }
    Ok(())
}

fn check_target_source_dependencies(
    pairs: &[RenamePair],
    source_keys: &HashSet<String>,
) -> Result<(), PipelineError> {
    for pair in pairs {
        if pair
            .requested_new
            .ancestors()
            .skip(1)
            .any(|ancestor| source_keys.contains(&path_key(ancestor)))
        {
            return Err(PipelineError::Template(format!(
                "target depends on a selected source directory: {}",
                pair.requested_new.display()
            )));
        }
    }
    Ok(())
}

fn check_target_ancestor_dependencies(pairs: &[RenamePair]) -> Result<(), PipelineError> {
    let target_keys: HashSet<_> = pairs
        .iter()
        .map(|pair| path_key(&pair.requested_new))
        .collect();
    for pair in pairs {
        if let Some(ancestor) = pair
            .requested_new
            .ancestors()
            .skip(1)
            .find(|ancestor| target_keys.contains(&path_key(ancestor)))
        {
            return Err(PipelineError::Template(format!(
                "one target is an ancestor of another target: {}",
                ancestor.display()
            )));
        }
    }
    Ok(())
}

fn template_projects(
    items: &[PathItem],
    values: &[String],
    metadata: &[(DateTime<FixedOffset>, DateTime<FixedOffset>, i64)],
    compiled: &CompiledBatch,
) -> Result<Vec<ProjectContext>, PipelineError> {
    let cwd = std::env::current_dir()?;
    let count = items.len() as i64;
    items
        .iter()
        .zip(values)
        .zip(metadata)
        .enumerate()
        .map(|(index, ((item, value), (mtime, ctime, size)))| {
            let resolved_full = if item.full().is_absolute() {
                absolute_path::lexical(item.full())
            } else {
                absolute_path::lexical(&cwd.join(item.full()))
            };
            let parent = resolved_full
                .parent()
                .and_then(Path::file_name)
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned();
            let project = ProjectContext::new(
                value.clone(),
                item.stem(),
                item.name(),
                item.ext(),
                resolved_full.to_string_lossy().into_owned(),
                parent,
                *mtime,
                *ctime,
                *size,
                index as i64 + 1,
                count,
            );
            // Resolve only actual variable references, once for both preflight and evaluation.
            if compiled.uses_taken_at(index)
                && let Some(date) = photo::capture_time(item.full())
            {
                return Ok(project.with_taken_at(date));
            }
            Ok(project)
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
fn template_targets(
    pipeline: &RenamePipeline,
    session: &PlanSession,
    path_type: PathType,
    edited: &[EditedRow],
    results: &[String],
    project_contexts: Vec<ProjectContext>,
    batch_context: BatchContext,
    logger: Option<&RenameLogger>,
) -> Result<TemplatePlan, PipelineError> {
    let mut requested = Vec::with_capacity(results.len());
    for (index, ((item, row), result)) in session.items.iter().zip(edited).zip(results).enumerate()
    {
        let target = if row.eval_mode == RowEvalMode::Full {
            let raw = PathBuf::from(result);
            // On Windows target_structure rejects ADS before normal sanitization. Clean
            // generated leaf colons (e.g. HH:mm) without altering roots or literal ADS.
            #[cfg(windows)]
            let raw = if session.absolute_sources.is_some()
                && pipeline.config.safety.sanitize
                && let Some((_, leaf)) = result.rsplit_once(std::path::is_separator)
                && leaf.contains(':')
                && has_template_expression(&row.compile_text)
                && !strip_template_expressions(&row.compile_text)
                    .rsplit(std::path::is_separator)
                    .next()
                    .is_some_and(|name| name.contains(':'))
            {
                let prefix = &result[..result.len() - leaf.len()];
                PathBuf::from(format!("{prefix}{}", leaf.replace(':', "_")))
            } else {
                raw
            };
            absolute_path::target_structure(&raw).map_err(|error| {
                PipelineError::Absolute(absolute_path::row_error(
                    index + 1,
                    item.full(),
                    &raw,
                    error,
                ))
            })?;
            let target = if pipeline.config.safety.sanitize {
                let mut clean = PathBuf::new();
                for component in raw.components() {
                    use std::path::Component;
                    match component {
                        Component::Prefix(prefix) => clean.push(prefix.as_os_str()),
                        Component::RootDir => clean.push(component.as_os_str()),
                        Component::CurDir => {}
                        Component::ParentDir => {
                            return Err(PipelineError::Template(format!(
                                "row {}: parent path segments are not allowed",
                                index + 1
                            )));
                        }
                        Component::Normal(part) => {
                            clean.push(sanitize_non_empty(&part.to_string_lossy(), "_"))
                        }
                    }
                }
                clean
            } else {
                raw
            };
            absolute_path::target(&target, true).map_err(|error| {
                PipelineError::Absolute(absolute_path::row_error(
                    index + 1,
                    item.full(),
                    &target,
                    error,
                ))
            })?;
            if item.full() != target {
                check_source_log_safety(item.full())?;
            }
            target
        } else {
            let target = materialize_ordinary_target(row, result, pipeline.config.safety.sanitize)?;
            if item.full() != target {
                check_source_log_safety(item.full())?;
                check_target_log_safety(&target)?;
            }
            target
        };
        requested.push(target);
    }
    let pairs: Vec<_> = session
        .items
        .iter()
        .zip(&requested)
        .map(|(item, target)| RenamePair::new(item.full(), target))
        .collect();
    check_duplicate_targets(&pairs)?;
    let mut requested_keys = HashSet::new();
    if pairs
        .iter()
        .any(|pair| !requested_keys.insert(path_key(&pair.requested_new)))
    {
        return Err(PipelineError::Template(
            "template rows produce duplicate targets".into(),
        ));
    }
    let source_keys: HashSet<_> = session
        .items
        .iter()
        .map(|item| path_key(item.full()))
        .collect();
    check_target_source_dependencies(&pairs, &source_keys)?;
    check_target_ancestor_dependencies(&pairs)?;

    let all_requested_keys: HashSet<_> = pairs
        .iter()
        .map(|pair| path_key(&pair.requested_new))
        .collect();
    let mut reserved = HashSet::new();
    let mut rows = Vec::with_capacity(pairs.len());
    let mut frozen_pairs = Vec::with_capacity(pairs.len());
    for ((pair, item), row) in pairs.iter().zip(&session.items).zip(edited) {
        let mut actual = pair.requested_new.clone();
        let mut suffix = 1_u64;
        while {
            let key = path_key(&actual);
            let another_requested =
                key != path_key(&pair.requested_new) && all_requested_keys.contains(&key);
            let occupied_entry = entry_identity(&actual)?.is_some()
                && (!source_keys.contains(&key) || actual != pair.requested_new);
            another_requested || occupied_entry || reserved.contains(&key)
        } {
            actual = numbered_path_for(&pair.requested_new, suffix, item.is_dir());
            suffix += 1;
        }
        reserved.insert(path_key(&actual));
        frozen_pairs.push(RenamePair::new(&pair.old, &actual));
        rows.push(TemplateDisplayRow {
            original: item.serialize(path_type),
            edited: row.display_edited.clone(),
            requested_target: pair.requested_new.clone(),
            actual_target: actual.clone(),
            status: if pair.old == actual {
                "unchanged"
            } else if actual != pair.requested_new {
                "numbered conflict target"
            } else {
                "ready"
            }
            .into(),
        });
    }
    check_duplicate_targets(&frozen_pairs)?;
    check_target_source_dependencies(&frozen_pairs, &source_keys)?;
    check_target_ancestor_dependencies(&frozen_pairs)?;

    let absolute_target_parents = if let Some(sources) = &session.absolute_sources {
        let _ = MovePlan::build(sources.clone(), &frozen_pairs, logger)?;
        Some(
            frozen_pairs
                .iter()
                .map(|pair| {
                    absolute_path::Parent::read(
                        pair.requested_new
                            .parent()
                            .expect("validated absolute target parent"),
                    )
                })
                .collect::<io::Result<Vec<_>>>()?,
        )
    } else {
        None
    };

    if absolute_target_parents.is_none()
        && let Some(logger) = logger
    {
        check_log_conflicts(&frozen_pairs, logger)?;
    }
    let source_identities = if session.absolute_sources.is_some() {
        IdentitySnapshot(
            session
                .items
                .iter()
                .map(|item| {
                    entry_identity(item.full())?
                        .map(|identity| (item.full().to_owned(), identity))
                        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "模板源项目不存在"))
                })
                .collect::<io::Result<HashMap<_, _>>>()?,
        )
    } else {
        session.identity_snapshot()
    };
    let target_parent_identities = frozen_pairs
        .iter()
        .map(|pair| {
            pair.requested_new
                .ancestors()
                .skip(1)
                .map(|path| Ok((path.to_owned(), entry_identity(path)?)))
                .collect::<io::Result<Vec<_>>>()
        })
        .collect::<io::Result<Vec<_>>>()?;
    Ok(TemplatePlan {
        rows,
        pairs: frozen_pairs,
        source_identities,
        project_contexts,
        batch_context,
        results: results.to_vec(),
        target_parent_identities,
        absolute_target_parents,
        absolute_sources: session.absolute_sources.clone(),
    })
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
    exact_targets: bool,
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
            exact_targets: false,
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
            exact_targets: false,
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
            exact_targets: false,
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
        if self.checked_log.is_none()
            && !self.exact_targets
            && let Err(error) = check_ordinary_plan(pairs, self.logger.as_ref())
        {
            return Ok(RenameResult {
                failed: pairs
                    .iter()
                    .map(|pair| {
                        (
                            pair.old.clone(),
                            pair.requested_new.clone(),
                            error.to_string(),
                        )
                    })
                    .collect(),
                ..RenameResult::default()
            });
        }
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
        let started = crate::debug_log::is_enabled().then(Instant::now);
        let is_restore = log.as_ref().is_some_and(|log| log.is_restore());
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

        let mut seen_sources = HashSet::with_capacity(pairs.len());
        let has_duplicate_source = pairs
            .iter()
            .any(|pair| !seen_sources.insert(path_key(&pair.old)));
        if has_duplicate_source {
            for (index, pair) in pairs.iter().enumerate() {
                let mut single_reserved: HashSet<String> =
                    [path_key(&pair.old), path_key(&pair.requested_new)]
                        .into_iter()
                        .collect();
                let is_dir =
                    fs::symlink_metadata(&pair.old).is_ok_and(|metadata| metadata.is_dir());
                self.run_direct_pair(
                    index,
                    pairs,
                    &identities,
                    is_dir,
                    is_restore,
                    &mut single_reserved,
                    &mut move_entry,
                    log.as_deref_mut(),
                    &mut result,
                );
            }
            crate::debug_event!(
                "core.pipeline",
                "renamer done pairs={} exact_targets={} restore={} success={} skipped={} failed={} log_errors={} state_errors={} elapsed_ms={}",
                pairs.len(),
                self.exact_targets,
                is_restore,
                result.success.len(),
                result.skipped.len(),
                result.failed.len(),
                result.log_errors.len(),
                result.state_errors.len(),
                started.map_or(0, |t| t.elapsed().as_millis())
            );
            return result;
        }

        let is_dirs: Vec<bool> = pairs
            .iter()
            .map(|pair| fs::symlink_metadata(&pair.old).is_ok_and(|metadata| metadata.is_dir()))
            .collect();
        let active_by_old: HashMap<String, usize> = pairs
            .iter()
            .enumerate()
            .filter(|(_, pair)| pair.old != pair.requested_new)
            .map(|(index, pair)| (path_key(&pair.old), index))
            .collect();
        let dependencies: Vec<Option<usize>> = pairs
            .iter()
            .map(|pair| {
                if pair.old == pair.requested_new {
                    None
                } else {
                    active_by_old.get(&path_key(&pair.requested_new)).copied()
                }
            })
            .collect();
        let mut reserved: HashSet<String> = pairs
            .iter()
            .flat_map(|pair| [path_key(&pair.old), path_key(&pair.requested_new)])
            .collect();
        if !is_restore && !self.exact_targets {
            reserved.extend(ordinary_ancestors(pairs));
        }
        let mut done = vec![false; pairs.len()];
        let mut failed_deps = HashSet::new();

        // A restore phase can include a shift or swap whose peer disappeared.
        // Mark it before any move can populate that path with another file.
        if let Some(checked) = log.as_deref_mut().filter(|log| log.is_restore()) {
            for &idx in dependencies.iter().flatten() {
                let pair = &pairs[idx];
                if !done[idx] && matches!(entry_identity(&pair.old), Ok(None)) {
                    record_restore_failure(&mut result, checked, pair, "源目录项不存在".into());
                    done[idx] = true;
                }
            }
        }

        for start in 0..pairs.len() {
            if done[start] {
                continue;
            }
            let pair = &pairs[start];
            if pair.old == pair.requested_new {
                done[start] = true;
                result.skipped.push(pair.old.clone());
                crate::debug_event!(
                    "core.pipeline",
                    "renamer skip index={} path={:?}",
                    start,
                    pair.old.display()
                );
                if is_restore {
                    self.record(
                        log.as_deref_mut(),
                        start,
                        &pair.old,
                        &pair.requested_new,
                        &mut result,
                    );
                }
                continue;
            }

            let mut chain = Vec::new();
            let mut visited = HashMap::new();
            let mut current = start;
            let mut cycle_start = None;
            while !done[current] && pairs[current].old != pairs[current].requested_new {
                if let Some(&pos) = visited.get(&current) {
                    cycle_start = Some(pos);
                    break;
                }
                visited.insert(current, chain.len());
                chain.push(current);
                if let Some(dep) = dependencies[current]
                    && !done[dep]
                    && (dep == current || entry_identity(&pairs[dep].old).ok().flatten().is_some())
                {
                    current = dep;
                } else {
                    break;
                }
            }

            if let Some(pos) = cycle_start {
                let cycle = &chain[pos..];
                for &idx in cycle {
                    done[idx] = true;
                }
                self.run_cycle(
                    cycle,
                    pairs,
                    &identities,
                    &is_dirs,
                    is_restore,
                    &mut reserved,
                    &mut failed_deps,
                    &mut move_entry,
                    log.as_deref_mut(),
                    &mut result,
                );
                for &idx in chain[..pos].iter().rev() {
                    done[idx] = true;
                    let is_dir = is_dirs[idx]
                        || fs::symlink_metadata(&pairs[idx].old)
                            .is_ok_and(|metadata| metadata.is_dir());
                    let ok = self.run_chain_entry(
                        idx,
                        &pairs[idx],
                        dependencies[idx],
                        identities[idx],
                        is_dir,
                        is_restore,
                        &mut reserved,
                        &failed_deps,
                        &mut move_entry,
                        log.as_deref_mut(),
                        &mut result,
                    );
                    if !ok {
                        failed_deps.insert(idx);
                    }
                }
            } else {
                for &idx in chain.iter().rev() {
                    done[idx] = true;
                    let is_dir = is_dirs[idx]
                        || fs::symlink_metadata(&pairs[idx].old)
                            .is_ok_and(|metadata| metadata.is_dir());
                    let ok = self.run_chain_entry(
                        idx,
                        &pairs[idx],
                        dependencies[idx],
                        identities[idx],
                        is_dir,
                        is_restore,
                        &mut reserved,
                        &failed_deps,
                        &mut move_entry,
                        log.as_deref_mut(),
                        &mut result,
                    );
                    if !ok {
                        failed_deps.insert(idx);
                    }
                }
            }
        }
        crate::debug_event!(
            "core.pipeline",
            "renamer done pairs={} exact_targets={} restore={} success={} skipped={} failed={} log_errors={} state_errors={} elapsed_ms={}",
            pairs.len(),
            self.exact_targets,
            is_restore,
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
    fn run_direct_pair(
        &mut self,
        index: usize,
        pairs: &[RenamePair],
        identities: &[Option<Identity>],
        is_dir: bool,
        is_restore: bool,
        reserved: &mut HashSet<String>,
        move_entry: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
        log: Option<&mut CheckedSession>,
        result: &mut RenameResult,
    ) {
        let pair = &pairs[index];
        if pair.old == pair.requested_new {
            result.skipped.push(pair.old.clone());
            crate::debug_event!(
                "core.pipeline",
                "renamer skip index={} path={:?}",
                index,
                pair.old.display()
            );
            if is_restore {
                self.record(log, index, &pair.old, &pair.requested_new, result);
            }
            return;
        }
        if path_key(&pair.old) == path_key(&pair.requested_new) {
            let mut failed_deps = HashSet::new();
            let mut is_dirs = vec![false; pairs.len()];
            is_dirs[index] = is_dir;
            self.run_cycle(
                &[index],
                pairs,
                identities,
                &is_dirs,
                is_restore,
                reserved,
                &mut failed_deps,
                move_entry,
                log,
                result,
            );
            return;
        }
        let empty_failed = HashSet::new();
        self.run_chain_entry(
            index,
            pair,
            None,
            identities[index],
            is_dir,
            is_restore,
            reserved,
            &empty_failed,
            move_entry,
            log,
            result,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn run_chain_entry(
        &mut self,
        index: usize,
        pair: &RenamePair,
        dependency: Option<usize>,
        expected_identity: Option<Identity>,
        is_dir: bool,
        is_restore: bool,
        reserved: &mut HashSet<String>,
        failed_deps: &HashSet<usize>,
        move_entry: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
        log: Option<&mut CheckedSession>,
        result: &mut RenameResult,
    ) -> bool {
        let mut actual_new = pair.requested_new.clone();
        let operation = (|| -> io::Result<()> {
            check_identity(&pair.old, expected_identity)?;
            if is_restore {
                crate::debug_event!(
                    "core.pipeline",
                    "restore_identity index={} status={} path={:?}",
                    index,
                    if expected_identity.is_some() {
                        "match"
                    } else {
                        "legacy_no_identity"
                    },
                    pair.old.display()
                );
            }
            if pair.old.to_str().is_none() || actual_new.to_str().is_none() {
                return Err(io::Error::other(PipelineError::NonUtf8Path));
            }
            if dependency.is_some_and(|dep| failed_deps.contains(&dep))
                && entry_identity(&actual_new)?.is_some()
            {
                return Err(io::Error::other("待移动的目标占用项移动失败"));
            }
            loop {
                if entry_identity(&actual_new)?.is_some() {
                    if self.exact_targets {
                        return Err(io::Error::other("预览目标已被占用，请重新生成计划"));
                    }
                    actual_new = next_available_path(&pair.requested_new, is_dir, reserved);
                    crate::debug_event!(
                        "core.pipeline",
                        "renamer numbered index={} requested={:?} actual={:?}",
                        index,
                        pair.requested_new.display(),
                        actual_new.display()
                    );
                }
                check_identity(&pair.old, expected_identity)?;
                match move_entry(&pair.old, &actual_new) {
                    Ok(()) => {
                        reserved.insert(path_key(&actual_new));
                        return Ok(());
                    }
                    Err(error) if occupied(&error) => {
                        if self.exact_targets {
                            return Err(io::Error::other("预览目标已被占用，请重新生成计划"));
                        }
                        reserved.insert(path_key(&actual_new));
                        actual_new = next_available_path(&pair.requested_new, is_dir, reserved);
                        crate::debug_event!(
                            "core.pipeline",
                            "renamer numbered_retry index={} requested={:?} actual={:?}",
                            index,
                            pair.requested_new.display(),
                            actual_new.display()
                        );
                    }
                    Err(error) => return Err(error),
                }
            }
        })();
        match operation {
            Ok(()) => {
                crate::debug_event!(
                    "core.pipeline",
                    "renamer move_ok index={} old={:?} actual={:?}",
                    index,
                    pair.old.display(),
                    actual_new.display()
                );
                result.success.push((pair.old.clone(), actual_new.clone()));
                self.record(log, index, &pair.old, &actual_new, result);
                true
            }
            Err(error) => {
                crate::debug_warn!(
                    "core.pipeline",
                    "renamer move_failed index={} old={:?} target={:?} err={}",
                    index,
                    pair.old.display(),
                    actual_new.display(),
                    error
                );
                result
                    .failed
                    .push((pair.old.clone(), actual_new.clone(), error.to_string()));
                Self::record_error(
                    log,
                    &format!(
                        "{} -> {}: {error}",
                        pair.old.display(),
                        actual_new.display()
                    ),
                    result,
                );
                false
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn run_cycle(
        &mut self,
        cycle: &[usize],
        pairs: &[RenamePair],
        identities: &[Option<Identity>],
        is_dirs: &[bool],
        is_restore: bool,
        reserved: &mut HashSet<String>,
        failed_deps: &mut HashSet<usize>,
        move_entry: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
        mut log: Option<&mut CheckedSession>,
        result: &mut RenameResult,
    ) {
        // Pre-check all cycle members before staging anything.
        let mut precheck_failure: Option<(usize, io::Error)> = None;
        for &idx in cycle {
            let pair = &pairs[idx];
            let check = (|| -> io::Result<()> {
                check_identity(&pair.old, identities[idx])?;
                if is_restore {
                    crate::debug_event!(
                        "core.pipeline",
                        "restore_identity index={} status={} path={:?}",
                        idx,
                        if identities[idx].is_some() {
                            "match"
                        } else {
                            "legacy_no_identity"
                        },
                        pair.old.display()
                    );
                }
                if pair.old.to_str().is_none() || pair.requested_new.to_str().is_none() {
                    return Err(io::Error::other(PipelineError::NonUtf8Path));
                }
                if entry_identity(&pair.old)?.is_none() {
                    return Err(io::Error::new(
                        io::ErrorKind::NotFound,
                        format!("源目录项不存在: {}", pair.old.display()),
                    ));
                }
                Ok(())
            })();
            if let Err(error) = check {
                precheck_failure = Some((idx, error));
                break;
            }
        }
        if let Some((failed_idx, error)) = precheck_failure {
            let failed_message = error.to_string();
            for &idx in cycle {
                failed_deps.insert(idx);
                let pair = &pairs[idx];
                let reason = if idx == failed_idx {
                    failed_message.clone()
                } else {
                    "交换环中其他项目验证失败，已跳过".into()
                };
                result
                    .failed
                    .push((pair.old.clone(), pair.requested_new.clone(), reason.clone()));
                Self::record_error(
                    log.as_deref_mut(),
                    &format!(
                        "{} -> {}: {reason}",
                        pair.old.display(),
                        pair.requested_new.display()
                    ),
                    result,
                );
            }
            return;
        }

        // Break the cycle by staging cycle[1] (or cycle[0] for a case-only self-move).
        let (break_idx, middle_order): (usize, Vec<usize>) = if cycle.len() == 1 {
            (cycle[0], Vec::new())
        } else {
            let mut order = Vec::with_capacity(cycle.len() - 1);
            order.push(cycle[0]);
            order.extend(cycle[2..].iter().copied().rev());
            (cycle[1], order)
        };

        let break_old = &pairs[break_idx].old;
        let mut temporary = self.temp_name(break_old);
        let staged = loop {
            if let Err(error) = check_identity(break_old, identities[break_idx]) {
                break Err(error);
            }
            match move_entry(break_old, &temporary) {
                Ok(()) => break Ok(temporary),
                Err(error) if occupied(&error) => {
                    temporary = self.temp_name(break_old);
                }
                Err(error) => break Err(error),
            }
        };
        let temp = match staged {
            Ok(temp) => {
                crate::debug_event!(
                    "core.pipeline",
                    "renamer stage displaced={} from={:?} to={:?}",
                    break_idx,
                    break_old.display(),
                    temp.display()
                );
                temp
            }
            Err(error) => {
                let failed_message = error.to_string();
                for &idx in cycle {
                    failed_deps.insert(idx);
                    let pair = &pairs[idx];
                    let reason = if idx == break_idx {
                        failed_message.clone()
                    } else {
                        "交换环中待移动项暂存失败，已跳过".into()
                    };
                    result.failed.push((
                        pair.old.clone(),
                        pair.requested_new.clone(),
                        reason.clone(),
                    ));
                    Self::record_error(
                        log.as_deref_mut(),
                        &format!(
                            "{} -> {}: {reason}",
                            pair.old.display(),
                            pair.requested_new.display()
                        ),
                        result,
                    );
                }
                return;
            }
        };

        let mut completed_moves: Vec<(usize, PathBuf)> = Vec::with_capacity(cycle.len());
        let mut middle_failure: Option<(usize, io::Error)> = None;
        for idx in middle_order {
            let pair = &pairs[idx];
            let step = (|| -> io::Result<PathBuf> {
                check_identity(&pair.old, identities[idx])?;
                if entry_identity(&pair.requested_new)?.is_some() {
                    return Err(io::Error::other(if self.exact_targets {
                        "预览目标已被占用，请重新生成计划"
                    } else {
                        "待移动的目标占用项已变化"
                    }));
                }
                move_entry(&pair.old, &pair.requested_new)?;
                reserved.insert(path_key(&pair.requested_new));
                Ok(pair.requested_new.clone())
            })();
            match step {
                Ok(actual) => completed_moves.push((idx, actual)),
                Err(error) => {
                    middle_failure = Some((idx, error));
                    break;
                }
            }
        }

        if let Some((failed_idx, error)) = middle_failure {
            self.rollback_cycle(
                cycle,
                break_idx,
                &temp,
                completed_moves,
                failed_idx,
                error.to_string(),
                pairs,
                identities,
                failed_deps,
                move_entry,
                log,
                result,
            );
            return;
        }

        let break_pair = &pairs[break_idx];
        let mut final_target = break_pair.requested_new.clone();
        let mut temp_identity_mismatch = false;
        let final_step = (|| -> io::Result<PathBuf> {
            loop {
                if let Err(error) = check_identity(&temp, identities[break_idx]) {
                    temp_identity_mismatch = true;
                    return Err(error);
                }
                if entry_identity(&final_target)?.is_some() {
                    if self.exact_targets {
                        return Err(io::Error::other("预览目标已被占用，请重新生成计划"));
                    }
                    if cycle.len() >= 2 {
                        return Err(io::Error::other("待移动的目标占用项已变化"));
                    }
                    final_target = next_available_path(
                        &break_pair.requested_new,
                        is_dirs[break_idx],
                        reserved,
                    );
                }
                match move_entry(&temp, &final_target) {
                    Ok(()) => {
                        reserved.insert(path_key(&final_target));
                        return Ok(final_target.clone());
                    }
                    Err(error) if occupied(&error) => {
                        if self.exact_targets {
                            return Err(io::Error::other("预览目标已被占用，请重新生成计划"));
                        }
                        if cycle.len() >= 2 {
                            return Err(io::Error::other("待移动的目标占用项已变化"));
                        }
                        reserved.insert(path_key(&final_target));
                        final_target = next_available_path(
                            &break_pair.requested_new,
                            is_dirs[break_idx],
                            reserved,
                        );
                    }
                    Err(error) => return Err(error),
                }
            }
        })();

        match final_step {
            Ok(actual) => {
                completed_moves.push((break_idx, actual));
                for (idx, target) in completed_moves {
                    let old = &pairs[idx].old;
                    crate::debug_event!(
                        "core.pipeline",
                        "renamer move_ok index={} old={:?} actual={:?}",
                        idx,
                        old.display(),
                        target.display()
                    );
                    result.success.push((old.clone(), target.clone()));
                    self.record(log.as_deref_mut(), idx, old, &target, result);
                }
            }
            Err(error) if temp_identity_mismatch => {
                // The staged temp entry no longer matches the original identity, so rolling
                // it back onto the original slot would corrupt data. Commit already-moved
                // entries and report the identity mismatch on the staged entry.
                for (idx, target) in completed_moves {
                    let old = &pairs[idx].old;
                    crate::debug_event!(
                        "core.pipeline",
                        "renamer move_ok index={} old={:?} actual={:?}",
                        idx,
                        old.display(),
                        target.display()
                    );
                    result.success.push((old.clone(), target.clone()));
                    self.record(log.as_deref_mut(), idx, old, &target, result);
                }
                failed_deps.insert(break_idx);
                let reason = format!("{error}；暂存项保留在: {}", temp.display());
                crate::debug_warn!(
                    "core.pipeline",
                    "renamer staged_move_failed index={} old={:?} target={:?} err={}",
                    break_idx,
                    break_pair.old.display(),
                    final_target.display(),
                    reason
                );
                result
                    .failed
                    .push((break_pair.old.clone(), final_target.clone(), reason.clone()));
                Self::record_error(
                    log.as_deref_mut(),
                    &format!(
                        "{} -> {}: {reason}",
                        break_pair.old.display(),
                        final_target.display()
                    ),
                    result,
                );
            }
            Err(error) => {
                self.rollback_cycle(
                    cycle,
                    break_idx,
                    &temp,
                    completed_moves,
                    break_idx,
                    error.to_string(),
                    pairs,
                    identities,
                    failed_deps,
                    move_entry,
                    log,
                    result,
                );
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn rollback_cycle(
        &self,
        cycle: &[usize],
        break_idx: usize,
        temp: &Path,
        completed_moves: Vec<(usize, PathBuf)>,
        failed_idx: usize,
        failed_message: String,
        pairs: &[RenamePair],
        identities: &[Option<Identity>],
        failed_deps: &mut HashSet<usize>,
        move_entry: &mut impl FnMut(&Path, &Path) -> io::Result<()>,
        mut log: Option<&mut CheckedSession>,
        result: &mut RenameResult,
    ) {
        let mut undo_errors: HashMap<usize, String> = HashMap::new();
        for (idx, actual) in completed_moves.into_iter().rev() {
            let old = &pairs[idx].old;
            let undone =
                check_identity(&actual, identities[idx]).and_then(|()| move_entry(&actual, old));
            if let Err(undo_error) = undone {
                undo_errors.insert(
                    idx,
                    format!(
                        "回滚已移动项失败 ({undo_error})，当前路径: {}",
                        actual.display()
                    ),
                );
            }
        }

        let break_old = &pairs[break_idx].old;
        let can_rollback_temp = check_identity(temp, identities[break_idx]).is_ok()
            && entry_identity(break_old).ok().flatten().is_none();
        let temp_note = if can_rollback_temp {
            match move_entry(temp, break_old) {
                Ok(()) => Some("（暂存项已回滚至原路径）".to_owned()),
                Err(rollback_error) => Some(format!(
                    "；暂存回滚失败 ({rollback_error})，暂存项保留在: {}",
                    temp.display()
                )),
            }
        } else {
            Some(format!("；暂存项保留在: {}", temp.display()))
        };

        for &idx in cycle {
            failed_deps.insert(idx);
            let pair = &pairs[idx];
            let mut reason = if idx == failed_idx {
                failed_message.clone()
            } else {
                "交换环中其他项目移动失败，已回滚".into()
            };
            if let Some(undo_error) = undo_errors.get(&idx) {
                reason.push('；');
                reason.push_str(undo_error);
            }
            if idx == break_idx
                && let Some(note) = &temp_note
            {
                reason.push_str(note);
            }
            crate::debug_warn!(
                "core.pipeline",
                "renamer cycle_failed index={} old={:?} target={:?} err={}",
                idx,
                pair.old.display(),
                pair.requested_new.display(),
                reason
            );
            result
                .failed
                .push((pair.old.clone(), pair.requested_new.clone(), reason.clone()));
            Self::record_error(
                log.as_deref_mut(),
                &format!(
                    "{} -> {}: {reason}",
                    pair.old.display(),
                    pair.requested_new.display()
                ),
                result,
            );
        }
    }

    pub fn run_checked(
        pairs: &[RenamePair],
        logger: Option<RenameLogger>,
    ) -> Result<RenameResult, PipelineError> {
        check_duplicate_targets(pairs)?;
        check_ordinary_plan(pairs, logger.as_ref())?;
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
        check_ordinary_plan(pairs, logger.as_ref())?;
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
        loop {
            self.temp_sequence += 1;
            let candidate = parent.join(format!(
                ".__onomedit_tmp_{}_{}",
                std::process::id(),
                self.temp_sequence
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
        if let Some(log) = log
            && let Err(error) = log.record_error(message)
        {
            result.log_errors.push(format!("写入错误日志失败: {error}"));
        }
    }
}

fn next_available_path(requested: &Path, is_dir: bool, reserved: &HashSet<String>) -> PathBuf {
    for number in 1_u64.. {
        let candidate = numbered_path_for(requested, number, is_dir);
        if !reserved.contains(&path_key(&candidate)) && fs::symlink_metadata(&candidate).is_err() {
            return candidate;
        }
    }
    unreachable!()
}

fn check_identity(path: &Path, expected: Option<Identity>) -> io::Result<()> {
    if let Some(expected) = expected
        && entry_identity(path)? != Some(expected)
    {
        crate::debug_warn!(
            "core.pipeline",
            "identity_check status=mismatch path={:?}",
            path.display()
        );
        return Err(io::Error::other("源目录项身份已变化，已跳过"));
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
            crate::debug_event!(
                "core.pipeline",
                "rename_ensure_parent create_dir_all parent={:?}",
                parent.display()
            );
            fs::create_dir_all(parent).map_err(|error| {
                // A collision in the parent cannot be resolved by numbering the leaf.
                if occupied(&error) {
                    io::Error::new(io::ErrorKind::NotADirectory, error)
                } else {
                    error
                }
            })?;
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
    let started = crate::debug_log::is_enabled().then(Instant::now);
    let operation = logger.lock_operation()?;
    if let Err(error) = snapshot.verify(logger) {
        crate::debug_warn!(
            "core.pipeline",
            "restore_snapshot verify=failed entries={} err={}",
            snapshot.entries().len(),
            error
        );
        return Err(error.into());
    }
    let original = snapshot.entries();
    let indexes = if let Some(lines) = partial_lines {
        partial_indexes(original, lines)?
    } else {
        (0..original.len()).collect()
    };
    crate::debug_event!(
        "core.pipeline",
        "restore_snapshot verify=ok snapshot_entries={} partial={} selected={}",
        original.len(),
        partial_lines.is_some(),
        indexes.len()
    );
    if indexes.is_empty() {
        return Ok(RenameResult::default());
    }
    let legacy_last_pairs: Vec<_> = indexes
        .iter()
        .rev()
        .copied()
        .filter(|&index| snapshot.is_legacy_last_entry(index))
        .map(|index| {
            let (old, new) = &original[index];
            RenamePair::new(new, old)
        })
        .collect();
    if !legacy_last_pairs.is_empty() {
        check_duplicate_targets(&legacy_last_pairs)?;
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
        let session_id = original_refs[session[0]].session_id;
        let is_legacy_history = snapshot.is_legacy_history_session(session_id, legacy_session);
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
            let missing_count = identities.iter().filter(|id| id.is_none()).count();
            crate::debug_warn!(
                "core.pipeline",
                "restore_snapshot legacy_identity_warning missing_count={} session_entries={}",
                missing_count,
                identities.len()
            );
            result
                .identity_warnings
                .push("部分日志记录没有身份数据，缺失项按路径兼容恢复".to_owned());
        }
        let current = restore_session(
            logger,
            &mut checked,
            &pairs,
            identities,
            entry_refs,
            is_legacy_history,
        );
        if !merge_restore_step(&mut result, &mut checked, &pairs, current)? {
            break;
        }
    }
    crate::debug_event!(
        "core.pipeline",
        "restore_snapshot done snapshot_entries={} selected={} success={} skipped={} failed={} log_errors={} state_errors={} identity_warnings={} elapsed_ms={}",
        original.len(),
        indexes.len(),
        result.success.len(),
        result.skipped.len(),
        result.failed.len(),
        result.log_errors.len(),
        result.state_errors.len(),
        result.identity_warnings.len(),
        started.map_or(0, |t| t.elapsed().as_millis())
    );
    Ok(result)
}

/// Sessions and phases both stop on error. Once anything has been consumed,
/// callers need the accumulated result even if a later step cannot start.
fn merge_restore_step(
    result: &mut RenameResult,
    checked: &mut CheckedSession,
    pairs: &[RenamePair],
    current: Result<RenameResult, PipelineError>,
) -> Result<bool, PipelineError> {
    match current {
        Ok(current) => merge_rename_result(result, current),
        Err(error) if result.success.is_empty() && result.skipped.is_empty() => return Err(error),
        Err(error) => {
            let reason = error.to_string();
            for pair in pairs {
                record_restore_failure(result, checked, pair, reason.clone());
            }
            return Ok(false);
        }
    }
    Ok(result.failed.is_empty() && result.log_errors.is_empty() && result.state_errors.is_empty())
}

fn restore_session(
    logger: &RenameLogger,
    checked: &mut CheckedSession,
    reverse_pairs: &[RenamePair],
    expected: Vec<Option<Identity>>,
    entry_refs: Vec<RestoreEntryRef>,
    allow_cross_session_phases: bool,
) -> Result<RenameResult, PipelineError> {
    if !allow_cross_session_phases {
        check_duplicate_targets(reverse_pairs)?;
    }
    let all_absolute = reverse_pairs.iter().all(|pair| {
        absolute_path::target(&pair.old, true).is_ok()
            && absolute_path::target(&pair.requested_new, true).is_ok()
    });
    let mut result = RenameResult::default();
    let mut expected_iter = expected.into_iter();
    let mut refs_iter = entry_refs.into_iter();
    let mut offset = 0;
    while offset < reverse_pairs.len() {
        let mut end = offset;
        let mut phase_sources = HashSet::new();
        let mut phase_targets = HashSet::new();
        while end < reverse_pairs.len() {
            let pair = &reverse_pairs[end];
            if pair.old == pair.requested_new {
                end += 1;
                continue;
            }
            let old_key = path_key(&pair.old);
            let new_key = path_key(&pair.requested_new);
            // Absolute preflight can isolate duplicate entries within a session.
            let duplicate_source =
                (allow_cross_session_phases || !all_absolute) && phase_sources.contains(&old_key);
            let duplicate_target = allow_cross_session_phases && phase_targets.contains(&new_key);
            // Within one session a missing peer of a shift or swap is a failure,
            // not a source to recreate by moving another entry first.
            let missing_produced_source = ((allow_cross_session_phases
                && phase_targets.contains(&old_key))
                || pair
                    .old
                    .ancestors()
                    .skip(1)
                    .any(|ancestor| phase_targets.contains(&path_key(ancestor))))
                && entry_identity(&pair.old).ok().flatten().is_none();
            if end > offset && (duplicate_source || duplicate_target || missing_produced_source) {
                break;
            }
            phase_sources.insert(old_key);
            phase_targets.insert(new_key);
            end += 1;
        }
        let phase_len = end - offset;
        let phase_pairs = &reverse_pairs[offset..end];
        let phase_expected: Vec<_> = expected_iter.by_ref().take(phase_len).collect();
        let phase_refs: Vec<_> = refs_iter.by_ref().take(phase_len).collect();
        let current = if all_absolute {
            restore_absolute_session(logger, checked, phase_pairs, phase_expected, phase_refs)
        } else {
            let renamer = Renamer {
                restore_identities: Some(phase_expected),
                restore_entry_refs: Some(phase_refs),
                ..Renamer::new(None)
            };
            check_log_conflicts(phase_pairs, logger)
                .map(|()| renamer.run_pairs(phase_pairs, rename_ensure_parent, Some(checked)))
                .map_err(PipelineError::from)
        };
        if !merge_restore_step(&mut result, checked, phase_pairs, current)? {
            break;
        }
        offset = end;
    }
    Ok(result)
}

fn restore_absolute_session(
    logger: &RenameLogger,
    checked: &mut CheckedSession,
    reverse_pairs: &[RenamePair],
    expected: Vec<Option<Identity>>,
    entry_refs: Vec<RestoreEntryRef>,
) -> Result<RenameResult, PipelineError> {
    let cwd = std::env::current_dir()?;
    let mut result = RenameResult::default();
    let mut seen = HashSet::new();
    let mut candidates = Vec::with_capacity(reverse_pairs.len());
    for ((pair, expected_id), entry_ref) in reverse_pairs.iter().zip(&expected).zip(&entry_refs) {
        let source = match Source::read(&pair.old, &cwd) {
            Ok(source) => source,
            Err(error) => {
                record_restore_failure(&mut result, checked, pair, error.to_string());
                continue;
            }
        };
        if let Some(expected_id) = expected_id {
            if source.identity != *expected_id {
                crate::debug_warn!(
                    "core.pipeline",
                    "restore_absolute_identity status=mismatch path={:?}",
                    pair.old.display()
                );
                record_restore_failure(
                    &mut result,
                    checked,
                    pair,
                    "源目录项身份已变化，已跳过".into(),
                );
                continue;
            }
            crate::debug_event!(
                "core.pipeline",
                "restore_absolute_identity status=match path={:?}",
                pair.old.display()
            );
        } else {
            crate::debug_event!(
                "core.pipeline",
                "restore_absolute_identity status=legacy_no_identity path={:?}",
                pair.old.display()
            );
        }
        if !seen.insert(source.key()) {
            // Only the newest matching entry can own this source. Re-reading
            // sources after each move could pick up a newly restored peer.
            record_restore_failure(
                &mut result,
                checked,
                pair,
                "源目录项与编辑计划不匹配".into(),
            );
            continue;
        }
        let normalized_pair = RenamePair::new(&source.path, &pair.requested_new);
        candidates.push(RestoreCandidate {
            source,
            pair: normalized_pair,
            entry_ref: *entry_ref,
        });
    }

    if candidates.is_empty() {
        return Ok(result);
    }

    let batch_sources: Vec<_> = candidates.iter().map(|c| c.source.clone()).collect();
    let batch_pairs: Vec<_> = candidates.iter().map(|c| c.pair.clone()).collect();
    let batch_refs: Vec<_> = candidates.iter().map(|c| c.entry_ref).collect();
    match MovePlan::build_with_restore_entries(
        batch_sources,
        &batch_pairs,
        Some(logger),
        batch_refs,
    ) {
        Ok(plan) => {
            let executed = plan.execute_with_log(false, Some(checked))?;
            merge_rename_result(&mut result, executed);
            Ok(result)
        }
        Err(_) => {
            let mut runnable = Vec::new();
            for candidate in candidates {
                match MovePlan::build_with_restore_entries(
                    vec![candidate.source.clone()],
                    std::slice::from_ref(&candidate.pair),
                    Some(logger),
                    vec![candidate.entry_ref],
                ) {
                    Ok(_) => runnable.push(candidate),
                    Err(error) => {
                        record_restore_failure(
                            &mut result,
                            checked,
                            &candidate.pair,
                            error.to_string(),
                        );
                    }
                }
            }
            if runnable.is_empty() {
                return Ok(result);
            }
            let run_sources: Vec<_> = runnable.iter().map(|c| c.source.clone()).collect();
            let run_pairs: Vec<_> = runnable.iter().map(|c| c.pair.clone()).collect();
            let run_refs: Vec<_> = runnable.iter().map(|c| c.entry_ref).collect();
            match MovePlan::build_with_restore_entries(
                run_sources,
                &run_pairs,
                Some(logger),
                run_refs,
            ) {
                Ok(plan) => {
                    let executed = plan.execute_with_log(false, Some(checked))?;
                    merge_rename_result(&mut result, executed);
                }
                Err(_) => {
                    let components = partition_restore_components(&runnable);
                    let mut slots: Vec<Option<RestoreCandidate>> =
                        runnable.into_iter().map(Some).collect();
                    for component_indices in components {
                        let component: Vec<RestoreCandidate> = component_indices
                            .into_iter()
                            .map(|idx| slots[idx].take().expect("unique component member"))
                            .collect();
                        let comp_sources: Vec<_> =
                            component.iter().map(|c| c.source.clone()).collect();
                        let comp_pairs: Vec<_> = component.iter().map(|c| c.pair.clone()).collect();
                        let comp_refs: Vec<_> = component.iter().map(|c| c.entry_ref).collect();
                        match MovePlan::build_with_restore_entries(
                            comp_sources,
                            &comp_pairs,
                            Some(logger),
                            comp_refs,
                        ) {
                            Ok(plan) => {
                                let executed = plan.execute_with_log(false, Some(checked))?;
                                merge_rename_result(&mut result, executed);
                            }
                            Err(error) => {
                                let refs: Vec<&RestoreCandidate> = component.iter().collect();
                                if component.len() > 1 && component_has_cycle(&refs) {
                                    for candidate in component {
                                        record_restore_failure(
                                            &mut result,
                                            checked,
                                            &candidate.pair,
                                            error.to_string(),
                                        );
                                    }
                                } else {
                                    for candidate in order_acyclic_restore_component(component) {
                                        match MovePlan::build_with_restore_entries(
                                            vec![candidate.source],
                                            std::slice::from_ref(&candidate.pair),
                                            Some(logger),
                                            vec![candidate.entry_ref],
                                        ) {
                                            Ok(plan) => {
                                                let executed =
                                                    plan.execute_with_log(false, Some(checked))?;
                                                merge_rename_result(&mut result, executed);
                                            }
                                            Err(err) => {
                                                record_restore_failure(
                                                    &mut result,
                                                    checked,
                                                    &candidate.pair,
                                                    err.to_string(),
                                                );
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Ok(result)
        }
    }
}

struct RestoreCandidate {
    source: Source,
    pair: RenamePair,
    entry_ref: RestoreEntryRef,
}

fn partition_restore_components(runnable: &[RestoreCandidate]) -> Vec<Vec<usize>> {
    let count = runnable.len();
    let mut parent: Vec<usize> = (0..count).collect();
    fn find(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    let mut union = |a: usize, b: usize| {
        let ra = find(&mut parent, a);
        let rb = find(&mut parent, b);
        if ra != rb {
            parent[rb] = ra;
        }
    };

    let mut endpoint_owners: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    let mut ancestor_owners: HashMap<PathBuf, Vec<usize>> = HashMap::new();
    for (index, candidate) in runnable.iter().enumerate() {
        endpoint_owners
            .entry(candidate.source.key())
            .or_default()
            .push(index);

        let target_key = restore_target_key(&candidate.pair.requested_new, |ancestor| {
            ancestor_owners.entry(ancestor).or_default().push(index);
        });
        endpoint_owners.entry(target_key).or_default().push(index);

        if let Some(source_parent_path) = candidate.source.path.parent() {
            for ancestor in candidate.source.parent.ancestors(source_parent_path) {
                ancestor_owners.entry(ancestor).or_default().push(index);
            }
        }
    }

    for (key, owners) in &endpoint_owners {
        let first = owners[0];
        for &other in &owners[1..] {
            union(first, other);
        }
        if let Some(descendants) = ancestor_owners.get(key) {
            for &descendant in descendants {
                union(first, descendant);
            }
        }
    }

    let mut groups: HashMap<usize, Vec<usize>> = HashMap::new();
    let mut order: Vec<usize> = Vec::new();
    for index in 0..count {
        let root = find(&mut parent, index);
        groups
            .entry(root)
            .or_insert_with(|| {
                order.push(root);
                Vec::new()
            })
            .push(index);
    }
    order
        .into_iter()
        .map(|root| groups.remove(&root).expect("component exists"))
        .collect()
}

fn restore_target_key(path: &Path, mut visit_ancestor: impl FnMut(PathBuf)) -> PathBuf {
    if let Ok(target) = absolute_path::target(path, true)
        && let Some(parent_path) = target.parent()
        && let Ok(parent) = absolute_path::Parent::read(parent_path)
    {
        parent.ancestors(parent_path).for_each(visit_ancestor);
        return parent.child_key(&target);
    }
    for ancestor in path.ancestors().skip(1) {
        visit_ancestor(absolute_path::key(ancestor));
    }
    absolute_path::key(path)
}

fn order_acyclic_restore_component(component: Vec<RestoreCandidate>) -> Vec<RestoreCandidate> {
    fn visit(idx: usize, deps: &[Vec<usize>], state: &mut [u8], order: &mut Vec<usize>) {
        if state[idx] != 0 {
            return;
        }
        state[idx] = 1;
        for &dep in &deps[idx] {
            visit(dep, deps, state, order);
        }
        state[idx] = 2;
        order.push(idx);
    }

    let count = component.len();
    let by_source: HashMap<PathBuf, usize> = component
        .iter()
        .enumerate()
        .map(|(idx, candidate)| (candidate.source.key(), idx))
        .collect();
    let mut by_target = HashMap::with_capacity(count);
    let mut target_ancestors = vec![Vec::new(); count];
    let mut deps: Vec<Vec<usize>> = vec![Vec::new(); count];
    for (idx, candidate) in component.iter().enumerate() {
        let target_key = restore_target_key(&candidate.pair.requested_new, |ancestor| {
            target_ancestors[idx].push(ancestor);
        });
        if let Some(&dep) = by_source.get(&target_key)
            && dep != idx
        {
            deps[idx].push(dep);
        }
        by_target.insert(target_key, idx);
        if let Some(source_parent_path) = candidate.source.path.parent() {
            for ancestor in candidate.source.parent.ancestors(source_parent_path) {
                if let Some(&dir_idx) = by_source.get(&ancestor)
                    && dir_idx != idx
                    && !deps[dir_idx].contains(&idx)
                {
                    deps[dir_idx].push(idx);
                }
            }
        }
    }
    // Restore the directory first when moving an external entry into its old
    // or new location. Entries already inside must still leave before it moves.
    for (idx, ancestors) in target_ancestors.into_iter().enumerate() {
        for ancestor in ancestors {
            for &dir_idx in by_source
                .get(&ancestor)
                .into_iter()
                .chain(by_target.get(&ancestor))
            {
                if dir_idx != idx && !deps[dir_idx].contains(&idx) && !deps[idx].contains(&dir_idx)
                {
                    deps[idx].push(dir_idx);
                }
            }
        }
    }
    let mut state = vec![0u8; count];
    let mut order = Vec::with_capacity(count);
    for start in 0..count {
        visit(start, &deps, &mut state, &mut order);
    }
    let mut slots: Vec<Option<RestoreCandidate>> = component.into_iter().map(Some).collect();
    order
        .into_iter()
        .map(|idx| slots[idx].take().expect("unique candidate"))
        .collect()
}

fn component_has_cycle(component: &[&RestoreCandidate]) -> bool {
    let by_source: HashMap<PathBuf, usize> = component
        .iter()
        .enumerate()
        .map(|(idx, candidate)| (candidate.source.key(), idx))
        .collect();
    let edges: Vec<Option<usize>> = component
        .iter()
        .map(|candidate| {
            if candidate.source.path == candidate.pair.requested_new {
                return None;
            }
            let target_key = restore_target_key(&candidate.pair.requested_new, |_| {});
            by_source.get(&target_key).copied()
        })
        .collect();
    let mut state = vec![0u8; component.len()];
    for start in 0..component.len() {
        if state[start] != 0 {
            continue;
        }
        let mut current = start;
        let mut path = Vec::new();
        while state[current] == 0 {
            state[current] = 1;
            path.push(current);
            if let Some(next) = edges[current] {
                if state[next] == 1 {
                    return true;
                }
                current = next;
            } else {
                break;
            }
        }
        for node in path {
            state[node] = 2;
        }
    }
    false
}

fn record_restore_failure(
    result: &mut RenameResult,
    checked: &mut CheckedSession,
    pair: &RenamePair,
    reason: String,
) {
    Renamer::record_error(
        Some(checked),
        &format!(
            "{} -> {}: {reason}",
            pair.old.display(),
            pair.requested_new.display()
        ),
        result,
    );
    result
        .failed
        .push((pair.old.clone(), pair.requested_new.clone(), reason));
}

fn merge_rename_result(target: &mut RenameResult, other: RenameResult) {
    target.success.extend(other.success);
    target.skipped.extend(other.skipped);
    target.failed.extend(other.failed);
    target.log_errors.extend(other.log_errors);
    target.state_errors.extend(other.state_errors);
    target.identity_warnings.extend(other.identity_warnings);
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

    #[test]
    fn vanished_file_list_entries_never_expand_as_patterns() {
        let dir = tempfile::tempdir().unwrap();
        let other = dir.path().join("a.txt");
        fs::write(&other, "unrelated").unwrap();
        for absolute in [false, true] {
            let pipeline = RenamePipeline::new(Config {
                path_type: PathType::Full,
                respect_gitignore: false,
                ..Config::default()
            })
            .with_absolute(absolute)
            .with_recursive(true);
            for name in ["*.txt", "?.txt", "[ab].txt"] {
                let path = dir.path().join(name);
                let raw = [path.to_string_lossy().into_owned()];
                if cfg!(unix) || name.starts_with('[') {
                    fs::write(&path, "selected").unwrap();
                    let session = pipeline
                        .prepare_with_source(&raw, collection::PathSource::FileList)
                        .unwrap();
                    assert_eq!(session.items.len(), 1);
                    assert_eq!(session.items[0].full(), path);
                    fs::remove_file(&path).unwrap();
                }
                assert!(matches!(
                    pipeline.prepare_with_source(&raw, collection::PathSource::FileList),
                    Err(PipelineError::NoFiles)
                ));
                let session = pipeline.prepare(&raw).unwrap();
                assert_eq!(session.items.len(), 1);
                assert_eq!(session.items[0].full(), other);
            }
        }
    }

    #[test]
    fn template_rows_unescape_dollars_and_freeze_results_in_plan() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Name,
            enable_auto_rules: false,
            ..Config::default()
        });
        let mut session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        let edit = session.edit_file.as_mut().unwrap();
        fs::write(edit.path(), "$${stem}-${seq(width=2)}.txt\n").unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected a frozen template plan");
        };
        assert_eq!(plan.rows[0].edited, "$${stem}-${seq(width=2)}.txt");
        assert_eq!(
            plan.rows[0].requested_target.file_name().unwrap(),
            "${stem}-01.txt"
        );
        assert_eq!(plan.rows[0].actual_target, plan.rows[0].requested_target);
        assert!(source.exists(), "planning must not execute the rename");
    }

    #[test]
    fn legacy_environment_setting_does_not_expand_in_ordinary_plan() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Name,
            enable_envvars: true,
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        assert!(matches!(
            pipeline.finish_plan_outcome(&session).unwrap(),
            PlanOutcome::Ordinary(_)
        ));
        assert_eq!(
            pipeline.finish_plan(&session).unwrap()[0]
                .requested_new
                .file_name()
                .unwrap(),
            "a.txt"
        );
    }

    fn template_test_session(
        lines: &[&str],
        path_type: PathType,
    ) -> (tempfile::TempDir, RenamePipeline, PlanSession) {
        let dir = tempfile::tempdir().unwrap();
        let paths: Vec<_> = (0..lines.len())
            .map(|index| {
                let path = dir.path().join(format!("source{index}.txt"));
                fs::write(&path, format!("payload{index}")).unwrap();
                path.to_string_lossy().into_owned()
            })
            .collect();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type,
            sort_by: "name".into(),
            expand_subdirs: false,
            ..Config::default()
        });
        let session = pipeline.prepare(&paths).unwrap();
        fs::write(session.edit_path(), format!("{}\n", lines.join("\n"))).unwrap();
        (dir, pipeline, session)
    }

    #[test]
    fn template_escaped_only_rows_use_ordinary_flow_after_single_unescape() {
        let (_dir, pipeline, session) = template_test_session(&["$${uuid()}-$$"], PathType::Stem);
        let PlanOutcome::Ordinary(pairs) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert_eq!(
            pairs[0].requested_new.file_name().unwrap(),
            "${uuid()}-$.txt"
        );
    }

    #[test]
    fn template_escaped_rows_with_empty_row_match_ordinary_mode() {
        for path_type in [PathType::Stem, PathType::Name] {
            let (_dir, pipeline, session) = template_test_session(&["$${uuid()}", ""], path_type);
            let PlanOutcome::Ordinary(pairs) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!("expected ordinary flow for escaped-only batch ({path_type:?})")
            };
            let (_plain_dir, plain_pipeline, plain_session) =
                template_test_session(&["plain", ""], path_type);
            let PlanOutcome::Ordinary(plain_pairs) =
                plain_pipeline.finish_plan_outcome(&plain_session).unwrap()
            else {
                panic!()
            };
            let expected_first = match path_type {
                PathType::Stem => "${uuid()}.txt",
                PathType::Name => "${uuid()}",
                _ => unreachable!(),
            };
            assert_eq!(pairs[0].requested_new.file_name().unwrap(), expected_first);
            assert_eq!(
                pairs[1].requested_new.file_name().unwrap(),
                plain_pairs[1].requested_new.file_name().unwrap()
            );

            let mut unsanitized_config = pipeline.config.clone();
            unsanitized_config.safety.sanitize = false;
            let unsanitized = RenamePipeline::new(unsanitized_config);
            let outcome = unsanitized.finish_plan_outcome(&session);
            let plain_unsanitized = RenamePipeline::new(unsanitized.config.clone());
            let plain_outcome = plain_unsanitized.finish_plan_outcome(&plain_session);
            assert_eq!(outcome.is_ok(), plain_outcome.is_ok(), "{path_type:?}");
            match (outcome, plain_outcome) {
                (Ok(PlanOutcome::Ordinary(escaped)), Ok(PlanOutcome::Ordinary(plain))) => {
                    assert_eq!(
                        escaped[0].requested_new.file_name().unwrap(),
                        expected_first
                    );
                    assert_eq!(
                        escaped[1].requested_new.file_name().unwrap(),
                        plain[1].requested_new.file_name().unwrap()
                    );
                }
                (Err(escaped_err), Err(plain_err)) => {
                    assert!(
                        !escaped_err
                            .to_string()
                            .contains("expanded row cannot be empty"),
                        "{escaped_err}"
                    );
                    assert_eq!(escaped_err.to_string(), plain_err.to_string());
                }
                _ => panic!("unexpected outcome mismatch"),
            }
        }

        // An unescaped expression (including odd `$` prefixes like `$$${stem}`) with an empty
        // row must still fail under strict template rules.
        for expr in ["${stem}", "$$${stem}"] {
            let (_dir, pipeline, session) = template_test_session(&[expr, ""], PathType::Stem);
            let Err(err) = pipeline.finish_plan_outcome(&session) else {
                panic!("expected template error for {expr}");
            };
            assert!(
                err.to_string().contains("expanded row cannot be empty"),
                "{expr}: {err}"
            );
        }
    }

    #[test]
    fn template_rules_run_once_before_expansion_and_keep_dots_in_raw_stem() {
        let (_dir, mut pipeline, session) =
            template_test_session(&["${replace(stem, \"source\", \"a.b\")}"], PathType::Stem);
        pipeline.config.auto_rules = vec![Rule {
            scope: PathType::Stem,
            kind: "insert".into(),
            insert: "${seq()}-".into(),
            ..Rule::default()
        }];
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert_eq!(
            plan.rows[0].actual_target.file_name().unwrap(),
            "1-a.b0.txt"
        );
    }

    #[test]
    fn template_value_uses_original_field_for_edited_and_rule_generated_expressions() {
        let (_dir, mut pipeline, session) =
            template_test_session(&["edited-${value}"], PathType::Stem);
        let PlanOutcome::Template(edited_plan) = pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!()
        };
        assert!(
            edited_plan.rows[0]
                .actual_target
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("edited-source0")
        );

        pipeline.config.auto_rules = vec![Rule {
            scope: PathType::Stem,
            kind: "insert".into(),
            insert: "${value}-".into(),
            ..Rule::default()
        }];
        let (_dir, _pipeline, session) = template_test_session(&["plain"], PathType::Stem);
        let pipeline = RenamePipeline {
            config: Config {
                open_editor: false,
                path_type: PathType::Stem,
                sort_by: "name".into(),
                expand_subdirs: false,
                auto_rules: vec![Rule {
                    scope: PathType::Stem,
                    kind: "insert".into(),
                    insert: "${value}-".into(),
                    ..Rule::default()
                }],
                ..Config::default()
            },
            clipboard_text: None,
            clipboard_loader: None,
            recursive: false,
            absolute: false,
        };
        let PlanOutcome::Template(rule_plan) = pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!()
        };
        assert!(
            rule_plan.rows[0]
                .actual_target
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("source0-plain")
        );
    }

    #[test]
    fn template_batch_context_and_metadata_are_frozen_before_editing() {
        let (_dir, mut pipeline, session) =
            template_test_session(&["${size}-${clipboard()}"], PathType::Stem);
        pipeline.clipboard_text = Some("captured".into());
        let session = PlanSession {
            clipboard_text: Some("captured".into()),
            ..session
        };
        pipeline.clipboard_text = Some("changed".into());
        fs::write(session.items[0].full(), "longer replacement contents").unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert!(
            plan.rows[0]
                .actual_target
                .to_string_lossy()
                .contains("8-captured")
        );
        assert!(
            plan.rows[0]
                .actual_target
                .to_string_lossy()
                .contains("captured")
        );
    }

    #[test]
    fn photo_lookup_only_for_rows_with_capture_time_variables() {
        let compiled = compile_batch(&[
            r#"$${date(taken_at, "yyyy")}"#.into(),
            r#"${"taken_at"}-${date(mtime, "yyyy")}"#.into(),
            r#"${upper(date(format="yyyy", value=taken_at))}"#.into(),
        ])
        .unwrap();
        assert!(!compiled.uses_taken_at(0));
        assert!(!compiled.uses_taken_at(1));
        assert!(compiled.uses_taken_at(2));
    }

    #[test]
    fn photo_presets_use_camera_time_and_count_each_day_in_row_order() {
        let dir = tempfile::tempdir().unwrap();
        let paths = [
            ("a.tif", "2024:05:01 23:30:25"),
            ("b.tif", "2024:05:02 00:00:01"),
            ("c.tif", "2024:05:01 08:00:01"),
        ]
        .map(|(name, date)| {
            let path = dir.path().join(name);
            let data = photo::tests::tiff(
                &[
                    (exif::Tag::DateTimeOriginal, date),
                    (exif::Tag::OffsetTimeOriginal, "-07:00"),
                ],
                true,
            );
            fs::write(&path, data).unwrap();
            path.to_string_lossy().into_owned()
        });
        let store = crate::presets::PresetStore::default();
        for (preset, expected) in [
            (
                "taken_at_prefix",
                [
                    "20240501-233025-a.tif",
                    "20240502-000001-b.tif",
                    "20240501-080001-c.tif",
                ],
            ),
            (
                "taken_at_daily_seq",
                ["20240501-001.tif", "20240502-001.tif", "20240501-002.tif"],
            ),
        ] {
            let pipeline = RenamePipeline::new(Config {
                path_type: PathType::Stem,
                sort_by: "name".into(),
                auto_rules: store.resolve(preset, "zh-CN").unwrap().preset.rules,
                ..Config::default()
            });
            let session = pipeline.prepare(&paths).unwrap();
            let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!("{preset} must require template confirmation")
            };
            assert_eq!(plan.rows.len(), expected.len());
            for (row, name) in plan.rows.iter().zip(expected) {
                assert_eq!(row.actual_target, dir.path().join(name));
            }
        }
    }

    #[test]
    fn photo_template_freezes_rule_generated_dates_and_numbered_target() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("original.tif");
        fs::write(&source, b"before editing").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let pipeline = RenamePipeline::new(Config {
            path_type: PathType::Stem,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                kind: "insert".into(),
                insert: r#"${date(taken_at, "yyyyMMdd")}-${date(taken_at, "HHmmss-fff")}-"#.into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        let mtime = session.metadata[0].0.format("%Y%m%d").to_string();
        fs::write(session.edit_path(), "${date(mtime, \"yyyyMMdd\")}\n").unwrap();
        let photo = |date| photo::tests::tiff(&[(exif::Tag::DateTimeOriginal, date)], true);
        fs::write(&source, photo("2024:05:01 23:30:25")).unwrap();
        let stem = format!("20240501-233025-000-{mtime}");
        let requested = dir.path().join(format!("{stem}.tif"));
        let actual = dir.path().join(format!("{stem} (1).tif"));
        fs::write(&requested, b"occupied").unwrap();
        let outcome = pipeline
            .complete(session, false, Some(logger.clone()))
            .unwrap();
        let plan = outcome.pending_template.unwrap();
        assert_eq!(plan.results, [stem]);
        assert_eq!(plan.rows[0].actual_target, actual);
        assert!(source.exists() && !actual.exists());
        assert!(logger.read_last().is_empty());

        // In-place edits keep the source identity. Neither EXIF nor numbering is recomputed.
        let changed = photo("2025:03:02 12:00:00");
        fs::write(&source, &changed).unwrap();
        fs::remove_file(&requested).unwrap();
        let result = pipeline
            .execute_template_plan(&plan, &[0], Some(logger.clone()))
            .unwrap();
        assert_eq!(result.success, [(source.clone(), actual.clone())]);
        assert_eq!(logger.read_last(), result.success);
        assert_eq!(fs::read(actual).unwrap(), changed);
        assert!(!source.exists() && !requested.exists());
    }

    #[test]
    fn photo_template_fallback_uses_pre_edit_mtime_and_preserves_batch_checks() {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["broken.jpg", "missing.tiff", "other.txt"].map(|name| dir.path().join(name));
        for path in &paths {
            fs::write(path, b"").unwrap();
            fs::File::options()
                .write(true)
                .open(path)
                .unwrap()
                .set_modified(std::time::SystemTime::UNIX_EPOCH)
                .unwrap();
        }
        let pipeline = RenamePipeline::new(Config {
            path_type: PathType::Stem,
            sort_by: "name".into(),
            ..Config::default()
        });
        let session = pipeline
            .prepare(&paths.each_ref().map(|p| p.to_string_lossy().into_owned()))
            .unwrap();
        let expected = session.metadata[0].0.format("%Y%m%d-%H%M%S").to_string();
        fs::write(&paths[0], b"\xff\xd8\xff\xe1\x00\x80Exif\0\0").unwrap();
        fs::write(
            &paths[1],
            photo::tests::tiff(&[(exif::Tag::DateTime, "2020:01:02 03:04:05")], false),
        )
        .unwrap();
        fs::write(&paths[2], b"plain").unwrap();
        let line = "${date(value=taken_at,format=\"yyyyMMdd-HHmmss\")}-${stem}\n";
        fs::write(
            session.edit_path(),
            format!("{line}{line}${{date(taken_at,\"YYYY\")}}\n"),
        )
        .unwrap();
        assert!(
            matches!(pipeline.finish_plan_outcome(&session), Err(PipelineError::Template(message)) if message.contains("row 3"))
        );
        fs::write(session.edit_path(), line.repeat(3)).unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let plan = pipeline
            .complete(session, true, Some(logger.clone()))
            .unwrap()
            .pending_template
            .unwrap();
        for (row, path) in plan.rows.iter().zip(&paths) {
            assert_eq!(
                row.actual_target,
                dir.path().join(format!(
                    "{expected}-{}",
                    path.file_name().unwrap().to_string_lossy()
                ))
            );
            assert!(path.exists() && !row.actual_target.exists());
        }
        fs::write(&plan.rows[2].actual_target, b"occupied").unwrap();
        assert!(
            pipeline
                .execute_template_plan(&plan, &[0, 1, 2], Some(logger.clone()))
                .is_err()
        );
        assert!(paths.iter().all(|path| path.exists()));
        assert!(!plan.rows[0].actual_target.exists());
        assert_eq!(fs::read(&plan.rows[2].actual_target).unwrap(), b"occupied");
        assert!(logger.read_last().is_empty());
    }

    #[test]
    fn template_complete_never_executes_even_without_dry_run_and_freezes_suffix() {
        for dry_run in [true, false] {
            let (dir, pipeline, session) =
                template_test_session(&["${upper(\"target\")}"], PathType::Stem);
            fs::write(dir.path().join("TARGET.txt"), "occupied").unwrap();
            let source = session.items[0].full().to_owned();
            let outcome = pipeline.complete(session, dry_run, None).unwrap();
            let plan = outcome.pending_template.unwrap();
            assert_eq!(
                plan.rows[0].actual_target,
                dir.path().join("TARGET (1).txt")
            );
            assert_eq!(plan.rows[0].requested_target, dir.path().join("TARGET.txt"));
            assert_eq!(plan.rows[0].status, "numbered conflict target");
            assert_eq!(plan.results, ["TARGET"]);
            assert_eq!(plan.project_contexts.len(), 1);
            assert!(source.exists());
            assert_eq!(
                pipeline
                    .execute_template_plan(&plan, &[0], None)
                    .unwrap()
                    .success,
                [(source, dir.path().join("TARGET (1).txt"))]
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn dangling_symlink_is_occupied_when_freezing_template_suffix() {
        use std::os::unix::fs::symlink;
        let (dir, pipeline, session) =
            template_test_session(&["${upper(\"target\")}"], PathType::Stem);
        symlink(dir.path().join("absent"), dir.path().join("TARGET.txt")).unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert_eq!(
            plan.rows[0].actual_target,
            dir.path().join("TARGET (1).txt")
        );
        assert_eq!(plan.rows[0].status, "numbered conflict target");
    }

    #[test]
    fn template_stale_target_or_source_aborts_entire_selected_batch() {
        for stale_source in [true, false] {
            let (dir, pipeline, session) =
                template_test_session(&["${seq()}", "${seq()}"], PathType::Stem);
            let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!()
            };
            if stale_source {
                fs::rename(&plan.pairs[1].old, dir.path().join("saved")).unwrap();
                fs::write(&plan.pairs[1].old, "replacement").unwrap();
            } else {
                fs::write(&plan.pairs[1].requested_new, "intruder").unwrap();
            }
            assert!(
                pipeline
                    .execute_template_plan(&plan, &[0, 1], None)
                    .is_err()
            );
            assert!(plan.pairs[0].old.exists());
            assert!(!plan.pairs[0].requested_new.exists());
        }
    }

    #[test]
    fn template_rejects_relative_full_path_and_source_target_directory_dependencies() {
        let (_dir, pipeline, session) =
            template_test_session(&["relative/${stem}"], PathType::Full);
        assert!(pipeline.finish_plan_outcome(&session).is_err());
        let (dir, pipeline, session) = template_test_session(&["${stem}/nested"], PathType::Full);
        fs::write(
            session.edit_path(),
            format!("{}\n", dir.path().join("${stem}").join("nested").display()),
        )
        .unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert_eq!(
            plan.rows[0].actual_target,
            dir.path().join("source0").join("nested")
        );

        let root = tempfile::tempdir().unwrap();
        let selected_dir = root.path().join("selected");
        fs::create_dir(&selected_dir).unwrap();
        fs::write(selected_dir.join("inside.txt"), "payload").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Full,
            expand_subdirs: false,
            exclude: crate::config::ExcludeOptions {
                hidden: false,
                system: false,
                ..Default::default()
            },
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[selected_dir.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(
            session.edit_path(),
            format!(
                "{}\n",
                selected_dir.join("${stem}").join("nested").display()
            ),
        )
        .unwrap();
        assert!(matches!(
            pipeline.finish_plan_outcome(&session),
            Err(PipelineError::Template(message))
                if message.contains("target depends on a selected source directory")
        ));
    }

    #[cfg(windows)]
    #[test]
    fn full_template_sanitizes_directory_and_file_segments_before_final_validation() {
        let (dir, pipeline, session) = template_test_session(&["placeholder"], PathType::Full);
        fs::write(
            session.edit_path(),
            format!("{}\\bad?\\bad*${{stem}}.txt\n", dir.path().display()),
        )
        .unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert!(
            plan.rows[0]
                .actual_target
                .ends_with("bad_\\bad_source0.txt")
        );
    }

    #[cfg(windows)]
    #[test]
    fn full_template_rejects_targets_with_trailing_separator_or_dot_segment() {
        let (dir, pipeline, session) = template_test_session(&["placeholder"], PathType::Full);
        for suffix in ["\\", "\\."] {
            fs::write(
                session.edit_path(),
                format!("{}\\bad?\\${{stem}}{suffix}\n", dir.path().display()),
            )
            .unwrap();
            assert!(
                pipeline.finish_plan_outcome(&session).is_err(),
                "{suffix:?}"
            );
        }
    }

    #[test]
    fn template_selected_swap_requires_both_sources_and_executes_exact_targets() {
        let (_dir, pipeline, session) =
            template_test_session(&["${\"source1\"}", "${\"source0\"}"], PathType::Stem);
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        assert!(pipeline.execute_template_plan(&plan, &[0], None).is_err());
        assert_eq!(fs::read(&plan.pairs[0].old).unwrap(), b"payload0");
        let result = pipeline
            .execute_template_plan(&plan, &[1, 0], None)
            .unwrap();
        assert_eq!(result.success.len(), 2);
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(fs::read(&plan.pairs[0].old).unwrap(), b"payload1");
        assert_eq!(fs::read(&plan.pairs[1].old).unwrap(), b"payload0");
    }

    #[test]
    fn template_rejects_target_parent_changes_before_any_move() {
        let (dir, mut pipeline, session) =
            template_test_session(&["placeholder", "placeholder"], PathType::Full);
        pipeline.config.enable_auto_rules = false;
        let parent = dir.path().join("output");
        fs::create_dir(&parent).unwrap();
        fs::write(
            session.edit_path(),
            format!(
                "{}\n{}\n",
                parent.join("${stem}").display(),
                parent.join("${stem}").display()
            ),
        )
        .unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!()
        };
        fs::rename(&parent, dir.path().join("saved-output")).unwrap();
        fs::create_dir(&parent).unwrap();
        assert!(
            pipeline
                .execute_template_plan(&plan, &[0, 1], None)
                .is_err()
        );
        assert!(
            plan.pairs
                .iter()
                .all(|pair| pair.old.exists() && !pair.requested_new.exists())
        );
    }

    #[test]
    fn template_full_paths_reject_target_ancestor_dependencies() {
        let (dir, pipeline, session) =
            template_test_session(&["placeholder", "placeholder"], PathType::Full);
        fs::write(
            session.edit_path(),
            format!(
                "{}\n{}\n",
                dir.path().join("${\"new\"}").display(),
                dir.path().join("new/${stem}").display()
            ),
        )
        .unwrap();
        assert!(pipeline.finish_plan_outcome(&session).is_err());
    }

    #[test]
    fn template_targets_that_overlap_sources_get_frozen_suffixes() {
        let (_dir, pipeline, session) =
            template_test_session(&["${\"source1\"}", "source1"], PathType::Stem);
        assert!(pipeline.finish_plan_outcome(&session).is_err());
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
            .join(format!(".__onomedit_tmp_{}_1", std::process::id()));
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

    #[test]
    fn non_full_modes_sanitize_path_traversal_and_absolute_escapes_before_joining() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("sample.txt");
        fs::write(&source, "payload").unwrap();

        for path_type in [PathType::Name, PathType::Stem, PathType::Ext] {
            for malicious in ["../evil", "/tmp/pwn", r"D:\x\y", "nested/escape"] {
                let pipeline = RenamePipeline::new(Config {
                    open_editor: false,
                    path_type,
                    expand_subdirs: false,
                    ..Config::default()
                });
                let session = pipeline
                    .prepare(&[source.to_string_lossy().into_owned()])
                    .unwrap();
                fs::write(session.edit_path(), format!("{malicious}\n")).unwrap();
                let PlanOutcome::Ordinary(pairs) = pipeline.finish_plan_outcome(&session).unwrap()
                else {
                    panic!("expected ordinary plan");
                };
                assert_eq!(
                    pairs[0].requested_new.parent(),
                    Some(dir.path()),
                    "ordinary {path_type} {malicious:?} escaped directory: {:?}",
                    pairs[0].requested_new
                );

                // Also verify direct plan() call with pre-joined escaped path.
                let item = PathItem::new(&source);
                let direct = pipeline.plan(
                    std::slice::from_ref(&item),
                    &[item.with_field(path_type, malicious)],
                );
                assert_eq!(
                    direct[0].requested_new.parent(),
                    Some(dir.path()),
                    "direct plan() {path_type} {malicious:?} escaped directory: {:?}",
                    direct[0].requested_new
                );

                // Also verify template path.
                let escaped_literal = malicious.replace('\\', "\\\\");
                fs::write(session.edit_path(), format!("${{\"{escaped_literal}\"}}\n")).unwrap();
                let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap()
                else {
                    panic!("expected template plan");
                };
                assert_eq!(
                    plan.pairs[0].requested_new.parent(),
                    Some(dir.path()),
                    "template {path_type} {malicious:?} escaped directory: {:?}",
                    plan.pairs[0].requested_new
                );
            }
        }
    }

    #[test]
    fn empty_filenames_fallback_when_sanitizing_and_reject_when_unsanitized() {
        let dir = tempfile::tempdir().unwrap();
        let extensionless = dir.path().join("Makefile");
        fs::write(&extensionless, "all:\n").unwrap();

        for path_type in [PathType::Name, PathType::Stem] {
            // sanitize = true -> falls back to "_" inside item.directory(), never dir/
            let sanitized = RenamePipeline::new(Config {
                open_editor: false,
                path_type,
                expand_subdirs: false,
                ..Config::default()
            });
            let session = sanitized
                .prepare(&[extensionless.to_string_lossy().into_owned()])
                .unwrap();
            fs::write(session.edit_path(), "\n").unwrap();
            let PlanOutcome::Ordinary(pairs) = sanitized.finish_plan_outcome(&session).unwrap()
            else {
                panic!("expected ordinary plan");
            };
            assert_eq!(pairs[0].requested_new, dir.path().join("_"), "{path_type}");

            let item = PathItem::new(&extensionless);
            let direct = sanitized.plan(
                std::slice::from_ref(&item),
                &[item.with_field(path_type, "")],
            );
            assert_eq!(direct[0].requested_new, dir.path().join("_"), "{path_type}");

            // sanitize = false -> rejects empty filename instead of targeting dir/
            let mut cfg = Config {
                open_editor: false,
                path_type,
                expand_subdirs: false,
                ..Config::default()
            };
            cfg.safety.sanitize = false;
            let unsanitized = RenamePipeline::new(cfg);
            let session = unsanitized
                .prepare(&[extensionless.to_string_lossy().into_owned()])
                .unwrap();
            fs::write(session.edit_path(), "\n").unwrap();
            assert!(
                unsanitized.finish_plan_outcome(&session).is_err(),
                "{path_type} must reject empty filename when sanitize=false"
            );
            let direct = unsanitized.plan(
                std::slice::from_ref(&item),
                &[item.with_field(path_type, "")],
            );
            assert_ne!(direct[0].requested_new, dir.path(), "{path_type}");
        }
    }

    #[test]
    fn no_enabled_rules_skips_field_round_trip_for_extensionless_and_ext_clear() {
        let dir = tempfile::tempdir().unwrap();
        let makefile = dir.path().join("Makefile");
        let archive = dir.path().join("archive.tar.gz");
        fs::write(&makefile, "all:\n").unwrap();
        fs::write(&archive, "data").unwrap();

        for disabled_rule in [false, true] {
            let mut config = Config {
                open_editor: false,
                path_type: PathType::Stem,
                expand_subdirs: false,
                ..Config::default()
            };
            if disabled_rule {
                config.auto_rules = vec![Rule {
                    scope: PathType::Stem,
                    find: "Make".into(),
                    replace: "Broken".into(),
                    enabled: false,
                    ..Rule::default()
                }];
            }
            let pipeline = RenamePipeline::new(config);
            let session = pipeline
                .prepare(&[makefile.to_string_lossy().into_owned()])
                .unwrap();
            fs::write(session.edit_path(), "Makefile.bak\n").unwrap();
            let pairs = pipeline.finish_plan(&session).unwrap();
            assert_eq!(pairs[0].requested_new, dir.path().join("Makefile.bak"));

            let mut ext_config = Config {
                open_editor: false,
                path_type: PathType::Ext,
                expand_subdirs: false,
                ..Config::default()
            };
            if disabled_rule {
                ext_config.auto_rules = vec![Rule {
                    scope: PathType::Ext,
                    find: ".gz".into(),
                    replace: ".bz2".into(),
                    enabled: false,
                    ..Rule::default()
                }];
            }
            let ext_pipeline = RenamePipeline::new(ext_config);
            let ext_session = ext_pipeline
                .prepare(&[archive.to_string_lossy().into_owned()])
                .unwrap();
            // Also exercises 0-byte empty edit file for single-item Ext mode.
            fs::write(ext_session.edit_path(), "").unwrap();
            let ext_pairs = ext_pipeline.finish_plan(&ext_session).unwrap();
            assert_eq!(ext_pairs[0].requested_new, dir.path().join("archive.tar"));
        }
    }

    #[test]
    fn same_scope_and_cross_scope_auto_rules_preserve_edits_and_cross_scope_changes() {
        let dir = tempfile::tempdir().unwrap();
        let makefile = dir.path().join("Makefile");
        let note = dir.path().join("note.txt");
        let archive = dir.path().join("archive.tar.gz");
        fs::write(&makefile, "all:\n").unwrap();
        fs::write(&note, "hello").unwrap();
        fs::write(&archive, "data").unwrap();

        // 1. Same-scope Stem rule on extensionless file edited to Makefile.bak keeps .bak.
        let same_scope = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "Makefile".into(),
                replace: "Buildfile".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = same_scope
            .prepare(&[makefile.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "Makefile.bak\n").unwrap();
        assert_eq!(
            same_scope.finish_plan(&session).unwrap()[0].requested_new,
            dir.path().join("Buildfile.bak")
        );

        // 2. Cross-scope Ext rule in Stem mode applies both ordinary and template edits + .md ext.
        let cross_ext = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            auto_rules: vec![Rule {
                scope: PathType::Ext,
                find: ".txt".into(),
                replace: ".md".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = cross_ext
            .prepare(&[note.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "renamed\n").unwrap();
        assert_eq!(
            cross_ext.finish_plan(&session).unwrap()[0].requested_new,
            dir.path().join("renamed.md")
        );
        fs::write(session.edit_path(), "${upper(stem)}\n").unwrap();
        let PlanOutcome::Template(plan) = cross_ext.finish_plan_outcome(&session).unwrap() else {
            panic!("expected template plan");
        };
        assert_eq!(plan.pairs[0].requested_new, dir.path().join("NOTE.md"));

        // 3. Cross-scope Stem rule in Ext mode preserves both stem change and cleared extension.
        let cross_stem = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Ext,
            expand_subdirs: false,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "archive".into(),
                replace: "backup".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = cross_stem
            .prepare(&[archive.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "").unwrap();
        assert_eq!(
            cross_stem.finish_plan(&session).unwrap()[0].requested_new,
            dir.path().join("backup.tar")
        );
    }

    #[test]
    fn ordinary_executor_does_not_displace_unchanged_rows() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();

        let result = Renamer::new(None)
            .run(&[pair(&a, &b), pair(&b, &b)])
            .unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(result.skipped, std::slice::from_ref(&b));
        assert_eq!(result.success, [(a.clone(), dir.path().join("b (1).txt"))]);
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(
            fs::read_to_string(dir.path().join("b (1).txt")).unwrap(),
            "A"
        );
    }

    #[test]
    fn ordinary_log_preflight_preserves_independent_moves_when_a_parent_is_a_file() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path().join("log"));
        let first = dir.path().join("first");
        let second = dir.path().join("second");
        let blocker = dir.path().join("blocker");
        let target = dir.path().join("ok");
        fs::write(&first, "1").unwrap();
        fs::write(&second, "2").unwrap();
        fs::write(&blocker, "blocker").unwrap();
        let result = Renamer::run_checked(
            &[pair(&first, &blocker.join("child")), pair(&second, &target)],
            Some(logger.clone()),
        )
        .unwrap();
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].0, first);
        assert_eq!(result.success, [(second.clone(), target.clone())]);
        assert_eq!(logger.read_last(), result.success);
        assert_eq!(fs::read(&first).unwrap(), b"1");
        assert_eq!(fs::read(&blocker).unwrap(), b"blocker");
        assert_eq!(fs::read(&target).unwrap(), b"2");
        assert!(!second.exists());
    }

    #[test]
    fn ordinary_and_template_plans_protect_log_directory_before_any_move() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("log"));
        let file = root.path().join("history.1.log");
        fs::write(&file, "payload").unwrap();
        let pipeline = RenamePipeline::new(Config {
            path_type: PathType::Full,
            respect_gitignore: false,
            ..Config::default()
        });
        for leaf in ["history.1.log", "${name}"] {
            for dry_run in [true, false] {
                let session = pipeline.prepare(&[file.display().to_string()]).unwrap();
                fs::write(
                    session.edit_path(),
                    logger.log_dir.join(leaf).display().to_string(),
                )
                .unwrap();
                let error = pipeline
                    .complete(session, dry_run, Some(logger.clone()))
                    .unwrap_err();
                assert!(
                    error.to_string().contains("路径与活动日志目录冲突"),
                    "{error}"
                );
                assert!(!logger.log_dir.exists());
            }
        }
        let session = pipeline.prepare(&[file.display().to_string()]).unwrap();
        fs::write(
            session.edit_path(),
            logger.log_dir.join("${name}").display().to_string(),
        )
        .unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("template")
        };
        assert!(
            pipeline
                .execute_template_plan(&plan, &[0], Some(logger.clone()))
                .is_err()
        );
        assert!(!logger.log_dir.exists());
        logger.begin_session().unwrap();
        let undo = fs::read(&logger.undo_path).unwrap();
        for path in [&logger.last_path, &logger.log_dir, root.path()] {
            assert!(
                Renamer::run_checked(
                    &[pair(path, &root.path().join("other"))],
                    Some(logger.clone())
                )
                .is_err()
            );
        }
        assert_eq!(fs::read(&logger.undo_path).unwrap(), undo);
        assert_eq!(fs::read(&file).unwrap(), b"payload");
        assert!(logger.read_last().is_empty());
    }

    #[test]
    fn ordinary_directory_dependencies_abort_before_resetting_history() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("f.txt");
        let folder = dir.path().join("D");
        let target = dir.path().join("E");
        fs::write(&file, "payload").unwrap();
        fs::create_dir(&folder).unwrap();
        let logger = RenameLogger::new(dir.path().join("log"));
        logger
            .record(&dir.path().join("before"), &dir.path().join("after"))
            .unwrap();
        let history = logger.read_last();
        let pipeline = RenamePipeline::new(Config {
            path_type: PathType::Full,
            respect_gitignore: false,
            ..Config::default()
        });
        for parent in [&folder, &target] {
            let child = parent.join("f.txt");
            for dry_run in [false, true] {
                let session = pipeline
                    .prepare(&[file.display().to_string(), folder.display().to_string()])
                    .unwrap();
                fs::write(
                    session.edit_path(),
                    format!("{}\n{}\n", child.display(), target.display()),
                )
                .unwrap();
                let error = pipeline
                    .complete(session, dry_run, Some(logger.clone()))
                    .unwrap_err();
                assert!(error.to_string().contains("存在目录依赖"), "{error}");
            }
            assert!(
                Renamer::run_checked(
                    &[pair(&folder, &target), pair(&file, &child)],
                    Some(logger.clone())
                )
                .is_err()
            );
            assert_eq!(logger.read_last(), history);
            assert_eq!(fs::read(&file).unwrap(), b"payload");
            assert!(folder.is_dir() && !target.exists() && !child.exists());
        }
    }

    #[test]
    fn ordinary_numbering_reserves_future_parent_directories() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src");
        let occupied = dir.path().join("out");
        let child = dir.path().join("out (1)/child");
        let file = dir.path().join("file");
        fs::create_dir(&src).unwrap();
        fs::create_dir(&occupied).unwrap();
        fs::write(&file, "payload").unwrap();
        let logger = RenameLogger::new(dir.path().join("log"));
        let result = Renamer::run_checked(
            &[pair(&src, &occupied), pair(&file, &child)],
            Some(logger.clone()),
        )
        .unwrap();
        let actual = dir.path().join("out (2)");
        assert_eq!(
            result.success,
            [(src, actual.clone()), (file, child.clone())]
        );
        assert_eq!(logger.read_last(), result.success);
        assert!(actual.is_dir() && occupied.is_dir());
        assert_eq!(fs::read(child).unwrap(), b"payload");
    }

    #[test]
    fn ordinary_executor_reserves_other_rows_planned_targets_during_numbering() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        let b1 = dir.path().join("b (1).txt");
        let b2 = dir.path().join("b (2).txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "EXTERNAL").unwrap();
        fs::write(&c, "C").unwrap();

        let result = Renamer::new(None)
            .run(&[pair(&a, &b), pair(&c, &b1)])
            .unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(result.success, [(a, b2.clone()), (c, b1.clone())]);
        assert_eq!(fs::read_to_string(&b).unwrap(), "EXTERNAL");
        assert_eq!(fs::read_to_string(&b1).unwrap(), "C");
        assert_eq!(fs::read_to_string(&b2).unwrap(), "A");
    }

    #[test]
    fn ordinary_executor_numbers_colliding_dotted_directories_without_splitting_dots() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("src.dir");
        let occupied = dir.path().join("v1.2");
        fs::create_dir(&src).unwrap();
        fs::write(src.join("inside.txt"), "payload").unwrap();
        fs::create_dir(&occupied).unwrap();

        let result = Renamer::new(None).run(&[pair(&src, &occupied)]).unwrap();
        let expected = dir.path().join("v1.2 (1)");
        assert_eq!(result.success, [(src, expected.clone())]);
        assert!(result.failed.is_empty());
        assert_eq!(
            fs::read_to_string(expected.join("inside.txt")).unwrap(),
            "payload"
        );
    }

    #[test]
    fn ordinary_executor_temp_name_is_fixed_length_for_long_filenames() {
        let dir = tempfile::tempdir().unwrap();
        let long = dir.path().join(format!("{}.txt", "a".repeat(200)));
        let mut renamer = Renamer::new(None);
        let temp = renamer.temp_name(&long);
        let temp_name = temp.file_name().unwrap().to_string_lossy();
        assert!(temp_name.starts_with(".__onomedit_tmp_"));
        assert!(
            temp_name.len() < 48,
            "temp name should stay fixed-length: {temp_name}"
        );
    }

    #[test]
    fn ordinary_executor_rolls_back_staged_entry_on_phase_two_failure() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();

        // Fail moving a -> b after b was staged, and fail phase-2 b -> a under exact_targets.
        let mut renamer = Renamer::new(None);
        renamer.exact_targets = true;
        let result = renamer
            .run_with_move(&[pair(&a, &b), pair(&b, &a)], |old, new| {
                if old == a && new == b {
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "denied"));
                }
                rename_ensure_parent(old, new)
            })
            .unwrap();
        assert!(result.success.is_empty(), "{result:?}");
        assert_eq!(result.failed.len(), 2, "{result:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert!(
            !fs::read_dir(dir.path()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".__onomedit_tmp_")),
            "rolled-back staged entry must not leave temp file behind"
        );
    }

    #[test]
    fn template_rejects_target_ancestor_created_by_conflict_numbering() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.txt");
        let second = dir.path().join("second.txt");
        let occupied_dir = dir.path().join("out");
        fs::write(&first, "1").unwrap();
        fs::write(&second, "2").unwrap();
        fs::create_dir(&occupied_dir).unwrap();

        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Full,
            expand_subdirs: false,
            sort_by: "name".into(),
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[
                first.to_string_lossy().into_owned(),
                second.to_string_lossy().into_owned(),
            ])
            .unwrap();
        fs::write(
            session.edit_path(),
            format!(
                "{}\n{}\n",
                dir.path().join("${\"out\"}").display(),
                dir.path().join("out (1)").join("${stem}").display()
            ),
        )
        .unwrap();
        let Err(error) = pipeline.finish_plan_outcome(&session) else {
            panic!("expected target ancestor error");
        };
        assert!(
            error
                .to_string()
                .contains("one target is an ancestor of another target"),
            "{error}"
        );
    }

    #[test]
    fn template_projects_resolves_relative_paths_for_path_and_parent() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let relative = dir
            .path()
            .strip_prefix(std::env::current_dir().unwrap())
            .unwrap();
        let file = relative.join("photo.jpg");
        fs::write(&file, "img").unwrap();
        let expected_parent = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();

        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[file.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "${parent}-${stem}\n").unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected template plan");
        };
        assert_eq!(
            plan.rows[0].actual_target.file_name().unwrap(),
            format!("{expected_parent}-photo.jpg").as_str()
        );
        // Verify ${path} itself expands to an absolute path.
        fs::write(session.edit_path(), "${path}\n").unwrap();
        let PlanOutcome::Template(path_plan) = pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected template plan");
        };
        assert!(Path::new(&path_plan.results[0]).is_absolute());
    }

    #[test]
    fn absolute_template_enforces_log_protection_and_only_validates_selected_rows() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.txt");
        let second = dir.path().join("second.txt");
        fs::write(&first, "1").unwrap();
        fs::write(&second, "2").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        logger.begin_session().unwrap();

        let pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            sort_by: "name".into(),
            ..Config::default()
        })
        .with_absolute(true);

        // 1. Targeting active log file is rejected during complete() with logger.
        let session = pipeline
            .prepare(&[first.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(
            session.edit_path(),
            format!("{}\n", logger.log_dir.join("${\"last.log\"}").display()),
        )
        .unwrap();
        let err = pipeline
            .complete(session, true, Some(logger.clone()))
            .unwrap_err();
        assert!(err.to_string().contains("活动日志目录冲突"), "{err}");

        // 2. Deselected row whose source/parent changed does not block selected row execution.
        let session = pipeline
            .prepare(&[
                first.to_string_lossy().into_owned(),
                second.to_string_lossy().into_owned(),
            ])
            .unwrap();
        let out_first = dir.path().join("out_first");
        let out_second = dir.path().join("out_second");
        fs::create_dir(&out_first).unwrap();
        fs::create_dir(&out_second).unwrap();
        fs::write(
            session.edit_path(),
            format!(
                "{}\n{}\n",
                out_first.join("${stem}.txt").display(),
                out_second.join("${stem}.txt").display()
            ),
        )
        .unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected template plan");
        };
        // Mutate deselected row 1's source and target parent after planning.
        fs::remove_file(&second).unwrap();
        fs::write(&second, "changed").unwrap();
        fs::remove_dir(&out_second).unwrap();
        fs::create_dir(&out_second).unwrap();

        let result = pipeline
            .execute_template_plan(&plan, &[0], Some(logger.clone()))
            .unwrap();
        assert_eq!(
            result.success,
            [(first.clone(), out_first.join("first.txt"))]
        );
        assert!(result.failed.is_empty());
        assert_eq!(fs::read_to_string(&second).unwrap(), "changed");
    }

    #[test]
    fn absolute_restore_isolates_per_entry_parent_replacement_failure() {
        let dir = tempfile::tempdir().unwrap();
        let dir_a = dir.path().join("dir_a");
        let dir_b = dir.path().join("dir_b");
        let target_b_dir = dir.path().join("target_b");
        fs::create_dir_all(&dir_a).unwrap();
        fs::create_dir_all(&dir_b).unwrap();
        fs::create_dir_all(&target_b_dir).unwrap();

        let old_a = dir_a.join("a.txt");
        let new_a = dir_a.join("x.txt");
        let old_b = target_b_dir.join("b.txt");
        let new_b = dir_b.join("y.txt");
        fs::write(&old_a, "A").unwrap();
        fs::write(&old_b, "B").unwrap();

        let logger = RenameLogger::new(dir.path().join("logs"));
        Renamer::run_checked(
            &[pair(&old_a, &new_a), pair(&old_b, &new_b)],
            Some(logger.clone()),
        )
        .unwrap();

        // Replace target_b_dir with a regular file so restoring new_b -> old_b hits NotADirectory.
        fs::remove_dir(&target_b_dir).unwrap();
        fs::write(&target_b_dir, "blocking-file").unwrap();

        let result = restore(&logger, false, None).unwrap();
        assert_eq!(
            result.success,
            [(new_a.clone(), old_a.clone())],
            "{result:?}"
        );
        assert_eq!(result.failed.len(), 1, "{result:?}");
        assert_eq!(fs::read_to_string(&old_a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&new_b).unwrap(), "B");
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[(old_b.clone(), new_b.clone())]
        );
    }

    #[test]
    fn absolute_restore_duplicate_source_fallback_records_each_failure_once() {
        let dir = tempfile::tempdir().unwrap();
        let orig_ok = dir.path().join("orig_ok.txt");
        let ok = dir.path().join("ok.txt");
        let orig_first = dir.path().join("orig_first.txt");
        let orig_second = dir.path().join("orig_second.txt");
        let dup = dir.path().join("dup.txt");
        let orig_missing = dir.path().join("orig_missing.txt");
        let missing = dir.path().join("missing.txt");
        fs::write(&ok, "OK").unwrap();
        fs::write(&dup, "DUP").unwrap();

        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        // Entries are restored in reverse order: missing fails preflight first,
        // then only the newer of the two duplicate-source entries can be restored.
        fs::write(
            &logger.last_path,
            format!(
                "{}<-->{}\n{}<-->{}\n{}<-->{}\n{}<-->{}\n",
                orig_ok.display(),
                ok.display(),
                orig_first.display(),
                dup.display(),
                orig_second.display(),
                dup.display(),
                orig_missing.display(),
                missing.display(),
            ),
        )
        .unwrap();

        let result = restore(&logger, false, None).unwrap();
        assert_eq!(
            result.success,
            [
                (dup.clone(), orig_second.clone()),
                (ok.clone(), orig_ok.clone())
            ],
            "{result:?}"
        );
        assert_eq!(result.failed.len(), 2, "{result:?}");
        assert_eq!(result.failed[0].0, missing);
        assert_eq!(result.failed[0].1, orig_missing);
        assert_eq!(result.failed[1].0, dup);
        assert_eq!(result.failed[1].1, orig_first);
        assert!(result.log_errors.is_empty(), "{result:?}");
        assert!(result.state_errors.is_empty(), "{result:?}");

        // Verify file tree and exact placement.
        assert_eq!(fs::read_to_string(&orig_ok).unwrap(), "OK");
        assert_eq!(fs::read_to_string(&orig_second).unwrap(), "DUP");
        assert!(!ok.exists());
        assert!(!dup.exists());
        assert!(!orig_first.exists());
        assert!(!orig_missing.exists());

        // Verify error.log has no duplicate lines for the earlier preflight failure.
        let error_lines: Vec<_> = fs::read_to_string(&logger.error_path)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert_eq!(error_lines.len(), 2, "{error_lines:?}");
        assert_eq!(
            error_lines
                .iter()
                .filter(|line| line.contains(&missing.display().to_string()))
                .count(),
            1,
            "{error_lines:?}"
        );

        // Verify undo.json consumed only succeeded entries and retained failed entries.
        assert_eq!(
            logger.snapshot(false).unwrap().entries(),
            &[
                (orig_first.clone(), dup.clone()),
                (orig_missing.clone(), missing.clone()),
            ]
        );
    }

    #[test]
    fn unsanitized_ordinary_and_template_plans_reject_log_corrupting_targets() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();
        let mut config = Config {
            open_editor: false,
            path_type: PathType::Name,
            expand_subdirs: false,
            ..Config::default()
        };
        config.safety.sanitize = false;
        let pipeline = RenamePipeline::new(config);
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "bad<-->name.txt\n").unwrap();
        assert!(pipeline.finish_plan_outcome(&session).is_err());

        fs::write(session.edit_path(), "${\"bad<-->\"}${stem}.txt\n").unwrap();
        assert!(pipeline.finish_plan_outcome(&session).is_err());
    }

    #[test]
    fn apply_rules_false_keeps_templates_and_double_dollar_verbatim_and_skips_auto_rules() {
        let dir = tempfile::tempdir().unwrap();
        let sources: Vec<_> = ["a1.txt", "a2.txt", "a3.txt", "a4.txt", "a5.txt"]
            .into_iter()
            .map(|name| {
                let path = dir.path().join(name);
                fs::write(&path, name).unwrap();
                path
            })
            .collect();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            sort_by: "name".into(),
            apply_rules: false,
            enable_auto_rules: true,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "a".into(),
                replace: "RULED".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let raw_paths: Vec<String> = sources
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        let session = pipeline.prepare(&raw_paths).unwrap();
        let literal_stems = [
            "${seq(width=3)}",
            "${unknown()}",
            "${foo",
            "价格$$100",
            "$${uuid()}",
        ];
        fs::write(
            session.edit_path(),
            format!("{}\n", literal_stems.join("\n")),
        )
        .unwrap();

        let PlanOutcome::Ordinary(pairs) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("apply_rules=false must always return an ordinary plan");
        };
        let expected: Vec<PathBuf> = literal_stems
            .iter()
            .map(|stem| dir.path().join(format!("{stem}.txt")))
            .collect();
        let actual: Vec<PathBuf> = pairs
            .iter()
            .map(|pair| pair.requested_new.clone())
            .collect();
        assert_eq!(actual, expected);

        // Even without edits, active auto_rules must not execute when apply_rules=false.
        let untouched = pipeline.prepare(&[raw_paths[0].clone()]).unwrap();
        let PlanOutcome::Ordinary(untouched_pairs) =
            pipeline.finish_plan_outcome(&untouched).unwrap()
        else {
            panic!("expected ordinary plan");
        };
        assert_eq!(untouched_pairs[0].requested_new, sources[0]);
    }

    #[test]
    fn apply_rules_false_preserves_full_relative_absolute_sanitize_and_empty_ext() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("archive.tar.gz");
        fs::write(&file, "payload").unwrap();
        let raw = file.to_string_lossy().into_owned();

        // 1. Ordinary Full mode allows relative paths and keeps template/$$ syntax verbatim.
        let full_pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Full,
            expand_subdirs: false,
            apply_rules: false,
            enable_auto_rules: true,
            auto_rules: vec![Rule {
                scope: PathType::Full,
                find: "archive".into(),
                replace: "RULED".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = full_pipeline.prepare(std::slice::from_ref(&raw)).unwrap();
        fs::write(session.edit_path(), "relative/${seq()}-$$100.txt\n").unwrap();
        let PlanOutcome::Ordinary(pairs) = full_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected ordinary plan");
        };
        assert_eq!(
            pairs[0].requested_new,
            PathBuf::from("relative").join("${seq()}-$$100.txt")
        );

        // Empty Full line still errors.
        fs::write(session.edit_path(), "\n").unwrap();
        assert!(full_pipeline.finish_plan_outcome(&session).is_err());

        // 2. --absolute enforces absolute validation while keeping ${...}/$$ literal and skipping auto_rules.
        let abs_pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            apply_rules: false,
            enable_auto_rules: true,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "seq".into(),
                replace: "RULED".into(),
                ..Rule::default()
            }],
            ..Config::default()
        })
        .with_absolute(true);
        let session = abs_pipeline.prepare(std::slice::from_ref(&raw)).unwrap();
        fs::write(session.edit_path(), "relative/not-abs.txt\n").unwrap();
        assert!(matches!(
            abs_pipeline.finish_plan_outcome(&session),
            Err(PipelineError::Absolute(_))
        ));
        let abs_target = dir.path().join("${seq(width=2)}-$$100.txt");
        fs::write(session.edit_path(), format!("{}\n", abs_target.display())).unwrap();
        let PlanOutcome::Ordinary(abs_pairs) = abs_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected ordinary plan for --absolute with apply_rules=false");
        };
        assert_eq!(abs_pairs[0].requested_new, abs_target);

        // 3. safety.sanitize still cleans illegal chars while keeping ${...} and $$ literal.
        let sanitize_pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            apply_rules: false,
            ..Config::default()
        });
        let session = sanitize_pipeline
            .prepare(std::slice::from_ref(&raw))
            .unwrap();
        fs::write(session.edit_path(), "bad<${foo}>$$\n").unwrap();
        let PlanOutcome::Ordinary(sanitized_pairs) =
            sanitize_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected ordinary plan");
        };
        assert_eq!(
            sanitized_pairs[0].requested_new,
            dir.path().join("bad_${foo}_$$.gz")
        );

        // 4. Empty ext still removes extension.
        let ext_pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Ext,
            expand_subdirs: false,
            apply_rules: false,
            ..Config::default()
        });
        let session = ext_pipeline.prepare(std::slice::from_ref(&raw)).unwrap();
        fs::write(session.edit_path(), "").unwrap();
        let PlanOutcome::Ordinary(ext_pairs) = ext_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected ordinary plan");
        };
        assert_eq!(ext_pairs[0].requested_new, dir.path().join("archive.tar"));
    }

    #[test]
    fn apply_rules_true_with_enable_auto_rules_false_skips_auto_rules_but_evaluates_templates() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            apply_rules: true,
            enable_auto_rules: false,
            auto_rules: vec![Rule {
                scope: PathType::Stem,
                find: "a".into(),
                replace: "RULED".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();

        fs::write(session.edit_path(), "${upper(stem)}-$$1\n").unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected template plan when apply_rules=true");
        };
        assert_eq!(plan.pairs[0].requested_new, dir.path().join("A-$1.txt"));

        fs::write(session.edit_path(), "a-$$1\n").unwrap();
        let PlanOutcome::Ordinary(pairs) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected ordinary plan for escape-only line");
        };
        assert_eq!(pairs[0].requested_new, dir.path().join("a-$1.txt"));
    }

    #[test]
    fn ordinary_chain_failure_does_not_strand_temp_files() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        let d = dir.path().join("d.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();

        let result = Renamer::new(None)
            .run_with_move(&[pair(&a, &b), pair(&b, &c), pair(&c, &d)], |old, new| {
                if old == c && new == d {
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "blocked"));
                }
                rename_ensure_parent(old, new)
            })
            .unwrap();

        assert!(result.success.is_empty(), "{result:?}");
        assert_eq!(result.failed.len(), 3, "{result:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(fs::read_to_string(&c).unwrap(), "C");
        assert!(!d.exists());
        assert!(
            !fs::read_dir(dir.path()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".__onomedit_tmp_")),
            "chain failure must never strand temp files"
        );
    }

    #[test]
    fn ordinary_cycle_failure_rolls_back_all_moves_without_stranding_temps() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();

        // Fail mid-cycle on c -> a after b was staged and a -> b succeeded.
        let result = Renamer::new(None)
            .run_with_move(&[pair(&a, &b), pair(&b, &c), pair(&c, &a)], |old, new| {
                if old == c && new == a {
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "blocked"));
                }
                rename_ensure_parent(old, new)
            })
            .unwrap();

        assert!(result.success.is_empty(), "{result:?}");
        assert_eq!(result.failed.len(), 3, "{result:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(fs::read_to_string(&c).unwrap(), "C");
        assert!(
            !fs::read_dir(dir.path()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".__onomedit_tmp_")),
            "mid-cycle failure must roll back without stranding temp files"
        );

        // Also fail the final staged move temp -> c after a -> b and c -> a succeeded.
        let result = Renamer::new(None)
            .run_with_move(&[pair(&a, &b), pair(&b, &c), pair(&c, &a)], |old, new| {
                if old
                    .file_name()
                    .unwrap()
                    .to_string_lossy()
                    .starts_with(".__onomedit_tmp_")
                    && new == c
                {
                    return Err(io::Error::new(io::ErrorKind::PermissionDenied, "blocked"));
                }
                rename_ensure_parent(old, new)
            })
            .unwrap();

        assert!(result.success.is_empty(), "{result:?}");
        assert_eq!(result.failed.len(), 3, "{result:?}");
        assert_eq!(fs::read_to_string(&a).unwrap(), "A");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(fs::read_to_string(&c).unwrap(), "C");
        assert!(
            !fs::read_dir(dir.path()).unwrap().any(|entry| entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".__onomedit_tmp_")),
            "final-step cycle failure must roll back without stranding temp files"
        );
    }

    #[test]
    fn non_absolute_restore_with_duplicate_sources_restores_sequentially_without_scrambling() {
        let dir = tempfile::tempdir().unwrap();
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        // Use a `sub/..` path so restore_session takes the non-absolute Renamer::run_pairs branch
        // without mutating the process working directory.
        let non_abs = |name: &str| sub.join("..").join(name);
        let a = non_abs("a.txt");
        let b = non_abs("b.txt");
        let d = non_abs("d.txt");
        let e = non_abs("e.txt");

        // Final on-disk state after: a->b, b->e, d->b (b holds D, e holds A).
        fs::write(dir.path().join("b.txt"), "D").unwrap();
        fs::write(dir.path().join("e.txt"), "A").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(
            &logger.history_path,
            format!(
                "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                a.display(),
                b.display(),
                b.display(),
                e.display(),
                d.display(),
                b.display(),
            ),
        )
        .unwrap();

        let result = restore(&logger, true, None).unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(result.success.len(), 3, "{result:?}");
        assert_eq!(fs::read_to_string(dir.path().join("a.txt")).unwrap(), "A");
        assert_eq!(fs::read_to_string(dir.path().join("d.txt")).unwrap(), "D");
        assert!(!dir.path().join("b.txt").exists());
        assert!(!dir.path().join("e.txt").exists());
    }

    #[test]
    fn non_matching_full_auto_rule_keeps_stem_template_and_sanitization() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("sample.txt");
        fs::write(&source, "payload").unwrap();

        let non_matching_full_rule = Rule {
            scope: PathType::Full,
            find: "NEVER_MATCHES_ANYTHING_XYZ".into(),
            replace: "REPLACED".into(),
            ..Rule::default()
        };

        // (a) Strict template in stem mode stays in RowEvalMode::Stem even with a non-matching
        // enabled scope=full rule (does not demand an absolute path target).
        let template_pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            apply_rules: true,
            enable_auto_rules: true,
            auto_rules: vec![non_matching_full_rule.clone()],
            ..Config::default()
        });
        let session = template_pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "${upper(stem)}\n").unwrap();
        let PlanOutcome::Template(plan) = template_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected template plan");
        };
        assert_eq!(plan.pairs[0].requested_new, dir.path().join("SAMPLE.txt"));

        // (b) sanitize=true in stem mode still sanitizes `/` in stem instead of moving into subdir.
        let session = template_pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "sub/nested\n").unwrap();
        let PlanOutcome::Ordinary(pairs) = template_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected ordinary plan");
        };
        assert_eq!(pairs[0].requested_new, dir.path().join("sub_nested.txt"));
    }

    #[test]
    fn absolute_restore_fallback_keeps_swap_component_intact_alongside_conflicting_pair() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let sub = dir.path().join("sub");
        let child = sub.join("child.txt");
        let old_sub = dir.path().join("old_sub");
        let old_child = dir.path().join("old_child.txt");
        fs::write(&a, "B").unwrap();
        fs::write(&b, "A").unwrap();
        fs::create_dir(&sub).unwrap();
        fs::write(&child, "CHILD").unwrap();

        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        // Forward log contains: swap (a <-> b) plus a directory-dependency pair (old_sub -> sub,
        // old_child -> sub/child.txt) whose combined MovePlan fails on directory dependency.
        fs::write(
            &logger.last_path,
            format!(
                "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                a.display(),
                b.display(),
                b.display(),
                a.display(),
                old_sub.display(),
                sub.display(),
                old_child.display(),
                child.display(),
            ),
        )
        .unwrap();

        let result = restore(&logger, false, None).unwrap();
        assert_eq!(fs::read_to_string(&a).unwrap(), "A", "{result:?}");
        assert_eq!(fs::read_to_string(&b).unwrap(), "B", "{result:?}");
        assert!(!dir.path().join("a (1).txt").exists());
        assert!(!dir.path().join("b (1).txt").exists());
    }

    #[test]
    fn unsanitized_targets_reject_directory_pointing_paths() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();

        let mut bad_targets = vec![".", "..", "/", "sub/.", "sub/..", "sub/"];
        if cfg!(windows) {
            bad_targets.extend([r"C:\", "C:/", "C:", r"sub\", r"sub\.", r"sub\.."]);
        }

        for path_type in [PathType::Name, PathType::Full] {
            let mut config = Config {
                open_editor: false,
                path_type,
                expand_subdirs: false,
                apply_rules: false,
                ..Config::default()
            };
            config.safety.sanitize = false;
            let pipeline = RenamePipeline::new(config);
            let session = pipeline
                .prepare(&[source.to_string_lossy().into_owned()])
                .unwrap();
            for bad in &bad_targets {
                fs::write(session.edit_path(), format!("{bad}\n")).unwrap();
                assert!(
                    pipeline.finish_plan_outcome(&session).is_err(),
                    "expected error for path_type={path_type:?} target={bad:?}"
                );
            }
        }
    }

    #[cfg(windows)]
    #[test]
    fn unsanitized_targets_reject_windows_reserved_names_and_trailing_dots_or_spaces() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();

        let bad_names = [
            "CON",
            "con.txt",
            "CON .txt",
            "PRN",
            "AUX",
            "NUL",
            "COM1",
            "LPT9",
            "CONIN$",
            "CONOUT$",
            "COM¹",
            "LPT³.log",
            "foo.",
            "foo ",
            "sub/CON.txt",
            "CON/ok.txt",
            "sub./ok.txt",
            "sub /ok.txt",
            "sub/foo.",
        ];

        for path_type in [PathType::Name, PathType::Full] {
            let mut config = Config {
                open_editor: false,
                path_type,
                expand_subdirs: false,
                apply_rules: false,
                ..Config::default()
            };
            config.safety.sanitize = false;
            let pipeline = RenamePipeline::new(config);
            let session = pipeline
                .prepare(&[source.to_string_lossy().into_owned()])
                .unwrap();
            for bad in bad_names {
                fs::write(session.edit_path(), format!("{bad}\n")).unwrap();
                assert!(
                    pipeline.finish_plan_outcome(&session).is_err(),
                    "expected error on Windows for path_type={path_type:?} target={bad:?}"
                );
            }
        }
    }

    #[test]
    fn pipeline_clipboard_loader_is_lazy_and_frozen_per_batch() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let inputs = vec![
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        ];

        let calls = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            sort_by: "name".into(),
            ..Config::default()
        })
        .with_clipboard_loader(move || {
            let n = counter.fetch_add(1, Ordering::SeqCst) + 1;
            Some(format!("clip{n}"))
        });

        // Ordinary edit without ${clipboard()} must not invoke the loader.
        let session = pipeline.prepare(&inputs).unwrap();
        fs::write(session.edit_path(), "one\ntwo\n").unwrap();
        assert!(matches!(
            pipeline.finish_plan_outcome(&session).unwrap(),
            PlanOutcome::Ordinary(_)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Template without ${clipboard()} must not invoke the loader.
        fs::write(session.edit_path(), "${upper(stem)}\n${lower(stem)}\n").unwrap();
        assert!(matches!(
            pipeline.finish_plan_outcome(&session).unwrap(),
            PlanOutcome::Template(_)
        ));
        assert_eq!(calls.load(Ordering::SeqCst), 0);

        // Template using ${clipboard()} across multiple rows invokes loader once and freezes value.
        fs::write(
            session.edit_path(),
            "${clipboard()}-${stem}\n${clipboard()}-${stem}\n",
        )
        .unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected template plan");
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(plan.pairs[0].requested_new, dir.path().join("clip1-a.txt"));
        assert_eq!(plan.pairs[1].requested_new, dir.path().join("clip1-b.txt"));

        // Explicit clipboard_text takes precedence without calling the loader.
        let explicit_pipeline = pipeline.with_clipboard_text(Some("explicit".into()));
        let session = explicit_pipeline.prepare(&inputs).unwrap();
        fs::write(session.edit_path(), "${clipboard()}-1\n${clipboard()}-2\n").unwrap();
        let PlanOutcome::Template(plan) = explicit_pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected template plan");
        };
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(
            plan.pairs[0].requested_new,
            dir.path().join("explicit-1.txt")
        );
    }

    #[test]
    fn legacy_multi_session_restore_handles_chains_swap_then_rename_and_round_trip() {
        // Scenario 1: multi-step chain across legacy sessions (a -> b, then b -> c; only c exists).
        {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("sub");
            fs::create_dir(&sub).unwrap();
            let non_abs = |name: &str| sub.join("..").join(name);
            let a = non_abs("a.txt");
            let b = non_abs("b.txt");
            let c = non_abs("c.txt");
            fs::write(dir.path().join("c.txt"), "payload").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(
                &logger.history_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    a.display(),
                    b.display(),
                    b.display(),
                    c.display(),
                ),
            )
            .unwrap();

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 2);
            assert_eq!(
                fs::read_to_string(dir.path().join("a.txt")).unwrap(),
                "payload"
            );
            assert!(!dir.path().join("b.txt").exists());
            assert!(!dir.path().join("c.txt").exists());
        }

        // Scenario 2a: Renamer::run_pairs with `[d -> a, a -> b, b -> a]` when `d` and `b`
        // exist on disk and `a` does not (dynamic existence check must run `d -> a` first,
        // then swap `a <-> b`).
        {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("a.txt");
            let b = dir.path().join("b.txt");
            let d = dir.path().join("d.txt");
            fs::write(&d, "orig-b").unwrap();
            fs::write(&b, "orig-a").unwrap();

            let result = Renamer::new(None).run_pairs(
                &[pair(&d, &a), pair(&a, &b), pair(&b, &a)],
                rename_ensure_parent,
                None,
            );
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 3);
            assert_eq!(fs::read_to_string(&a).unwrap(), "orig-a");
            assert_eq!(fs::read_to_string(&b).unwrap(), "orig-b");
            assert!(!d.exists());
        }

        // Scenario 2b: two-session undo.json swap followed by rename (session 1: a <-> b;
        // session 2: a -> d; `restore --all` steps through both sessions cleanly).
        {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("sub");
            fs::create_dir(&sub).unwrap();
            let non_abs = |name: &str| sub.join("..").join(name);
            let a = non_abs("a.txt");
            let b = non_abs("b.txt");
            let d = non_abs("d.txt");
            fs::write(dir.path().join("a.txt"), "orig-a").unwrap();
            fs::write(dir.path().join("b.txt"), "orig-b").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            let session1 = logger.begin_checked_session(true).unwrap();
            let swap_result = Renamer::with_checked_log(Some(session1))
                .run(&[pair(&a, &b), pair(&b, &a)])
                .unwrap();
            assert!(swap_result.failed.is_empty(), "{swap_result:?}");
            let session2 = logger.begin_checked_session(true).unwrap();
            let move_result = Renamer::with_checked_log(Some(session2))
                .run(&[pair(&a, &d)])
                .unwrap();
            assert!(move_result.failed.is_empty(), "{move_result:?}");

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 3);
            assert_eq!(
                fs::read_to_string(dir.path().join("a.txt")).unwrap(),
                "orig-a"
            );
            assert_eq!(
                fs::read_to_string(dir.path().join("b.txt")).unwrap(),
                "orig-b"
            );
            assert!(!dir.path().join("d.txt").exists());
        }

        // Scenario 3: round-trip across legacy sessions (a -> b, then b -> a; only a exists).
        {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("sub");
            fs::create_dir(&sub).unwrap();
            let non_abs = |name: &str| sub.join("..").join(name);
            let a = non_abs("a.txt");
            let b = non_abs("b.txt");
            fs::write(dir.path().join("a.txt"), "roundtrip").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(
                &logger.history_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    a.display(),
                    b.display(),
                    b.display(),
                    a.display(),
                ),
            )
            .unwrap();

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 2);
            assert_eq!(
                fs::read_to_string(dir.path().join("a.txt")).unwrap(),
                "roundtrip"
            );
            assert!(!dir.path().join("b.txt").exists());
        }
    }

    #[test]
    fn legacy_absolute_history_restore_handles_chains_round_trip_swap_then_rename_and_duplicate_old()
     {
        // 1. Absolute chain across legacy sessions: a -> b, b -> c (only c exists).
        {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("a.txt");
            let b = dir.path().join("b.txt");
            let c = dir.path().join("c.txt");
            fs::write(&c, "chain").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(
                &logger.history_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    a.display(),
                    b.display(),
                    b.display(),
                    c.display(),
                ),
            )
            .unwrap();

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 2);
            assert_eq!(fs::read_to_string(&a).unwrap(), "chain");
            assert!(!b.exists() && !c.exists());
            assert!(logger.snapshot(true).unwrap().entries().is_empty());
        }

        // 2. Absolute round-trip across legacy sessions: a -> b, b -> a (only a exists).
        {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("a.txt");
            let b = dir.path().join("b.txt");
            fs::write(&a, "roundtrip").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(
                &logger.history_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    a.display(),
                    b.display(),
                    b.display(),
                    a.display(),
                ),
            )
            .unwrap();

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 2);
            assert_eq!(fs::read_to_string(&a).unwrap(), "roundtrip");
            assert!(!b.exists());
            assert!(logger.snapshot(true).unwrap().entries().is_empty());
        }

        // 3. Absolute swap-then-rename in legacy history in both log orderings.
        for swap_b_first in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("a.txt");
            let b = dir.path().join("b.txt");
            let d = dir.path().join("d.txt");
            fs::write(&d, "orig-b").unwrap();
            fs::write(&b, "orig-a").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            let log = if swap_b_first {
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    b.display(),
                    a.display(),
                    a.display(),
                    b.display(),
                    a.display(),
                    d.display(),
                )
            } else {
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    a.display(),
                    b.display(),
                    b.display(),
                    a.display(),
                    a.display(),
                    d.display(),
                )
            };
            fs::write(&logger.history_path, log).unwrap();

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{swap_b_first}: {result:?}");
            assert_eq!(result.success.len(), 3, "{swap_b_first}: {result:?}");
            assert_eq!(fs::read_to_string(&a).unwrap(), "orig-a");
            assert_eq!(fs::read_to_string(&b).unwrap(), "orig-b");
            assert!(!d.exists());
            assert!(logger.snapshot(true).unwrap().entries().is_empty());
        }

        // 4. Cross-session duplicate `old` in legacy history restores cleanly without wedging undo.json.
        {
            let dir = tempfile::tempdir().unwrap();
            let a = dir.path().join("a.txt");
            let b = dir.path().join("b.txt");
            let c = dir.path().join("c.txt");
            fs::write(&b, "first-a").unwrap();
            fs::write(&c, "second-a").unwrap();

            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir_all(&logger.log_dir).unwrap();
            fs::write(
                &logger.history_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    a.display(),
                    b.display(),
                    a.display(),
                    c.display(),
                ),
            )
            .unwrap();

            let result = restore(&logger, true, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(result.success.len(), 2, "{result:?}");
            assert_eq!(fs::read_to_string(&a).unwrap(), "second-a");
            assert_eq!(
                fs::read_to_string(dir.path().join("a (1).txt")).unwrap(),
                "first-a"
            );
            assert!(!b.exists() && !c.exists());
            assert!(logger.snapshot(true).unwrap().entries().is_empty());
        }
    }

    #[test]
    fn legacy_last_missing_peer_cannot_reuse_a_just_restored_file() {
        for (first, middle, last, use_renamer) in [
            ("a.txt", "b.txt", "c.txt", false), // shift
            ("b.txt", "a.txt", "b.txt", false), // swap
            ("a.txt", "b.txt", "c.txt", true),
            ("b.txt", "a.txt", "b.txt", true),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let base = if use_renamer {
                let sub = dir.path().join("sub");
                fs::create_dir(&sub).unwrap();
                sub.join("..")
            } else {
                dir.path().to_owned()
            };
            let first = base.join(first);
            let middle = base.join(middle);
            let last = base.join(last);
            fs::write(&last, "survivor").unwrap();
            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir(&logger.log_dir).unwrap();
            fs::write(
                &logger.last_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    first.display(),
                    middle.display(),
                    middle.display(),
                    last.display()
                ),
            )
            .unwrap();

            let result = restore(&logger, false, None).unwrap();
            assert_eq!(result.success, [(last.clone(), middle.clone())]);
            assert_eq!(result.failed.len(), 1);
            assert_eq!(result.failed[0].0, middle);
            assert_eq!(result.failed[0].1, first);
            assert_eq!(fs::read_to_string(&middle).unwrap(), "survivor");
            assert!(!last.exists() && !first.exists());
            assert_eq!(
                logger.snapshot(false).unwrap().entries(),
                &[(first, middle)]
            );
        }
    }

    #[test]
    fn unrelated_duplicate_source_does_not_replay_a_missing_shift_peer() {
        let dir = tempfile::tempdir().unwrap();
        let [a, b, c, x, y, z] = ["a", "b", "c", "x", "y", "z"].map(|name| dir.path().join(name));
        fs::write(&c, "survivor").unwrap();
        fs::write(&z, "other").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir(&logger.log_dir).unwrap();
        let entries = [(&a, &b), (&b, &c), (&x, &z), (&y, &z)];
        let log: String = entries
            .iter()
            .map(|(from, to)| format!("{}{SEPARATOR}{}\n", from.display(), to.display()))
            .collect();
        fs::write(&logger.last_path, log).unwrap();
        let result = restore(&logger, false, None).unwrap();
        assert_eq!(result.success.len(), 2);
        assert_eq!(result.failed.len(), 2);
        assert_eq!(fs::read_to_string(&b).unwrap(), "survivor");
        assert_eq!(fs::read_to_string(&y).unwrap(), "other");
        assert!(!a.exists() && !c.exists() && !x.exists() && !z.exists());
        assert_eq!(logger.snapshot(false).unwrap().entries(), &[(a, b), (x, z)]);
    }

    #[test]
    fn restore_step_error_preserves_prior_progress_and_logs_only_the_failing_phase() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let operation = logger.lock_operation().unwrap();
        let mut checked = logger.begin_restore_locked_session(operation).unwrap();
        let mut result = RenameResult::default();
        let phase = [pair(&dir.path().join("b"), &dir.path().join("a"))];
        let error = || Err(PipelineError::Absolute("phase failed".into()));
        assert!(merge_restore_step(&mut result, &mut checked, &phase, error()).is_err());
        assert!(result.failed.is_empty());

        let skipped = dir.path().join("unchanged");
        result.skipped.push(skipped.clone());
        assert!(!merge_restore_step(&mut result, &mut checked, &phase, error()).unwrap());
        assert_eq!(result.skipped, [skipped]);
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].0, phase[0].old);
        assert_eq!(result.failed[0].1, phase[0].requested_new);
        assert_eq!(
            fs::read_to_string(&logger.error_path)
                .unwrap()
                .matches("phase failed")
                .count(),
            1
        );
    }

    #[test]
    fn legacy_history_stops_before_older_phase_after_missing_source() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let missing = dir.path().join("missing");
        fs::write(&b, "older").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir(&logger.log_dir).unwrap();
        fs::write(
            &logger.history_path,
            format!(
                "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                a.display(),
                b.display(),
                a.display(),
                missing.display()
            ),
        )
        .unwrap();

        let result = restore(&logger, true, None).unwrap();
        assert!(result.success.is_empty());
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.failed[0].0, missing);
        assert!(!a.exists());
        assert_eq!(fs::read_to_string(&b).unwrap(), "older");
        assert_eq!(
            logger.snapshot(true).unwrap().entries(),
            &[(a.clone(), b), (a, missing)]
        );
    }

    #[test]
    fn legacy_history_stops_at_intermediate_path_if_undo_write_fails() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a");
        let b = dir.path().join("b");
        let c = dir.path().join("c");
        fs::write(&c, "payload").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir(&logger.log_dir).unwrap();
        fs::write(
            &logger.history_path,
            format!(
                "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                a.display(),
                b.display(),
                b.display(),
                c.display()
            ),
        )
        .unwrap();
        let snapshot = logger.snapshot(true).unwrap();
        let operation = logger.lock_operation().unwrap();
        let imported = snapshot.import_legacy_for_restore(&logger).unwrap();
        let mut refs = snapshot.entry_refs(imported).unwrap();
        refs.reverse();
        let mut checked = logger.begin_restore_locked_session(operation).unwrap();
        let saved = dir.path().join("saved-undo.json");
        fs::rename(&logger.undo_path, &saved).unwrap();
        fs::create_dir(&logger.undo_path).unwrap();

        let result = restore_session(
            &logger,
            &mut checked,
            &[pair(&c, &b), pair(&b, &a)],
            vec![None; 2],
            refs,
            true,
        )
        .unwrap();
        assert_eq!(result.success, [(c.clone(), b.clone())]);
        assert_eq!(result.state_errors.len(), 1);
        assert!(result.failed.is_empty() && result.log_errors.is_empty());
        assert_eq!(fs::read_to_string(&b).unwrap(), "payload");
        assert!(!a.exists() && !c.exists());
        assert!(logger.undo_path.is_dir());
        let state: serde_json::Value = serde_json::from_slice(&fs::read(saved).unwrap()).unwrap();
        assert_eq!(state["sessions"][0]["entries"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn legacy_last_duplicate_target_aborts_without_creating_undo_json() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();

        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(
            &logger.last_path,
            format!(
                "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                a.display(),
                b.display(),
                a.display(),
                c.display(),
            ),
        )
        .unwrap();

        let err = restore(&logger, false, None).unwrap_err();
        assert!(matches!(err, PipelineError::DuplicateTarget(_)), "{err:?}");
        assert!(
            !logger.undo_path.exists(),
            "preflight failure must not persist undo.json"
        );
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(fs::read_to_string(&c).unwrap(), "C");
        assert!(!a.exists());
    }

    #[test]
    fn multi_session_restore_preserves_earlier_session_progress_when_older_session_errors() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        let c = dir.path().join("c.txt");
        let x = dir.path().join("x.txt");
        let y = dir.path().join("y.txt");
        fs::write(&b, "B").unwrap();
        fs::write(&c, "C").unwrap();
        fs::write(&y, "Y").unwrap();

        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        let state = serde_json::json!({
            "version": 1,
            "next_session_id": 3,
            "cursor": { "Session": 2 },
            "sessions": [
                {
                    "id": 1,
                    "entries": [
                        { "id": 0, "old": a, "new": b, "identity": null, "legacy_identity": true },
                        { "id": 1, "old": a, "new": c, "identity": null, "legacy_identity": true }
                    ]
                },
                {
                    "id": 2,
                    "entries": [
                        { "id": 0, "old": x, "new": y, "identity": null, "legacy_identity": true }
                    ]
                }
            ]
        });
        fs::write(
            &logger.undo_path,
            serde_json::to_vec_pretty(&state).unwrap(),
        )
        .unwrap();

        let result = restore(&logger, true, None).unwrap();
        assert_eq!(result.success, [(y.clone(), x.clone())], "{result:?}");
        assert_eq!(result.failed.len(), 2, "{result:?}");
        assert_eq!(fs::read_to_string(&x).unwrap(), "Y");
        assert!(!y.exists());
        assert_eq!(fs::read_to_string(&b).unwrap(), "B");
        assert_eq!(fs::read_to_string(&c).unwrap(), "C");
        assert_eq!(
            logger.snapshot(true).unwrap().entries(),
            &[(a.clone(), b.clone()), (a, c)]
        );
    }

    #[test]
    fn absolute_restore_moves_directory_before_incoming_file_at_either_location() {
        for destination in ["sub", "old_sub"] {
            let dir = tempfile::tempdir().unwrap();
            let sub = dir.path().join("sub");
            let old_sub = dir.path().join("old_sub");
            let outside = dir.path().join("outside.txt");
            let target = dir.path().join(destination).join("a.txt");
            fs::create_dir(&sub).unwrap();
            fs::write(sub.join("existing"), "inside").unwrap();
            fs::write(&outside, "incoming").unwrap();
            let logger = RenameLogger::new(dir.path().join("logs"));
            fs::create_dir(&logger.log_dir).unwrap();
            // The incoming file is encountered first in reverse log order.
            fs::write(
                &logger.last_path,
                format!(
                    "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                    old_sub.display(),
                    sub.display(),
                    target.display(),
                    outside.display()
                ),
            )
            .unwrap();

            let result = restore(&logger, false, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            assert_eq!(
                result.success,
                [
                    (sub.clone(), old_sub.clone()),
                    (outside.clone(), target.clone())
                ]
            );
            assert_eq!(fs::read_to_string(&target).unwrap(), "incoming");
            assert_eq!(
                fs::read_to_string(old_sub.join("existing")).unwrap(),
                "inside"
            );
            assert_eq!(sub.exists(), destination == "sub");
            assert!(!outside.exists());
            assert!(logger.snapshot(false).unwrap().entries().is_empty());
        }
    }

    #[test]
    fn absolute_restore_acyclic_component_fallback_sorts_chain_and_directory_dependencies() {
        let dir = tempfile::tempdir().unwrap();
        let old_sub = dir.path().join("old_sub");
        let sub = dir.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let a = sub.join("a.txt");
        let b = sub.join("b.txt");
        let c = sub.join("c.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();

        let logger = RenameLogger::new(dir.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        // Reverse order is: [sub -> old_sub, sub/a -> sub/b, sub/b -> sub/c].
        // Combined MovePlan fails on directory dependency (`sub`), so fallback must run
        // `sub/b -> sub/c` first, then `sub/a -> sub/b`, then `sub -> old_sub`.
        fs::write(
            &logger.last_path,
            format!(
                "{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n{}{SEPARATOR}{}\n",
                c.display(),
                b.display(),
                b.display(),
                a.display(),
                old_sub.display(),
                sub.display(),
            ),
        )
        .unwrap();

        let result = restore(&logger, false, None).unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        assert_eq!(result.success.len(), 3, "{result:?}");
        assert!(!sub.exists());
        assert_eq!(fs::read_to_string(old_sub.join("b.txt")).unwrap(), "A");
        assert_eq!(fs::read_to_string(old_sub.join("c.txt")).unwrap(), "B");
        assert!(!old_sub.join("b (1).txt").exists());
        assert!(logger.snapshot(false).unwrap().entries().is_empty());
    }

    #[test]
    fn ordinary_full_sanitize_rejects_directory_targets_and_sanitizes_parent_segments() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("a.txt");
        fs::write(&source, "payload").unwrap();

        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Full,
            expand_subdirs: false,
            apply_rules: false,
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();

        let mut bad_targets = vec!["", ".", "..", "/", "sub/", "sub/.", "sub/.."];
        if cfg!(windows) {
            bad_targets.extend([r"C:\", "C:/", "C:", r"sub\", r"sub\.", r"sub\.."]);
        }
        for bad in bad_targets {
            fs::write(session.edit_path(), format!("{bad}\n")).unwrap();
            let err = pipeline.finish_plan_outcome(&session).err().unwrap();
            assert!(
                err.to_string().contains("目标文件名不能为空或指向目录"),
                "target={bad:?}: {err}"
            );
        }

        fs::write(session.edit_path(), "../CON/sub./bad?/a*.txt\n").unwrap();
        let PlanOutcome::Ordinary(pairs) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected ordinary plan");
        };
        assert_eq!(
            pairs[0].requested_new,
            PathBuf::from("../_CON/sub/bad_/a_.txt")
        );

        #[cfg(windows)]
        {
            fs::write(session.edit_path(), "C:\\CON\\sub.\\bad?\\a*.txt\n").unwrap();
            let PlanOutcome::Ordinary(win_pairs) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!("expected ordinary plan");
            };
            assert_eq!(
                win_pairs[0].requested_new,
                PathBuf::from(r"C:\_CON\sub\bad_\a_.txt")
            );
        }
    }

    #[test]
    fn absolute_mode_validates_before_and_after_each_rule_without_breaking_templates() {
        let dir = tempfile::tempdir().unwrap();
        let makefile = dir.path().join("Makefile");
        let note = dir.path().join("note.txt");
        fs::write(&makefile, "all:\n").unwrap();
        fs::write(&note, "hello").unwrap();

        // 1. Stem rule emptying extensionless file must abort before next rule rewrites parent.
        let parent_name = dir
            .path()
            .file_name()
            .unwrap()
            .to_string_lossy()
            .into_owned();
        let pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            auto_rules: vec![
                Rule {
                    scope: PathType::Stem,
                    find: "Makefile".into(),
                    replace: String::new(),
                    ..Rule::default()
                },
                Rule {
                    scope: PathType::Stem,
                    find: parent_name,
                    replace: "hijacked".into(),
                    ..Rule::default()
                },
            ],
            ..Config::default()
        })
        .with_absolute(true);
        let session = pipeline
            .prepare(&[makefile.to_string_lossy().into_owned()])
            .unwrap();
        assert!(matches!(
            pipeline.finish_plan_outcome(&session),
            Err(PipelineError::Absolute(_))
        ));

        // 2. Name rule producing "." or ".." aborts immediately.
        for dot in [".", ".."] {
            let dot_pipeline = RenamePipeline::new(Config {
                open_editor: true,
                path_type: PathType::Full,
                expand_subdirs: false,
                auto_rules: vec![Rule {
                    scope: PathType::Name,
                    find: "note.txt".into(),
                    replace: dot.into(),
                    ..Rule::default()
                }],
                ..Config::default()
            })
            .with_absolute(true);
            let session = dot_pipeline
                .prepare(&[note.to_string_lossy().into_owned()])
                .unwrap();
            assert!(
                matches!(
                    dot_pipeline.finish_plan_outcome(&session),
                    Err(PipelineError::Absolute(_))
                ),
                "dot={dot:?}"
            );
        }

        // 3. All-Full rules validate both before rules and after each rule.
        let full_rules_pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            auto_rules: vec![
                Rule {
                    scope: PathType::Full,
                    find: note.to_string_lossy().into_owned(),
                    replace: "relative/broken.txt".into(),
                    ..Rule::default()
                },
                Rule {
                    scope: PathType::Full,
                    find: "relative/broken.txt".into(),
                    replace: dir
                        .path()
                        .join("repaired.txt")
                        .to_string_lossy()
                        .into_owned(),
                    ..Rule::default()
                },
            ],
            ..Config::default()
        })
        .with_absolute(true);
        let session = full_rules_pipeline
            .prepare(&[note.to_string_lossy().into_owned()])
            .unwrap();
        assert!(matches!(
            full_rules_pipeline.finish_plan_outcome(&session),
            Err(PipelineError::Absolute(_))
        ));

        // Invalid initial line must fail before a Full rule can repair it.
        let repair_pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            auto_rules: vec![Rule {
                scope: PathType::Full,
                find: "relative/only.txt".into(),
                replace: dir
                    .path()
                    .join("repaired.txt")
                    .to_string_lossy()
                    .into_owned(),
                ..Rule::default()
            }],
            ..Config::default()
        })
        .with_absolute(true);
        let session = repair_pipeline
            .prepare(&[note.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "relative/only.txt\n").unwrap();
        assert!(matches!(
            repair_pipeline.finish_plan_outcome(&session),
            Err(PipelineError::Absolute(_))
        ));

        // 4. Valid template expression in Stem rule and extension removal in Ext rule still succeed.
        let template_rule_pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            auto_rules: vec![
                Rule {
                    scope: PathType::Stem,
                    kind: "insert".into(),
                    insert: r#"${date(mtime, "yyyyMMdd")}-"#.into(),
                    ..Rule::default()
                },
                Rule {
                    scope: PathType::Ext,
                    find: ".txt".into(),
                    replace: String::new(),
                    ..Rule::default()
                },
            ],
            ..Config::default()
        })
        .with_absolute(true);
        let session = template_rule_pipeline
            .prepare(&[note.to_string_lossy().into_owned()])
            .unwrap();
        let expected_date = session.metadata[0].0.format("%Y%m%d").to_string();
        let PlanOutcome::Template(plan) = template_rule_pipeline
            .finish_plan_outcome(&session)
            .unwrap()
        else {
            panic!("expected template plan");
        };
        assert_eq!(
            plan.pairs[0].requested_new,
            dir.path().join(format!("{expected_date}-note"))
        );
    }

    #[test]
    fn absolute_rules_defer_template_path_checks_until_evaluation() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("old.txt");
        fs::write(&source, "hello").unwrap();
        let original = source.to_string_lossy();
        let mut pipeline = RenamePipeline::new(Config {
            open_editor: true,
            path_type: PathType::Full,
            expand_subdirs: false,
            ..Config::default()
        })
        .with_absolute(true);
        let session = pipeline.prepare(&[original.to_string()]).unwrap();
        let expression = r#"${replace(value, "old", "new")}"#;
        let renamed = PathBuf::from(original.replace("old", "new"));
        let time = session.metadata[0].0.format("%H_%M");
        for (line, rule, expected) in [
            (
                expression,
                Rule {
                    scope: PathType::Ext,
                    find: ".txt".into(),
                    replace: ".md".into(),
                    ..Rule::default()
                },
                renamed.clone(),
            ),
            (
                original.as_ref(),
                Rule {
                    scope: PathType::Full,
                    find: original.to_string(),
                    replace: expression.into(),
                    ..Rule::default()
                },
                renamed,
            ),
            (
                original.as_ref(),
                Rule {
                    scope: PathType::Stem,
                    kind: "insert".into(),
                    insert: r#"${date(mtime, "HH:mm")}-"#.into(),
                    ..Rule::default()
                },
                dir.path().join(format!("{time}-old.txt")),
            ),
        ] {
            fs::write(session.edit_path(), line).unwrap();
            pipeline.config.auto_rules = vec![rule];
            let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!("expected template plan for {line}");
            };
            assert_eq!(plan.pairs[0].requested_new, expected);
        }
        #[cfg(windows)]
        {
            pipeline.config.auto_rules.clear();
            pipeline.config.safety.sanitize = false;
            let date = dir.path().join(r#"${date(mtime, "HH:mm")}.txt"#);
            fs::write(session.edit_path(), date.to_string_lossy().as_bytes()).unwrap();
            assert!(matches!(
                pipeline.finish_plan_outcome(&session),
                Err(PipelineError::Absolute(_))
            ));
            pipeline.config.safety.sanitize = true;
            let ads = dir.path().join("${stem}:stream");
            fs::write(session.edit_path(), ads.to_string_lossy().as_bytes()).unwrap();
            assert!(matches!(
                pipeline.finish_plan_outcome(&session),
                Err(PipelineError::Absolute(_))
            ));
        }
    }

    #[test]
    fn absolute_name_rules_distinguish_literal_separators_from_quoted_arguments() {
        let source = std::env::current_dir().unwrap().join("old.txt");
        let item = PathItem::with_directory_hint(&source, false);
        let build = |line: &str, replacement: &str| {
            let rules = rules::compile_rules(&[Rule {
                scope: PathType::Name,
                find: "old.txt".into(),
                replace: replacement.into(),
                ..Rule::default()
            }]);
            build_edited_rows(
                std::slice::from_ref(&item),
                &[line.to_owned()],
                PathType::Full,
                true,
                &rules,
            )
        };
        let original = source.to_string_lossy();
        let quoted = r#"${replace(stem, "a/b", "c")}.txt"#;
        assert!(
            build(&original, quoted).unwrap()[0]
                .compile_text
                .ends_with(quoted)
        );
        assert!(build(&original, &format!("nested/{quoted}")).is_err());
        assert!(build(&original, &format!("nested\\{quoted}")).is_err());
        #[cfg(windows)]
        assert!(build(&original, &format!("{quoted}:stream")).is_err());
        for suffix in ["/", "/.", "/.."] {
            assert!(build(&format!("${{value}}{suffix}"), "new.txt").is_err());
        }
    }

    #[test]
    fn template_name_split_handles_quoted_braces_dotfiles_and_unicode() {
        let stem = r#".${replace(name, "文\"}.jpg", ".png")}"#;
        assert_eq!(
            split_name_parts_preserving_templates(stem, false),
            (stem.to_owned(), String::new())
        );
        let name = format!("{stem}.txt");
        assert_eq!(
            split_name_parts_preserving_templates(&name, false),
            (stem.to_owned(), ".txt".into())
        );
        assert_eq!(
            split_name_parts_preserving_templates(&name, true),
            (name, String::new())
        );
    }

    #[test]
    fn name_rule_preserves_dots_in_expressions_for_subsequent_stem_rules() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("photo.jpg");
        fs::write(&photo, "img").unwrap();
        let mut config = Config {
            open_editor: false,
            path_type: PathType::Stem,
            auto_rules: vec![
                Rule {
                    scope: PathType::Name,
                    find: "photo.jpg".into(),
                    replace: r#"${replace(name, ".jpg", ".png")}"#.into(),
                    ..Rule::default()
                },
                Rule {
                    scope: PathType::Stem,
                    kind: "insert".into(),
                    insert_at: "end".into(),
                    insert: "_v2".into(),
                    ..Rule::default()
                },
            ],
            ..Config::default()
        };
        for path_type in [PathType::Stem, PathType::Full] {
            config.path_type = path_type;
            let pipeline = RenamePipeline::new(config.clone());
            let session = pipeline
                .prepare(&[photo.to_string_lossy().into_owned()])
                .unwrap();
            let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!("expected template plan for {path_type:?}");
            };
            assert_eq!(plan.pairs[0].requested_new, dir.path().join("photo.png_v2"));
        }
    }

    #[test]
    fn literal_ext_rule_keeps_stem_template_sanitization() {
        let dir = tempfile::tempdir().unwrap();
        let source = dir.path().join("photo.JPG");
        fs::write(&source, "img").unwrap();
        let pipeline = RenamePipeline::new(Config {
            path_type: PathType::Stem,
            auto_rules: vec![Rule {
                scope: PathType::Ext,
                find: ".JPG".into(),
                replace: ".jpg".into(),
                ..Rule::default()
            }],
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), r#"${upper("foo.")}"#).unwrap();
        let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap() else {
            panic!("expected template plan");
        };
        assert_eq!(plan.pairs[0].requested_new, dir.path().join("FOO.jpg"));
    }

    #[test]
    fn stem_and_ext_modes_with_name_rule_containing_dot_inside_template_expression() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("photo.jpg");
        fs::write(&photo, "img").unwrap();

        for path_type in [PathType::Stem, PathType::Ext] {
            let pipeline = RenamePipeline::new(Config {
                open_editor: false,
                path_type,
                expand_subdirs: false,
                auto_rules: vec![Rule {
                    scope: PathType::Name,
                    find: "photo.jpg".into(),
                    replace: r#"${replace(name, ".jpg", ".png")}"#.into(),
                    ..Rule::default()
                }],
                ..Config::default()
            });
            let session = pipeline
                .prepare(&[photo.to_string_lossy().into_owned()])
                .unwrap();
            let PlanOutcome::Template(plan) = pipeline.finish_plan_outcome(&session).unwrap()
            else {
                panic!("expected template plan for {path_type:?}");
            };
            assert_eq!(
                plan.pairs[0].requested_new,
                dir.path().join("photo.png"),
                "{path_type:?}"
            );
        }
    }

    #[test]
    fn run_checked_preflight_rejects_unsafe_source_only_when_changed() {
        let dir = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));
        let unsafe_source = dir.path().join("Icon\r");
        let target = dir.path().join("clean.txt");

        let err = Renamer::run_checked(&[pair(&unsafe_source, &target)], Some(logger.clone()))
            .unwrap_err();
        assert!(err.to_string().contains("源路径包含换行符或 NUL"), "{err}");
        assert!(!logger.last_path.exists());

        let unchanged =
            Renamer::run_checked(&[pair(&unsafe_source, &unsafe_source)], Some(logger)).unwrap();
        assert!(unchanged.failed.is_empty(), "{unchanged:?}");
        assert_eq!(unchanged.skipped, [unsafe_source]);
    }

    #[cfg(unix)]
    #[test]
    fn source_path_log_safety_preflight_rejects_cr_sources_before_moving_and_allows_unchanged() {
        let dir = tempfile::tempdir().unwrap();
        let icon = dir.path().join("Icon\r");
        let regular = dir.path().join("a.txt");
        fs::write(&icon, "icon").unwrap();
        fs::write(&regular, "A").unwrap();
        let logger = RenameLogger::new(dir.path().join("logs"));

        // 1. Unchanged CR source is allowed/skipped while sibling file renames cleanly.
        let mut unchanged_cfg = Config {
            open_editor: false,
            path_type: PathType::Name,
            expand_subdirs: false,
            sort_by: "name".into(),
            ..Config::default()
        };
        unchanged_cfg.safety.sanitize = false;
        let pipeline = RenamePipeline::new(unchanged_cfg);
        let session = pipeline
            .prepare(&[
                icon.to_string_lossy().into_owned(),
                regular.to_string_lossy().into_owned(),
            ])
            .unwrap();
        let lines: Vec<_> = session
            .items
            .iter()
            .map(|item| {
                if item.full() == regular {
                    "b.txt".to_owned()
                } else {
                    item.name()
                }
            })
            .collect();
        fs::write(session.edit_path(), format!("{}\n", lines.join("\n"))).unwrap();
        let outcome = pipeline
            .complete(session, false, Some(logger.clone()))
            .unwrap();
        assert!(outcome.result.failed.is_empty(), "{:?}", outcome.result);
        assert!(outcome.result.log_errors.is_empty(), "{:?}", outcome.result);
        assert_eq!(outcome.result.skipped, std::slice::from_ref(&icon));
        assert_eq!(
            outcome.result.success,
            [(regular.clone(), dir.path().join("b.txt"))]
        );
        assert!(icon.exists());

        // 2. Changing CR source is rejected during ordinary planning before moving on disk.
        let mut rename_cfg = Config {
            open_editor: false,
            path_type: PathType::Name,
            expand_subdirs: false,
            ..Config::default()
        };
        rename_cfg.safety.sanitize = false;
        let rename_pipeline = RenamePipeline::new(rename_cfg);
        let session = rename_pipeline
            .prepare(&[icon.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "clean.txt\n").unwrap();
        let err = rename_pipeline
            .complete(session, false, Some(logger.clone()))
            .unwrap_err();
        assert!(err.to_string().contains("源路径包含换行符或 NUL"), "{err}");
        assert!(icon.exists());
        assert!(!dir.path().join("clean.txt").exists());

        // 3. Changing CR source via template is rejected during template planning before moving.
        let session = rename_pipeline
            .prepare(&[icon.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "${upper(\"clean\")}.txt\n").unwrap();
        let err = rename_pipeline.finish_plan_outcome(&session).err().unwrap();
        assert!(err.to_string().contains("源路径包含换行符或 NUL"), "{err}");
        assert!(icon.exists());

        // 4. Direct Renamer::run_checked with logger rejects CR source before moving.
        let err =
            Renamer::run_checked(&[pair(&icon, &dir.path().join("direct.txt"))], Some(logger))
                .unwrap_err();
        assert!(err.to_string().contains("源路径包含换行符或 NUL"), "{err}");
        assert!(icon.exists());
        assert!(!dir.path().join("direct.txt").exists());
    }
}
