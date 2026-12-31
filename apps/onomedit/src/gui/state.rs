use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::i18n::Language;
use onomedit_core::collection;
use onomedit_core::config::{self, Config};
use onomedit_core::diff::{diff_text, levenshtein};
use onomedit_core::journal::RestoreSnapshot;
use onomedit_core::path::{PathItem, PathType};
use onomedit_core::pipeline::{IdentitySnapshot, RenamePair, RenameResult, TemplatePlan};
use onomedit_core::presets::{self, PresetStore};
use onomedit_core::rules::Rule;

pub(crate) const MAX_RULES_UNDO_STEPS: usize = 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Operation {
    Rename,
    Restore,
}

pub(crate) enum WorkerEvent {
    Status(String),
    QuickEditReady(Box<QuickEditState>),
    ClipboardRead {
        generation: u64,
        paths: Vec<PathBuf>,
    },
    PathsRefreshed {
        generation: u64,
        paths: Vec<PathBuf>,
        baseline_shown: Option<Vec<PathBuf>>,
    },
    RefreshFailed {
        generation: u64,
        error: String,
    },
    Planned {
        pairs: Vec<RenamePair>,
        identities: IdentitySnapshot,
        base: PathBuf,
        config: Box<Config>,
        dry_run: bool,
        template_plan: Option<Box<TemplatePlan>>,
    },
    Completed {
        result: RenameResult,
        operation: Operation,
    },
    Failed(String),
}

