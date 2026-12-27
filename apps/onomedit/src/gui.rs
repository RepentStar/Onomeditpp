use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::i18n::{ALL_LANGUAGES, Language, translate_core_message};
use eframe::egui::{self, Color32, RichText};
use onomedit_core::collection;
use onomedit_core::config::{self, Config};
use onomedit_core::diff::{diff_text, levenshtein};
use onomedit_core::journal::{RenameLogger, RestoreSnapshot};
use onomedit_core::path::{PathItem, PathType};
use onomedit_core::pipeline::{
    DuplicateTargetError, IdentitySnapshot, RenamePair, RenamePipeline, RenameResult, Renamer,
    TemplatePlan, find_duplicate_targets, restore_snapshot,
};
use onomedit_platform::{clipboard, editor};

const WINDOW_TITLE: &str = "Onomedit - 批量重命名";

#[cfg(all(test, windows))]
#[path = "../tests/support/restore_failure.rs"]
mod restore_failure;

pub fn run() -> eframe::Result<()> {
    onomedit_core::debug_event!("gui.lifecycle", "run_start");
    let config = config::try_load().map_err(|error| {
        onomedit_core::debug_warn!("gui.lifecycle", "config_load status=error error={}", error);
        eframe::Error::AppCreation(Box::new(error))
    })?;
    let language = Language::from_code(&config.language);
    onomedit_core::debug_event!(
        "gui.lifecycle",
        "config_loaded language={} path_type={} expand_subdirs={} depth={} respect_gitignore={}",
        config.language,
        config.path_type,
        config.expand_subdirs,
        config.subdirs_depth,
        config.respect_gitignore
    );
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/onomedit.png"))
        .expect("the embedded Onomedit window icon must be a valid PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([900.0, 640.0])
            .with_icon(icon),
        ..eframe::NativeOptions::default()
    };
    let title = language.text(WINDOW_TITLE);
    onomedit_core::debug_event!(
        "gui.lifecycle",
        "viewport_launch title={:?} size=900x640",
        title
    );
    let result = eframe::run_native(
        title,
        options,
        Box::new(move |creation| Ok(Box::new(OnomeditApp::new(creation, config)))),
    );
    match &result {
        Ok(()) => onomedit_core::debug_event!("gui.lifecycle", "run_done status=ok"),
        Err(error) => {
            onomedit_core::debug_warn!("gui.lifecycle", "run_done status=error error={}", error)
        }
    }
    result
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Operation {
    Rename,
    Restore,
}

enum WorkerEvent {
    Status(String),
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
struct RefreshRequest {
    generation: u64,
    raw_paths: Vec<PathBuf>,
    baseline_raw_paths: Option<Vec<PathBuf>>,
    expand_subdirs: bool,
    depth: i32,
    respect_gitignore: bool,
    exclude: config::ExcludeOptions,
    sort_by: String,
    sort_reverse: bool,
}

#[derive(Debug, Clone)]
struct ConfirmRow {
    id: usize,
    pair: RenamePair,
    old_display: String,
    new_display: String,
    template_display: Option<String>,
    requested_display: Option<String>,
    template_status: Option<String>,
    diff: String,
    distance: usize,
    checked: bool,
}

#[derive(Debug, Clone)]
struct ConfirmationState {
    rows: Vec<ConfirmRow>,
    config: Config,
    dry_run: bool,
    identities: IdentitySnapshot,
    template_plan: Option<Box<TemplatePlan>>,
}

impl ConfirmationState {
    fn new(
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
                let old_display = display_path(&pair.old, base);
                let new_display = display_path(&pair.requested_new, base);
                let template_row = template_plan.as_ref().and_then(|plan| plan.rows.get(id));
                let template_display = template_row.map(|row| row.edited.clone());
                let requested_display = template_row
                    .filter(|row| row.requested_target != row.actual_target)
                    .map(|row| display_path(&row.requested_target, base));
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
        }
    }

    fn selected_pairs(&self) -> Vec<RenamePair> {
        self.rows
            .iter()
            .filter(|row| row.checked)
            .map(|row| row.pair.clone())
            .collect()
    }

    fn selected_identities(&self) -> IdentitySnapshot {
        self.identities.for_pairs(&self.selected_pairs())
    }

    fn selected_indexes(&self) -> Vec<usize> {
        self.rows
            .iter()
            .filter(|row| row.checked)
            .map(|row| row.id)
            .collect()
    }
}

#[derive(Debug, Clone)]
struct SettingsDraft {
    config: Config,
    editor_timeout: String,
    subdirs_depth: String,
}

impl SettingsDraft {
    fn new(config: &Config) -> Self {
        Self {
            config: config.clone(),
            editor_timeout: config.editor_timeout.to_string(),
            subdirs_depth: config.subdirs_depth.to_string(),
        }
    }

    fn reset_defaults(loaded_bytes: Option<Vec<u8>>) -> Self {
        let mut defaults = Config {
            loaded_bytes,
            ..Config::default()
        };
        config::ensure_default_editor(&mut defaults);
        Self::new(&defaults)
    }

    fn finish(mut self) -> Result<Config, String> {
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
        config::validate_user_update(
            &mut self.config,
            &[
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
                "enable_envvars",
                "enable_auto_rules",
                "sort_reverse",
                "expand_subdirs",
                "skip_confirmation",
                "exit_after",
                "exclude",
                "preview",
                "safety",
            ],
        )
        .map_err(|error| error.to_string())?;
        Ok(self.config)
    }
}

#[derive(Debug, Clone)]
enum View {
    Main,
    Confirm(ConfirmationState),
    Settings(SettingsDraft),
    RestoreConfirm(RestoreSnapshot),
    ClearHistoryConfirm,
}

#[derive(Debug, Clone)]
enum AddBaseline {
    Shown(Vec<PathBuf>),
    RawPaths(Vec<PathBuf>),
}

#[derive(Debug, Clone)]
struct PendingAddStatus {
    generation: u64,
    baseline: AddBaseline,
}

struct OnomeditApp {
    config: Config,
    raw_paths: Vec<PathBuf>,
    shown_paths: Vec<PathBuf>,
    path_type: PathType,
    expand_subdirs: bool,
    depth: i32,
    status: String,
    busy: bool,
    refresh_generation: u64,
    refresh_pending: bool,
    pending_add_status: Option<PendingAddStatus>,
    view: View,
    sender: Sender<WorkerEvent>,
    receiver: Receiver<WorkerEvent>,
    worker_handles: Vec<JoinHandle<()>>,
    close_at: Option<Instant>,
    alert: Option<String>,
}

impl OnomeditApp {
    fn new(creation: &eframe::CreationContext<'_>, config: Config) -> Self {
        install_system_font(&creation.egui_ctx);
        let language = Language::from_code(&config.language);
        onomedit_core::debug_event!(
            "gui.lifecycle",
            "app_new language={} path_type={} expand_subdirs={} depth={}",
            config.language,
            config.path_type,
            config.expand_subdirs,
            config.subdirs_depth
        );
        let debug_init_warning = onomedit_core::debug_log::init_warning();
        let status = initial_status(language, debug_init_warning.as_deref());
        let (sender, receiver) = mpsc::channel();
        Self {
            path_type: config.path_type,
            expand_subdirs: config.expand_subdirs,
            depth: config.subdirs_depth,
            config,
            raw_paths: Vec::new(),
            shown_paths: Vec::new(),
            status,
            busy: false,
            refresh_generation: 0,
            refresh_pending: false,
            pending_add_status: None,
            view: View::Main,
            sender,
            receiver,
            worker_handles: Vec::new(),
            close_at: None,
            alert: None,
        }
    }

    fn language(&self) -> Language {
        Language::from_code(&self.config.language)
    }

    fn reap_finished_workers(&mut self) {
        let mut remaining = Vec::with_capacity(self.worker_handles.len());
        for handle in self.worker_handles.drain(..) {
            if handle.is_finished() {
                let _ = handle.join();
            } else {
                remaining.push(handle);
            }
        }
        self.worker_handles = remaining;
    }

    fn join_all_workers(&mut self) {
        for handle in self.worker_handles.drain(..) {
            let _ = handle.join();
        }
    }

    fn spawn_busy_worker(
        &mut self,
        context: &egui::Context,
        task: impl FnOnce(Sender<WorkerEvent>, egui::Context) -> Result<WorkerEvent, String>
        + Send
        + 'static,
    ) {
        self.reap_finished_workers();
        let language = self.language();
        let sender = self.sender.clone();
        let repaint = context.clone();
        let handle = std::thread::Builder::new()
            .name("gui-worker".into())
            .spawn(move || {
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    task(sender.clone(), repaint.clone())
                }));
                let event = match outcome {
                    Ok(Ok(terminal)) => terminal,
                    Ok(Err(error)) => {
                        onomedit_core::debug_warn!("gui.worker", "failed error={}", error);
                        WorkerEvent::Failed(translate_core_message(&error, language))
                    }
                    Err(payload) => {
                        let message = format_worker_panic(language, payload);
                        onomedit_core::debug_warn!("gui.worker", "panic error={}", message);
                        WorkerEvent::Failed(message)
                    }
                };
                send_event(&sender, &repaint, event);
            })
            .expect("failed to spawn gui-worker thread");
        self.worker_handles.push(handle);
    }

    fn push_raw_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        for path in paths {
            if path.exists() && !self.raw_paths.contains(&path) {
                self.raw_paths.push(path);
            }
        }
    }

    fn format_added_status(&self, added: usize, total: usize) -> String {
        match self.language() {
            Language::ZhCn => format!("已添加 {added} 项，共 {total} 项"),
            Language::EnUs => format!("Added {added} items; {total} total"),
        }
    }

    #[cfg(test)]
    fn add_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        let baseline = self.capture_add_baseline();
        self.push_raw_paths(paths);
        self.refresh_paths();
        let before_shown = match baseline {
            AddBaseline::Shown(shown) => shown,
            AddBaseline::RawPaths(raw_paths) => {
                let mut baseline_request = self.build_refresh_request();
                baseline_request.raw_paths = raw_paths;
                baseline_request.baseline_raw_paths = None;
                compute_shown_paths(&baseline_request)
            }
        };
        let added = count_added_paths(&before_shown, &self.shown_paths);
        self.status = self.format_added_status(added, self.shown_paths.len());
    }

    fn capture_add_baseline(&mut self) -> AddBaseline {
        if let Some(pending) = self.pending_add_status.take() {
            pending.baseline
        } else if self.refresh_pending {
            AddBaseline::RawPaths(self.raw_paths.clone())
        } else {
            AddBaseline::Shown(self.shown_paths.clone())
        }
    }

    fn add_paths_async(
        &mut self,
        context: &egui::Context,
        paths: impl IntoIterator<Item = PathBuf>,
    ) {
        let baseline = self.capture_add_baseline();
        self.push_raw_paths(paths);
        let baseline_raw_paths = match &baseline {
            AddBaseline::Shown(_) => None,
            AddBaseline::RawPaths(raw_paths) => Some(raw_paths.clone()),
        };
        self.start_refresh_paths_with_baseline(context, baseline_raw_paths);
        if self.refresh_pending {
            self.pending_add_status = Some(PendingAddStatus {
                generation: self.refresh_generation,
                baseline,
            });
        } else {
            let before_shown = match baseline {
                AddBaseline::Shown(shown) => shown,
                AddBaseline::RawPaths(_) => Vec::new(),
            };
            let added = count_added_paths(&before_shown, &self.shown_paths);
            self.status = self.format_added_status(added, self.shown_paths.len());
        }
    }

    fn add_clipboard_paths(&mut self, context: &egui::Context, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            onomedit_core::debug_event!("gui.action", "add_clipboard status=empty");
            self.pending_add_status = None;
            self.status = self.language().text("剪贴板为空或不可读").to_owned();
        } else {
            onomedit_core::debug_event!("gui.action", "add_clipboard count={}", paths.len());
            self.add_paths_async(context, paths);
        }
    }

    fn handle_dropped_files(&mut self, context: &egui::Context) {
        let dropped: Vec<PathBuf> = context.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect()
        });
        if !dropped.is_empty() && !self.busy && matches!(self.view, View::Main) {
            onomedit_core::debug_event!("gui.action", "drop_files count={}", dropped.len());
            self.add_paths_async(context, dropped);
        }
    }

    fn build_refresh_request(&self) -> RefreshRequest {
        RefreshRequest {
            generation: self.refresh_generation,
            raw_paths: self.raw_paths.clone(),
            baseline_raw_paths: None,
            expand_subdirs: self.expand_subdirs,
            depth: self.depth,
            respect_gitignore: self.config.respect_gitignore,
            exclude: self.config.exclude.clone(),
            sort_by: self.config.sort_by.clone(),
            sort_reverse: self.config.sort_reverse,
        }
    }

    fn refresh_paths(&mut self) {
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_pending = false;
        self.pending_add_status = None;
        let request = self.build_refresh_request();
        self.shown_paths = compute_shown_paths(&request);
    }

    fn start_refresh_paths(&mut self, context: &egui::Context) {
        self.start_refresh_paths_with_baseline(context, None);
    }

    fn start_refresh_paths_with_baseline(
        &mut self,
        context: &egui::Context,
        baseline_raw_paths: Option<Vec<PathBuf>>,
    ) {
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.pending_add_status = None;
        if self.raw_paths.is_empty() {
            self.shown_paths.clear();
            self.refresh_pending = false;
            return;
        }
        self.refresh_pending = true;
        self.reap_finished_workers();
        let mut request = self.build_refresh_request();
        request.baseline_raw_paths = baseline_raw_paths;
        onomedit_core::debug_event!(
            "gui.refresh",
            "start generation={} raw_paths={} expand_subdirs={} depth={} has_baseline={}",
            request.generation,
            request.raw_paths.len(),
            request.expand_subdirs,
            request.depth,
            request.baseline_raw_paths.is_some()
        );
        let language = self.language();
        let sender = self.sender.clone();
        let repaint = context.clone();
        let handle = std::thread::Builder::new()
            .name("gui-refresh".into())
            .spawn(move || {
                let generation = request.generation;
                let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    let paths = compute_shown_paths(&request);
                    let baseline_shown = request.baseline_raw_paths.as_ref().map(|raw_paths| {
                        let mut baseline_request = request.clone();
                        baseline_request.raw_paths = raw_paths.clone();
                        baseline_request.baseline_raw_paths = None;
                        compute_shown_paths(&baseline_request)
                    });
                    (paths, baseline_shown)
                }));
                let event = match outcome {
                    Ok((paths, baseline_shown)) => {
                        onomedit_core::debug_event!(
                            "gui.refresh",
                            "worker_done generation={} shown={}",
                            generation,
                            paths.len()
                        );
                        WorkerEvent::PathsRefreshed {
                            generation,
                            paths,
                            baseline_shown,
                        }
                    }
                    Err(payload) => {
                        let error = format_worker_panic(language, payload);
                        onomedit_core::debug_warn!(
                            "gui.refresh",
                            "worker_panic generation={} error={}",
                            generation,
                            error
                        );
                        WorkerEvent::RefreshFailed { generation, error }
                    }
                };
                send_event(&sender, &repaint, event);
            })
            .expect("failed to spawn gui-refresh thread");
        self.worker_handles.push(handle);
    }

    fn start_plan(&mut self, context: &egui::Context, no_editor: bool, dry_run: bool) {
        if self.busy {
            return;
        }
        self.pending_add_status = None;
        let pending_refresh = self.refresh_pending;
        if pending_refresh {
            if self.raw_paths.is_empty() {
                self.status = self.language().text("请先添加文件").to_owned();
                return;
            }
        } else if self.shown_paths.is_empty() {
            self.status = self.language().text("请先添加文件").to_owned();
            return;
        }
        if !pending_refresh
            && self
                .shown_paths
                .iter()
                .chain(&self.raw_paths)
                .any(|path| path.to_str().is_none())
        {
            self.status = match self.language() {
                Language::ZhCn => "路径包含不能无损表示的非 UTF-8 名称，未执行任何移动".into(),
                Language::EnUs => {
                    "A path cannot be represented as UTF-8; no files were moved".into()
                }
            };
            return;
        }
        let mut settings = self.config.clone();
        settings.path_type = self.path_type;
        settings.expand_subdirs = false;
        settings.subdirs_depth = self.depth;
        settings.legacy_values.remove("path_type");
        settings.legacy_values.remove("subdirs_depth");
        let language = self.language();
        if let Err(error) = config::validate(&settings) {
            self.status = translate_core_message(&error.to_string(), language);
            return;
        }
        if no_editor && !settings.apply_rules {
            let message = language
                .text(
                    "当前已关闭“应用规则（模板与自动规则）”，无法直接应用规则；请在设置中开启后再试",
                )
                .to_owned();
            self.status = message.clone();
            self.alert = Some(message);
            return;
        }
        if no_editor {
            settings.open_editor = false;
        } else if !dry_run {
            settings.open_editor = true;
        }

        let raw_paths = self.raw_paths.clone();
        let refresh_request = if pending_refresh {
            self.refresh_generation = self.refresh_generation.wrapping_add(1);
            Some(self.build_refresh_request())
        } else {
            None
        };
        let initial_shown_paths = self.shown_paths.clone();

        self.busy = true;
        onomedit_core::debug_event!(
            "gui.plan",
            "start no_editor={} dry_run={} open_editor={} path_type={} pending_refresh={} raw_paths={} shown_paths={}",
            no_editor,
            dry_run,
            settings.open_editor,
            settings.path_type,
            pending_refresh,
            raw_paths.len(),
            initial_shown_paths.len()
        );
        self.status = if settings.open_editor {
            language.text("后台线程：准备文件并等待编辑器…").to_owned()
        } else {
            language.text("后台线程：正在生成重命名计划…").to_owned()
        };
        self.spawn_busy_worker(context, move |sender, repaint| {
            let shown_paths = if let Some(request) = refresh_request {
                let refreshed = compute_shown_paths(&request);
                send_event(
                    &sender,
                    &repaint,
                    WorkerEvent::PathsRefreshed {
                        generation: request.generation,
                        paths: refreshed.clone(),
                        baseline_shown: None,
                    },
                );
                refreshed
            } else {
                initial_shown_paths
            };
            if shown_paths.is_empty() {
                return Err(language.text("请先添加文件").to_owned());
            }
            if shown_paths
                .iter()
                .chain(&raw_paths)
                .any(|path| path.to_str().is_none())
            {
                return Err(match language {
                    Language::ZhCn => "路径包含不能无损表示的非 UTF-8 名称，未执行任何移动".into(),
                    Language::EnUs => {
                        "A path cannot be represented as UTF-8; no files were moved".into()
                    }
                });
            }
            let paths: Vec<String> = shown_paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            let base = collection::display_base(
                &raw_paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            );
            let clipboard_text = clipboard::get_text();
            let pipeline =
                RenamePipeline::new(settings.clone()).with_clipboard_text(clipboard_text);
            let session = pipeline
                .prepare(&paths)
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            if settings.open_editor {
                if settings.editor.trim().is_empty() {
                    return Err(language
                        .text("未配置编辑器，请先在设置中填写编辑器命令")
                        .to_owned());
                }
                send_event(
                    &sender,
                    &repaint,
                    WorkerEvent::Status(match language {
                        Language::ZhCn => format!(
                            "已写入临时文件: {}，等待编辑器保存并退出…",
                            session.edit_path().display()
                        ),
                        Language::EnUs => format!(
                            "Edit file created: {}; waiting for the editor to save and close…",
                            session.edit_path().display()
                        ),
                    }),
                );
                let signature = session
                    .signature()
                    .map_err(|error| translate_core_message(&error.to_string(), language))?;
                onomedit_core::debug_event!(
                    "gui.plan",
                    "editor_wait command={:?} edit_path={} multi_tab={} timeout_s={}",
                    settings.editor,
                    session.edit_path().display(),
                    settings.multi_tab,
                    settings.editor_timeout
                );
                editor::launch_and_wait(
                    &settings.editor,
                    session.edit_path(),
                    signature,
                    settings.multi_tab,
                    config::editor_timeout(settings.editor_timeout)
                        .map_err(|error| translate_core_message(&error.to_string(), language))?,
                    |message| {
                        send_event(
                            &sender,
                            &repaint,
                            WorkerEvent::Status(translate_core_message(message, language)),
                        );
                    },
                )
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
                onomedit_core::debug_event!("gui.plan", "editor_done status=ok");
            }
            let outcome = pipeline
                .finish_plan_outcome(&session)
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            let (pairs, template_plan) = match outcome {
                onomedit_core::pipeline::PlanOutcome::Ordinary(pairs) => (pairs, None),
                onomedit_core::pipeline::PlanOutcome::Template(plan) => {
                    (plan.pairs.clone(), Some(plan))
                }
            };
            let conflicts = find_duplicate_targets(&pairs);
            if !conflicts.is_empty() {
                onomedit_core::debug_warn!(
                    "gui.plan",
                    "duplicate_targets groups={}",
                    conflicts.len()
                );
                return Err(translate_core_message(
                    &DuplicateTargetError { conflicts }.to_string(),
                    language,
                ));
            }
            if should_execute_without_confirmation(
                settings.skip_confirmation,
                dry_run,
                template_plan.is_some(),
            ) {
                onomedit_core::debug_event!(
                    "gui.plan",
                    "outcome=direct_execute pairs={} skip_confirmation={}",
                    pairs.len(),
                    settings.skip_confirmation
                );
                let logger = RenameLogger::new(config::log_dir());
                let result = Renamer::run_checked_with_snapshot(
                    &pairs,
                    Some(logger),
                    session.identity_snapshot(),
                )
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
                Ok(WorkerEvent::Completed {
                    result,
                    operation: Operation::Rename,
                })
            } else {
                onomedit_core::debug_event!(
                    "gui.plan",
                    "outcome=confirm_view pairs={} dry_run={} template={}",
                    pairs.len(),
                    dry_run,
                    template_plan.is_some()
                );
                Ok(WorkerEvent::Planned {
                    pairs,
                    identities: session.identity_snapshot(),
                    base,
                    config: Box::new(settings),
                    dry_run,
                    template_plan,
                })
            }
        });
    }

    fn execute_confirmation(&mut self, context: &egui::Context) {
        if self.busy {
            return;
        }
        let View::Confirm(confirmation) = &self.view else {
            return;
        };
        if confirmation.dry_run {
            self.status = self.language().text("预览模式不会执行重命名").to_owned();
            return;
        }
        let pairs = confirmation.selected_pairs();
        let identities = confirmation.selected_identities();
        let template_plan = confirmation.template_plan.clone();
        let selected_indexes = confirmation.selected_indexes();
        let total_rows = confirmation.rows.len();
        if pairs.is_empty() {
            onomedit_core::debug_event!("gui.confirm", "execute_blocked reason=none_selected");
            self.status = self.language().text("未勾选任何项目").to_owned();
            return;
        }
        onomedit_core::debug_event!(
            "gui.confirm",
            "execute selected={} total={} template={}",
            pairs.len(),
            total_rows,
            template_plan.is_some()
        );
        self.busy = true;
        let language = self.language();
        self.status = language.text("后台线程：正在执行重命名…").to_owned();
        self.spawn_busy_worker(context, move |_sender, _repaint| {
            let logger = RenameLogger::new(config::log_dir());
            let result = if let Some(plan) = template_plan {
                RenamePipeline::new(Config::default())
                    .execute_template_plan(&plan, &selected_indexes, Some(logger))
                    .map_err(|error| translate_core_message(&error.to_string(), language))?
            } else {
                Renamer::run_checked_with_snapshot(&pairs, Some(logger), identities)
                    .map_err(|error| translate_core_message(&error.to_string(), language))?
            };
            Ok(WorkerEvent::Completed {
                result,
                operation: Operation::Rename,
            })
        });
    }

    fn restore_last(&mut self) {
        let logger = RenameLogger::new(config::log_dir());
        self.restore_last_from(&logger);
    }

    fn restore_last_from(&mut self, logger: &RenameLogger) {
        self.pending_add_status = None;
        match logger.snapshot(false) {
            Ok(snapshot) if snapshot.entries().is_empty() => {
                onomedit_core::debug_event!("gui.restore", "request status=empty");
                self.status = self.language().text("没有可恢复的记录").to_owned();
            }
            Ok(snapshot) => {
                onomedit_core::debug_event!(
                    "gui.restore",
                    "request status=confirm_view entries={}",
                    snapshot.entries().len()
                );
                self.view = View::RestoreConfirm(snapshot);
            }
            Err(error) => {
                onomedit_core::debug_warn!("gui.restore", "request status=error error={}", error);
                let message = translate_core_message(&error.to_string(), self.language());
                self.show_failure(message);
            }
        }
    }

    fn request_clear_history(&mut self) {
        if !self.busy {
            onomedit_core::debug_event!("gui.history", "clear_request");
            self.pending_add_status = None;
            self.view = View::ClearHistoryConfirm;
        }
    }

    fn cancel_clear_history(&mut self) {
        onomedit_core::debug_event!("gui.history", "clear_cancel");
        self.pending_add_status = None;
        self.view = View::Main;
        self.status = self.language().text("已取消清空历史").to_owned();
    }

    fn confirm_clear_history(&mut self, logger: &RenameLogger) {
        self.pending_add_status = None;
        match logger.clear_history() {
            Ok(()) => {
                onomedit_core::debug_event!("gui.history", "clear_confirm status=ok");
                self.view = View::Main;
                self.status = self.language().text("历史记录已清空").to_owned();
            }
            Err(error) => {
                onomedit_core::debug_warn!(
                    "gui.history",
                    "clear_confirm status=error error={}",
                    error
                );
                let message = translate_core_message(&error.to_string(), self.language());
                self.show_failure(message);
            }
        }
    }

    fn execute_restore(&mut self, context: &egui::Context, snapshot: RestoreSnapshot) {
        if self.busy {
            return;
        }
        onomedit_core::debug_event!(
            "gui.restore",
            "execute entries={}",
            snapshot.entries().len()
        );
        self.busy = true;
        let language = self.language();
        self.status = language.text("后台线程：正在恢复上次重命名…").to_owned();
        self.spawn_busy_worker(context, move |_sender, _repaint| {
            let logger = RenameLogger::new(config::log_dir());
            let result = restore_snapshot(&logger, &snapshot, None)
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            Ok(WorkerEvent::Completed {
                result,
                operation: Operation::Restore,
            })
        });
    }

    #[cfg(test)]
    fn receive_events(&mut self) {
        self.receive_events_with_context(None);
    }

    fn receive_events_with_context(&mut self, context: Option<&egui::Context>) {
        self.reap_finished_workers();
        let language = self.language();
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                WorkerEvent::Status(status) => {
                    self.status = translate_core_message(&status, language);
                }
                WorkerEvent::PathsRefreshed {
                    generation,
                    paths,
                    baseline_shown,
                } => {
                    if generation == self.refresh_generation {
                        self.shown_paths = paths;
                        self.refresh_pending = false;
                        onomedit_core::debug_event!(
                            "gui.refresh",
                            "applied generation={} shown={}",
                            generation,
                            self.shown_paths.len()
                        );
                        if let Some(pending) = self.pending_add_status.take()
                            && pending.generation == generation
                        {
                            let before_shown = match (pending.baseline, baseline_shown) {
                                (_, Some(computed)) => computed,
                                (AddBaseline::Shown(shown), None) => shown,
                                (AddBaseline::RawPaths(_), None) => Vec::new(),
                            };
                            let added = count_added_paths(&before_shown, &self.shown_paths);
                            self.status = self.format_added_status(added, self.shown_paths.len());
                        }
                    } else {
                        onomedit_core::debug_event!(
                            "gui.refresh",
                            "superseded generation={} current={}",
                            generation,
                            self.refresh_generation
                        );
                    }
                }
                WorkerEvent::RefreshFailed { generation, error } => {
                    if generation == self.refresh_generation {
                        onomedit_core::debug_warn!(
                            "gui.refresh",
                            "failed generation={} error={}",
                            generation,
                            error
                        );
                        self.refresh_pending = false;
                        self.pending_add_status = None;
                        self.show_failure(error);
                    } else {
                        onomedit_core::debug_event!(
                            "gui.refresh",
                            "failed_superseded generation={} current={}",
                            generation,
                            self.refresh_generation
                        );
                    }
                }
                WorkerEvent::Planned {
                    pairs,
                    identities,
                    base,
                    config,
                    dry_run,
                    template_plan,
                } => {
                    self.busy = false;
                    self.status = match (language, dry_run) {
                        (Language::ZhCn, true) => format!("预览共 {} 项（未执行）", pairs.len()),
                        (Language::ZhCn, false) => {
                            format!("重命名计划共 {} 项，请确认", pairs.len())
                        }
                        (Language::EnUs, true) => {
                            format!("Preview: {} items (not applied)", pairs.len())
                        }
                        (Language::EnUs, false) => {
                            format!("Rename plan: {} items; review before applying", pairs.len())
                        }
                    };
                    self.view = View::Confirm(ConfirmationState::new(
                        pairs,
                        &base,
                        *config,
                        dry_run,
                        identities,
                        template_plan,
                    ));
                }
                WorkerEvent::Completed { result, operation } => {
                    self.busy = false;
                    self.close_at = None;
                    onomedit_core::debug_event!(
                        "gui.worker",
                        "completed operation={:?} success={} failed={} skipped={} log_errors={} state_errors={} warnings={}",
                        operation,
                        result.success.len(),
                        result.failed.len(),
                        result.skipped.len(),
                        result.log_errors.len(),
                        result.state_errors.len(),
                        result.identity_warnings.len()
                    );
                    self.status = format_result(language, operation, &result);
                    if !result.log_errors.is_empty()
                        || !result.state_errors.is_empty()
                        || !result.failed.is_empty()
                        || !result.identity_warnings.is_empty()
                    {
                        let mut details = vec![self.status.clone()];
                        if !result.log_errors.is_empty() || !result.state_errors.is_empty() {
                            details.extend(result.success.iter().map(|(old, new)| {
                                format!("{} -> {}", old.display(), new.display())
                            }));
                        }
                        details.extend(result.failed.iter().map(|(old, new, reason)| {
                            let reason = translate_core_message(reason, language);
                            format!("{} -> {}: {reason}", old.display(), new.display())
                        }));
                        self.alert = Some(details.join("\n"));
                    }
                    self.view = View::Main;
                    for path in &mut self.raw_paths {
                        if let Some((_, actual_new)) =
                            result.success.iter().find(|(old, _)| old == path)
                        {
                            *path = actual_new.clone();
                        }
                    }
                    if let Some(context) = context {
                        self.start_refresh_paths(context);
                    } else {
                        self.refresh_paths();
                    }
                    if operation == Operation::Rename
                        && self.config.exit_after
                        && result.failed.is_empty()
                        && result.log_errors.is_empty()
                        && result.state_errors.is_empty()
                        && result.identity_warnings.is_empty()
                    {
                        onomedit_core::debug_event!(
                            "gui.lifecycle",
                            "exit_after_scheduled delay_ms=600"
                        );
                        self.close_at = Some(Instant::now() + Duration::from_millis(600));
                    }
                }
                WorkerEvent::Failed(error) => {
                    self.show_failure(error);
                }
            }
        }
    }

    fn show_failure(&mut self, error: String) {
        self.busy = false;
        self.close_at = None;
        self.pending_add_status = None;
        let localized = translate_core_message(&error, self.language());
        self.alert = Some(localized.clone());
        self.status = match self.language() {
            Language::ZhCn => format!("操作已中止: {localized}"),
            Language::EnUs => format!("Operation aborted: {localized}"),
        };
    }

    fn handle_close_request(&mut self, context: &egui::Context) {
        if self.busy && context.input(|input| input.viewport().close_requested()) {
            onomedit_core::debug_event!("gui.lifecycle", "close_blocked busy=true");
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.status = self
                .language()
                .text("后台操作进行中，请等待完成后再关闭窗口")
                .to_owned();
        }
    }

    fn show_main(&mut self, context: &egui::Context, ui: &mut egui::Ui) {
        let language = self.language();
        ui.heading(language.text(WINDOW_TITLE));
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(language.text("添加文件…")).clicked()
                && let Some(paths) = rfd::FileDialog::new().pick_files()
            {
                onomedit_core::debug_event!("gui.action", "add_files picked={}", paths.len());
                self.add_paths_async(context, paths);
            }
            if ui.button(language.text("添加文件夹…")).clicked()
                && let Some(path) = rfd::FileDialog::new().pick_folder()
            {
                onomedit_core::debug_event!("gui.action", "add_folder path={}", path.display());
                self.add_paths_async(context, [path]);
            }
            if ui.button(language.text("从剪贴板")).clicked() {
                let paths: Vec<PathBuf> =
                    clipboard::get_paths().into_iter().map(Into::into).collect();
                self.add_clipboard_paths(context, paths);
            }
            if ui.button(language.text("清空")).clicked() {
                onomedit_core::debug_event!(
                    "gui.action",
                    "clear_paths raw={} shown={}",
                    self.raw_paths.len(),
                    self.shown_paths.len()
                );
                self.raw_paths.clear();
                self.shown_paths.clear();
                self.refresh_generation = self.refresh_generation.wrapping_add(1);
                self.refresh_pending = false;
                self.pending_add_status = None;
                self.status = language.text("已清空").to_owned();
            }
            ui.separator();
            if ui.button(language.text("恢复上次")).clicked() {
                self.restore_last();
            }
            if ui.button(language.text("清空历史")).clicked() {
                self.request_clear_history();
            }
            if ui.button(language.text("设置…")).clicked() {
                self.open_settings(&config::config_path());
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(language.text("路径类型:"));
            let previous_path_type = self.path_type;
            egui::ComboBox::from_id_salt("main_path_type")
                .selected_text(self.path_type.to_string())
                .show_ui(ui, |ui| {
                    for value in PathType::ALL {
                        let path_type = PathType::from_str(value).expect("static path type");
                        ui.selectable_value(&mut self.path_type, path_type, value);
                    }
                });
            if self.path_type != previous_path_type {
                onomedit_core::debug_event!(
                    "gui.action",
                    "path_type_changed from={} to={}",
                    previous_path_type,
                    self.path_type
                );
            }
            if ui
                .checkbox(&mut self.expand_subdirs, language.text("展开子文件夹"))
                .changed()
            {
                onomedit_core::debug_event!(
                    "gui.action",
                    "expand_subdirs_changed value={}",
                    self.expand_subdirs
                );
                self.start_refresh_paths(context);
            }
            ui.label(language.text("层级:"));
            if ui
                .add(egui::DragValue::new(&mut self.depth).range(0..=99))
                .changed()
            {
                onomedit_core::debug_event!("gui.action", "depth_changed value={}", self.depth);
                self.start_refresh_paths(context);
            }
        });

        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(language.text("开始（打开编辑器）")).clicked() {
                self.start_plan(context, false, false);
            }
            if ui
                .button(language.text("直接应用规则（跳过编辑器）"))
                .clicked()
            {
                self.start_plan(context, true, false);
            }
            if ui.button(language.text("预览（进入重命名确认）")).clicked() {
                self.start_plan(context, false, true);
            }
        });

        ui.add_space(6.0);
        let list_height = ui.available_height().max(120.0);
        ui.group(|ui| {
            ui.set_min_height(list_height);
            ui.label(language.text("文件（将按此顺序写入临时文件）"));
            ui.separator();
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .max_height((list_height - 38.0).max(80.0))
                .show(ui, |ui| {
                    if self.shown_paths.is_empty() {
                        ui.weak(language.text("拖入文件/文件夹，或使用上方按钮添加"));
                    }
                    for (index, path) in self.shown_paths.iter().enumerate() {
                        ui.label(format!("{}. {}", index + 1, path.display()));
                    }
                });
        });
    }

    fn show_confirmation(&mut self, context: &egui::Context, ui: &mut egui::Ui) {
        let language = self.language();
        let View::Confirm(confirmation) = &mut self.view else {
            return;
        };
        ui.horizontal(|ui| {
            ui.heading(if confirmation.dry_run {
                language.text("重命名预览")
            } else {
                language.text("重命名确认")
            });
            if confirmation.dry_run {
                ui.label(
                    RichText::new(language.text("只读，不会修改文件")).color(Color32::DARK_GREEN),
                );
            }
        });
        ui.separator();
        let mut cancel = false;
        let mut execute = false;
        ui.horizontal(|ui| {
            if !confirmation.dry_run {
                if ui.button(language.text("全选")).clicked() {
                    confirmation
                        .rows
                        .iter_mut()
                        .for_each(|row| row.checked = true);
                }
                if ui.button(language.text("全不选")).clicked() {
                    confirmation
                        .rows
                        .iter_mut()
                        .for_each(|row| row.checked = false);
                }
            }
            let total = confirmation.rows.len();
            let selected = confirmation.rows.iter().filter(|row| row.checked).count();
            ui.label(match language {
                Language::ZhCn => format!("共 {total} 项，已选 {selected} 项"),
                Language::EnUs => format!("{total} items; {selected} selected"),
            });
            if ui
                .button(if confirmation.dry_run {
                    language.text("关闭预览")
                } else {
                    language.text("取消")
                })
                .clicked()
            {
                cancel = true;
            }
            if !confirmation.dry_run && ui.button(language.text("执行重命名")).clicked() {
                execute = true;
            }
        });

        ui.add_space(6.0);
        egui::ScrollArea::both()
            .auto_shrink([false, false])
            .max_height(ui.available_height().max(100.0))
            .show(ui, |ui| {
                egui::Grid::new("confirmation_grid")
                    .striped(true)
                    .min_col_width(80.0)
                    .show(ui, |ui| {
                        ui.strong(language.text("执行"));
                        ui.strong(language.text("原文件名"));
                        if confirmation.template_plan.is_some() {
                            ui.strong(language.text("编辑模板"));
                            ui.strong(language.text("请求目标"));
                            ui.strong(language.text("实际目标"));
                            ui.strong(language.text("状态"));
                        } else {
                            ui.strong(language.text("新文件名"));
                        }
                        if confirmation.config.preview.diff {
                            ui.strong(language.text("差异"));
                        }
                        if confirmation.config.preview.distance {
                            ui.strong(language.text("距离"));
                        }
                        ui.end_row();
                        for row in &mut confirmation.rows {
                            ui.push_id(("checked", row.id), |ui| {
                                ui.add_enabled(
                                    !confirmation.dry_run,
                                    egui::Checkbox::without_text(&mut row.checked),
                                );
                            });
                            ui.label(&row.old_display)
                                .on_hover_text(row.pair.old.display().to_string());
                            if confirmation.template_plan.is_some() {
                                ui.label(row.template_display.as_deref().unwrap_or_default());
                                ui.label(row.requested_display.as_deref().unwrap_or_default());
                                ui.label(&row.new_display)
                                    .on_hover_text(row.pair.requested_new.display().to_string());
                                ui.label(row.template_status.as_deref().unwrap_or_default());
                            } else {
                                ui.label(&row.new_display)
                                    .on_hover_text(row.pair.requested_new.display().to_string());
                            }
                            if confirmation.config.preview.diff {
                                ui.label(&row.diff);
                            }
                            if confirmation.config.preview.distance {
                                ui.label(row.distance.to_string());
                            }
                            // 必须在 Grid 的父 UI 上结束行；放进 push_id 子 UI 会让所有项目连成一行。
                            ui.end_row();
                        }
                    });
            });
        if cancel {
            let dry_run = confirmation.dry_run;
            onomedit_core::debug_event!("gui.confirm", "cancel dry_run={}", dry_run);
            self.view = View::Main;
            self.status = if dry_run {
                language.text("预览已关闭（未执行）").to_owned()
            } else {
                language.text("重命名确认已取消").to_owned()
            };
        } else if execute {
            self.execute_confirmation(context);
        }
    }

    fn show_settings(&mut self, context: &egui::Context, ui: &mut egui::Ui) {
        let language = self.language();
        let View::Settings(draft) = &mut self.view else {
            return;
        };
        ui.heading(language.text("Onomedit 设置"));
        ui.separator();
        let mut save_requested = false;
        let mut cancel_requested = false;
        let mut reset_requested = false;
        ui.horizontal(|ui| {
            if ui.button(language.text("保存")).clicked() {
                save_requested = true;
            }
            if ui.button(language.text("重置默认")).clicked() {
                reset_requested = true;
            }
            if ui.button(language.text("取消")).clicked() {
                cancel_requested = true;
            }
        });
        ui.add_space(6.0);
        egui::ScrollArea::vertical()
            .max_height(ui.available_height().max(120.0))
            .show(ui, |ui| {
                egui::Grid::new("settings_grid")
                    .num_columns(2)
                    .spacing([18.0, 5.0])
                    .show(ui, |ui| {
                        ui.label(language.text("语言"));
                        let selected_language = Language::from_code(&draft.config.language);
                        egui::ComboBox::from_id_salt("settings_language")
                            .selected_text(format!(
                                "{} ({})",
                                selected_language.name(),
                                selected_language.code()
                            ))
                            .show_ui(ui, |ui| {
                                for value in ALL_LANGUAGES {
                                    ui.selectable_value(
                                        &mut draft.config.language,
                                        value.code().to_owned(),
                                        format!("{} ({})", value.name(), value.code()),
                                    );
                                }
                            });
                        ui.end_row();

                        setting_text(ui, language.text("主编辑器命令"), &mut draft.config.editor);
                        setting_text(
                            ui,
                            language.text("备用编辑器命令"),
                            &mut draft.config.editor_alt,
                        );
                        setting_text(
                            ui,
                            language.text("等待超时（秒）"),
                            &mut draft.editor_timeout,
                        );
                        setting_check(
                            ui,
                            language.text("多标签编辑器"),
                            &mut draft.config.multi_tab,
                        );
                        setting_check(
                            ui,
                            language.text("打开编辑器"),
                            &mut draft.config.open_editor,
                        );
                        setting_check(
                            ui,
                            language.text("应用规则（模板与自动规则）"),
                            &mut draft.config.apply_rules,
                        );
                        setting_check_enabled(
                            ui,
                            language.text("自动替换规则"),
                            &mut draft.config.enable_auto_rules,
                            draft.config.apply_rules,
                        );

                        ui.label(language.text("路径类型"));
                        egui::ComboBox::from_id_salt("settings_path_type")
                            .selected_text(draft.config.path_type.to_string())
                            .show_ui(ui, |ui| {
                                for value in PathType::ALL {
                                    let path_type =
                                        PathType::from_str(value).expect("static path type");
                                    ui.selectable_value(
                                        &mut draft.config.path_type,
                                        path_type,
                                        value,
                                    );
                                }
                            });
                        ui.end_row();

                        ui.label(language.text("排序依据"));
                        egui::ComboBox::from_id_salt("settings_sort_by")
                            .selected_text(&draft.config.sort_by)
                            .show_ui(ui, |ui| {
                                for value in collection::SORT_BY_CHOICES {
                                    ui.selectable_value(
                                        &mut draft.config.sort_by,
                                        value.to_owned(),
                                        value,
                                    );
                                }
                            });
                        ui.end_row();
                        setting_check(
                            ui,
                            language.text("反转顺序"),
                            &mut draft.config.sort_reverse,
                        );
                        setting_check(
                            ui,
                            language.text("展开子文件夹"),
                            &mut draft.config.expand_subdirs,
                        );
                        setting_text(ui, language.text("展开层级"), &mut draft.subdirs_depth);
                        setting_check(
                            ui,
                            language.text("跳过重命名确认"),
                            &mut draft.config.skip_confirmation,
                        );
                        setting_check(
                            ui,
                            language.text("完成后退出"),
                            &mut draft.config.exit_after,
                        );

                        setting_check(
                            ui,
                            language.text("排除文件"),
                            &mut draft.config.exclude.files,
                        );
                        setting_check(
                            ui,
                            language.text("排除目录"),
                            &mut draft.config.exclude.dirs,
                        );
                        setting_check(
                            ui,
                            language.text("排除符号链接"),
                            &mut draft.config.exclude.symlinks,
                        );
                        setting_check(
                            ui,
                            language.text("排除只读"),
                            &mut draft.config.exclude.readonly,
                        );
                        setting_check(
                            ui,
                            language.text("排除隐藏"),
                            &mut draft.config.exclude.hidden,
                        );
                        setting_check(
                            ui,
                            language.text("排除系统"),
                            &mut draft.config.exclude.system,
                        );

                        setting_check(
                            ui,
                            language.text("显示差异"),
                            &mut draft.config.preview.diff,
                        );
                        setting_check(
                            ui,
                            language.text("显示距离"),
                            &mut draft.config.preview.distance,
                        );
                        setting_check(
                            ui,
                            language.text("安全命名"),
                            &mut draft.config.safety.sanitize,
                        );
                    });
            });
        if reset_requested {
            onomedit_core::debug_event!("gui.settings", "reset_defaults");
            self.view = View::Settings(SettingsDraft::reset_defaults(
                draft.config.loaded_bytes.clone(),
            ));
        } else if cancel_requested {
            onomedit_core::debug_event!("gui.settings", "cancel");
            self.view = View::Main;
            self.status = language.text("设置未更改").to_owned();
        } else if save_requested {
            let View::Settings(draft) = self.view.clone() else {
                return;
            };
            match draft.finish() {
                Ok(config) => match config::commit_candidate_at(config, &config::config_path()) {
                    Ok(config) => {
                        onomedit_core::debug_event!(
                            "gui.settings",
                            "save status=ok language={} path_type={} expand_subdirs={} depth={}",
                            config.language,
                            config.path_type,
                            config.expand_subdirs,
                            config.subdirs_depth
                        );
                        self.config = config;
                        self.path_type = self.config.path_type;
                        self.expand_subdirs = self.config.expand_subdirs;
                        self.depth = self.config.subdirs_depth;
                        self.start_refresh_paths(context);
                        self.view = View::Main;
                        self.status = self.language().text("设置已保存").to_owned();
                    }
                    Err(error) => {
                        onomedit_core::debug_warn!(
                            "gui.settings",
                            "save status=error error={}",
                            error
                        );
                        let error = translate_core_message(&error.to_string(), language);
                        self.status = match language {
                            Language::ZhCn => format!("保存设置失败: {error}"),
                            Language::EnUs => format!("Could not save settings: {error}"),
                        }
                    }
                },
                Err(error) => {
                    onomedit_core::debug_warn!(
                        "gui.settings",
                        "validate status=error error={}",
                        error
                    );
                    let error = translate_core_message(&error, language);
                    self.status = match language {
                        Language::ZhCn => format!("设置无效: {error}"),
                        Language::EnUs => format!("Invalid settings: {error}"),
                    }
                }
            }
        }
    }

    fn show_restore_confirm(&mut self, context: &egui::Context, ui: &mut egui::Ui) {
        let View::RestoreConfirm(snapshot) = &self.view else {
            return;
        };
        let snapshot = snapshot.clone();
        let language = self.language();
        ui.heading(language.text("恢复上次"));
        ui.label(match language {
            Language::ZhCn => format!("本次将恢复 {} 条记录", snapshot.entries().len()),
            Language::EnUs => format!("Entries to restore: {}", snapshot.entries().len()),
        });
        if ui.button(language.text("确认恢复")).clicked() {
            self.execute_restore(context, snapshot);
        }
        if ui.button(language.text("取消")).clicked() {
            onomedit_core::debug_event!("gui.restore", "cancel");
            self.view = View::Main;
        }
    }

    fn show_clear_history_confirmation(
        &mut self,
        ui: &mut egui::Ui,
        logger: &RenameLogger,
    ) -> (egui::Rect, egui::Rect) {
        let language = self.language();
        ui.heading(language.text("清空历史"));
        ui.label(language.text("确认清空历史记录及撤销数据？此操作无法撤销。"));
        let (confirm_rect, cancel_rect, confirm, cancel) = ui
            .horizontal(|ui| {
                let confirm = ui.button(language.text("确认清空历史"));
                let cancel = ui.button(language.text("取消"));
                (
                    confirm.rect,
                    cancel.rect,
                    confirm.clicked(),
                    cancel.clicked(),
                )
            })
            .inner;
        if confirm {
            self.confirm_clear_history(logger);
        } else if cancel {
            self.cancel_clear_history();
        }
        (confirm_rect, cancel_rect)
    }

    fn open_settings(&mut self, path: &Path) {
        self.pending_add_status = None;
        match config::try_load_from(path) {
            Ok(current) => {
                onomedit_core::debug_event!("gui.settings", "open path={}", path.display());
                self.view = View::Settings(SettingsDraft::new(&current));
            }
            Err(error) => {
                onomedit_core::debug_warn!(
                    "gui.settings",
                    "open path={} status=error error={}",
                    path.display(),
                    error
                );
                self.status = translate_core_message(&error.to_string(), self.language());
            }
        }
    }
}

