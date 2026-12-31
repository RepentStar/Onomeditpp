mod confirm_view;
mod icons;
mod main_view;
mod mini_view;
mod quick_edit_view;
mod restore_view;
mod rules_view;
mod settings_view;
mod state;
mod theme;
mod window;

#[cfg(test)]
mod tests;

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use crate::i18n::{Language, translate_core_message};
use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use onomedit_core::collection;
use onomedit_core::config::{self, Config};
use onomedit_core::journal::{RenameLogger, RestoreSnapshot};
use onomedit_core::path::{PathItem, PathType};
use onomedit_core::pipeline::{
    DuplicateTargetError, IdentitySnapshot, RenamePipeline, RenameResult, Renamer,
    find_duplicate_targets, restore_snapshot,
};
use onomedit_core::presets::{self, DuplicatePolicy, PresetError, PresetStore};
use onomedit_platform::{clipboard, editor};

use icons::{Icon, paint_icon};
use state::{
    AddBaseline, ConfirmationState, HistoryViewState, Operation, PendingAddStatus, QuickEditState,
    RefreshRequest, RulesDraft, SettingsDraft, View, WorkerEvent,
};
use theme::{Palette, ThemeMode};

const WINDOW_TITLE: &str = "Onomedit - 批量重命名";
pub static LOGO_PNG: &[u8] = include_bytes!("../../assets/onomedit.png");

#[cfg(all(test, windows))]
#[path = "../../tests/support/restore_failure.rs"]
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
    let icon = eframe::icon_data::from_png_bytes(LOGO_PNG)
        .expect("the embedded Onomedit window icon must be a valid PNG");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(mini_view::FULL_DEFAULT_SIZE)
            .with_min_inner_size(window::MIN_SIZE)
            .with_icon(icon),
        centered: true,
        #[cfg(windows)]
        window_builder: Some(Box::new(window::initial_viewport)),
        ..eframe::NativeOptions::default()
    };
    let title = language.text(WINDOW_TITLE);
    onomedit_core::debug_event!("gui.lifecycle", "viewport_launch title={:?}", title);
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

pub(crate) struct OnomeditApp {
    window: window::WindowSizing,
    logger: RenameLogger,
    pub(crate) config: Config,
    pub(crate) raw_paths: Vec<PathBuf>,
    pub(crate) shown_paths: Vec<PathBuf>,
    pub(crate) path_type: PathType,
    pub(crate) expand_subdirs: bool,
    pub(crate) depth: i32,
    pub(crate) respect_gitignore: bool,
    pub(crate) sort_by: String,
    pub(crate) sort_reverse: bool,
    pub(crate) list_search: String,
    pub(crate) status: String,
    pub(crate) busy: bool,
    pub(crate) refresh_generation: u64,
    pub(crate) refresh_pending: bool,
    clipboard_generation: Option<u64>,
    pub(crate) pending_add_status: Option<PendingAddStatus>,
    pub(crate) view: View,
    pub(crate) theme_mode: ThemeMode,
    pub(crate) applied_theme: Option<ThemeMode>,
    pub(crate) pending_titlebar_refresh: Option<ThemeMode>,
    pub(crate) logo_texture: Option<egui::TextureHandle>,
    pub(crate) sender: Sender<WorkerEvent>,
    pub(crate) receiver: Receiver<WorkerEvent>,
    pub(crate) worker_handles: Vec<JoinHandle<()>>,
    pub(crate) close_at: Option<Instant>,
    pub(crate) alert: Option<String>,
}