#[derive(Debug, Clone)]
pub(crate) struct RefreshRequest {
    pub(crate) generation: u64,
    pub(crate) raw_paths: Vec<PathBuf>,
    pub(crate) baseline_raw_paths: Option<Vec<PathBuf>>,
    pub(crate) expand_subdirs: bool,
    pub(crate) depth: i32,
    pub(crate) respect_gitignore: bool,
    pub(crate) exclude: config::ExcludeOptions,
    pub(crate) sort_by: String,
    pub(crate) sort_reverse: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct ConfirmRow {
    pub(crate) id: usize,
    pub(crate) pair: RenamePair,
    pub(crate) old_display: String,
    pub(crate) new_display: String,
    pub(crate) template_display: Option<String>,
    pub(crate) requested_display: Option<String>,
    pub(crate) template_status: Option<String>,
    pub(crate) diff: String,
    pub(crate) distance: usize,
    pub(crate) checked: bool,
}

impl ConfirmRow {
    pub(crate) fn is_changed(&self) -> bool {
        self.pair.old != self.pair.requested_new
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ConfirmationState {
    pub(crate) rows: Vec<ConfirmRow>,
    pub(crate) config: Config,
    pub(crate) dry_run: bool,
    pub(crate) identities: IdentitySnapshot,
    pub(crate) template_plan: Option<Box<TemplatePlan>>,
    pub(crate) search: String,
    pub(crate) changed_only: bool,
}

impl ConfirmationState {
    pub(crate) fn new(
        pairs: Vec<RenamePair>,
        base: &Path,
        config: Config,
        dry_run: bool,
        identities: IdentitySnapshot,
        template_plan: Option<Box<TemplatePlan>>,
    ) -> Self {
        let rows = pairs
            .into_iter()
            .enumerate()
            .map(|(id, pair)| {
                let old_display = super::display_path(&pair.old, base);
                let new_display = super::display_path(&pair.requested_new, base);
                let template_row = template_plan.as_ref().and_then(|plan| plan.rows.get(id));
                let template_display = template_row.map(|row| row.edited.clone());
                let requested_display = template_row
                    .filter(|row| row.requested_target != row.actual_target)
                    .map(|row| super::display_path(&row.requested_target, base));
                let template_status = template_row.map(|row| row.status.clone());
                ConfirmRow {
                    id,
                    diff: if config.preview.diff {
                        diff_text(&old_display, &new_display)
                    } else {
                        String::new()
                    },
                    distance: if config.preview.distance {
                        levenshtein(&old_display, &new_display)
                    } else {
                        0
                    },
                    pair,
                    old_display,
                    new_display,
                    template_display,
                    requested_display,
                    template_status,
                    checked: true,
                }
            })
            .collect();
        Self {
            rows,
            config,
            dry_run,
            identities,
            template_plan,
            search: String::new(),
            changed_only: false,
        }
    }

    pub(crate) fn selected_pairs(&self) -> Vec<RenamePair> {
        self.rows
            .iter()
            .filter(|row| row.checked)
            .map(|row| row.pair.clone())
            .collect()
    }

    pub(crate) fn selected_identities(&self) -> IdentitySnapshot {
        self.identities.for_pairs(&self.selected_pairs())
    }

    pub(crate) fn selected_indexes(&self) -> Vec<usize> {
        self.rows
            .iter()
            .filter(|row| row.checked)
            .map(|row| row.id)
            .collect()
    }

    pub(crate) fn unchecked_source_conflicts(&self) -> HashSet<usize> {
        let unchecked_old_keys: HashSet<String> = self
            .rows
            .iter()
            .filter(|row| !row.checked && row.is_changed())
            .map(|row| collection::path_key(&row.pair.old))
            .collect();
        if unchecked_old_keys.is_empty() {
            return HashSet::new();
        }
        self.rows
            .iter()
            .filter(|row| row.checked && row.is_changed())
            .filter(|row| {
                let target_key = collection::path_key(&row.pair.requested_new);
                unchecked_old_keys.contains(&target_key)
                    || row
                        .pair
                        .requested_new
                        .ancestors()
                        .skip(1)
                        .filter(|ancestor| !ancestor.as_os_str().is_empty())
                        .any(|ancestor| {
                            unchecked_old_keys.contains(&collection::path_key(ancestor))
                        })
            })
            .map(|row| row.id)
            .collect()
    }
}

const SETTINGS_FIELDS: &[&str] = &[
    "language",
    "editor",
    "editor_alt",
    "editor_timeout",
    "subdirs_depth",
    "path_type",
    "sort_by",
    "multi_tab",
    "open_editor",
    "apply_rules",
    "respect_gitignore",
    "enable_envvars",
    "enable_auto_rules",
    "sort_reverse",
    "expand_subdirs",
    "skip_confirmation",
    "exit_after",
    "exclude",
    "preview",
    "safety",
];

#[derive(Debug, Clone)]
pub(crate) struct SettingsDraft {
    pub(crate) config: Config,
    pub(crate) editor_timeout: String,
    pub(crate) subdirs_depth: String,
}

impl SettingsDraft {
    pub(crate) fn new(config: &Config) -> Self {
        Self {
            config: config.clone(),
            editor_timeout: config.editor_timeout.to_string(),
            subdirs_depth: config.subdirs_depth.to_string(),
        }
    }

    pub(crate) fn reset_defaults(existing: &Config) -> Self {
        let mut defaults = Config {
            auto_rules: existing.auto_rules.clone(),
            temp_dir: existing.temp_dir.clone(),
            shell_props: existing.shell_props.clone(),
            enable_envvars: existing.enable_envvars,
            loaded_bytes: existing.loaded_bytes.clone(),
            legacy_values: existing.legacy_values.clone(),
            ..Config::default()
        };
        config::ensure_default_editor(&mut defaults);
        config::clear_legacy_values_for_fields(&mut defaults, SETTINGS_FIELDS);
        Self::new(&defaults)
    }

    pub(crate) fn finish(mut self) -> Result<Config, String> {
        let language = Language::from_code(&self.config.language);
        self.config.editor_timeout = self
            .editor_timeout
            .trim()
            .parse()
            .map_err(|_| language.text("等待超时必须是数字").to_owned())?;
        self.config.subdirs_depth = self
            .subdirs_depth
            .trim()
            .parse()
            .map_err(|_| language.text("展开层级必须是整数").to_owned())?;
        config::validate_user_update(&mut self.config, SETTINGS_FIELDS)
            .map_err(|error| error.to_string())?;
        Ok(self.config)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct QuickEditState {
    pub(crate) identities: IdentitySnapshot,
    pub(crate) path_type: PathType,
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) originals: Vec<String>,
    pub(crate) buffer: String,
    pub(crate) find_text: String,
    pub(crate) replace_text: String,
    pub(crate) case_sensitive: bool,
    pub(crate) use_regex: bool,
    pub(crate) prefix_text: String,
    pub(crate) suffix_text: String,
    pub(crate) inline_error: Option<String>,
}

impl QuickEditState {
    pub(crate) fn new(
        paths: Vec<PathBuf>,
        path_type: PathType,
        identities: IdentitySnapshot,
    ) -> Self {
        let originals: Vec<String> = paths
            .iter()
            .map(|path| PathItem::new(path).serialize(path_type))
            .collect();
        let buffer = originals.join("\n");
        Self {
            identities,
            path_type,
            paths,
            originals,
            buffer,
            find_text: String::new(),
            replace_text: String::new(),
            case_sensitive: true,
            use_regex: false,
            prefix_text: String::new(),
            suffix_text: String::new(),
            inline_error: None,
        }
    }

    pub(crate) fn normalized_buffer(&self) -> String {
        Self::normalize_line_endings(&self.buffer, &self.originals)
    }

    pub(crate) fn normalize_line_endings(buffer: &str, originals: &[String]) -> String {
        if !originals.iter().any(|line| line.ends_with('\r')) {
            return buffer.replace("\r\n", "\n");
        }
        // Joining the original rows with LF can itself create a CRLF sequence.
        // Only an extra CR on such a row belongs to a pasted line ending.
        let mut normalized = String::with_capacity(buffer.len());
        for (index, line) in buffer.split_inclusive('\n').enumerate() {
            if let Some(body) = line.strip_suffix("\r\n") {
                normalized.push_str(body);
                if index + 1 < originals.len()
                    && originals[index].ends_with('\r')
                    && !body.ends_with('\r')
                {
                    normalized.push('\r');
                }
                normalized.push('\n');
            } else {
                normalized.push_str(line);
            }
        }
        normalized
    }

    pub(crate) fn line_count(&self) -> usize {
        let normalized = self.normalized_buffer();
        if normalized.is_empty() {
            if self.originals.len() == 1 && self.path_type == PathType::Ext {
                1
            } else {
                0
            }
        } else {
            normalized.split('\n').count()
        }
    }

    pub(crate) fn reset(&mut self) {
        self.buffer = self.originals.join("\n");
        self.inline_error = None;
    }

    pub(crate) fn apply_find_replace(&mut self, language: Language) {
        if self.find_text.is_empty() {
            return;
        }
        let rule = Rule {
            scope: self.path_type,
            kind: if self.use_regex {
                "regex".to_owned()
            } else if self.case_sensitive {
                "replace".to_owned()
            } else {
                "replace_icase".to_owned()
            },
            find: self.find_text.clone(),
            replace: self.replace_text.clone(),
            ..Rule::default()
        };
        if self.use_regex && !onomedit_core::rules::is_valid_regex(&self.find_text) {
            self.inline_error = Some(language.text("正则表达式无效").to_owned());
            return;
        }
        let compiled = onomedit_core::rules::CompiledRule::compile(&rule);
        let normalized = self.normalized_buffer();
        let lines: Vec<String> = normalized
            .split('\n')
            .map(|line| compiled.apply(line))
            .collect();
        self.buffer = lines.join("\n");
        self.inline_error = None;
    }

    pub(crate) fn apply_prefix_suffix(&mut self) {
        if self.prefix_text.is_empty() && self.suffix_text.is_empty() {
            return;
        }
        let normalized = self.normalized_buffer();
        let lines: Vec<String> = normalized
            .split('\n')
            .map(|line| format!("{}{line}{}", self.prefix_text, self.suffix_text))
            .collect();
        self.buffer = lines.join("\n");
        self.inline_error = None;
    }

    pub(crate) fn apply_template_to_all(&mut self, template: &str) {
        let count = self.originals.len().max(1);
        self.buffer = vec![template; count].join("\n");
        self.inline_error = None;
    }

    pub(crate) fn append_to_all_lines(&mut self, snippet: &str) {
        let normalized = self.normalized_buffer();
        let lines: Vec<String> = normalized
            .split('\n')
            .map(|line| format!("{line}{snippet}"))
            .collect();
        self.buffer = lines.join("\n");
        self.inline_error = None;
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum PresetFilter {
    #[default]
    All,
    Favorites,
    Builtin,
    User,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct SavePresetForm {
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) favorite: bool,
    pub(crate) enabled_only: bool,
    pub(crate) duplicate_conflict: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct RulesDraft {
    pub(crate) config: Config,
    pub(crate) initial_rules: Vec<Rule>,
    pub(crate) undo_stack: Vec<Vec<Rule>>,
    pub(crate) preset_store: PresetStore,
    pub(crate) presets_path: PathBuf,
    pub(crate) has_previous_backup: bool,
    pub(crate) options_open: bool,
    pub(crate) preset_panel_open: bool,
    pub(crate) preview_open: Option<bool>,
    pub(crate) expanded_rules: Vec<bool>,
    pub(crate) preset_filter: PresetFilter,
    pub(crate) save_preset_modal: Option<SavePresetForm>,
    pub(crate) confirm_delete_preset: Option<(String, String)>,
    pub(crate) confirm_rollback_presets: bool,
    pub(crate) preset_notice: Option<(String, bool)>,
    pub(crate) preset_external_change: bool,
}

impl RulesDraft {
    #[cfg(test)]
    pub(crate) fn new(config: &Config) -> Self {
        Self::new_with_presets(config, PresetStore::default(), presets::presets_path())
    }

    pub(crate) fn new_with_presets(
        config: &Config,
        preset_store: PresetStore,
        presets_path: PathBuf,
    ) -> Self {
        Self {
            initial_rules: config.auto_rules.clone(),
            config: config.clone(),
            undo_stack: Vec::new(),
            preset_store,
            presets_path,
            has_previous_backup: false,
            options_open: false,
            preset_panel_open: false,
            preview_open: None,
            expanded_rules: vec![false; config.auto_rules.len()],
            preset_filter: PresetFilter::All,
            save_preset_modal: None,
            confirm_delete_preset: None,
            confirm_rollback_presets: false,
            preset_notice: None,
            preset_external_change: false,
        }
    }

    pub(crate) fn push_undo_snapshot(&mut self) {
        if self
            .undo_stack
            .last()
            .is_some_and(|top| top == &self.config.auto_rules)
        {
            return;
        }
        self.undo_stack.push(self.config.auto_rules.clone());
        if self.undo_stack.len() > MAX_RULES_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
    }

    pub(crate) fn apply_preset(&mut self, rules: &[Rule], replace: bool) {
        let next = presets::apply_preset_rules(&self.config.auto_rules, rules, replace);
        if next == self.config.auto_rules {
            return;
        }
        self.push_undo_snapshot();
        if replace {
            self.expanded_rules.clear();
        }
        self.expanded_rules.resize(next.len(), false);
        self.config.auto_rules = next;
    }

    pub(crate) fn undo_last_apply(&mut self) -> bool {
        if let Some(previous) = self.undo_stack.pop() {
            self.expanded_rules = vec![false; previous.len()];
            self.config.auto_rules = previous;
            true
        } else {
            false
        }
    }

    pub(crate) fn restore_initial_rules(&mut self) -> bool {
        if self.config.auto_rules == self.initial_rules {
            return false;
        }
        self.push_undo_snapshot();
        self.config.auto_rules = self.initial_rules.clone();
        self.expanded_rules = vec![false; self.initial_rules.len()];
        true
    }

    pub(crate) fn clear_all_rules(&mut self) -> bool {
        if self.config.auto_rules.is_empty() {
            return false;
        }
        self.push_undo_snapshot();
        self.config.auto_rules.clear();
        self.expanded_rules.clear();
        true
    }

    pub(crate) fn finish(mut self) -> Result<Config, String> {
        config::validate_user_update(
            &mut self.config,
            &["apply_rules", "enable_auto_rules", "auto_rules"],
        )
        .map_err(|error| error.to_string())?;
        Ok(self.config)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct HistoryViewState {
    pub(crate) last_entries: Vec<(PathBuf, PathBuf)>,
    pub(crate) history_entries: Vec<(PathBuf, PathBuf)>,
    pub(crate) show_all_history: bool,
    pub(crate) search: String,
}

#[derive(Debug, Clone)]
pub(crate) enum View {
    Main,
    QuickEdit(QuickEditState),
    Rules(Box<RulesDraft>),
    History(HistoryViewState),
    Confirm(ConfirmationState),
    Settings(SettingsDraft),
    RestoreConfirm(RestoreSnapshot),
    ClearHistoryConfirm,
}

#[derive(Debug, Clone)]
pub(crate) enum AddBaseline {
    Shown(Vec<PathBuf>),
    RawPaths(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
pub(crate) struct PendingAddStatus {
    pub(crate) generation: u64,
    pub(crate) baseline: AddBaseline,
}