impl eframe::App for OnomeditApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive_events_with_context(Some(context));
        self.handle_close_request(context);
        self.handle_dropped_files(context);
        if self.busy || self.refresh_pending {
            context.request_repaint_after(Duration::from_millis(100));
        }
        if self
            .close_at
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            onomedit_core::debug_event!("gui.lifecycle", "exit_after_triggered");
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if let Some(deadline) = self.close_at {
            context.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
        }

        egui::TopBottomPanel::bottom("status_bar")
            .exact_height(34.0)
            .show(context, |ui| {
                ui.horizontal(|ui| {
                    if self.busy || self.refresh_pending {
                        ui.spinner();
                    }
                    let color = if is_error_status(&self.status) {
                        Color32::RED
                    } else {
                        ui.visuals().text_color()
                    };
                    ui.label(RichText::new(&self.status).color(color));
                });
            });
        egui::CentralPanel::default().show(context, |ui| {
            ui.add_enabled_ui(!self.busy, |ui| match self.view {
                View::Main => self.show_main(context, ui),
                View::Confirm(_) => self.show_confirmation(context, ui),
                View::Settings(_) => self.show_settings(context, ui),
                View::ClearHistoryConfirm => {
                    let logger = RenameLogger::new(config::log_dir());
                    self.show_clear_history_confirmation(ui, &logger);
                }
                View::RestoreConfirm(_) => self.show_restore_confirm(context, ui),
            });
        });
        if let Some(message) = self.alert.clone() {
            let mut open = true;
            let mut dismiss = false;
            let language = self.language();
            egui::Window::new(language.text("操作详情"))
                .collapsible(false)
                .resizable(true)
                .open(&mut open)
                .show(context, |ui| {
                    ui.label(message);
                    ui.add_space(8.0);
                    if ui.button(language.text("关闭")).clicked() {
                        dismiss = true;
                    }
                });
            if dismiss || !open {
                self.alert = None;
            }
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        onomedit_core::debug_event!(
            "gui.lifecycle",
            "on_exit workers={}",
            self.worker_handles.len()
        );
        self.join_all_workers();
    }
}

