use std::path::Path;
use std::str::FromStr;

use eframe::egui::{self, RichText};
use onomedit_core::collection;
use onomedit_core::config;
use onomedit_core::path::PathType;

use crate::i18n::{ALL_LANGUAGES, Language, translate_core_message};

use super::OnomeditApp;
use super::main_view::sort_label;
use super::state::{SettingsDraft, View};
use super::theme::{self, Palette};

impl OnomeditApp {
    pub(crate) fn show_settings(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();
        let View::Settings(draft) = &mut self.view else {
            return;
        };

        let mut save_requested = false;
        let mut cancel_requested = false;
        let mut reset_requested = false;
        let mut dialog_hint: Option<String> = None;

        // Header bar
        theme::card_frame(palette).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(language.text("Onomedit 设置"));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary_button(ui, palette, language.text("保存")).clicked() {
                        save_requested = true;
                    }
                    if ui.button(language.text("重置默认")).clicked() {
                        reset_requested = true;
                    }
                    if ui.button(language.text("取消")).clicked() {
                        cancel_requested = true;
                    }
                });
            });
        });

        ui.add_space(8.0);

        let compact = ui.available_width() < 560.0;
        let col_width = if compact { 120.0 } else { 210.0 };
        let col_gap = if compact { 10.0 } else { 20.0 };
        let input_width = if compact { 135.0 } else { 240.0 };

        egui::ScrollArea::both()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .max_height(ui.available_height().max(80.0))
            .show(ui, |ui| {
                // Card 1: General & Editor
                settings_section(
                    ui,
                    palette,
                    language.text("通用与外部编辑器"),
                    |ui| {
                        egui::Grid::new("settings_general_grid")
                            .num_columns(2)
                            .spacing([col_gap, 6.0])
                            .min_col_width(col_width)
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

                                ui.label(language.text("主编辑器命令"));
                                ui.horizontal_wrapped(|ui| {
                                    ui.add(
                                        egui::TextEdit::singleline(&mut draft.config.editor)
                                            .desired_width(input_width),
                                    );
                                    if ui.button(language.text("浏览…")).clicked() {
                                        if let Some(path) = rfd::FileDialog::new().pick_file() {
                                            draft.config.editor = format_editor_path(&path);
                                        } else if let Some(hint) =
                                            super::diagnose_empty_file_dialog(
                                                "settings_browse_editor",
                                                language,
                                            )
                                        {
                                            dialog_hint = Some(hint);
                                        }
                                    }
                                    if ui.button(language.text("自动探测")).clicked() {
                                        let detected = detect_gui_editor();
                                        if !detected.is_empty() {
                                            draft.config.editor = detected;
                                        }
                                    }
                                });
                                ui.end_row();

                                ui.label(language.text("备用编辑器命令"));
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.config.editor_alt)
                                        .desired_width(input_width),
                                );
                                ui.end_row();

                                ui.label(language.text("等待超时（秒）"));
                                ui.add(
                                    egui::TextEdit::singleline(&mut draft.editor_timeout)
                                        .desired_width(100.0),
                                );
                                ui.end_row();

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
                            });
                    },
                );

                ui.add_space(8.0);

                // Card 2: Rules & Templates (placed near top so labels and checkboxes are always visible without scrolling)
                settings_section(ui, palette, language.text("规则与模板"), |ui| {
                    egui::Grid::new("settings_rules_grid")
                        .num_columns(2)
                        .spacing([col_gap, 6.0])
                        .min_col_width(col_width)
                        .show(ui, |ui| {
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
                        });
                });

                ui.add_space(8.0);

                // Card 3: Collection & Sorting
                settings_section(ui, palette, language.text("文件收集与排序"), |ui| {
                    egui::Grid::new("settings_collection_grid")
                        .num_columns(2)
                        .spacing([col_gap, 6.0])
                        .min_col_width(col_width)
                        .show(ui, |ui| {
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
                                .selected_text(sort_label(language, &draft.config.sort_by))
                                .show_ui(ui, |ui| {
                                    for value in collection::SORT_BY_CHOICES {
                                        ui.selectable_value(
                                            &mut draft.config.sort_by,
                                            value.to_owned(),
                                            sort_label(language, value),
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
                            ui.label(language.text("展开层级"));
                            ui.add(
                                egui::TextEdit::singleline(&mut draft.subdirs_depth)
                                    .desired_width(100.0),
                            );
                            ui.end_row();
                            setting_check(
                                ui,
                                language.text("遵循 Git 忽略规则"),
                                &mut draft.config.respect_gitignore,
                            );
                        });
                });

                ui.add_space(8.0);

                // Card 4: Exclusions
                settings_section(ui, palette, language.text("排除项"), |ui| {
                    egui::Grid::new("settings_exclude_grid")
                        .num_columns(2)
                        .spacing([col_gap, 6.0])
                        .min_col_width(col_width)
                        .show(ui, |ui| {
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
                        });
                });

                ui.add_space(8.0);

                // Card 5: Preview, Safety & Window
                settings_section(
                    ui,
                    palette,
                    language.text("预览、安全与窗口"),
                    |ui| {
                        egui::Grid::new("settings_misc_grid")
                            .num_columns(2)
                            .spacing([col_gap, 6.0])
                            .min_col_width(col_width)
                            .show(ui, |ui| {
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
                            });
                    },
                );
            });

        if reset_requested {
            onomedit_core::debug_event!("gui.settings", "reset_defaults");
            let reset = SettingsDraft::reset_defaults(&draft.config);
            self.view = View::Settings(reset);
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
                        self.respect_gitignore = self.config.respect_gitignore;
                        self.sort_by = self.config.sort_by.clone();
                        self.sort_reverse = self.config.sort_reverse;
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
                        };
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
                    };
                }
            }
        } else if let Some(hint) = dialog_hint {
            self.status = hint;
        }
    }
}