impl OnomeditApp {
    fn new(creation: &eframe::CreationContext<'_>, config: Config) -> Self {
        theme::install_system_font(&creation.egui_ctx);
        let theme_mode = ThemeMode::from_context(&creation.egui_ctx);
        let logo_texture = theme::load_logo_texture(&creation.egui_ctx);
        let language = Language::from_code(&config.language);
        onomedit_core::debug_event!(
            "gui.lifecycle",
            "app_new language={} path_type={} expand_subdirs={} depth={}",
            config.language,
            config.path_type,
            config.expand_subdirs,
            config.subdirs_depth
        );
        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
            if is_linux_dbus_session_missing(dbus_addr.as_deref()) {
                onomedit_core::debug_warn!(
                    "gui.dialog",
                    "startup dbus_session_missing=true hint=\"xdg-desktop-portal file dialogs may be unavailable\""
                );
            }
        }
        let debug_init_warning = onomedit_core::debug_log::init_warning();
        let status = initial_status(language, debug_init_warning.as_deref());
        let (sender, receiver) = mpsc::channel();
        Self {
            window: window::WindowSizing::default(),
            logger: RenameLogger::new(config::log_dir()),
            path_type: config.path_type,
            expand_subdirs: config.expand_subdirs,
            depth: config.subdirs_depth,
            respect_gitignore: config.respect_gitignore,
            sort_by: config.sort_by.clone(),
            sort_reverse: config.sort_reverse,
            config,
            raw_paths: Vec::new(),
            shown_paths: Vec::new(),
            list_search: String::new(),
            status,
            busy: false,
            refresh_generation: 0,
            refresh_pending: false,
            clipboard_generation: None,
            pending_add_status: None,
            view: View::Main,
            theme_mode,
            applied_theme: None,
            pending_titlebar_refresh: None,
            logo_texture,
            sender,
            receiver,
            worker_handles: Vec::new(),
            close_at: None,
            alert: None,
        }
    }

    pub(crate) fn language(&self) -> Language {
        Language::from_code(&self.config.language)
    }

    pub(crate) fn palette(&self) -> Palette {
        Palette::for_mode(self.theme_mode)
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

    pub(crate) fn join_all_workers(&mut self) {
        for handle in self.worker_handles.drain(..) {
            let _ = handle.join();
        }
    }

    pub(crate) fn spawn_busy_worker(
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
    pub(crate) fn add_paths(&mut self, paths: impl IntoIterator<Item = PathBuf>) {
        self.close_at = None;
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

    pub(crate) fn add_paths_async(
        &mut self,
        context: &egui::Context,
        paths: impl IntoIterator<Item = PathBuf>,
    ) {
        self.close_at = None;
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

    pub(crate) fn remove_raw_path(&mut self, context: &egui::Context, target: &Path) {
        let before = self.raw_paths.len();
        self.raw_paths.retain(|path| path != target);
        if self.raw_paths.len() != before {
            self.close_at = None;
            onomedit_core::debug_event!("gui.action", "remove_path path={}", target.display());
            self.start_refresh_paths(context);
            self.status = self.language().text("已移除 1 项").to_owned();
        }
    }

    pub(crate) fn clear_paths(&mut self) {
        self.close_at = None;
        onomedit_core::debug_event!(
            "gui.action",
            "clear_paths raw={} shown={}",
            self.raw_paths.len(),
            self.shown_paths.len()
        );
        self.raw_paths.clear();
        self.shown_paths.clear();
        self.list_search.clear();
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_pending = false;
        self.pending_add_status = None;
        self.status = self.language().text("已清空").to_owned();
    }

    fn clipboard_pending(&self) -> bool {
        self.clipboard_generation == Some(self.refresh_generation)
    }

    fn start_clipboard_read(&mut self, context: &egui::Context) {
        self.start_clipboard_read_with(context, clipboard::get_paths);
    }

    fn start_clipboard_read_with(
        &mut self,
        context: &egui::Context,
        read: impl FnOnce() -> Vec<String> + Send + std::panic::UnwindSafe + 'static,
    ) {
        if self.busy || self.clipboard_pending() {
            return;
        }
        self.close_at = None;
        let generation = self.refresh_generation;
        self.clipboard_generation = Some(generation);
        self.spawn_busy_worker(context, move |_, _| {
            // Keep read failures scoped to this generation, including worker panics.
            let paths = std::panic::catch_unwind(read)
                .unwrap_or_default()
                .into_iter()
                .map(PathBuf::from)
                .collect();
            Ok(WorkerEvent::ClipboardRead { generation, paths })
        });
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

    pub(crate) fn handle_dropped_files(&mut self, context: &egui::Context) {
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
            respect_gitignore: self.respect_gitignore,
            exclude: self.config.exclude.clone(),
            sort_by: self.sort_by.clone(),
            sort_reverse: self.sort_reverse,
        }
    }

    pub(crate) fn refresh_paths(&mut self) {
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_pending = false;
        self.pending_add_status = None;
        let request = self.build_refresh_request();
        self.shown_paths = compute_shown_paths(&request);
    }

    pub(crate) fn start_refresh_paths(&mut self, context: &egui::Context) {
        self.start_refresh_paths_with_baseline(context, None);
    }

    fn start_refresh_paths_with_baseline(
        &mut self,
        context: &egui::Context,
        baseline_raw_paths: Option<Vec<PathBuf>>,
    ) {
        self.close_at = None;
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

    pub(crate) fn open_quick_edit(&mut self, context: &egui::Context) {
        if self.busy || self.clipboard_pending() {
            return;
        }
        self.close_at = None;
        self.pending_add_status = None;
        if self.refresh_pending {
            self.refresh_paths();
        }
        if self.shown_paths.is_empty() {
            self.status = self.language().text("请先添加文件").to_owned();
            return;
        }
        onomedit_core::debug_event!(
            "gui.quick_edit",
            "open count={} path_type={}",
            self.shown_paths.len(),
            self.path_type
        );
        let paths = self.shown_paths.clone();
        let path_type = self.path_type;
        self.busy = true;
        self.status = self
            .language()
            .text("后台线程：正在生成内置编辑计划…")
            .to_owned();
        self.spawn_busy_worker(context, move |_, _| {
            let identities = IdentitySnapshot::capture(paths.iter().map(PathBuf::as_path))
                .map_err(|error| error.to_string())?;
            Ok(WorkerEvent::QuickEditReady(Box::new(QuickEditState::new(
                paths, path_type, identities,
            ))))
        });
    }

    pub(crate) fn start_quick_edit_plan(
        &mut self,
        context: &egui::Context,
        paths: Vec<PathBuf>,
        path_type: PathType,
        identities: IdentitySnapshot,
        edited_buffer: String,
        dry_run: bool,
    ) {
        if self.busy {
            return;
        }
        self.close_at = None;
        self.pending_add_status = None;
        if paths.is_empty() {
            self.status = self.language().text("请先添加文件").to_owned();
            return;
        }
        if paths.iter().any(|path| path.to_str().is_none()) {
            self.status = match self.language() {
                Language::ZhCn => "路径包含不能无损表示的非 UTF-8 名称，未执行任何移动".into(),
                Language::EnUs => {
                    "A path cannot be represented as UTF-8; no files were moved".into()
                }
            };
            return;
        }
        let mut settings = self.config.clone();
        settings.path_type = path_type;
        settings.expand_subdirs = false;
        settings.subdirs_depth = self.depth;
        settings.open_editor = false;
        // Preserve the exact pre-collected, pre-sorted item list and order shown in Quick Edit.
        settings.sort_by = "default".into();
        settings.sort_reverse = false;
        settings.respect_gitignore = false;
        settings.exclude = config::ExcludeOptions {
            files: false,
            dirs: false,
            symlinks: false,
            readonly: false,
            hidden: false,
            system: false,
        };
        settings.legacy_values.remove("path_type");
        settings.legacy_values.remove("subdirs_depth");
        settings.legacy_values.remove("sort_by");
        let language = self.language();
        if let Err(error) = config::validate(&settings) {
            self.status = translate_core_message(&error.to_string(), language);
            return;
        }
        let raw_paths = self.raw_paths.clone();
        self.busy = true;
        onomedit_core::debug_event!(
            "gui.quick_edit",
            "plan_start dry_run={} path_type={} count={}",
            dry_run,
            path_type,
            paths.len()
        );
        self.status = language.text("后台线程：正在生成内置编辑计划…").to_owned();
        let logger = self.logger.clone();
        self.spawn_busy_worker(context, move |_sender, _repaint| {
            let path_strings: Vec<String> = paths
                .iter()
                .map(|path| path.to_string_lossy().into_owned())
                .collect();
            let base = collection::display_base(
                &raw_paths
                    .iter()
                    .map(|path| path.to_string_lossy().into_owned())
                    .collect::<Vec<_>>(),
            );
            let pipeline =
                RenamePipeline::new(settings.clone()).with_clipboard_loader(clipboard::get_text);
            let session = pipeline
                .prepare_with_source(&path_strings, collection::PathSource::FileList)
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            if session.items.len() != paths.len()
                || session
                    .items
                    .iter()
                    .zip(&paths)
                    .any(|(item, expected)| item.full() != expected.as_path())
            {
                return Err(translate_core_message("源目录项与编辑计划不匹配", language));
            }
            if session.identity_snapshot() != identities {
                return Err(translate_core_message(
                    "源目录项身份已变化，已跳过",
                    language,
                ));
            }
            let mut content = if edited_buffer.contains("\r\n") {
                let originals: Vec<_> = session
                    .items
                    .iter()
                    .map(|item| item.serialize(path_type))
                    .collect();
                QuickEditState::normalize_line_endings(&edited_buffer, &originals)
            } else {
                edited_buffer
            };
            if !content.is_empty() {
                // Quick Edit stores N lines separated by '\n' with no trailing terminator.
                // Always append one '\n' so an empty final line (e.g. Ext on extensionless files)
                // is preserved when core parses the edit file via str::lines().
                content.push('\n');
            }
            fs::write(session.edit_path(), content.as_bytes())
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            let outcome = pipeline
                .finish_plan_outcome_with_logger(&session, Some(&logger))
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            let (pairs, template_plan) = match outcome {
                onomedit_core::pipeline::PlanOutcome::Ordinary(pairs) => (pairs, None),
                onomedit_core::pipeline::PlanOutcome::Template(plan) => {
                    (plan.pairs.clone(), Some(plan))
                }
            };
            let conflicts = find_duplicate_targets(&pairs);
            if !conflicts.is_empty() {
                return Err(translate_core_message(
                    &DuplicateTargetError { conflicts }.to_string(),
                    language,
                ));
            }
            // Built-in editor always goes to Confirmation/Preview so users review changes safely.
            Ok(WorkerEvent::Planned {
                pairs,
                identities,
                base,
                config: Box::new(settings),
                dry_run,
                template_plan,
            })
        });
    }

    pub(crate) fn start_plan(&mut self, context: &egui::Context, no_editor: bool, dry_run: bool) {
        if self.busy || self.clipboard_pending() {
            return;
        }
        self.close_at = None;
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
        // Preserve the exact pre-collected, pre-filtered, pre-sorted item list and order shown in Main view.
        settings.sort_by = "default".into();
        settings.sort_reverse = false;
        settings.respect_gitignore = false;
        settings.exclude = config::ExcludeOptions {
            files: false,
            dirs: false,
            symlinks: false,
            readonly: false,
            hidden: false,
            system: false,
        };
        settings.legacy_values.remove("path_type");
        settings.legacy_values.remove("subdirs_depth");
        settings.legacy_values.remove("sort_by");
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
        let logger = self.logger.clone();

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
            let pipeline =
                RenamePipeline::new(settings.clone()).with_clipboard_loader(clipboard::get_text);
            let session = pipeline
                .prepare_with_source(&paths, collection::PathSource::FileList)
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            if settings.open_editor {
                if settings.editor.trim().is_empty() {
                    return Err(language
                        .text("未配置编辑器，请先在设置中填写编辑器命令")
                        .to_owned());
                }
                #[cfg(all(unix, not(target_os = "macos")))]
                {
                    use std::io::IsTerminal;
                    if should_block_terminal_editor_in_gui(
                        &settings.editor,
                        std::io::stdin().is_terminal(),
                    ) {
                        onomedit_core::debug_warn!(
                            "gui.plan",
                            "editor_blocked reason=terminal_only_no_tty editor={:?}",
                            settings.editor
                        );
                        return Err(terminal_editor_blocked_message(language, &settings.editor));
                    }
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
                .finish_plan_outcome_with_logger(&session, Some(&logger))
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

    pub(crate) fn execute_confirmation(&mut self, context: &egui::Context) {
        self.execute_confirmation_with_logger(context, self.logger.clone());
    }

    pub(crate) fn execute_confirmation_with_logger(
        &mut self,
        context: &egui::Context,
        logger: RenameLogger,
    ) {
        if self.busy {
            return;
        }
        self.close_at = None;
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
        let conflicts = confirmation.unchecked_source_conflicts();
        if !conflicts.is_empty() {
            let conflict_lines: Vec<String> = confirmation
                .rows
                .iter()
                .filter(|row| conflicts.contains(&row.id))
                .map(|row| format!("{} -> {}", row.old_display, row.new_display))
                .collect();
            onomedit_core::debug_warn!(
                "gui.confirm",
                "execute_blocked reason=unchecked_source_conflict count={}",
                conflicts.len()
            );
            let message = match self.language() {
                Language::ZhCn => format!(
                    "已勾选目标与未勾选源项目冲突，已中止（未执行任何重命名）。请重新勾选冲突项或重新生成计划:\n{}",
                    conflict_lines.join("\n")
                ),
                Language::EnUs => format!(
                    "Checked targets conflict with unchecked source items; operation aborted (no files were renamed). Re-check the conflicting items or regenerate the plan:\n{}",
                    conflict_lines.join("\n")
                ),
            };
            self.show_failure(message);
            return;
        }
        onomedit_core::debug_event!(
            "gui.confirm",
            "execute selected={} total={} template={}",
            pairs.len(),
            total_rows,
            template_plan.is_some()
        );
        self.pending_add_status = None;
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_pending = false;
        self.busy = true;
        let language = self.language();
        self.status = language.text("后台线程：正在执行重命名…").to_owned();
        self.spawn_busy_worker(context, move |_sender, _repaint| {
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

    pub(crate) fn open_history(&mut self) {
        let logger = self.logger.clone();
        self.open_history_from(&logger);
    }

    pub(crate) fn open_history_from(&mut self, logger: &RenameLogger) {
        if self.busy {
            return;
        }
        self.close_at = None;
        self.pending_add_status = None;
        let last_entries = logger.read_last();
        let history_entries = logger.read_history();
        onomedit_core::debug_event!(
            "gui.history",
            "open last={} history={}",
            last_entries.len(),
            history_entries.len()
        );
        self.view = View::History(HistoryViewState {
            last_entries,
            history_entries,
            show_all_history: false,
            search: String::new(),
        });
    }

    pub(crate) fn restore_last(&mut self) {
        if self.busy {
            return;
        }
        let logger = self.logger.clone();
        self.restore_last_from(&logger);
    }

    pub(crate) fn restore_last_from(&mut self, logger: &RenameLogger) {
        self.close_at = None;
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

    pub(crate) fn request_clear_history(&mut self) {
        if !self.busy {
            self.close_at = None;
            onomedit_core::debug_event!("gui.history", "clear_request");
            self.pending_add_status = None;
            self.view = View::ClearHistoryConfirm;
        }
    }

    pub(crate) fn cancel_clear_history(&mut self) {
        self.close_at = None;
        onomedit_core::debug_event!("gui.history", "clear_cancel");
        self.pending_add_status = None;
        self.view = View::Main;
        self.status = self.language().text("已取消清空历史").to_owned();
    }

    pub(crate) fn confirm_clear_history(&mut self, logger: &RenameLogger) {
        self.close_at = None;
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

    pub(crate) fn execute_restore(&mut self, context: &egui::Context, snapshot: RestoreSnapshot) {
        self.execute_restore_with_logger(context, snapshot, self.logger.clone());
    }

    pub(crate) fn execute_restore_with_logger(
        &mut self,
        context: &egui::Context,
        snapshot: RestoreSnapshot,
        logger: RenameLogger,
    ) {
        if self.busy {
            return;
        }
        self.close_at = None;
        self.pending_add_status = None;
        self.refresh_generation = self.refresh_generation.wrapping_add(1);
        self.refresh_pending = false;
        onomedit_core::debug_event!(
            "gui.restore",
            "execute entries={}",
            snapshot.entries().len()
        );
        self.busy = true;
        let language = self.language();
        self.status = language.text("后台线程：正在恢复上次重命名…").to_owned();
        self.spawn_busy_worker(context, move |_sender, _repaint| {
            let result = restore_snapshot(&logger, &snapshot, None)
                .map_err(|error| translate_core_message(&error.to_string(), language))?;
            Ok(WorkerEvent::Completed {
                result,
                operation: Operation::Restore,
            })
        });
    }

    pub(crate) fn open_rules(&mut self, path: &Path) {
        let presets_path = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .map(|parent| parent.join("rule_presets.json"))
            .unwrap_or_else(presets::presets_path);
        self.open_rules_with_presets(path, &presets_path);
    }

    pub(crate) fn open_rules_with_presets(&mut self, config_path: &Path, presets_path: &Path) {
        if self.busy {
            return;
        }
        self.close_at = None;
        self.pending_add_status = None;
        let language = self.language();
        match config::try_load_from(config_path) {
            Ok(current) => {
                let (store, notice) = match presets::try_load_from(presets_path) {
                    Ok(store) => (store, None),
                    Err(error) => {
                        onomedit_core::debug_warn!(
                            "gui.rules",
                            "presets_load path={} status=error error={}",
                            presets_path.display(),
                            error
                        );
                        (
                            PresetStore::default(),
                            Some((translate_core_message(&error.to_string(), language), true)),
                        )
                    }
                };
                onomedit_core::debug_event!(
                    "gui.rules",
                    "open path={} count={} presets_path={} user_presets={}",
                    config_path.display(),
                    current.auto_rules.len(),
                    presets_path.display(),
                    store.presets.len()
                );
                let mut draft =
                    RulesDraft::new_with_presets(&current, store, presets_path.to_path_buf());
                draft.has_previous_backup = presets::has_previous_backup(presets_path);
                draft.preset_notice = notice;
                self.view = View::Rules(Box::new(draft));
            }
            Err(error) => {
                onomedit_core::debug_warn!(
                    "gui.rules",
                    "open path={} status=error error={}",
                    config_path.display(),
                    error
                );
                self.status = translate_core_message(&error.to_string(), language);
            }
        }
    }

    pub(crate) fn reload_presets(&mut self) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        match presets::try_load_from(&draft.presets_path) {
            Ok(store) => {
                draft.preset_store = store;
                draft.has_previous_backup = presets::has_previous_backup(&draft.presets_path);
                draft.preset_external_change = false;
                draft.confirm_delete_preset = None;
                draft.confirm_rollback_presets = false;
                draft.preset_notice = Some((language.text("已重新加载预设库").to_owned(), false));
            }
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn toggle_preset_favorite(&mut self, id: &str) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        let mut candidate = draft.preset_store.clone();
        let entry = match candidate.toggle_favorite(id, language.code()) {
            Ok(entry) => entry,
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
                return;
            }
        };
        match presets::commit_at(candidate, &draft.presets_path, false) {
            Ok(saved) => {
                draft.preset_store = saved;
                draft.has_previous_backup = presets::has_previous_backup(&draft.presets_path);
                draft.preset_external_change = false;
                let message = match (language, entry.preset.favorite) {
                    (Language::ZhCn, true) => format!("已收藏预设: {}", entry.preset.name),
                    (Language::ZhCn, false) => format!("已取消收藏: {}", entry.preset.name),
                    (Language::EnUs, true) => format!("Favorited preset: {}", entry.preset.name),
                    (Language::EnUs, false) => {
                        format!("Removed from favorites: {}", entry.preset.name)
                    }
                };
                draft.preset_notice = Some((message, false));
            }
            Err(PresetError::ExternalChange) => {
                draft.preset_external_change = true;
                draft.preset_notice = Some((
                    translate_core_message(&PresetError::ExternalChange.to_string(), language),
                    true,
                ));
            }
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn save_current_as_preset(&mut self, policy: DuplicatePolicy) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        let Some(form) = draft.save_preset_modal.as_ref() else {
            return;
        };
        let name = form.name.clone();
        let description = form.description.clone();
        let favorite = form.favorite;
        let enabled_only = form.enabled_only;

        let rules = if enabled_only {
            draft
                .config
                .auto_rules
                .iter()
                .filter(|rule| rule.enabled)
                .cloned()
                .collect()
        } else {
            draft.config.auto_rules.clone()
        };

        let mut candidate = draft.preset_store.clone();
        let outcome = match candidate.save_user_preset(
            &name,
            &description,
            rules,
            favorite,
            policy.clone(),
        ) {
            Ok(outcome) => outcome,
            Err(PresetError::DuplicateName(_)) if policy == DuplicatePolicy::Reject => {
                if let Some(form) = draft.save_preset_modal.as_mut() {
                    form.duplicate_conflict = true;
                }
                draft.preset_notice = None;
                return;
            }
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
                return;
            }
        };

        match presets::commit_at(candidate, &draft.presets_path, outcome.overwritten) {
            Ok(saved) => {
                draft.preset_store = saved;
                draft.has_previous_backup = presets::has_previous_backup(&draft.presets_path);
                draft.preset_external_change = false;
                draft.save_preset_modal = None;
                let saved_name = &outcome.preset.name;
                let message = if outcome.overwritten {
                    match language {
                        Language::ZhCn => format!("已覆盖预设: {saved_name}"),
                        Language::EnUs => format!("Overwrote preset: {saved_name}"),
                    }
                } else if outcome.renamed_from.is_some() {
                    match language {
                        Language::ZhCn => format!("已另存为副本: {saved_name}"),
                        Language::EnUs => format!("Saved as copy: {saved_name}"),
                    }
                } else {
                    match language {
                        Language::ZhCn => format!("已保存预设: {saved_name}"),
                        Language::EnUs => format!("Saved preset: {saved_name}"),
                    }
                };
                draft.preset_notice = Some((message, false));
            }
            Err(PresetError::ExternalChange) => {
                draft.preset_external_change = true;
                draft.preset_notice = Some((
                    translate_core_message(&PresetError::ExternalChange.to_string(), language),
                    true,
                ));
            }
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn delete_user_preset(&mut self, id: &str) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        let mut candidate = draft.preset_store.clone();
        let deleted = match candidate.delete_user_preset(id, language.code()) {
            Ok(deleted) => deleted,
            Err(error) => {
                draft.confirm_delete_preset = None;
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
                return;
            }
        };
        match presets::commit_at(candidate, &draft.presets_path, true) {
            Ok(saved) => {
                draft.preset_store = saved;
                draft.has_previous_backup = presets::has_previous_backup(&draft.presets_path);
                draft.preset_external_change = false;
                draft.confirm_delete_preset = None;
                let message = match language {
                    Language::ZhCn => format!("已删除预设: {}", deleted.name),
                    Language::EnUs => format!("Deleted preset: {}", deleted.name),
                };
                draft.preset_notice = Some((message, false));
            }
            Err(PresetError::ExternalChange) => {
                draft.preset_external_change = true;
                draft.confirm_delete_preset = None;
                draft.preset_notice = Some((
                    translate_core_message(&PresetError::ExternalChange.to_string(), language),
                    true,
                ));
            }
            Err(error) => {
                draft.confirm_delete_preset = None;
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn import_presets_from_path(&mut self, file_path: &Path) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        let mut candidate = draft.preset_store.clone();
        let report = match presets::import_from_file(&mut candidate, file_path) {
            Ok(report) => report,
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
                return;
            }
        };
        match presets::commit_at(candidate, &draft.presets_path, true) {
            Ok(saved) => {
                draft.preset_store = saved;
                draft.has_previous_backup = presets::has_previous_backup(&draft.presets_path);
                draft.preset_external_change = false;
                draft.preset_notice = Some((format_import_notice(language, &report), false));
            }
            Err(PresetError::ExternalChange) => {
                draft.preset_external_change = true;
                draft.preset_notice = Some((
                    translate_core_message(&PresetError::ExternalChange.to_string(), language),
                    true,
                ));
            }
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn export_presets_to_path(&mut self, file_path: &Path, preset_id: Option<&str>) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        let presets_to_export = match preset_id {
            Some(id) => match draft.preset_store.resolve(id, language.code()) {
                Ok(entry) => vec![entry.preset],
                Err(error) => {
                    draft.preset_notice =
                        Some((translate_core_message(&error.to_string(), language), true));
                    return;
                }
            },
            None => {
                if draft.preset_store.presets.is_empty() {
                    draft.preset_notice =
                        Some((language.text("没有可导出的自定义预设").to_owned(), true));
                    return;
                }
                draft.preset_store.presets.clone()
            }
        };

        match presets::export_to_file(file_path, &presets_to_export) {
            Ok(()) => {
                let count = presets_to_export.len();
                let message = match language {
                    Language::ZhCn => {
                        format!("已导出 {count} 个预设至 {}", file_path.display())
                    }
                    Language::EnUs => {
                        format!("Exported {count} preset(s) to {}", file_path.display())
                    }
                };
                draft.preset_notice = Some((message, false));
            }
            Err(error) => {
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn rollback_preset_store(&mut self) {
        let language = self.language();
        let View::Rules(draft) = &mut self.view else {
            return;
        };
        match presets::restore_previous_at(&draft.presets_path) {
            Ok(restored) => {
                draft.preset_store = restored;
                draft.has_previous_backup = presets::has_previous_backup(&draft.presets_path);
                draft.preset_external_change = false;
                draft.confirm_rollback_presets = false;
                draft.confirm_delete_preset = None;
                draft.preset_notice =
                    Some((language.text("已恢复到上一次预设库状态").to_owned(), false));
            }
            Err(error) => {
                draft.confirm_rollback_presets = false;
                draft.preset_notice =
                    Some((translate_core_message(&error.to_string(), language), true));
            }
        }
    }

    pub(crate) fn save_rules(&mut self, context: &egui::Context, draft: RulesDraft) {
        if self.save_rules_to(draft, &config::config_path()) {
            self.start_refresh_paths(context);
        }
    }

    pub(crate) fn save_rules_to(&mut self, draft: RulesDraft, path: &Path) -> bool {
        let language = self.language();
        match draft.finish() {
            Ok(candidate) => match config::commit_candidate_at(candidate, path) {
                Ok(saved) => {
                    onomedit_core::debug_event!(
                        "gui.rules",
                        "save status=ok count={} apply_rules={} enable_auto_rules={}",
                        saved.auto_rules.len(),
                        saved.apply_rules,
                        saved.enable_auto_rules
                    );
                    self.config = saved;
                    self.view = View::Main;
                    self.status = language.text("规则已保存").to_owned();
                    true
                }
                Err(error) => {
                    onomedit_core::debug_warn!("gui.rules", "save status=error error={}", error);
                    let error = translate_core_message(&error.to_string(), language);
                    self.status = match language {
                        Language::ZhCn => format!("保存设置失败: {error}"),
                        Language::EnUs => format!("Could not save settings: {error}"),
                    };
                    false
                }
            },
            Err(error) => {
                onomedit_core::debug_warn!("gui.rules", "validate status=error error={}", error);
                let error = translate_core_message(&error, language);
                self.status = match language {
                    Language::ZhCn => format!("设置无效: {error}"),
                    Language::EnUs => format!("Invalid settings: {error}"),
                };
                false
            }
        }
    }

    pub(crate) fn open_settings(&mut self, path: &Path) {
        if self.busy {
            return;
        }
        self.close_at = None;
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

    #[cfg(test)]
    pub(crate) fn receive_events(&mut self) {
        self.receive_events_with_context(None);
    }

    pub(crate) fn receive_events_with_context(&mut self, context: Option<&egui::Context>) {
        self.reap_finished_workers();
        let language = self.language();
        while let Ok(event) = self.receiver.try_recv() {
            match event {
                WorkerEvent::Status(status) => {
                    self.status = translate_core_message(&status, language);
                }
                WorkerEvent::ClipboardRead { generation, paths } => {
                    if self.clipboard_generation != Some(generation) {
                        continue;
                    }
                    self.clipboard_generation = None;
                    if generation == self.refresh_generation
                        && !self.busy
                        && matches!(self.view, View::Main)
                    {
                        self.add_clipboard_paths(&context.cloned().unwrap_or_default(), paths);
                    }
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
                        self.set_failure_notice(error);
                    } else {
                        onomedit_core::debug_event!(
                            "gui.refresh",
                            "failed_superseded generation={} current={}",
                            generation,
                            self.refresh_generation
                        );
                    }
                }
                WorkerEvent::QuickEditReady(state) => {
                    self.busy = false;
                    self.status = language.text("内置编辑").to_owned();
                    self.view = View::QuickEdit(*state);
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

    fn set_failure_notice(&mut self, error: String) {
        let localized = translate_core_message(&error, self.language());
        self.alert = Some(localized.clone());
        self.status = match self.language() {
            Language::ZhCn => format!("操作已中止: {localized}"),
            Language::EnUs => format!("Operation aborted: {localized}"),
        };
    }

    pub(crate) fn show_failure(&mut self, error: String) {
        self.busy = false;
        self.close_at = None;
        self.pending_add_status = None;
        self.refresh_pending = false;
        self.set_failure_notice(error);
    }

    pub(crate) fn handle_close_request(&mut self, context: &egui::Context) {
        if self.busy && context.input(|input| input.viewport().close_requested()) {
            onomedit_core::debug_event!("gui.lifecycle", "close_blocked busy=true");
            context.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.status = self
                .language()
                .text("后台操作进行中，请等待完成后再关闭窗口")
                .to_owned();
        }
    }

    fn show_top_bar(&mut self, context: &egui::Context, palette: &Palette, is_mini: bool) {
        let language = self.language();
        let bar_margin = if is_mini {
            Margin::symmetric(10, 6)
        } else {
            Margin::symmetric(16, 8)
        };
        egui::TopBottomPanel::top("top_nav_bar")
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_panel)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(bar_margin),
            )
            .show(context, |ui| {
                ui.add_enabled_ui(!self.busy, |ui| {
                    ui.horizontal(|ui| {
                        let logo_size = if is_mini { 20.0 } else { 24.0 };
                        if let Some(texture) = &self.logo_texture {
                            ui.add(
                                egui::Image::new((texture.id(), Vec2::splat(logo_size)))
                                    .corner_radius(CornerRadius::same(5)),
                            );
                        }
                        ui.label(
                            RichText::new("Onomedit")
                                .size(if is_mini { 14.5 } else { 16.5 })
                                .strong()
                                .color(palette.text_primary),
                        );

                        if is_mini {
                            theme::badge(
                                ui,
                                language.text("迷你"),
                                palette.accent,
                                palette.accent_soft,
                            );

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    ui.spacing_mut().item_spacing.x = 5.0;
                                    // Expand to full window size
                                    if top_icon_button(
                                        ui,
                                        palette,
                                        Icon::ExpandWindow,
                                        26.0,
                                        language.text("恢复标准窗口大小"),
                                    )
                                    .clicked()
                                    {
                                        self.close_at = None;
                                        self.window.resize(context, mini_view::FULL_DEFAULT_SIZE);
                                    }

                                    // Theme toggle
                                    let theme_icon = match self.theme_mode {
                                        ThemeMode::Dark => Icon::Sun,
                                        ThemeMode::Light => Icon::Moon,
                                    };
                                    if top_icon_button(
                                        ui,
                                        palette,
                                        theme_icon,
                                        26.0,
                                        language.text("切换深色 / 浅色主题"),
                                    )
                                    .clicked()
                                    {
                                        self.close_at = None;
                                        self.theme_mode = self.theme_mode.toggled();
                                        context.request_repaint();
                                    }

                                    if !matches!(self.view, View::Main) {
                                        if ui.button(language.text("返回")).clicked() {
                                            self.close_at = None;
                                            self.view = View::Main;
                                        }
                                    } else {
                                        ui.menu_button(language.text("更多"), |ui| {
                                            if ui.button(language.text("自动规则")).clicked() {
                                                self.open_rules(&config::config_path());
                                                ui.close();
                                            }
                                            if ui.button(language.text("历史")).clicked() {
                                                self.open_history();
                                                ui.close();
                                            }
                                            if ui.button(language.text("恢复上次")).clicked() {
                                                self.restore_last();
                                                ui.close();
                                            }
                                            if ui.button(language.text("设置")).clicked() {
                                                self.open_settings(&config::config_path());
                                                ui.close();
                                            }
                                            ui.separator();
                                            if ui
                                                .button(language.text("恢复标准窗口大小"))
                                                .clicked()
                                            {
                                                self.close_at = None;
                                                self.window
                                                    .resize(context, mini_view::FULL_DEFAULT_SIZE);
                                                ui.close();
                                            }
                                        });
                                    }
                                },
                            );
                        } else {
                            ui.label(
                                RichText::new(format!("vR{}", env!("CARGO_PKG_VERSION")))
                                    .small()
                                    .color(palette.text_muted),
                            );

                            ui.add_space(12.0);
                            ui.separator();
                            ui.add_space(6.0);

                            // Primary workspace navigation tabs (clicking an already-active tab is a no-op
                            // so unsaved drafts or active filters are not silently discarded)
                            let is_main = matches!(self.view, View::Main);
                            let is_quick_edit = matches!(self.view, View::QuickEdit(_));
                            let is_rules = matches!(self.view, View::Rules(_));
                            let is_history = matches!(
                                self.view,
                                View::History(_)
                                    | View::RestoreConfirm(_)
                                    | View::ClearHistoryConfirm
                            );
                            let is_settings = matches!(self.view, View::Settings(_));

                            if nav_tab(ui, palette, language.text("文件"), is_main || is_quick_edit)
                                .clicked()
                                && !is_main
                                && !is_quick_edit
                            {
                                self.close_at = None;
                                self.view = View::Main;
                            }
                            if nav_tab(ui, palette, language.text("自动规则"), is_rules).clicked()
                                && !is_rules
                            {
                                self.open_rules(&config::config_path());
                            }
                            if nav_tab(ui, palette, language.text("历史"), is_history).clicked()
                                && !is_history
                            {
                                self.open_history();
                            }
                            if nav_tab(ui, palette, language.text("设置"), is_settings).clicked()
                                && !is_settings
                            {
                                self.open_settings(&config::config_path());
                            }

                            // Right-aligned quick utility actions
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    // Theme toggle button
                                    let icon = match self.theme_mode {
                                        ThemeMode::Dark => Icon::Sun,
                                        ThemeMode::Light => Icon::Moon,
                                    };
                                    if top_icon_button(
                                        ui,
                                        palette,
                                        icon,
                                        28.0,
                                        language.text("切换深色 / 浅色主题"),
                                    )
                                    .clicked()
                                    {
                                        self.close_at = None;
                                        self.theme_mode = self.theme_mode.toggled();
                                        context.request_repaint();
                                    }

                                    // Snap into compact mini window
                                    if top_icon_button(
                                        ui,
                                        palette,
                                        Icon::MiniWindow,
                                        28.0,
                                        language.text("切换迷你窗口"),
                                    )
                                    .clicked()
                                    {
                                        self.close_at = None;
                                        self.window.resize(context, mini_view::MINI_DEFAULT_SIZE);
                                    }

                                    if ui.button(language.text("恢复上次")).clicked() {
                                        self.restore_last();
                                    }
                                },
                            );
                        }
                    });
                });
            });
    }
}

fn top_icon_button(
    ui: &mut egui::Ui,
    palette: &Palette,
    icon: Icon,
    size: f32,
    tooltip: &str,
) -> egui::Response {
    let (btn_rect, btn_resp) = ui.allocate_exact_size(Vec2::splat(size), egui::Sense::click());
    let hovered = btn_resp.hovered();
    ui.painter().rect_filled(
        btn_rect,
        CornerRadius::same(7),
        if hovered {
            palette.bg_hover
        } else {
            palette.bg_elevated
        },
    );
    ui.painter().rect_stroke(
        btn_rect,
        CornerRadius::same(7),
        Stroke::new(1.0_f32, palette.border),
        egui::StrokeKind::Inside,
    );
    paint_icon(
        ui.painter(),
        btn_rect.shrink(5.5),
        icon,
        palette.accent,
        1.6,
    );
    btn_resp.on_hover_text(tooltip)
}

fn nav_tab(ui: &mut egui::Ui, palette: &Palette, label: &str, active: bool) -> egui::Response {
    let text = if active {
        RichText::new(label).color(palette.accent).strong()
    } else {
        RichText::new(label).color(palette.text_secondary)
    };
    let button = egui::Button::new(text)
        .fill(if active {
            palette.accent_soft
        } else {
            Color32::TRANSPARENT
        })
        .stroke(if active {
            Stroke::new(1.0_f32, palette.accent.linear_multiply(0.5))
        } else {
            Stroke::NONE
        })
        .corner_radius(CornerRadius::same(7))
        .min_size(Vec2::new(56.0, 26.0));
    ui.add(button)
}

impl eframe::App for OnomeditApp {
    fn update(&mut self, context: &egui::Context, _frame: &mut eframe::Frame) {
        self.window.update(context);
        if let Some(mode) = self.pending_titlebar_refresh.take()
            && !theme::refresh_windows_titlebar(mode)
        {
            self.pending_titlebar_refresh = Some(mode);
        }
        if self.applied_theme != Some(self.theme_mode) {
            theme::apply_theme(context, self.theme_mode);
            self.applied_theme = Some(self.theme_mode);
            // Refresh the native Win10 title bar on the next frame, right after egui-winit
            // finishes applying `ViewportCommand::SetTheme` to the window handle.
            self.pending_titlebar_refresh = Some(self.theme_mode);
            context.request_repaint();
        }
        let palette = self.palette();
        let is_mini = mini_view::is_mini_viewport(context.screen_rect().size());

        self.receive_events_with_context(Some(context));
        self.handle_close_request(context);
        self.handle_dropped_files(context);
        if self.busy || self.refresh_pending || self.clipboard_pending() {
            context.request_repaint_after(Duration::from_millis(100));
        }
        if self.busy {
            self.close_at = None;
        } else if self
            .close_at
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.close_at = None;
            onomedit_core::debug_event!("gui.lifecycle", "exit_after_triggered");
            context.send_viewport_cmd(egui::ViewportCommand::Close);
        } else if let Some(deadline) = self.close_at {
            context.request_repaint_after(deadline.saturating_duration_since(Instant::now()));
        }

        self.show_top_bar(context, &palette, is_mini);

        egui::TopBottomPanel::bottom("status_bar")
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_panel)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .inner_margin(if is_mini {
                        Margin::symmetric(10, 5)
                    } else {
                        Margin::symmetric(16, 6)
                    }),
            )
            .exact_height(if is_mini { 28.0 } else { 34.0 })
            .show(context, |ui| {
                ui.horizontal_centered(|ui| {
                    if self.busy || self.refresh_pending || self.clipboard_pending() {
                        ui.spinner();
                    } else {
                        let dot_color = if is_error_status(&self.status) {
                            palette.danger
                        } else {
                            palette.accent
                        };
                        let (rect, _) =
                            ui.allocate_exact_size(Vec2::splat(8.0), egui::Sense::hover());
                        ui.painter().circle_filled(rect.center(), 3.5, dot_color);
                    }
                    let color = if is_error_status(&self.status) {
                        palette.danger
                    } else {
                        palette.text_secondary
                    };
                    ui.add(
                        egui::Label::new(RichText::new(&self.status).color(color).small())
                            .truncate(),
                    )
                    .on_hover_text(&self.status);
                });
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(palette.bg_canvas)
                    .inner_margin(if is_mini {
                        Margin::symmetric(8, 8)
                    } else {
                        Margin::symmetric(16, 12)
                    }),
            )
            .show(context, |ui| {
                ui.add_enabled_ui(!self.busy, |ui| match self.view {
                    View::Main if is_mini => self.show_main_mini(context, ui, &palette),
                    View::Main => self.show_main(context, ui, &palette),
                    View::QuickEdit(_) => self.show_quick_edit(context, ui, &palette),
                    View::Rules(_) => self.show_rules(context, ui, &palette),
                    View::History(_) => self.show_history(ui, &palette),
                    View::Confirm(_) => self.show_confirmation(context, ui, &palette),
                    View::Settings(_) => self.show_settings(context, ui, &palette),
                    View::ClearHistoryConfirm => {
                        let logger = self.logger.clone();
                        self.show_clear_history_confirmation(ui, &logger, &palette);
                    }
                    View::RestoreConfirm(_) => self.show_restore_confirm(context, ui, &palette),
                });
            });

        self.show_drag_overlay(context, &palette);

        if let Some(message) = self.alert.clone() {
            let mut open = true;
            let mut dismiss = false;
            let language = self.language();
            let screen = context.screen_rect().size();
            let modal_width = (screen.x - 32.0).clamp(260.0, 520.0);
            let scroll_max_height = (screen.y - 130.0).clamp(90.0, 320.0);
            egui::Window::new(language.text("操作详情"))
                .collapsible(false)
                .resizable(true)
                .default_width(modal_width)
                .max_width((screen.x - 16.0).max(260.0))
                .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
                .open(&mut open)
                .show(context, |ui| {
                    egui::ScrollArea::vertical()
                        .max_height(scroll_max_height)
                        .show(ui, |ui| {
                            ui.label(
                                RichText::new(message)
                                    .monospace()
                                    .color(palette.text_primary),
                            );
                        });
                    ui.add_space(10.0);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if theme::primary_button(ui, &palette, language.text("关闭")).clicked() {
                            dismiss = true;
                        }
                    });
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

pub(crate) fn count_added_paths(before: &[PathBuf], after: &[PathBuf]) -> usize {
    let existing: HashSet<&PathBuf> = before.iter().collect();
    after.iter().filter(|path| !existing.contains(path)).count()
}

pub(crate) fn compute_shown_paths(request: &RefreshRequest) -> Vec<PathBuf> {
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

pub(crate) fn initial_status(language: Language, debug_init_warning: Option<&str>) -> String {
    match debug_init_warning {
        Some(warn) => match language {
            Language::ZhCn => format!("调试日志初始化失败（已继续运行）: {warn}"),
            Language::EnUs => format!("Debug log initialization failed (continuing): {warn}"),
        },
        None => language.text("就绪（可拖入文件或文件夹）").to_owned(),
    }
}

pub(crate) fn is_error_status(status: &str) -> bool {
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

pub(crate) fn format_result(
    language: Language,
    operation: Operation,
    result: &RenameResult,
) -> String {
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

pub(crate) fn display_path(path: &Path, base: &Path) -> String {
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

fn format_import_notice(language: Language, report: &presets::ImportReport) -> String {
    let count = report.items.len();
    let renamed: Vec<String> = report
        .items
        .iter()
        .filter(|item| item.saved_name != item.original_name)
        .map(|item| format!("{} -> {}", item.original_name, item.saved_name))
        .collect();
    let warnings: Vec<String> = report
        .items
        .iter()
        .filter(|item| !item.regex_warning_rules.is_empty())
        .map(|item| {
            let nums = item
                .regex_warning_rules
                .iter()
                .map(|n| format!("#{n}"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{} ({nums})", item.saved_name)
        })
        .collect();

    let mut message = match language {
        Language::ZhCn => format!("已导入 {count} 个预设"),
        Language::EnUs => format!("Imported {count} preset(s)"),
    };
    if !renamed.is_empty() {
        message.push_str(&match language {
            Language::ZhCn => format!("；重名已另存副本: {}", renamed.join("、")),
            Language::EnUs => format!("; saved duplicates as copies: {}", renamed.join(", ")),
        });
    }
    if !warnings.is_empty() {
        message.push_str(&match language {
            Language::ZhCn => format!("；包含无效正则警告: {}", warnings.join("、")),
            Language::EnUs => format!("; invalid regex warnings: {}", warnings.join(", ")),
        });
    }
    message
}

pub(crate) fn should_execute_without_confirmation(
    skip_confirmation: bool,
    dry_run: bool,
    has_template_plan: bool,
) -> bool {
    skip_confirmation && !dry_run && !has_template_plan
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn is_terminal_only_editor(command: &str) -> bool {
    let Ok(parts) = editor::split_command(command) else {
        return false;
    };
    if editor::is_graphical_vim(&parts) {
        return false;
    }
    let Some(executable) = parts.first() else {
        return false;
    };
    let Some(stem) = Path::new(executable)
        .file_stem()
        .and_then(|value| value.to_str())
    else {
        return false;
    };
    let normalized = stem.to_ascii_lowercase();
    if matches!(
        normalized.as_str(),
        "nano"
            | "vi"
            | "vim"
            | "gvim"
            | "mvim"
            | "nvim"
            | "micro"
            | "pico"
            | "joe"
            | "jed"
            | "hx"
            | "helix"
    ) {
        return true;
    }
    if matches!(normalized.as_str(), "emacs" | "emacsclient") {
        return parts[1..]
            .iter()
            .any(|arg| matches!(arg.as_str(), "-nw" | "--no-window-system" | "-t" | "--tty"));
    }
    false
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn should_block_terminal_editor_in_gui(editor: &str, stdin_is_terminal: bool) -> bool {
    !stdin_is_terminal && is_terminal_only_editor(editor)
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn terminal_editor_blocked_message(language: Language, editor: &str) -> String {
    match language {
        Language::ZhCn => format!(
            "当前配置的编辑器 {editor:?} 需要交互式终端，无法在无终端的图形界面中直接打开。请在设置中改用图形编辑器（如 code -w、kate、gedit），或使用“内置编辑”直接编辑。"
        ),
        Language::EnUs => format!(
            "The configured editor {editor:?} requires an interactive terminal and cannot run directly from the GUI without one. Configure a GUI editor in Settings (for example: code -w, kate, gedit) or use Quick edit instead."
        ),
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn is_linux_dbus_session_missing(dbus_addr: Option<&str>) -> bool {
    dbus_addr.is_none_or(|value| value.trim().is_empty())
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn diagnose_empty_file_dialog_with_env(
    action: &'static str,
    dbus_addr: Option<&str>,
    language: Language,
) -> Option<String> {
    if is_linux_dbus_session_missing(dbus_addr) {
        onomedit_core::debug_warn!(
            "gui.dialog",
            "file_dialog_empty action={} reason=dbus_session_missing",
            action
        );
        Some(
            language
                .text(
                    "未检测到 D-Bus 会话，系统文件对话框可能无法打开；您也可以直接拖入文件或文件夹",
                )
                .to_owned(),
        )
    } else {
        onomedit_core::debug_event!(
            "gui.dialog",
            "file_dialog_empty action={} dbus_present=true",
            action
        );
        None
    }
}

pub(crate) fn diagnose_empty_file_dialog(
    action: &'static str,
    language: Language,
) -> Option<String> {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dbus_addr = std::env::var("DBUS_SESSION_BUS_ADDRESS").ok();
        diagnose_empty_file_dialog_with_env(action, dbus_addr.as_deref(), language)
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        let _ = (action, language);
        None
    }
}