fn count_added_paths(before: &[PathBuf], after: &[PathBuf]) -> usize {
    let existing: HashSet<&PathBuf> = before.iter().collect();
    after.iter().filter(|path| !existing.contains(path)).count()
}

fn compute_shown_paths(request: &RefreshRequest) -> Vec<PathBuf> {
    let items: Vec<PathItem> = request
        .raw_paths
        .iter()
        .cloned()
        .map(PathItem::new)
        .collect();
    let items = if request.expand_subdirs {
        collection::expand_subdirs(items, request.depth)
    } else {
        items
    };
    let items = if request.respect_gitignore {
        collection::filter_gitignored(items)
    } else {
        items
    };
    let items = collection::apply_excludes(items, &request.exclude);
    let items = collection::dedupe_items(items);
    collection::sort_items(
        collection::filter_overlapping_directories(items),
        &request.sort_by,
        request.sort_reverse,
    )
    .into_iter()
    .map(|item| item.full().to_owned())
    .collect()
}

fn format_worker_panic(language: Language, payload: Box<dyn std::any::Any + Send>) -> String {
    let detail = if let Some(message) = payload.downcast_ref::<&str>() {
        (*message).to_owned()
    } else if let Some(message) = payload.downcast_ref::<String>() {
        message.clone()
    } else {
        match language {
            Language::ZhCn => "未知内部错误".to_owned(),
            Language::EnUs => "unknown internal error".to_owned(),
        }
    };
    match language {
        Language::ZhCn => format!("后台任务异常中止: {detail}"),
        Language::EnUs => format!("Background task panicked: {detail}"),
    }
}