#[cfg(any(all(unix, not(target_os = "macos")), test))]
const LINUX_GUI_EDITOR_CANDIDATES: &[(&str, &str)] = &[
    ("code", "code -w"),
    ("codium", "codium -w"),
    ("subl", "subl -w"),
    ("kate", "kate"),
    ("gnome-text-editor", "gnome-text-editor"),
    ("gedit", "gedit"),
    ("mousepad", "mousepad"),
    ("xed", "xed"),
    ("pluma", "pluma"),
    ("geany", "geany"),
];

#[cfg(any(all(unix, not(target_os = "macos")), test))]
pub(crate) fn select_gui_editor_from_candidates<F>(
    visual: Option<&str>,
    editor: Option<&str>,
    mut command_exists: F,
    fallback: impl FnOnce() -> String,
) -> String
where
    F: FnMut(&str) -> bool,
{
    for env_value in [visual, editor].into_iter().flatten() {
        let trimmed = env_value.trim();
        if !trimmed.is_empty() && !super::is_terminal_only_editor(trimmed) {
            return trimmed.to_owned();
        }
    }
    for (binary, command) in LINUX_GUI_EDITOR_CANDIDATES {
        if command_exists(binary) {
            return (*command).to_owned();
        }
    }
    fallback()
}

#[cfg(all(unix, not(target_os = "macos")))]
fn command_exists_in_path(command: &str, path_var: Option<&std::ffi::OsStr>) -> bool {
    if command.is_empty() {
        return false;
    }
    if command.contains('/') {
        return is_executable_file(Path::new(command));
    }
    let Some(path_var) = path_var else {
        return false;
    };
    std::env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .any(|dir| is_executable_file(&dir.join(command)))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn is_executable_file(path: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(path)
        .is_ok_and(|metadata| metadata.is_file() && metadata.permissions().mode() & 0o111 != 0)
}

pub(crate) fn detect_gui_editor() -> String {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let visual = std::env::var("VISUAL").ok();
        let editor = std::env::var("EDITOR").ok();
        let path_var = std::env::var_os("PATH");
        let detected = select_gui_editor_from_candidates(
            visual.as_deref(),
            editor.as_deref(),
            |binary| command_exists_in_path(binary, path_var.as_deref()),
            config::detect_default_editor,
        );
        onomedit_core::debug_event!(
            "gui.settings",
            "detect_gui_editor platform=linux result={:?}",
            detected
        );
        detected
    }
    #[cfg(not(all(unix, not(target_os = "macos"))))]
    {
        config::detect_default_editor()
    }
}

fn settings_section(
    ui: &mut egui::Ui,
    palette: &Palette,
    title: &str,
    add_contents: impl FnOnce(&mut egui::Ui),
) {
    theme::card_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(RichText::new(title).color(palette.text_primary).strong());
        ui.add_space(4.0);
        ui.separator();
        ui.add_space(6.0);
        add_contents(ui);
    });
}

pub(crate) fn format_editor_path(path: &Path) -> String {
    let text = path.to_string_lossy();
    #[cfg(windows)]
    {
        if text
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '\'' | '"'))
        {
            format!("\"{}\"", text.replace('"', "\"'\"'\""))
        } else {
            text.into_owned()
        }
    }
    #[cfg(not(windows))]
    {
        if text
            .chars()
            .any(|ch| ch.is_whitespace() || matches!(ch, '\'' | '"' | '\\'))
        {
            let mut quoted = String::with_capacity(text.len() + 2);
            quoted.push('"');
            for ch in text.chars() {
                if matches!(ch, '\\' | '"') {
                    quoted.push('\\');
                }
                quoted.push(ch);
            }
            quoted.push('"');
            quoted
        } else {
            text.into_owned()
        }
    }
}

fn setting_check(ui: &mut egui::Ui, label: &str, value: &mut bool) {
    setting_check_enabled(ui, label, value, true);
}

fn setting_check_enabled(ui: &mut egui::Ui, label: &str, value: &mut bool, enabled: bool) {
    ui.add_enabled(enabled, egui::Label::new(label));
    ui.add_enabled(enabled, egui::Checkbox::without_text(value));
    ui.end_row();
}