fn initial_status(language: Language, debug_init_warning: Option<&str>) -> String {
    match debug_init_warning {
        Some(warn) => match language {
            Language::ZhCn => format!("调试日志初始化失败（已继续运行）: {warn}"),
            Language::EnUs => format!("Debug log initialization failed (continuing): {warn}"),
        },
        None => language.text("就绪（可拖入文件或文件夹）").to_owned(),
    }
}

fn is_error_status(status: &str) -> bool {
    status.starts_with("操作已中止:")
        || status.starts_with("Operation aborted:")
        || status.starts_with("出错")
        || status.starts_with("Error")
        || status.starts_with("保存设置失败")
        || status.starts_with("Could not save settings")
        || status.starts_with("设置无效")
        || status.starts_with("Invalid settings")
}

fn send_event(sender: &Sender<WorkerEvent>, context: &egui::Context, event: WorkerEvent) {
    let _ = sender.send(event);
    context.request_repaint();
}

fn format_result(language: Language, operation: Operation, result: &RenameResult) -> String {
    let incomplete_restore = operation == Operation::Restore && !result.state_errors.is_empty();
    let label = match (operation, incomplete_restore, language) {
        (Operation::Restore, true, Language::ZhCn) => "恢复部分完成（撤销状态更新失败）",
        (Operation::Restore, true, Language::EnUs) => {
            "Restore partially completed (undo state update failed)"
        }
        (Operation::Rename, _, _) => language.text("重命名完成"),
        (Operation::Restore, false, _) => language.text("恢复完成"),
    };
    let mut summary = match language {
        Language::ZhCn => format!(
            "{label}: 成功 {} / 失败 {} / 无变化 {}",
            result.success.len(),
            result.failed.len(),
            result.skipped.len()
        ),
        Language::EnUs => format!(
            "{label}: {} succeeded / {} failed / {} unchanged",
            result.success.len(),
            result.failed.len(),
            result.skipped.len()
        ),
    };
    if !result.log_errors.is_empty() {
        let details = result
            .log_errors
            .iter()
            .map(|entry| translate_core_message(entry, language))
            .collect::<Vec<_>>()
            .join("; ");
        summary.push_str(&match language {
            Language::ZhCn => format!("；日志不完整，已移动目标/错误: {details}"),
            Language::EnUs => {
                format!("; recovery log incomplete (moved targets/errors): {details}")
            }
        });
    }
    if !result.identity_warnings.is_empty() {
        let warnings = result
            .identity_warnings
            .iter()
            .map(|entry| translate_core_message(entry, language))
            .collect::<Vec<_>>()
            .join("; ");
        summary.push_str(&match language {
            Language::ZhCn => format!("；提示: {warnings}"),
            Language::EnUs => format!("; warning: {warnings}"),
        });
    }
    if !result.state_errors.is_empty() {
        let details = result
            .state_errors
            .iter()
            .map(|entry| translate_core_message(entry, language))
            .collect::<Vec<_>>()
            .join("; ");
        summary.push_str(&match language {
            Language::ZhCn => format!("；撤销状态持久化失败: {details}"),
            Language::EnUs => format!("; failed to persist undo state: {details}"),
        });
    }
    if incomplete_restore {
        summary.push_str(match language {
            Language::ZhCn => "；再次恢复前请核对文件当前位置和撤销状态，日志中可能仍保留已完成记录。核对后由用户发起重试。",
            Language::EnUs => "; Before retrying, check current file locations and undo state; the log may still contain completed entries. Retry manually after checking.",
        });
    }
    summary
}

fn display_path(path: &Path, base: &Path) -> String {
    if base.as_os_str().is_empty() {
        return path.to_string_lossy().into_owned();
    }
    path.strip_prefix(base)
        .ok()
        .filter(|relative| !relative.as_os_str().is_empty())
        .unwrap_or(path)
        .to_string_lossy()
        .into_owned()
}

fn should_execute_without_confirmation(
    skip_confirmation: bool,
    dry_run: bool,
    has_template_plan: bool,
) -> bool {
    skip_confirmation && !dry_run && !has_template_plan
}

fn setting_text(ui: &mut egui::Ui, label: &str, value: &mut String) {
    ui.label(label);
    ui.text_edit_singleline(value);
    ui.end_row();
}

fn setting_check(ui: &mut egui::Ui, label: &str, value: &mut bool) {
    setting_check_enabled(ui, label, value, true);
}

fn setting_check_enabled(ui: &mut egui::Ui, label: &str, value: &mut bool, enabled: bool) {
    ui.add_enabled(enabled, egui::Label::new(label));
    ui.add_enabled(enabled, egui::Checkbox::without_text(value));
    ui.end_row();
}

fn system_font_candidates() -> Vec<PathBuf> {
    if cfg!(windows) {
        vec![
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttc"),
            PathBuf::from(r"C:\Windows\Fonts\msyh.ttf"),
            PathBuf::from(r"C:\Windows\Fonts\simhei.ttf"),
            PathBuf::from(r"C:\Windows\Fonts\simsun.ttc"),
        ]
    } else if cfg!(target_os = "macos") {
        vec![
            PathBuf::from("/System/Library/Fonts/PingFang.ttc"),
            PathBuf::from("/System/Library/Fonts/STHeiti Medium.ttc"),
            PathBuf::from("/System/Library/Fonts/STHeiti Light.ttc"),
            PathBuf::from("/System/Library/Fonts/Hiragino Sans GB.ttc"),
            PathBuf::from("/System/Library/Fonts/Supplemental/Songti.ttc"),
            PathBuf::from("/System/Library/Fonts/Supplemental/Arial Unicode.ttf"),
            PathBuf::from("/Library/Fonts/Arial Unicode.ttf"),
            PathBuf::from("/Library/Fonts/NotoSansCJK-Regular.ttc"),
        ]
    } else {
        vec![
            PathBuf::from("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/noto-cjk/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/google-noto-cjk/NotoSansCJK-Regular.ttc"),
            PathBuf::from(
                "/usr/share/fonts/google-noto-sans-cjk-ttc-fonts/NotoSansCJK-Regular.ttc",
            ),
            PathBuf::from("/usr/share/fonts/noto/NotoSansCJK-Regular.ttc"),
            PathBuf::from("/usr/share/fonts/adobe-source-han-sans/SourceHanSansCN-Regular.otf"),
            PathBuf::from("/usr/share/fonts/opentype/source-han-sans/SourceHanSansCN-Regular.otf"),
            PathBuf::from("/usr/share/fonts/wenquanyi/wqy-zenhei/wqy-zenhei.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-zenhei.ttc"),
            PathBuf::from("/usr/share/fonts/wqy-zenhei/wqy-zenhei.ttc"),
            PathBuf::from("/usr/share/fonts/wenquanyi/wqy-microhei/wqy-microhei.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/wqy/wqy-microhei.ttc"),
            PathBuf::from("/usr/share/fonts/truetype/arphic/uming.ttc"),
        ]
    }
}

fn install_system_font(context: &egui::Context) {
    let Some(bytes) = system_font_candidates()
        .into_iter()
        .find_map(|path| fs::read(path).ok())
    else {
        return;
    };
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "onomedit_cjk".to_owned(),
        egui::FontData::from_owned(bytes).into(),
    );
    for family in [egui::FontFamily::Proportional, egui::FontFamily::Monospace] {
        fonts
            .families
            .entry(family)
            .or_default()
            .insert(0, "onomedit_cjk".to_owned());
    }
    context.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_app() -> OnomeditApp {
        let (sender, receiver) = mpsc::channel();
        OnomeditApp {
            config: Config {
                exit_after: true,
                ..Config::default()
            },
            raw_paths: Vec::new(),
            shown_paths: Vec::new(),
            path_type: PathType::Stem,
            expand_subdirs: false,
            depth: 0,
            status: String::new(),
            busy: true,
            refresh_generation: 0,
            refresh_pending: false,
            pending_add_status: None,
            view: View::Main,
            sender,
            receiver,
            worker_handles: Vec::new(),
            close_at: None,
            alert: None,
        }
    }

    #[test]
    fn refresh_paths_filters_directories_with_selected_descendants() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("album");
        fs::create_dir_all(album.join("trip/raw")).unwrap();
        for relative in ["cover.jpg", "trip/day1.jpg", "trip/raw/image.tif"] {
            fs::write(album.join(relative), relative).unwrap();
        }
        let mut app = test_app();
        app.raw_paths = vec![album.clone()];
        app.expand_subdirs = true;
        app.depth = 2;

        app.refresh_paths();

        assert_eq!(
            app.shown_paths
                .into_iter()
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([
                album.join("cover.jpg"),
                album.join("trip").join("day1.jpg"),
                album.join("trip").join("raw"),
            ])
        );
    }

    #[test]
    fn refresh_paths_filters_ignored_descendants_when_enabled() {
        let root = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root.path())
                .status()
                .unwrap()
                .success()
        );
        fs::write(
            root.path().join(".gitignore"),
            "album/ignored.jpg\nalbum/ignored_dir/\nalbum/ignored_empty_dir/\n",
        )
        .unwrap();
        let album = root.path().join("album");
        fs::create_dir_all(album.join("ignored_dir")).unwrap();
        fs::create_dir_all(album.join("ignored_empty_dir")).unwrap();
        fs::write(album.join("visible.jpg"), "visible").unwrap();
        fs::write(album.join("ignored.jpg"), "ignored").unwrap();
        fs::write(
            album.join("ignored_dir/image.jpg"),
            "ignored directory child",
        )
        .unwrap();
        let mut app = test_app();
        app.raw_paths = vec![album.clone()];
        app.expand_subdirs = true;
        app.depth = 2;

        app.refresh_paths();

        assert_eq!(app.shown_paths, vec![album.join("visible.jpg")]);
    }

    #[test]
    fn refresh_paths_keeps_ignored_descendants_when_gitignore_is_disabled() {
        let root = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root.path())
                .status()
                .unwrap()
                .success()
        );
        fs::write(
            root.path().join(".gitignore"),
            "album/ignored.jpg\nalbum/ignored_dir/\nalbum/ignored_empty_dir/\n",
        )
        .unwrap();
        let album = root.path().join("album");
        fs::create_dir_all(album.join("ignored_dir")).unwrap();
        fs::create_dir_all(album.join("ignored_empty_dir")).unwrap();
        fs::write(album.join("visible.jpg"), "visible").unwrap();
        fs::write(album.join("ignored.jpg"), "ignored").unwrap();
        fs::write(
            album.join("ignored_dir/image.jpg"),
            "ignored directory child",
        )
        .unwrap();
        let mut app = test_app();
        app.config.respect_gitignore = false;
        app.raw_paths = vec![album.clone()];
        app.expand_subdirs = true;
        app.depth = 2;

        app.refresh_paths();

        assert_eq!(
            app.shown_paths
                .into_iter()
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([
                album.join("visible.jpg"),
                album.join("ignored.jpg"),
                album.join("ignored_empty_dir"),
                album.join("ignored_dir/image.jpg"),
            ])
        );
    }

    #[test]
    fn refresh_paths_filters_an_ignored_selected_folder_without_expansion() {
        let root = tempfile::tempdir().unwrap();
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root.path())
                .status()
                .unwrap()
                .success()
        );
        fs::write(root.path().join(".gitignore"), "ignored_folder/\n").unwrap();
        let ignored_folder = root.path().join("ignored_folder");
        fs::create_dir_all(&ignored_folder).unwrap();
        fs::write(ignored_folder.join("image.jpg"), "ignored").unwrap();
        for expand_subdirs in [false, true] {
            let mut app = test_app();
            app.raw_paths = vec![ignored_folder.clone()];
            app.expand_subdirs = expand_subdirs;
            app.depth = 0;

            app.refresh_paths();

            assert!(app.shown_paths.is_empty());
        }
    }

    #[test]
    fn cancelling_clear_history_confirmation_leaves_logger_state_untouched() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(&logger.history_path, "history").unwrap();
        let mut app = test_app();
        app.busy = false;
        app.request_clear_history();
        assert!(matches!(app.view, View::ClearHistoryConfirm));
        app.cancel_clear_history();

        assert!(matches!(app.view, View::Main));
        assert_eq!(fs::read(&logger.history_path).unwrap(), b"history");
    }

    #[test]
    fn confirming_clear_history_uses_logger_and_reports_success_or_path_error() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(&logger.history_path, "history").unwrap();
        let mut app = test_app();
        app.confirm_clear_history(&logger);
        assert!(app.status.contains("历史记录已清空"));
        assert!(!logger.history_path.exists());

        let blocked_logger = RenameLogger::new(root.path().join("blocked"));
        fs::create_dir_all(&blocked_logger.log_dir).unwrap();
        fs::create_dir(&blocked_logger.history_path).unwrap();
        let blocked_path = blocked_logger.history_path.clone();
        app.confirm_clear_history(&blocked_logger);
        assert!(app.status.contains(blocked_path.to_str().unwrap()));
        assert!(
            app.alert
                .as_ref()
                .unwrap()
                .contains(blocked_path.to_str().unwrap())
        );
    }

    fn render_clear_history_confirmation(
        context: &egui::Context,
        app: &mut OnomeditApp,
        logger: &RenameLogger,
        input: egui::RawInput,
    ) -> (egui::Rect, egui::Rect) {
        let mut rects = None;
        let _ = context.run(input, |context| {
            egui::CentralPanel::default().show(context, |ui| {
                rects = Some(app.show_clear_history_confirmation(ui, logger));
            });
        });
        rects.unwrap()
    }

    fn click_egui_button(
        context: &egui::Context,
        app: &mut OnomeditApp,
        logger: &RenameLogger,
        rect: egui::Rect,
    ) {
        let position = rect.center();
        let _ = render_clear_history_confirmation(
            context,
            app,
            logger,
            egui::RawInput {
                events: vec![
                    egui::Event::PointerMoved(position),
                    egui::Event::PointerButton {
                        pos: position,
                        button: egui::PointerButton::Primary,
                        pressed: true,
                        modifiers: egui::Modifiers::NONE,
                    },
                ],
                ..Default::default()
            },
        );
        let _ = render_clear_history_confirmation(
            context,
            app,
            logger,
            egui::RawInput {
                events: vec![egui::Event::PointerButton {
                    pos: position,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
                ..Default::default()
            },
        );
    }

    #[test]
    fn rendered_clear_history_confirm_button_clears_logger_and_returns_to_main() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(&logger.history_path, "history").unwrap();
        let mut app = test_app();
        app.view = View::ClearHistoryConfirm;
        let context = egui::Context::default();
        let (confirm_rect, _) =
            render_clear_history_confirmation(&context, &mut app, &logger, Default::default());

        click_egui_button(&context, &mut app, &logger, confirm_rect);

        assert!(!logger.history_path.exists());
        assert!(matches!(app.view, View::Main));
        assert_eq!(app.status, "历史记录已清空");
    }

    #[test]
    fn rendered_clear_history_cancel_button_preserves_logger_and_returns_to_main() {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("logs"));
        fs::create_dir_all(&logger.log_dir).unwrap();
        fs::write(&logger.history_path, "history").unwrap();
        let mut app = test_app();
        app.view = View::ClearHistoryConfirm;
        let context = egui::Context::default();
        let (_, cancel_rect) =
            render_clear_history_confirmation(&context, &mut app, &logger, Default::default());

        click_egui_button(&context, &mut app, &logger, cancel_rect);

        assert_eq!(fs::read(&logger.history_path).unwrap(), b"history");
        assert!(matches!(app.view, View::Main));
        assert_eq!(app.status, "已取消清空历史");
    }

    #[test]
    fn completed_rename_refreshes_paths_for_repeat_and_restore() {
        for selected_count in [1, 2] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("logs"));
            let old = [
                root.path().join("报告.txt"),
                root.path().join("照片 01.jpg"),
            ];
            for path in &old {
                fs::write(path, "payload").unwrap();
            }
            let mut app = test_app();
            app.config.exit_after = false;
            app.add_paths(old.clone());
            let pairs: Vec<_> = old[..selected_count]
                .iter()
                .map(|path| {
                    RenamePair::new(
                        path,
                        path.with_file_name(format!(
                            "已整理-{}",
                            path.file_name().unwrap().to_str().unwrap()
                        )),
                    )
                })
                .collect();
            let result = Renamer::run_checked(&pairs, Some(logger.clone())).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            let mut expected = old.to_vec();
            for (index, pair) in pairs.iter().enumerate() {
                expected[index] = pair.requested_new.clone();
            }
            app.sender
                .send(WorkerEvent::Completed {
                    result,
                    operation: Operation::Rename,
                })
                .unwrap();
            app.receive_events();
            assert_eq!(app.raw_paths, expected);
            assert_eq!(app.shown_paths.len(), 2);
            assert!(
                app.shown_paths
                    .iter()
                    .all(|path| expected.contains(path) && path.exists())
            );
            assert!(!app.busy && app.close_at.is_none());

            let pipeline = RenamePipeline::new(Config {
                open_editor: false,
                expand_subdirs: false,
                ..Config::default()
            });
            let inputs: Vec<_> = app
                .shown_paths
                .iter()
                .map(|path| path.to_str().unwrap().into())
                .collect();
            assert_eq!(pipeline.prepare(&inputs).unwrap().items.len(), 2);

            let result = onomedit_core::pipeline::restore(&logger, false, None).unwrap();
            assert!(result.failed.is_empty(), "{result:?}");
            app.sender
                .send(WorkerEvent::Completed {
                    result,
                    operation: Operation::Restore,
                })
                .unwrap();
            app.receive_events();
            assert_eq!(app.raw_paths, old);
            assert!(app.shown_paths.iter().all(|path| path.exists()));
        }
    }

    #[test]
    fn completed_rename_uses_actual_numbered_targets_and_preserves_other_inputs() {
        let root = tempfile::tempdir().unwrap();
        let old = root.path().join("old.txt");
        let occupied = root.path().join("occupied.txt");
        let unchanged = root.path().join("unchanged.txt");
        let missing = root.path().join("missing.txt");
        for path in [&old, &occupied, &unchanged, &missing] {
            fs::write(path, "payload").unwrap();
        }
        let mut app = test_app();
        app.config.exit_after = false;
        app.add_paths([old.clone(), unchanged.clone(), missing.clone()]);
        fs::remove_file(&missing).unwrap();
        let result = Renamer::run_checked(
            &[
                RenamePair::new(&old, &occupied),
                RenamePair::new(&unchanged, &unchanged),
                RenamePair::new(&missing, root.path().join("failed.txt")),
            ],
            None,
        )
        .unwrap();
        assert_eq!(result.success.len(), 1);
        assert_eq!(result.failed.len(), 1);
        assert_eq!(result.skipped.len(), 1);
        app.sender
            .send(WorkerEvent::Completed {
                result,
                operation: Operation::Rename,
            })
            .unwrap();
        app.receive_events();
        assert_eq!(
            app.raw_paths,
            [root.path().join("occupied (1).txt"), unchanged, missing]
        );
        assert!(app.alert.is_some());
    }

    #[test]
    fn completed_swap_updates_inputs_simultaneously() {
        let root = tempfile::tempdir().unwrap();
        let a = root.path().join("a.txt");
        let b = root.path().join("b.txt");
        fs::write(&a, "A").unwrap();
        fs::write(&b, "B").unwrap();
        let mut app = test_app();
        app.add_paths([a.clone(), b.clone()]);
        let result =
            Renamer::run_checked(&[RenamePair::new(&a, &b), RenamePair::new(&b, &a)], None)
                .unwrap();
        assert!(result.failed.is_empty(), "{result:?}");
        app.sender
            .send(WorkerEvent::Completed {
                result,
                operation: Operation::Rename,
            })
            .unwrap();
        app.receive_events();
        assert_eq!(app.raw_paths, [b, a]);
    }

    #[cfg(windows)]
    #[test]
    fn restore_persistence_failure_keeps_window_and_all_move_details() {
        for (count, failed) in [(1, false), (3, false), (2, true)] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("log"));
            let _lock = restore_failure::prepare(root.path(), &logger, count, failed);
            let before = fs::read(&logger.undo_path).unwrap();
            let result = onomedit_core::pipeline::restore(&logger, false, None).unwrap();
            assert_eq!(result.success.len(), count);
            assert_eq!(result.failed.len(), usize::from(failed));
            assert_eq!(result.state_errors.len(), count);
            assert!(result.log_errors.is_empty());
            assert_eq!(fs::read(&logger.undo_path).unwrap(), before);
            let mut app = test_app();
            app.sender
                .send(WorkerEvent::Completed {
                    result,
                    operation: Operation::Restore,
                })
                .unwrap();
            app.receive_events();
            assert!(app.status.contains("部分完成"), "{}", app.status);
            assert!(app.close_at.is_none() && !app.busy);
            let details = app.alert.unwrap();
            assert!(
                details.contains("核对") && details.contains("撤销状态"),
                "{details}"
            );
            for index in 0..count {
                let old = root.path().join(format!("old-{index}"));
                let new = root.path().join(format!("new-{index}"));
                assert_eq!(
                    fs::read(&old).unwrap(),
                    format!("payload-{index}").as_bytes()
                );
                assert!(!new.exists());
                assert!(
                    details.contains(old.to_str().unwrap())
                        && details.contains(new.to_str().unwrap()),
                    "{details}"
                );
            }
            if failed {
                assert!(details.contains("身份已变化"), "{details}");
            }
        }
    }

    #[test]
    fn aborted_worker_operations_retain_error_details_and_keep_window_open() {
        for error in [
            "身份校验失败，恢复已中止，文件移动数 0: JSON",
            "Editor wait timed out; operation cancelled",
        ] {
            let mut app = test_app();
            app.close_at = Some(Instant::now());
            app.sender.send(WorkerEvent::Failed(error.into())).unwrap();
            app.receive_events();
            assert!(!app.busy && app.close_at.is_none());
            assert_eq!(app.alert.as_deref(), Some(error));
            assert!(app.status.contains(error));
        }
    }

    #[test]
    fn editor_timeout_preserves_gui_sources_and_cleans_the_edit_file() {
        let root = tempfile::tempdir().unwrap();
        let editor = root
            .path()
            .join(format!("fake-editor{}", std::env::consts::EXE_SUFFIX));
        assert!(
            std::process::Command::new("rustc")
                .args(["--edition=2024", "-o"])
                .arg(&editor)
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../crates/onomedit-platform/tests/support/fake_editor.rs"
                ))
                .status()
                .unwrap()
                .success()
        );
        let old = root.path().join("old.txt");
        let edit_dir = root.path().join("edits");
        fs::create_dir(&edit_dir).unwrap();
        fs::write(&old, "payload").unwrap();
        for multi_tab in [false, true] {
            let pipeline = RenamePipeline::new(Config {
                temp_dir: edit_dir.to_str().unwrap().into(),
                expand_subdirs: false,
                ..Config::default()
            });
            let error = (|| -> Result<(), String> {
                let session = pipeline.prepare(&[old.to_str().unwrap().into()]).unwrap();
                editor::launch_and_wait(
                    &format!("\"{}\" sleep 1", editor.display()),
                    session.edit_path(),
                    session.signature().unwrap(),
                    multi_tab,
                    Duration::from_millis(50),
                    |_| {},
                )
                .map_err(|error| error.to_string())?;
                let _ = pipeline.complete(session, false, None).unwrap();
                Ok(())
            })()
            .unwrap_err();
            let mut app = test_app();
            app.sender.send(WorkerEvent::Failed(error)).unwrap();
            app.receive_events();
            assert!(app.status.contains("中止") && app.status.contains("timed out"));
            assert!(app.alert.as_ref().unwrap().contains("timed out"));
            assert!(app.close_at.is_none() && !app.busy);
            assert_eq!(fs::read(&old).unwrap(), b"payload");
            assert_eq!(fs::read_dir(&edit_dir).unwrap().count(), 0);
        }
    }

    #[test]
    fn restore_identity_failure_is_visible_before_confirmation_and_allows_repair() {
        for read_failure in [false, true] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("log"));
            let old = root.path().join("old");
            let new = root.path().join("new");
            fs::write(&old, "payload").unwrap();
            Renamer::run_checked(&[RenamePair::new(&old, &new)], Some(logger.clone())).unwrap();
            let valid = fs::read(&logger.identity_path).unwrap();
            let state = fs::read(&logger.undo_path).unwrap();
            if read_failure {
                fs::remove_file(&logger.identity_path).unwrap();
                fs::create_dir(&logger.identity_path).unwrap();
            } else {
                fs::write(&logger.identity_path, "{truncated").unwrap();
            }
            let mut app = test_app();
            app.restore_last_from(&logger);
            assert!(matches!(app.view, View::Main));
            assert!(
                app.status.contains("中止") && app.status.contains("移动数 0"),
                "{}",
                app.status
            );
            assert!(app.alert.as_ref().unwrap().contains("身份校验失败"));
            assert!(app.close_at.is_none());
            assert!(!old.exists());
            assert_eq!(fs::read(&new).unwrap(), b"payload");
            assert_eq!(fs::read(&logger.undo_path).unwrap(), state);
            if read_failure {
                fs::remove_dir(&logger.identity_path).unwrap();
            }
            fs::write(&logger.identity_path, valid).unwrap();
            app.restore_last_from(&logger);
            let View::RestoreConfirm(snapshot) = &app.view else {
                panic!("repair should allow confirmation")
            };
            let result = restore_snapshot(&logger, snapshot, None).unwrap();
            assert_eq!(result.success, [(new, old.clone())]);
            app.sender
                .send(WorkerEvent::Completed {
                    result,
                    operation: Operation::Restore,
                })
                .unwrap();
            app.receive_events();
            assert!(app.status.starts_with("恢复完成"));
            assert_eq!(fs::read(&old).unwrap(), b"payload");
        }
    }

    fn pair(old: &str, new: &str) -> RenamePair {
        RenamePair::new(old, new)
    }

    #[test]
    fn confirmation_keeps_stable_ids_and_explicit_checks() {
        let mut state = ConfirmationState::new(
            vec![
                pair("C:/work/a.txt", "C:/work/b.txt"),
                pair("C:/work/c.txt", "C:/work/d.txt"),
            ],
            Path::new("C:/work"),
            Config::default(),
            false,
            IdentitySnapshot::default(),
            None,
        );
        assert_eq!(state.rows[0].id, 0);
        assert_eq!(state.rows[0].old_display, "a.txt");
        assert!(state.rows.iter().all(|row| row.checked));
        state.rows[0].checked = false;
        assert_eq!(
            state.selected_pairs(),
            vec![pair("C:/work/c.txt", "C:/work/d.txt")]
        );
        assert_eq!(state.selected_indexes(), [1]);
    }

    #[test]
    fn template_plan_cannot_use_skip_confirmation_to_execute_directly() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.txt");
        fs::write(&source, "payload").unwrap();
        let mut app = test_app();
        app.config.skip_confirmation = true;
        app.config.auto_rules = vec![onomedit_core::rules::Rule {
            scope: PathType::Stem,
            find: "source".into(),
            replace: "renamed-${upper(stem)}".into(),
            ..Default::default()
        }];
        app.raw_paths = vec![source.clone()];
        app.shown_paths = vec![source.clone()];
        app.busy = false;

        app.start_plan(&egui::Context::default(), true, false);
        wait_for_worker(&mut app);

        let View::Confirm(state) = &app.view else {
            panic!("template plan must require confirmation: {}", app.status)
        };
        assert!(state.template_plan.is_some());
        assert!(!state.dry_run);
        assert!(
            app.close_at.is_none(),
            "exit_after cannot bypass confirmation"
        );
        assert_eq!(fs::read(&source).unwrap(), b"payload");
        assert!(!root.path().join("renamed-SOURCE.txt").exists());
    }

    fn wait_for_worker(app: &mut OnomeditApp) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while app.busy && Instant::now() < deadline {
            app.receive_events();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.busy, "worker timed out: {}", app.status);
        assert!(app.alert.is_none(), "worker failed: {:?}", app.alert);
    }

    fn template_confirmation_fixture() -> (tempfile::TempDir, OnomeditApp) {
        let root = tempfile::tempdir().unwrap();
        let mut sources = Vec::new();
        for name in ["a.txt", "b.txt", "c.txt"] {
            let source = root.path().join(name);
            fs::write(&source, name).unwrap();
            sources.push(source.to_string_lossy().into_owned());
        }
        let config = Config {
            open_editor: false,
            expand_subdirs: false,
            ..Config::default()
        };
        let pipeline = RenamePipeline::new(config.clone());
        let session = pipeline.prepare(&sources).unwrap();
        fs::write(
            session.edit_path(),
            "${seq(width=2)}-${stem}\n${seq(width=2)}-${stem}\n${seq(width=2)}-${stem}\n",
        )
        .unwrap();
        let onomedit_core::pipeline::PlanOutcome::Template(plan) =
            pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected template plan")
        };
        let mut app = test_app();
        app.busy = false;
        app.view = View::Confirm(ConfirmationState::new(
            plan.pairs.clone(),
            root.path(),
            config,
            false,
            plan.source_identities.for_pairs(&plan.pairs),
            Some(plan),
        ));
        (root, app)
    }

    fn render_confirmation(
        context: &egui::Context,
        app: &mut OnomeditApp,
        input: egui::RawInput,
    ) -> egui::FullOutput {
        context.run(input, |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.show_confirmation(context, ui);
            });
        })
    }

    #[test]
    fn cancelling_template_confirmation_does_not_mutate_files() {
        let (root, mut app) = template_confirmation_fixture();
        let context = egui::Context::default();
        let output = render_confirmation(&context, &mut app, Default::default());
        let position = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.job.text == "取消" => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("cancel button must be rendered");
        for pressed in [true, false] {
            render_confirmation(
                &context,
                &mut app,
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
            );
        }
        assert!(matches!(app.view, View::Main));
        assert!(!app.busy);
        assert!(app.close_at.is_none());
        for name in ["a.txt", "b.txt", "c.txt"] {
            assert_eq!(fs::read_to_string(root.path().join(name)).unwrap(), name);
        }
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
    }

    #[test]
    fn selected_template_indexes_keep_frozen_sequence_after_deselection() {
        let (root, mut app) = template_confirmation_fixture();
        let View::Confirm(state) = &mut app.view else {
            panic!("expected confirmation")
        };
        state.rows[0].checked = false;
        state.rows[1].checked = false;
        assert_eq!(state.selected_indexes(), [2]);
        let result = RenamePipeline::new(Config::default())
            .execute_template_plan(
                state.template_plan.as_ref().unwrap(),
                &state.selected_indexes(),
                None,
            )
            .unwrap();
        assert_eq!(
            result.success,
            [(root.path().join("c.txt"), root.path().join("03-c.txt"))]
        );
        assert_eq!(
            fs::read_to_string(root.path().join("03-c.txt")).unwrap(),
            "c.txt"
        );
        assert!(root.path().join("a.txt").exists());
        assert!(root.path().join("b.txt").exists());
        assert!(!root.path().join("01-c.txt").exists());
    }

    #[test]
    fn template_confirmation_retains_frozen_plan_and_edited_rows() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.txt");
        fs::write(&source, "payload").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Name,
            expand_subdirs: false,
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_string_lossy().into_owned()])
            .unwrap();
        fs::write(session.edit_path(), "${upper(stem)}.txt\n").unwrap();
        let onomedit_core::pipeline::PlanOutcome::Template(plan) =
            pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected template plan")
        };
        let state = ConfirmationState::new(
            plan.pairs.clone(),
            root.path(),
            Config::default(),
            false,
            plan.source_identities.for_pairs(&plan.pairs),
            Some(plan),
        );
        assert!(state.template_plan.is_some());
        assert_eq!(
            state.rows[0].template_display.as_deref(),
            Some("${upper(stem)}.txt")
        );
        assert_eq!(state.selected_indexes(), [0]);
    }

    #[test]
    fn rendered_template_confirmation_shows_requested_actual_and_status() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("a.txt");
        let source2 = root.path().join("b.txt");
        let requested = root.path().join("requested.txt");
        let actual = root.path().join("requested (1).txt");
        fs::write(&source, "payload").unwrap();
        fs::write(&source2, "payload2").unwrap();
        fs::write(&requested, "occupied").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            path_type: PathType::Stem,
            expand_subdirs: false,
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[
                source.to_string_lossy().into_owned(),
                source2.to_string_lossy().into_owned(),
            ])
            .unwrap();
        fs::write(
            session.edit_path(),
            "${\"requested\"}\n${\"same_target\"}\n",
        )
        .unwrap();
        let onomedit_core::pipeline::PlanOutcome::Template(plan) =
            pipeline.finish_plan_outcome(&session).unwrap()
        else {
            panic!("expected template plan")
        };
        let conflict = plan
            .rows
            .iter()
            .find(|row| row.requested_target == requested)
            .unwrap();
        assert_eq!(conflict.actual_target, actual);
        let identical = plan
            .rows
            .iter()
            .find(|row| row.requested_target.file_name().unwrap() == "same_target.txt")
            .unwrap();
        assert_eq!(identical.requested_target, identical.actual_target);

        let state = ConfirmationState::new(
            plan.pairs.clone(),
            root.path(),
            Config::default(),
            false,
            plan.source_identities.for_pairs(&plan.pairs),
            Some(plan),
        );
        let mut app = test_app();
        app.view = View::Confirm(state);
        let context = egui::Context::default();
        let output = context.run(Default::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.show_confirmation(context, ui);
            });
        });
        let rendered: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        for expected in [
            "a.txt",
            "${\"requested\"}",
            "requested.txt",
            "requested (1).txt",
            "numbered conflict target",
        ] {
            assert!(
                rendered.contains(&expected),
                "missing {expected:?}: {rendered:?}"
            );
        }
        assert_eq!(
            rendered
                .iter()
                .filter(|text| **text == "same_target.txt")
                .count(),
            1,
            "identical requested and actual target is displayed once: {rendered:?}"
        );
    }

    #[test]
    fn dry_run_is_read_only_even_though_rows_are_visible() {
        let state = ConfirmationState::new(
            vec![pair("a.txt", "b.txt")],
            Path::new(""),
            Config::default(),
            true,
            IdentitySnapshot::default(),
            None,
        );
        assert!(state.dry_run);
        assert_eq!(state.selected_pairs().len(), 1);
    }

    #[test]
    fn executing_a_dry_run_confirmation_does_not_mutate_files() {
        let (root, mut app) = template_confirmation_fixture();
        let View::Confirm(state) = &mut app.view else {
            panic!("expected confirmation")
        };
        state.dry_run = true;
        let context = egui::Context::default();
        let output = render_confirmation(&context, &mut app, Default::default());
        let rendered: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(rendered.contains(&"关闭预览"));
        assert!(!rendered.contains(&"执行重命名"));
        assert!(!rendered.contains(&"全选"));

        app.execute_confirmation(&context);

        for name in ["a.txt", "b.txt", "c.txt"] {
            assert_eq!(fs::read_to_string(root.path().join(name)).unwrap(), name);
        }
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 3);
        assert!(!app.busy);
        assert!(app.status.contains("不会执行"));
    }

    #[test]
    fn settings_validates_numeric_fields_without_mutating_source() {
        let source = Config::default();
        let mut draft = SettingsDraft::new(&source);
        draft.editor_timeout = "invalid".to_owned();
        assert_eq!(draft.finish().unwrap_err(), "等待超时必须是数字");
        assert_eq!(source.editor_timeout, Config::default().editor_timeout);
    }

    #[test]
    fn settings_render_does_not_offer_legacy_envvar_toggle() {
        for language in ALL_LANGUAGES {
            let mut app = test_app();
            app.config.language = language.code().into();
            app.view = View::Settings(SettingsDraft::new(&app.config));
            let context = egui::Context::default();
            let output = context.run(Default::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.show_settings(context, ui);
                });
            });
            let rendered: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                    _ => None,
                })
                .collect();

            assert!(rendered.contains(&language.text("应用规则（模板与自动规则）")));
            assert!(rendered.contains(&language.text("自动替换规则")));
            assert!(!rendered.contains(&"环境变量替换"));
            assert!(!rendered.contains(&"Expand variables"));
        }
    }

    #[test]
    fn saving_settings_preserves_legacy_envvar_values() {
        for value in ["false", "true"] {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("config.json");
            fs::write(&path, format!(r#"{{"enable_envvars":{value}}}"#)).unwrap();
            let source = config::try_load_from(&path).unwrap();
            let draft = SettingsDraft::new(&source);
            config::commit_candidate_at(draft.finish().unwrap(), &path).unwrap();
            let disk: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
            assert_eq!(
                disk["enable_envvars"],
                serde_json::from_str::<serde_json::Value>(value).unwrap()
            );
        }
    }

    #[test]
    fn settings_rejects_out_of_range_numbers_without_mutating_source() {
        let source = Config::default();
        for raw in ["0", "-1", "NaN", "inf", "1e300"] {
            let mut draft = SettingsDraft::new(&source);
            draft.editor_timeout = raw.into();
            assert!(draft.finish().is_err(), "timeout={raw}");
        }
        let mut draft = SettingsDraft::new(&source);
        draft.subdirs_depth = "-1".into();
        assert!(draft.finish().is_err());
        assert_eq!(source.subdirs_depth, 0);
        assert_eq!(source.editor_timeout, 120.0);
    }

    #[test]
    fn settings_form_replaces_known_legacy_values_on_disk() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            r#"{"editor":123,"exclude":{"hidden":"legacy","files":true,"future":42}}"#,
        )
        .unwrap();
        let source = config::try_load_from(&path).unwrap();
        let mut draft = SettingsDraft::new(&source);
        draft.config.editor = "corrected-editor".into();
        draft.config.exclude.files = false;
        let saved = config::commit_candidate_at(draft.finish().unwrap(), &path).unwrap();
        let disk: serde_json::Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(disk["editor"], saved.editor);
        assert_eq!(disk["exclude"]["files"], false);
        assert_eq!(disk["exclude"]["hidden"], saved.exclude.hidden);
        assert_eq!(disk["exclude"]["future"], 42);
    }

    #[test]
    fn reopening_settings_after_conflict_loads_latest_document() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        config::save_to(
            &Config {
                editor: "configured".into(),
                ..Config::default()
            },
            &path,
        )
        .unwrap();
        let stale = config::try_load_from(&path).unwrap();
        config::update_at(&path, "sort_by", "size").unwrap();
        let (sender, receiver) = mpsc::channel();
        let mut app = OnomeditApp {
            config: stale,
            raw_paths: Vec::new(),
            shown_paths: Vec::new(),
            path_type: PathType::Stem,
            expand_subdirs: true,
            depth: 0,
            status: String::new(),
            busy: false,
            refresh_generation: 0,
            refresh_pending: false,
            pending_add_status: None,
            view: View::Main,
            sender,
            receiver,
            worker_handles: Vec::new(),
            close_at: None,
            alert: None,
        };
        app.open_settings(&path);
        let View::Settings(mut draft) = app.view else {
            panic!()
        };
        assert_eq!(draft.config.sort_by, "size");
        draft.config.preview.diff = true;
        config::commit_candidate_at(draft.finish().unwrap(), &path).unwrap();
        let loaded = config::try_load_from(&path).unwrap();
        assert_eq!(loaded.sort_by, "size");
        assert!(loaded.preview.diff);
    }

    #[test]
    fn result_status_reports_all_categories() {
        let result = RenameResult {
            success: vec![("a".into(), "b".into())],
            failed: vec![("c".into(), "d".into(), "no".into())],
            skipped: vec!["e".into()],
            ..RenameResult::default()
        };
        assert_eq!(
            format_result(Language::ZhCn, Operation::Rename, &result),
            "重命名完成: 成功 1 / 失败 1 / 无变化 1"
        );
        let mut incomplete = result;
        incomplete.log_errors.push("moved to target.txt".into());
        assert!(
            format_result(Language::ZhCn, Operation::Rename, &incomplete).contains("日志不完整")
        );
    }

    #[test]
    fn confirmation_preserves_plan_identity_after_edit_file_cleanup() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("source.txt");
        let replacement = root.path().join("replacement.txt");
        let target = root.path().join("target.txt");
        fs::write(&source, "original").unwrap();
        fs::write(&replacement, "replacement").unwrap();
        let pipeline = RenamePipeline::new(Config {
            open_editor: false,
            expand_subdirs: false,
            ..Config::default()
        });
        let session = pipeline
            .prepare(&[source.to_str().unwrap().to_owned()])
            .unwrap();
        let edit = session.edit_path().to_owned();
        let state = ConfirmationState::new(
            vec![RenamePair::new(&source, &target)],
            root.path(),
            Config::default(),
            false,
            session.identity_snapshot(),
            None,
        );
        drop(session);
        assert!(!edit.exists());
        fs::remove_file(&source).unwrap();
        fs::rename(&replacement, &source).unwrap();
        let result = Renamer::run_checked_with_snapshot(
            &state.selected_pairs(),
            None,
            state.selected_identities(),
        )
        .unwrap();
        assert_eq!(result.failed.len(), 1);
        assert_eq!(fs::read(source).unwrap(), b"replacement");
        assert!(!target.exists());
    }

    #[test]
    fn window_close_is_cancelled_while_busy_and_allowed_when_idle() {
        for (language, expected_status) in [
            (Language::ZhCn, "后台操作进行中，请等待完成后再关闭窗口"),
            (
                Language::EnUs,
                "Background operation in progress; please wait before closing",
            ),
        ] {
            let mut app = test_app();
            app.config.language = language.code().into();
            app.busy = true;
            let context = egui::Context::default();
            let mut input = egui::RawInput::default();
            input
                .viewports
                .entry(egui::ViewportId::ROOT)
                .or_default()
                .events
                .push(egui::ViewportEvent::Close);

            let output = context.run(input, |context| {
                app.handle_close_request(context);
            });
            let commands = &output
                .viewport_output
                .get(&egui::ViewportId::ROOT)
                .expect("root viewport output")
                .commands;
            assert!(
                commands
                    .iter()
                    .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose)),
                "close request must be cancelled while busy: {commands:?}"
            );
            assert_eq!(app.status, expected_status);
        }

        let mut idle_app = test_app();
        idle_app.busy = false;
        let context = egui::Context::default();
        let mut input = egui::RawInput::default();
        input
            .viewports
            .entry(egui::ViewportId::ROOT)
            .or_default()
            .events
            .push(egui::ViewportEvent::Close);
        let output = context.run(input, |context| {
            idle_app.handle_close_request(context);
        });
        let commands = &output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport output")
            .commands;
        assert!(
            !commands
                .iter()
                .any(|cmd| matches!(cmd, egui::ViewportCommand::CancelClose)),
            "idle app should not cancel close requests"
        );
    }

    #[test]
    fn worker_panic_recovery_clears_busy_and_reports_error() {
        for (language, expected_prefix) in [
            (
                Language::ZhCn,
                "操作已中止: 后台任务异常中止: simulated panic",
            ),
            (
                Language::EnUs,
                "Operation aborted: Background task panicked: simulated panic",
            ),
        ] {
            let mut app = test_app();
            app.config.language = language.code().into();
            app.busy = true;
            let context = egui::Context::default();
            app.spawn_busy_worker(
                &context,
                |_sender, _repaint| -> Result<WorkerEvent, String> {
                    panic!("simulated panic");
                },
            );

            let deadline = Instant::now() + Duration::from_secs(5);
            while app.busy && Instant::now() < deadline {
                app.receive_events();
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(!app.busy, "busy flag must be cleared after worker panic");
            assert_eq!(app.status, expected_prefix);
            assert!(app.alert.as_ref().unwrap().contains("simulated panic"));
            assert!(is_error_status(&app.status));
            app.join_all_workers();
            assert!(app.worker_handles.is_empty());
        }
    }

    #[test]
    fn settings_reset_populates_detected_default_editor() {
        let detected = config::detect_default_editor();
        let draft = SettingsDraft::reset_defaults(Some(b"{}".to_vec()));
        assert_eq!(draft.config.editor, detected);
        assert_eq!(draft.config.loaded_bytes.as_deref(), Some(b"{}".as_slice()));
        #[cfg(windows)]
        assert!(
            !draft.config.editor.is_empty(),
            "reset defaults on Windows should populate a detected editor"
        );

        let mut app = test_app();
        app.busy = false;
        app.config.editor = "custom-editor".into();
        app.view = View::Settings(SettingsDraft::new(&app.config));
        let context = egui::Context::default();
        let output = context.run(Default::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.show_settings(context, ui);
            });
        });
        let position = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) if text.galley.job.text == "重置默认" => {
                    Some(text.pos + text.galley.size() / 2.0)
                }
                _ => None,
            })
            .expect("reset defaults button must be rendered");
        for pressed in [true, false] {
            let _ = context.run(
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(position),
                        egui::Event::PointerButton {
                            pos: position,
                            button: egui::PointerButton::Primary,
                            pressed,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
                |context| {
                    egui::CentralPanel::default().show(context, |ui| {
                        app.show_settings(context, ui);
                    });
                },
            );
        }
        let View::Settings(reset_draft) = &app.view else {
            panic!("expected settings view after reset");
        };
        assert_eq!(reset_draft.config.editor, detected);
    }

    #[test]
    fn start_with_editor_forces_open_editor_even_when_config_disables_it() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("photo.txt");
        fs::write(&source, "payload").unwrap();
        let mut app = test_app();
        app.busy = false;
        app.config.open_editor = false;
        app.config.skip_confirmation = true;
        app.config.editor = String::new();
        app.config.auto_rules = vec![onomedit_core::rules::Rule {
            scope: PathType::Stem,
            find: "photo".into(),
            replace: "renamed".into(),
            ..Default::default()
        }];
        app.raw_paths = vec![source.clone()];
        app.shown_paths = vec![source.clone()];

        app.start_plan(&egui::Context::default(), false, false);
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.busy && Instant::now() < deadline {
            app.receive_events();
            std::thread::sleep(Duration::from_millis(5));
        }

        assert!(!app.busy);
        assert!(
            app.status
                .contains("未配置编辑器，请先在设置中填写编辑器命令"),
            "start (open editor) must attempt to open the editor instead of running rules directly: {}",
            app.status
        );
        assert!(source.exists(), "source file must not be renamed");
        assert!(!root.path().join("renamed.txt").exists());
        app.join_all_workers();
    }

    #[test]
    fn english_gui_localizes_editor_status_and_core_errors_and_marks_aborted_status_red() {
        let mut app = test_app();
        app.config.language = "en-US".into();
        app.busy = true;

        app.sender
            .send(WorkerEvent::Status(
                "编辑器已启动（多标签模式），等待文件保存…".into(),
            ))
            .unwrap();
        app.receive_events();
        assert_eq!(
            app.status,
            "Editor started in multi-tab mode; waiting for the file to be saved…"
        );
        assert!(!is_error_status(&app.status));

        app.sender
            .send(WorkerEvent::Failed(
                "身份校验失败，恢复已中止，文件移动数 0: 身份侧车格式损坏: bad json".into(),
            ))
            .unwrap();
        app.receive_events();
        assert_eq!(
            app.status,
            "Operation aborted: Identity validation failed; restore aborted; files moved: 0: Identity sidecar is corrupted: bad json"
        );
        assert_eq!(
            app.alert.as_deref(),
            Some(
                "Identity validation failed; restore aborted; files moved: 0: Identity sidecar is corrupted: bad json"
            )
        );
        assert!(is_error_status(&app.status));
        assert!(is_error_status("操作已中止: 任意错误"));
        assert!(is_error_status("Operation aborted: any error"));
    }

    #[test]
    fn async_refresh_generation_discards_stale_results_and_applies_latest() {
        let root = tempfile::tempdir().unwrap();
        let album = root.path().join("album");
        fs::create_dir_all(album.join("nested")).unwrap();
        let file_top = album.join("top.jpg");
        let file_nested = album.join("nested").join("deep.jpg");
        fs::write(&file_top, "top").unwrap();
        fs::write(&file_nested, "deep").unwrap();

        let mut app = test_app();
        app.busy = false;
        app.raw_paths = vec![album.clone()];
        app.expand_subdirs = true;
        app.depth = 1;
        let context = egui::Context::default();

        app.start_refresh_paths(&context);
        let stale_generation = app.refresh_generation;
        assert!(app.refresh_pending);

        // User changes depth before the previous refresh arrives.
        app.depth = 2;
        app.start_refresh_paths(&context);
        let latest_generation = app.refresh_generation;
        assert!(latest_generation > stale_generation);

        let deadline = Instant::now() + Duration::from_secs(5);
        while app.refresh_pending && Instant::now() < deadline {
            app.receive_events();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.refresh_pending);
        assert_eq!(
            app.shown_paths
                .iter()
                .cloned()
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([file_top.clone(), file_nested.clone()])
        );

        // Injecting an older generation result afterward must not overwrite current shown_paths.
        app.sender
            .send(WorkerEvent::PathsRefreshed {
                generation: stale_generation,
                paths: vec![album.join("stale.jpg")],
                baseline_shown: None,
            })
            .unwrap();
        app.receive_events();
        assert_eq!(
            app.shown_paths
                .iter()
                .cloned()
                .collect::<std::collections::HashSet<_>>(),
            std::collections::HashSet::from([file_top, file_nested])
        );
        app.join_all_workers();
    }

    #[test]
    fn apply_rules_disabled_intercepts_direct_apply_in_both_languages() {
        for (language, expected) in [
            (
                "zh-CN",
                "当前已关闭“应用规则（模板与自动规则）”，无法直接应用规则；请在设置中开启后再试",
            ),
            (
                "en-US",
                "Apply rules (templates and automatic rules) is disabled; enable it in Settings before applying rules directly",
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            let source = root.path().join("photo.txt");
            fs::write(&source, "payload").unwrap();
            let mut app = test_app();
            app.busy = false;
            app.config.language = language.into();
            app.config.apply_rules = false;
            app.config.enable_auto_rules = true;
            app.config.auto_rules = vec![onomedit_core::rules::Rule {
                scope: PathType::Stem,
                find: "photo".into(),
                replace: "renamed".into(),
                ..Default::default()
            }];
            app.raw_paths = vec![source.clone()];
            app.shown_paths = vec![source.clone()];

            app.start_plan(&egui::Context::default(), true, false);

            assert!(!app.busy, "direct apply must be intercepted before worker");
            assert!(
                app.worker_handles.is_empty(),
                "no worker thread may be spawned"
            );
            assert_eq!(app.status, expected);
            assert_eq!(app.alert.as_deref(), Some(expected));
            assert_eq!(fs::read(&source).unwrap(), b"payload");
            assert!(!root.path().join("renamed.txt").exists());
        }
    }

    #[test]
    fn apply_rules_disabled_allows_normal_start_and_preview_as_ordinary() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("photo.txt");
        fs::write(&source, "payload").unwrap();

        // 1. Preview (no_editor = false, dry_run = true) proceeds without interception and returns ordinary plan.
        let mut preview_app = test_app();
        preview_app.busy = false;
        preview_app.config.apply_rules = false;
        preview_app.config.open_editor = false;
        preview_app.config.auto_rules = vec![onomedit_core::rules::Rule {
            scope: PathType::Stem,
            find: "photo".into(),
            replace: "${upper(stem)}".into(),
            ..Default::default()
        }];
        preview_app.raw_paths = vec![source.clone()];
        preview_app.shown_paths = vec![source.clone()];
        preview_app.start_plan(&egui::Context::default(), false, true);
        wait_for_worker(&mut preview_app);
        let View::Confirm(state) = &preview_app.view else {
            panic!("expected preview confirmation: {}", preview_app.status);
        };
        assert!(state.dry_run);
        assert!(state.template_plan.is_none());
        assert_eq!(state.rows[0].pair.requested_new, source);
        preview_app.join_all_workers();

        // 2. Start (open editor) (no_editor = false, dry_run = false) proceeds and plans literal ${...}/$$ as Ordinary.
        let editor = root
            .path()
            .join(format!("fake-editor{}", std::env::consts::EXE_SUFFIX));
        assert!(
            std::process::Command::new("rustc")
                .args(["--edition=2024", "-o"])
                .arg(&editor)
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../crates/onomedit-platform/tests/support/fake_editor.rs"
                ))
                .status()
                .unwrap()
                .success()
        );
        let mut start_app = test_app();
        start_app.busy = false;
        start_app.config.apply_rules = false;
        start_app.config.skip_confirmation = false;
        start_app.config.exit_after = false;
        start_app.config.editor =
            format!("\"{}\" set 1 \"${{seq(width=2)}}-$$\"", editor.display());
        start_app.raw_paths = vec![source.clone()];
        start_app.shown_paths = vec![source.clone()];
        start_app.start_plan(&egui::Context::default(), false, false);
        wait_for_worker(&mut start_app);
        let View::Confirm(state) = &start_app.view else {
            panic!("expected confirmation view: {}", start_app.status);
        };
        assert!(!state.dry_run);
        assert!(state.template_plan.is_none());
        assert!(should_execute_without_confirmation(
            true,
            state.dry_run,
            state.template_plan.is_some()
        ));
        let expected_target = root.path().join("${seq(width=2)}-$$.txt");
        assert_eq!(state.rows[0].pair.requested_new, expected_target);
        let result = Renamer::run_checked_with_snapshot(
            &state.selected_pairs(),
            Some(RenameLogger::new(root.path().join("logs"))),
            state.selected_identities(),
        )
        .unwrap();
        assert_eq!(result.success, [(source.clone(), expected_target.clone())]);
        assert!(expected_target.exists());
        assert!(!source.exists());
        assert_eq!(fs::read(&expected_target).unwrap(), b"payload");
        start_app.join_all_workers();
    }

    #[test]
    fn settings_disables_auto_rules_toggle_when_apply_rules_is_off_and_preserves_value() {
        let find_checkbox_pos_for_label = |output: &egui::FullOutput, label: &str| {
            let label_rect = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Text(text) if text.galley.job.text == label => {
                        Some(egui::Rect::from_min_size(text.pos, text.galley.size()))
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("label {label:?} not found"));
            output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    egui::epaint::Shape::Rect(rect_shape)
                        if rect_shape.rect.min.x > label_rect.max.x
                            && (rect_shape.rect.center().y - label_rect.center().y).abs()
                                < 12.0
                            && rect_shape.rect.width() <= 30.0
                            && rect_shape.rect.height() <= 30.0 =>
                    {
                        Some(rect_shape.rect.center())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("checkbox for {label:?} not found"))
        };

        for stored_auto_rules in [true, false] {
            let dir = tempfile::tempdir().unwrap();
            let config_path = dir.path().join("config.json");
            let initial = Config {
                apply_rules: false,
                enable_auto_rules: stored_auto_rules,
                ..Config::default()
            };
            config::save_to(&initial, &config_path).unwrap();
            let loaded = config::try_load_from(&config_path).unwrap();

            let mut app = test_app();
            app.busy = false;
            app.config = loaded;
            app.view = View::Settings(SettingsDraft::new(&app.config));
            let context = egui::Context::default();
            let output = context.run(Default::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.show_settings(context, ui);
                });
            });
            let auto_rules_pos = find_checkbox_pos_for_label(&output, "自动替换规则");

            // Clicking the disabled checkbox must not mutate enable_auto_rules.
            for pressed in [true, false] {
                let _ = context.run(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(auto_rules_pos),
                            egui::Event::PointerButton {
                                pos: auto_rules_pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            app.show_settings(context, ui);
                        });
                    },
                );
            }
            let View::Settings(draft) = &app.view else {
                panic!("expected settings view");
            };
            assert!(!draft.config.apply_rules);
            assert_eq!(draft.config.enable_auto_rules, stored_auto_rules);

            // Saving preserves the underlying enable_auto_rules boolean on disk.
            let saved =
                config::commit_candidate_at(draft.clone().finish().unwrap(), &config_path).unwrap();
            assert!(!saved.apply_rules);
            assert_eq!(saved.enable_auto_rules, stored_auto_rules);
            let disk = config::try_load_from(&config_path).unwrap();
            assert!(!disk.apply_rules);
            assert_eq!(disk.enable_auto_rules, stored_auto_rules);

            // Re-enabling apply_rules re-enables the enable_auto_rules checkbox.
            let apply_rules_pos =
                find_checkbox_pos_for_label(&output, "应用规则（模板与自动规则）");
            for pressed in [true, false] {
                let _ = context.run(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(apply_rules_pos),
                            egui::Event::PointerButton {
                                pos: apply_rules_pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            app.show_settings(context, ui);
                        });
                    },
                );
            }
            let View::Settings(draft) = &app.view else {
                panic!("expected settings view");
            };
            assert!(draft.config.apply_rules);
            assert_eq!(draft.config.enable_auto_rules, stored_auto_rules);

            // Now clicking enable_auto_rules toggles it.
            let output_enabled = context.run(Default::default(), |context| {
                egui::CentralPanel::default().show(context, |ui| {
                    app.show_settings(context, ui);
                });
            });
            let auto_rules_pos = find_checkbox_pos_for_label(&output_enabled, "自动替换规则");
            for pressed in [true, false] {
                let _ = context.run(
                    egui::RawInput {
                        events: vec![
                            egui::Event::PointerMoved(auto_rules_pos),
                            egui::Event::PointerButton {
                                pos: auto_rules_pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: egui::Modifiers::NONE,
                            },
                        ],
                        ..Default::default()
                    },
                    |context| {
                        egui::CentralPanel::default().show(context, |ui| {
                            app.show_settings(context, ui);
                        });
                    },
                );
            }
            let View::Settings(draft) = &app.view else {
                panic!("expected settings view");
            };
            assert_eq!(draft.config.enable_auto_rules, !stored_auto_rules);
        }
    }

    fn init_git_repo(root: &Path) {
        assert!(
            std::process::Command::new("git")
                .args(["init", "-q"])
                .current_dir(root)
                .status()
                .unwrap()
                .success()
        );
    }

    fn wait_for_refresh(app: &mut OnomeditApp) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while app.refresh_pending && Instant::now() < deadline {
            app.receive_events();
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(!app.refresh_pending, "refresh timed out: {}", app.status);
    }

    #[test]
    fn add_paths_excludes_gitignored_and_duplicate_items_from_status_counts_in_both_languages() {
        for (language, expected) in [
            (
                "zh-CN",
                [
                    "已添加 0 项，共 0 项",
                    "已添加 0 项，共 0 项",
                    "已添加 1 项，共 1 项",
                    "已添加 0 项，共 1 项",
                    "已添加 1 项，共 2 项",
                    "已添加 0 项，共 2 项",
                ],
            ),
            (
                "en-US",
                [
                    "Added 0 items; 0 total",
                    "Added 0 items; 0 total",
                    "Added 1 items; 1 total",
                    "Added 0 items; 1 total",
                    "Added 1 items; 2 total",
                    "Added 0 items; 2 total",
                ],
            ),
        ] {
            let root = tempfile::tempdir().unwrap();
            init_git_repo(root.path());
            fs::write(root.path().join(".gitignore"), "*.log\nignored_dir/\n").unwrap();
            let ignored_a = root.path().join("a.log");
            let ignored_b = root.path().join("b.log");
            let ignored_dir = root.path().join("ignored_dir");
            let visible_a = root.path().join("visible-a.txt");
            let visible_b = root.path().join("visible-b.txt");
            fs::create_dir_all(&ignored_dir).unwrap();
            for path in [&ignored_a, &ignored_b, &visible_a, &visible_b] {
                fs::write(path, "payload").unwrap();
            }

            let mut app = test_app();
            app.busy = false;
            app.config.language = language.into();

            // 1. All Git-ignored files -> 0 added, 0 total, list empty, raw_paths preserved.
            app.add_paths([ignored_a.clone(), ignored_b.clone()]);
            assert!(app.shown_paths.is_empty());
            assert_eq!(app.raw_paths.len(), 2);
            assert_eq!(app.status, expected[0]);

            // 2. Ignored folder at depth 0 -> still 0 added, 0 total.
            app.add_paths([ignored_dir.clone()]);
            assert!(app.shown_paths.is_empty());
            assert_eq!(app.status, expected[1]);

            // 3. Partial: 1 visible + 1 already-added ignored -> 1 added, 1 total.
            app.add_paths([visible_a.clone(), ignored_a.clone()]);
            assert_eq!(app.shown_paths, vec![visible_a.clone()]);
            assert_eq!(app.status, expected[2]);

            // 4. Duplicate visible + duplicate ignored -> 0 added, 1 total.
            app.add_paths([visible_a.clone(), ignored_b.clone()]);
            assert_eq!(app.shown_paths, vec![visible_a.clone()]);
            assert_eq!(app.status, expected[3]);

            // 5. Additional visible item -> 1 added, 2 total.
            app.add_paths([visible_b.clone()]);
            assert_eq!(app.shown_paths.len(), 2);
            assert_eq!(app.status, expected[4]);

            // 6. Adding ignored item when list already has 2 visible items -> 0 added, 2 total.
            let ignored_c = root.path().join("c.log");
            fs::write(&ignored_c, "payload").unwrap();
            app.add_paths([ignored_c.clone()]);
            assert_eq!(app.shown_paths.len(), 2);
            assert_eq!(app.status, expected[5]);

            // Toggling respect_gitignore off later reveals the retained raw_paths.
            app.config.respect_gitignore = false;
            app.refresh_paths();
            assert_eq!(app.shown_paths.len(), 6);
        }
    }

    #[test]
    fn add_paths_counts_visible_expanded_children_and_respects_excludes() {
        let root = tempfile::tempdir().unwrap();
        init_git_repo(root.path());
        fs::write(root.path().join(".gitignore"), "album/ignored.jpg\n").unwrap();
        let album = root.path().join("album");
        let nested_dir = album.join("sub");
        fs::create_dir_all(&nested_dir).unwrap();
        let visible_a = album.join("a.jpg");
        let visible_b = album.join("b.jpg");
        let ignored = album.join("ignored.jpg");
        for path in [&visible_a, &visible_b, &ignored] {
            fs::write(path, "payload").unwrap();
        }

        // Expanded folder counts only visible expanded items.
        let mut app = test_app();
        app.busy = false;
        app.expand_subdirs = true;
        app.depth = 1;
        app.config.exclude.dirs = true;
        app.add_paths([album.clone()]);
        assert_eq!(
            app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
            HashSet::from([visible_a.clone(), visible_b.clone()])
        );
        assert_eq!(app.status, "已添加 2 项，共 2 项");

        // Excluding files filters out newly added files too.
        let mut excluded_app = test_app();
        excluded_app.busy = false;
        excluded_app.config.exclude.files = true;
        excluded_app.add_paths([visible_a.clone(), visible_b.clone()]);
        assert!(excluded_app.shown_paths.is_empty());
        assert_eq!(excluded_app.status, "已添加 0 项，共 0 项");

        // Disabling exclude.files later reveals them.
        excluded_app.config.exclude.files = false;
        excluded_app.refresh_paths();
        assert_eq!(excluded_app.shown_paths.len(), 2);
    }

    #[test]
    fn async_add_paths_defers_status_until_refresh_and_handles_races() {
        let root = tempfile::tempdir().unwrap();
        init_git_repo(root.path());
        fs::write(root.path().join(".gitignore"), "*.log\n").unwrap();
        let ignored = root.path().join("ignored.log");
        let visible_a = root.path().join("a.txt");
        let visible_b = root.path().join("b.txt");
        for path in [&ignored, &visible_a, &visible_b] {
            fs::write(path, "payload").unwrap();
        }

        let context = egui::Context::default();
        let mut app = test_app();
        app.busy = false;
        app.status = "就绪（可拖入文件或文件夹）".into();

        // Non-existent path on empty list settles synchronously to 0 added, 0 total.
        app.add_paths_async(&context, [root.path().join("missing.txt")]);
        assert!(!app.refresh_pending);
        assert_eq!(app.status, "已添加 0 项，共 0 项");

        // All-ignored async add does not report "已添加 1 项" before refresh finishes.
        app.status = "就绪（可拖入文件或文件夹）".into();
        app.add_paths_async(&context, [ignored.clone()]);
        assert!(app.refresh_pending);
        assert_eq!(app.status, "就绪（可拖入文件或文件夹）");
        wait_for_refresh(&mut app);
        assert!(app.shown_paths.is_empty());
        assert_eq!(app.status, "已添加 0 项，共 0 项");

        // Back-to-back async adds accumulate visible items from the prior settled baseline.
        app.add_paths_async(&context, [visible_a.clone()]);
        let first_gen = app.refresh_generation;
        app.add_paths_async(&context, [visible_b.clone(), ignored.clone()]);
        let second_gen = app.refresh_generation;
        assert!(second_gen > first_gen);
        wait_for_refresh(&mut app);
        assert_eq!(
            app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
            HashSet::from([visible_a.clone(), visible_b.clone()])
        );
        assert_eq!(app.status, "已添加 2 项，共 2 项");

        // Non-add refresh (e.g. toggling expand_subdirs) clears pending add status so a stale
        // add cannot overwrite a newer status message.
        let visible_c = root.path().join("c.txt");
        fs::write(&visible_c, "payload").unwrap();
        app.add_paths_async(&context, [visible_c.clone()]);
        assert!(app.pending_add_status.is_some());
        app.expand_subdirs = true;
        app.start_refresh_paths(&context);
        app.status = "设置已保存".into();
        wait_for_refresh(&mut app);
        assert_eq!(app.status, "设置已保存");
        assert_eq!(app.shown_paths.len(), 3);

        app.join_all_workers();
    }

    #[test]
    fn start_plan_clears_pending_add_status_so_inline_refresh_does_not_clobber_status() {
        let root = tempfile::tempdir().unwrap();
        let source = root.path().join("photo.txt");
        fs::write(&source, "payload").unwrap();

        let context = egui::Context::default();
        let mut app = test_app();
        app.busy = false;
        app.config.open_editor = false;
        app.config.skip_confirmation = false;

        app.add_paths_async(&context, [source.clone()]);
        assert!(app.refresh_pending);
        assert!(app.pending_add_status.is_some());

        // Start preview immediately before the add refresh finishes.
        app.start_plan(&context, false, true);
        assert!(app.pending_add_status.is_none());
        assert_eq!(app.status, "后台线程：正在生成重命名计划…");

        wait_for_worker(&mut app);
        assert!(matches!(app.view, View::Confirm(_)));
        assert_eq!(app.status, "预览共 1 项（未执行）");
        app.join_all_workers();
    }

    #[test]
    fn drag_and_drop_and_clipboard_entries_use_filtered_added_count() {
        let root = tempfile::tempdir().unwrap();
        init_git_repo(root.path());
        fs::write(root.path().join(".gitignore"), "*.log\n").unwrap();
        let ignored = root.path().join("ignored.log");
        let visible = root.path().join("visible.txt");
        let visible_b = root.path().join("visible-b.txt");
        fs::write(&ignored, "ignored").unwrap();
        fs::write(&visible, "visible").unwrap();
        fs::write(&visible_b, "visible-b").unwrap();

        let context = egui::Context::default();
        let mut app = test_app();
        app.busy = false;
        app.status = "就绪（可拖入文件或文件夹）".into();

        // Simulate dropping only an ignored file via production handle_dropped_files.
        let _ = context.run(
            egui::RawInput {
                dropped_files: vec![egui::DroppedFile {
                    path: Some(ignored.clone()),
                    ..Default::default()
                }],
                ..Default::default()
            },
            |ctx| app.handle_dropped_files(ctx),
        );
        wait_for_refresh(&mut app);
        assert!(app.shown_paths.is_empty());
        assert_eq!(app.status, "已添加 0 项，共 0 项");

        // Drop a mix of visible and ignored files.
        let _ = context.run(
            egui::RawInput {
                dropped_files: vec![
                    egui::DroppedFile {
                        path: Some(visible.clone()),
                        ..Default::default()
                    },
                    egui::DroppedFile {
                        path: Some(ignored.clone()),
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            |ctx| app.handle_dropped_files(ctx),
        );
        wait_for_refresh(&mut app);
        assert_eq!(app.shown_paths, vec![visible.clone()]);
        assert_eq!(app.status, "已添加 1 项，共 1 项");

        // Clipboard entry with ignored file -> 0 added, 1 total.
        app.add_clipboard_paths(&context, vec![ignored.clone()]);
        wait_for_refresh(&mut app);
        assert_eq!(app.shown_paths, vec![visible.clone()]);
        assert_eq!(app.status, "已添加 0 项，共 1 项");

        // Empty clipboard while an add refresh is in flight clears pending add status.
        app.add_paths_async(&context, [visible_b.clone()]);
        assert!(app.pending_add_status.is_some());
        app.add_clipboard_paths(&context, Vec::new());
        assert!(app.pending_add_status.is_none());
        assert_eq!(app.status, "剪贴板为空或不可读");
        wait_for_refresh(&mut app);
        assert_eq!(app.status, "剪贴板为空或不可读");
        assert_eq!(app.shown_paths.len(), 2);
        app.join_all_workers();
    }

    #[test]
    fn adding_ignored_file_during_in_flight_non_add_refresh_reports_zero_added() {
        let root = tempfile::tempdir().unwrap();
        init_git_repo(root.path());
        fs::write(root.path().join(".gitignore"), "*.log\n").unwrap();
        let album = root.path().join("album");
        fs::create_dir_all(&album).unwrap();
        let f1 = album.join("f1.txt");
        let f2 = album.join("f2.txt");
        let f3 = album.join("f3.txt");
        let ignored = root.path().join("ignored.log");
        let extra = root.path().join("extra.txt");
        for path in [&f1, &f2, &f3, &ignored, &extra] {
            fs::write(path, "payload").unwrap();
        }

        let context = egui::Context::default();
        let mut app = test_app();
        app.busy = false;
        app.expand_subdirs = false;
        app.depth = 1;
        app.add_paths([album.clone()]);
        assert_eq!(app.shown_paths, vec![album.clone()]);
        assert_eq!(app.status, "已添加 1 项，共 1 项");

        // Toggle expand_subdirs on (non-add refresh in flight while shown_paths is still [album]).
        app.expand_subdirs = true;
        app.start_refresh_paths(&context);
        assert!(app.refresh_pending);
        assert!(app.pending_add_status.is_none());
        assert_eq!(app.shown_paths, vec![album.clone()]);

        // Drop an ignored file before the non-add refresh settles: must report 0 added, 3 total.
        app.add_paths_async(&context, [ignored.clone()]);
        wait_for_refresh(&mut app);
        assert_eq!(
            app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
            HashSet::from([f1.clone(), f2.clone(), f3.clone()])
        );
        assert_eq!(app.status, "已添加 0 项，共 3 项");

        // Now repeat with a non-add refresh followed by back-to-back adds (ignored + visible).
        app.expand_subdirs = false;
        app.start_refresh_paths(&context);
        assert!(app.refresh_pending);
        app.add_paths_async(&context, [ignored]);
        app.add_paths_async(&context, [extra.clone()]);
        wait_for_refresh(&mut app);
        assert_eq!(
            app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
            HashSet::from([album, extra])
        );
        assert_eq!(app.status, "已添加 1 项，共 2 项");
        app.join_all_workers();
    }

    #[test]
    fn overlapping_directories_and_post_rename_async_refresh_keep_counts_accurate() {
        let root = tempfile::tempdir().unwrap();
        init_git_repo(root.path());
        fs::write(root.path().join(".gitignore"), "*.log\n").unwrap();
        let folder = root.path().join("folder");
        fs::create_dir_all(&folder).unwrap();
        let child = folder.join("child.txt");
        let ignored = root.path().join("ignored.log");
        fs::write(&child, "payload").unwrap();
        fs::write(&ignored, "ignored").unwrap();

        let mut app = test_app();
        app.busy = false;
        app.add_paths([folder.clone()]);
        assert_eq!(app.shown_paths, vec![folder.clone()]);
        assert_eq!(app.status, "已添加 1 项，共 1 项");

        // Adding a child replaces the parent folder via overlap filtering -> 1 new visible item.
        app.add_paths([child.clone()]);
        assert_eq!(app.shown_paths, vec![child.clone()]);
        assert_eq!(app.status, "已添加 1 项，共 1 项");

        // Re-adding the parent folder is filtered out by overlap -> 0 added, 1 total.
        app.add_paths([folder]);
        assert_eq!(app.shown_paths, vec![child.clone()]);
        assert_eq!(app.status, "已添加 0 项，共 1 项");

        // Windows case-variant duplicate is deduplicated -> 0 added, 1 total.
        #[cfg(windows)]
        {
            let mut case_app = test_app();
            case_app.busy = false;
            case_app.add_paths([child.clone()]);
            assert_eq!(case_app.shown_paths, vec![child.clone()]);
            assert_eq!(case_app.status, "已添加 1 项，共 1 项");
            let upper = child.with_file_name("CHILD.TXT");
            case_app.add_paths([upper]);
            assert_eq!(case_app.shown_paths, vec![child.clone()]);
            assert_eq!(case_app.status, "已添加 0 项，共 1 项");
        }

        // Post-rename async refresh preserves rename status and does not miscount a subsequent ignored drop.
        let context = egui::Context::default();
        let renamed = root.path().join("folder").join("renamed.txt");
        let result = Renamer::run_checked(&[RenamePair::new(&child, &renamed)], None).unwrap();
        assert!(result.failed.is_empty());
        app.config.exit_after = false;
        app.sender
            .send(WorkerEvent::Completed {
                result,
                operation: Operation::Rename,
            })
            .unwrap();
        app.receive_events_with_context(Some(&context));
        assert!(app.status.starts_with("重命名完成"));
        assert!(app.refresh_pending);
        app.add_paths_async(&context, [ignored]);
        wait_for_refresh(&mut app);
        assert_eq!(app.shown_paths, vec![renamed]);
        assert_eq!(app.status, "已添加 0 项，共 1 项");
        app.join_all_workers();
    }

    #[test]
    fn refresh_failure_clears_pending_add_status_without_clobbering_error() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("a.txt");
        fs::write(&file, "payload").unwrap();
        let mut app = test_app();
        app.busy = false;
        app.refresh_generation = 7;
        app.refresh_pending = true;
        app.pending_add_status = Some(PendingAddStatus {
            generation: 7,
            baseline: AddBaseline::Shown(Vec::new()),
        });
        app.sender
            .send(WorkerEvent::RefreshFailed {
                generation: 7,
                error: "simulated refresh panic".into(),
            })
            .unwrap();
        app.receive_events();
        assert!(!app.refresh_pending);
        assert!(app.pending_add_status.is_none());
        assert!(app.status.contains("simulated refresh panic"));
    }

    #[test]
    fn initial_status_surfaces_debug_init_warning_non_blockingly() {
        assert_eq!(
            initial_status(Language::ZhCn, None),
            "就绪（可拖入文件或文件夹）"
        );
        assert_eq!(
            initial_status(Language::EnUs, None),
            "Ready (drop files or folders here)"
        );
        assert_eq!(
            initial_status(Language::ZhCn, Some("permission denied")),
            "调试日志初始化失败（已继续运行）: permission denied"
        );
        assert_eq!(
            initial_status(Language::EnUs, Some("permission denied")),
            "Debug log initialization failed (continuing): permission denied"
        );
    }
}
