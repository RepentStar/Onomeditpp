use std::path::PathBuf;
use std::str::FromStr;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2, text::LayoutJob};
use onomedit_core::collection;
use onomedit_core::path::{PathItem, PathType};

use crate::i18n::Language;

use super::icons::{Icon, draw_inline_icon, paint_dashed_rect, paint_icon};
use super::theme::{self, Palette};
use super::{OnomeditApp, display_path};

impl OnomeditApp {
    pub(crate) fn show_main(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();

        // Compact Input & Options Toolbar Card
        theme::card_frame(palette).show(ui, |ui| {
            // Row 1: File source actions
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                if theme::tinted_button(ui, palette, language.text("添加文件…")).clicked() {
                    self.close_at = None;
                    if let Some(paths) = rfd::FileDialog::new().pick_files() {
                        onomedit_core::debug_event!(
                            "gui.action",
                            "add_files picked={}",
                            paths.len()
                        );
                        self.add_paths_async(context, paths);
                    } else if let Some(hint) =
                        super::diagnose_empty_file_dialog("main_add_files", language)
                    {
                        self.status = hint;
                    }
                }
                if ui.button(language.text("添加文件夹…")).clicked() {
                    self.close_at = None;
                    if let Some(path) = rfd::FileDialog::new().pick_folder() {
                        onomedit_core::debug_event!(
                            "gui.action",
                            "add_folder path={}",
                            path.display()
                        );
                        self.add_paths_async(context, [path]);
                    } else if let Some(hint) =
                        super::diagnose_empty_file_dialog("main_add_folder", language)
                    {
                        self.status = hint;
                    }
                }
                if ui.button(language.text("从剪贴板")).clicked() {
                    self.start_clipboard_read(context);
                }
                ui.add_enabled_ui(
                    !self.raw_paths.is_empty() || self.clipboard_pending(),
                    |ui| {
                        if theme::soft_danger_button(ui, palette, language.text("清空")).clicked()
                        {
                            self.clear_paths();
                        }
                    },
                );

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Quick gitignore indicator pill
                    let gitignore_label = if self.config.respect_gitignore {
                        language.text("Git 忽略：开")
                    } else {
                        language.text("Git 忽略：关")
                    };
                    let (fg, bg) = if self.config.respect_gitignore {
                        (palette.accent, palette.accent_soft)
                    } else {
                        (palette.text_muted, palette.bg_elevated)
                    };
                    let pill = egui::Button::new(RichText::new(gitignore_label).color(fg).small())
                        .fill(bg)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(6));
                    if ui
                        .add(pill)
                        .on_hover_text(language.text("点击切换本次会话的 .gitignore 过滤"))
                        .clicked()
                    {
                        self.config.respect_gitignore = !self.config.respect_gitignore;
                        self.start_refresh_paths(context);
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            // Row 2: Path type segmented pills + Subfolder expansion + Sort
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                ui.label(
                    RichText::new(language.text("路径类型:"))
                        .color(palette.text_secondary)
                        .strong(),
                );
                let previous_path_type = self.path_type;
                egui::Frame::new()
                    .fill(palette.bg_panel)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for value in PathType::ALL {
                                let path_type =
                                    PathType::from_str(value).expect("static path type");
                                let active = self.path_type == path_type;
                                let text = if active {
                                    RichText::new(value).color(palette.accent_fg).strong()
                                } else {
                                    RichText::new(value).color(palette.text_secondary)
                                };
                                let btn = egui::Button::new(text)
                                    .fill(if active {
                                        palette.accent
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(5))
                                    .min_size(Vec2::new(46.0, 22.0));
                                let hint = path_type_hint(language, path_type);
                                if ui.add(btn).on_hover_text(hint).clicked() {
                                    self.path_type = path_type;
                                }
                            }
                        });
                    });
                if self.path_type != previous_path_type {
                    onomedit_core::debug_event!(
                        "gui.action",
                        "path_type_changed from={} to={}",
                        previous_path_type,
                        self.path_type
                    );
                }

                ui.separator();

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
                ui.add_enabled_ui(self.expand_subdirs, |ui| {
                    ui.label(RichText::new(language.text("层级:")).color(palette.text_secondary));
                    if ui
                        .add(egui::DragValue::new(&mut self.depth).range(0..=99))
                        .changed()
                    {
                        onomedit_core::debug_event!(
                            "gui.action",
                            "depth_changed value={}",
                            self.depth
                        );
                        self.start_refresh_paths(context);
                    }
                });

                ui.separator();

                ui.label(RichText::new(language.text("排序:")).color(palette.text_secondary));
                let previous_sort = self.config.sort_by.clone();
                egui::ComboBox::from_id_salt("main_sort_by")
                    .width(86.0)
                    .selected_text(sort_label(language, &self.config.sort_by))
                    .show_ui(ui, |ui| {
                        for value in collection::SORT_BY_CHOICES {
                            ui.selectable_value(
                                &mut self.config.sort_by,
                                value.to_owned(),
                                sort_label(language, value),
                            );
                        }
                    });
                if self.config.sort_by != previous_sort {
                    self.config.legacy_values.remove("sort_by");
                    self.start_refresh_paths(context);
                }
                let dir_label = if self.config.sort_reverse {
                    language.text("降序")
                } else {
                    language.text("升序")
                };
                if ui
                    .button(RichText::new(dir_label).small())
                    .on_hover_text(language.text("切换正序 / 倒序"))
                    .clicked()
                {
                    self.config.sort_reverse = !self.config.sort_reverse;
                    self.start_refresh_paths(context);
                }
            });
        });

        ui.add_space(8.0);

        // Bottom Action Dock placed via TopBottomPanel::bottom inside this UI so it dynamically
        // adapts to 1-row or 2-row wrapping without ever clipping against the status bar.
        egui::TopBottomPanel::bottom("main_action_dock")
            .frame(egui::Frame::NONE.inner_margin(Margin {
                left: 0,
                right: 0,
                top: 8,
                bottom: 0,
            }))
            .show_inside(ui, |ui| {
                theme::subtle_card_frame(palette).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        // Active context pills on left
                        let editor_text = if self.config.editor.trim().is_empty() {
                            language.text("未配置编辑器").to_owned()
                        } else {
                            match language {
                                Language::ZhCn => format!("编辑器: {}", self.config.editor),
                                Language::EnUs => format!("Editor: {}", self.config.editor),
                            }
                        };
                        let editor_pill = egui::Button::new(
                            RichText::new(editor_text)
                                .color(palette.text_secondary)
                                .small(),
                        )
                        .fill(palette.bg_elevated)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(6));
                        if ui
                            .add(editor_pill)
                            .on_hover_text(language.text("点击打开设置配置编辑器"))
                            .clicked()
                        {
                            self.open_settings(&onomedit_core::config::config_path());
                        }

                        let enabled_rules = self
                            .config
                            .auto_rules
                            .iter()
                            .filter(|rule| rule.enabled)
                            .count();
                        let rules_text = match language {
                            Language::ZhCn => format!("规则: {enabled_rules} 条启用"),
                            Language::EnUs => format!("Rules: {enabled_rules} active"),
                        };
                        let rules_fg = if enabled_rules > 0
                            && self.config.apply_rules
                            && self.config.enable_auto_rules
                        {
                            palette.accent
                        } else {
                            palette.text_muted
                        };
                        let rules_pill =
                            egui::Button::new(RichText::new(rules_text).color(rules_fg).small())
                                .fill(palette.bg_elevated)
                                .stroke(Stroke::new(1.0_f32, palette.border))
                                .corner_radius(CornerRadius::same(6));
                        if ui
                            .add(rules_pill)
                            .on_hover_text(language.text("点击管理自动规则"))
                            .clicked()
                        {
                            self.open_rules(&onomedit_core::config::config_path());
                        }

                        // Right-aligned primary & secondary execution actions
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.spacing_mut().item_spacing.x = 8.0;
                            if theme::primary_button(
                                ui,
                                palette,
                                language.text("开始（打开编辑器）"),
                            )
                            .clicked()
                            {
                                self.start_plan(context, false, false);
                            }
                            if theme::tinted_button(ui, palette, language.text("内置编辑"))
                                .clicked()
                            {
                                self.open_quick_edit();
                            }
                            if ui
                                .button(language.text("直接应用规则（跳过编辑器）"))
                                .clicked()
                            {
                                self.start_plan(context, true, false);
                            }
                            if ui.button(language.text("预览（进入重命名确认）")).clicked()
                            {
                                self.start_plan(context, false, true);
                            }
                        });
                    });
                });
            });

        let list_card_height = (ui.available_height() - 26.0).max(120.0);

        let base_dir = common_base_dir(&self.shown_paths);
        let filter_query = self.list_search.trim().to_ascii_lowercase();
        let filtered_indices: Vec<usize> = self
            .shown_paths
            .iter()
            .enumerate()
            .filter(|(_, path)| {
                if filter_query.is_empty() {
                    true
                } else {
                    path.to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&filter_query)
                }
            })
            .map(|(idx, _)| idx)
            .collect();

        let mut remove_path: Option<PathBuf> = None;

        theme::card_frame(palette).show(ui, |ui| {
            ui.set_min_height(list_card_height);
            ui.set_max_height(list_card_height);

            // File list header bar
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(language.text("文件（将按此顺序写入临时文件）"))
                        .color(palette.text_primary)
                        .strong(),
                );
                let count_text = if filter_query.is_empty() {
                    match language {
                        Language::ZhCn => format!("{} 项", self.shown_paths.len()),
                        Language::EnUs => format!("{} items", self.shown_paths.len()),
                    }
                } else {
                    match language {
                        Language::ZhCn => {
                            format!("{} / {} 项", filtered_indices.len(), self.shown_paths.len())
                        }
                        Language::EnUs => {
                            format!(
                                "{} / {} items",
                                filtered_indices.len(),
                                self.shown_paths.len()
                            )
                        }
                    }
                };
                theme::badge(ui, &count_text, palette.accent, palette.accent_soft);

                if !base_dir.as_os_str().is_empty() {
                    let base_str = base_dir.display().to_string();
                    let max_base_width = (ui.available_width() - 240.0).max(40.0);
                    ui.add_sized(
                        [max_base_width, 20.0],
                        egui::Label::new(
                            RichText::new(format!("· {base_str}"))
                                .color(palette.text_muted)
                                .small(),
                        )
                        .truncate(),
                    )
                    .on_hover_text(base_str);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !self.list_search.is_empty()
                        && ui
                            .small_button("×")
                            .on_hover_text(language.text("清除筛选"))
                            .clicked()
                    {
                        self.list_search.clear();
                    }
                    ui.add_sized(
                        [180.0, 22.0],
                        egui::TextEdit::singleline(&mut self.list_search)
                            .id(egui::Id::new("file_filter"))
                            .hint_text(language.text("筛选文件名…")),
                    );
                    draw_inline_icon(ui, Icon::Search, 14.0, palette.text_muted);
                });
            });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            let scroll_height = ui.available_height().max(80.0);

            if self.shown_paths.is_empty() {
                self.show_empty_dropzone(context, ui, palette, scroll_height);
            } else if filtered_indices.is_empty() {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), scroll_height),
                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.label(
                            RichText::new(language.text("没有匹配当前筛选条件的文件"))
                                .color(palette.text_muted),
                        );
                    },
                );
            } else {
                let row_height = 28.0;
                egui::ScrollArea::vertical()
                    .id_salt("main_file_list_scroll")
                    .auto_shrink([false, false])
                    .max_height(scroll_height)
                    .show_rows(ui, row_height, filtered_indices.len(), |ui, row_range| {
                        for visible_idx in row_range {
                            let original_idx = filtered_indices[visible_idx];
                            let path = &self.shown_paths[original_idx];
                            let is_dir = path.is_dir();
                            let stripe = visible_idx % 2 == 1;
                            let row_bg = if stripe {
                                palette.bg_stripe
                            } else {
                                Color32::TRANSPARENT
                            };
                            let (row_rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), row_height),
                                egui::Sense::hover(),
                            );
                            if stripe {
                                ui.painter()
                                    .rect_filled(row_rect, CornerRadius::same(5), row_bg);
                            }

                            let inner_rect = row_rect.shrink2(egui::vec2(6.0, 2.0));
                            ui.scope_builder(egui::UiBuilder::new().max_rect(inner_rect), |ui| {
                                ui.horizontal_centered(|ui| {
                                    // Line index
                                    ui.add_sized(
                                        [34.0, 20.0],
                                        egui::Label::new(
                                            RichText::new(format!("{:>3}", original_idx + 1))
                                                .monospace()
                                                .color(palette.text_muted)
                                                .small(),
                                        ),
                                    );
                                    // File/Folder icon
                                    draw_inline_icon(
                                        ui,
                                        if is_dir { Icon::Folder } else { Icon::File },
                                        15.0,
                                        if is_dir { palette.folder } else { palette.file },
                                    );

                                    // Highlighted path display
                                    let rel = display_path(path, &base_dir);
                                    let job =
                                        highlighted_path_job(&rel, is_dir, self.path_type, palette);
                                    let full_display = path.display().to_string();
                                    let label_width = (ui.available_width() - 34.0).max(80.0);
                                    ui.add_sized(
                                        [label_width, 20.0],
                                        egui::Label::new(job).truncate(),
                                    )
                                    .on_hover_text(full_display);

                                    // Per-item remove button (enabled when path is directly in raw_paths)
                                    let removable = self.raw_paths.contains(path);
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            let tooltip = if removable {
                                                language.text("从列表移除")
                                            } else {
                                                language.text("此项来自已展开的文件夹")
                                            };
                                            let btn = egui::Button::new(
                                                RichText::new("×")
                                                    .color(if removable {
                                                        palette.text_muted
                                                    } else {
                                                        palette.border
                                                    })
                                                    .small(),
                                            )
                                            .fill(Color32::TRANSPARENT)
                                            .stroke(Stroke::NONE)
                                            .min_size(Vec2::new(22.0, 20.0));
                                            if ui
                                                .add_enabled(removable, btn)
                                                .on_hover_text(tooltip)
                                                .clicked()
                                            {
                                                remove_path = Some(path.clone());
                                            }
                                        },
                                    );
                                });
                            });
                        }
                    });
            }
        });

        if let Some(path) = remove_path {
            self.remove_raw_path(context, &path);
        }
    }

    fn show_empty_dropzone(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
        height: f32,
    ) {
        let language = self.language();
        let (zone_rect, _) = ui.allocate_exact_size(
            Vec2::new(ui.available_width(), height),
            egui::Sense::hover(),
        );
        let dashed_rect = zone_rect.shrink(14.0);
        ui.painter()
            .rect_filled(dashed_rect, CornerRadius::same(12), palette.bg_panel);
        paint_dashed_rect(
            ui.painter(),
            dashed_rect,
            Stroke::new(1.5_f32, palette.border_strong),
            8.0,
            6.0,
        );

        let title = RichText::new(language.text("拖入文件/文件夹，或使用上方按钮添加"))
            .size(15.0)
            .color(palette.text_primary)
            .strong();
        let hint = RichText::new(
            language.text("支持在外部编辑器或内置编辑器中批量修改名称、应用规则与安全恢复"),
        )
        .color(palette.text_muted)
        .small();
        let buttons = |ui: &mut egui::Ui| {
            [
                theme::primary_button(ui, palette, language.text("添加文件…")),
                ui.button(language.text("添加文件夹…")),
                ui.button(language.text("从剪贴板")),
            ]
        };

        // Reserve the measured button row first, then fit the optional content above it.
        let inner = dashed_rect.shrink(10.0);
        let mut measure = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .sizing_pass()
                .invisible(),
        );
        let gap = ui.spacing().item_spacing.y;
        let row = measure.horizontal(buttons).response.rect.size();
        let title_height = measure.label(title.clone()).rect.height() + gap;
        let hint_height = measure.label(hint.clone()).rect.height() + gap;
        let mut height = row.y;
        let show_title = height + title_height <= inner.height();
        if show_title {
            height += title_height;
        }
        let show_hint = show_title && height + hint_height <= inner.height();
        if show_hint {
            height += hint_height;
        }
        let icon_size = (inner.height() - height - gap).min(38.0);
        if icon_size >= 20.0 {
            height += icon_size + gap;
        }

        let mut content = ui.new_child(
            egui::UiBuilder::new()
                .max_rect(inner)
                .layout(egui::Layout::top_down(egui::Align::Center)),
        );
        content.add_space((inner.height() - height).max(0.0) * 0.5);
        if icon_size >= 20.0 {
            let (rect, _) =
                content.allocate_exact_size(Vec2::splat(icon_size), egui::Sense::hover());
            paint_icon(
                content.painter(),
                rect,
                Icon::UploadDrop,
                palette.accent,
                2.2,
            );
        }
        if show_title {
            content.label(title);
        }
        if show_hint {
            content.label(hint);
        }
        let [files, folder, clipboard] = content
            .allocate_ui_with_layout(
                row,
                egui::Layout::left_to_right(egui::Align::Center),
                buttons,
            )
            .inner;
        if files.clicked() {
            self.close_at = None;
            if let Some(paths) = rfd::FileDialog::new().pick_files() {
                onomedit_core::debug_event!("gui.action", "add_files picked={}", paths.len());
                self.add_paths_async(context, paths);
            } else if let Some(hint) =
                super::diagnose_empty_file_dialog("empty_add_files", language)
            {
                self.status = hint;
            }
        }
        if folder.clicked() {
            self.close_at = None;
            if let Some(path) = rfd::FileDialog::new().pick_folder() {
                onomedit_core::debug_event!("gui.action", "add_folder path={}", path.display());
                self.add_paths_async(context, [path]);
            } else if let Some(hint) =
                super::diagnose_empty_file_dialog("empty_add_folder", language)
            {
                self.status = hint;
            }
        }
        if clipboard.clicked() {
            self.start_clipboard_read(context);
        }
    }

    pub(crate) fn show_drag_overlay(&self, context: &egui::Context, palette: &Palette) {
        if self.busy || !matches!(self.view, super::state::View::Main) {
            return;
        }
        let hovered_count = context.input(|input| input.raw.hovered_files.len());
        if hovered_count == 0 {
            return;
        }
        let language = self.language();
        let screen = context.screen_rect();
        let layer_id = egui::LayerId::new(egui::Order::Foreground, egui::Id::new("drop_overlay"));
        let painter = context.layer_painter(layer_id);
        painter.rect_filled(
            screen,
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(15, 20, 32, 185),
        );
        let box_rect = screen.shrink(36.0);
        painter.rect_filled(box_rect, CornerRadius::same(16), palette.accent_soft);
        paint_dashed_rect(
            &painter,
            box_rect,
            Stroke::new(2.5_f32, palette.accent),
            10.0,
            7.0,
        );
        let text = match language {
            Language::ZhCn => format!("松开鼠标以添加 {hovered_count} 个项目"),
            Language::EnUs => format!("Drop to add {hovered_count} items"),
        };
        painter.text(
            box_rect.center(),
            egui::Align2::CENTER_CENTER,
            text,
            egui::FontId::proportional(20.0),
            palette.accent,
        );
    }
}

pub(crate) fn path_type_hint(language: Language, path_type: PathType) -> &'static str {
    match (language, path_type) {
        (Language::ZhCn, PathType::Stem) => "只编辑主文件名，保留扩展名（例如 photo.jpg → photo）",
        (Language::ZhCn, PathType::Name) => "编辑完整文件名含扩展名（例如 photo.jpg）",
        (Language::ZhCn, PathType::Ext) => "只编辑扩展名（例如 photo.jpg → .jpg）",
        (Language::ZhCn, PathType::Full) => "编辑完整路径，可用于批量移动文件到新目录",
        (Language::EnUs, PathType::Stem) => {
            "Edit file stem only, keeping the extension (e.g. photo.jpg → photo)"
        }
        (Language::EnUs, PathType::Name) => "Edit file name with extension (e.g. photo.jpg)",
        (Language::EnUs, PathType::Ext) => "Edit extension only (e.g. photo.jpg → .jpg)",
        (Language::EnUs, PathType::Full) => "Edit full path (allows moving files across folders)",
    }
}

pub(crate) fn sort_label(language: Language, sort_by: &str) -> &'static str {
    match (language, sort_by) {
        (Language::ZhCn, "default") => "默认",
        (Language::ZhCn, "name") => "名称",
        (Language::ZhCn, "path") => "路径",
        (Language::ZhCn, "mtime") => "修改时间",
        (Language::ZhCn, "ctime") => "创建时间",
        (Language::ZhCn, "size") => "大小",
        (Language::EnUs, "default") => "Default",
        (Language::EnUs, "name") => "Name",
        (Language::EnUs, "path") => "Path",
        (Language::EnUs, "mtime") => "Modified",
        (Language::EnUs, "ctime") => "Created",
        (Language::EnUs, "size") => "Size",
        _ => "default",
    }
}

pub(crate) fn common_base_dir(paths: &[PathBuf]) -> PathBuf {
    if paths.is_empty() {
        return PathBuf::new();
    }
    let strings: Vec<String> = paths
        .iter()
        .map(|path| path.to_string_lossy().into_owned())
        .collect();
    collection::display_base(&strings)
}

pub(crate) fn highlighted_path_job(
    relative: &str,
    is_dir: bool,
    path_type: PathType,
    palette: &Palette,
) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mono = egui::FontId::monospace(13.0);
    let muted = egui::TextFormat {
        font_id: mono.clone(),
        color: palette.text_muted,
        ..Default::default()
    };
    let active = egui::TextFormat {
        font_id: mono.clone(),
        color: palette.text_primary,
        ..Default::default()
    };
    let accent = egui::TextFormat {
        font_id: mono,
        color: palette.accent,
        ..Default::default()
    };

    if path_type == PathType::Full {
        job.append(relative, 0.0, accent);
        return job;
    }

    // Trim trailing path separators safely so UTF-8 boundaries are never violated and
    // root paths (e.g. "/" or "C:\") fall back cleanly.
    let trimmed = relative.trim_end_matches(['/', '\\']);
    if trimmed.is_empty() {
        job.append(relative, 0.0, active);
        return job;
    }
    let trailing_sep = &relative[trimmed.len()..];
    let (dir_prefix, file_name) = match trimmed.rfind(['/', '\\']) {
        Some(pos) => (&trimmed[..=pos], &trimmed[pos + 1..]),
        None => ("", trimmed),
    };

    if !dir_prefix.is_empty() {
        job.append(dir_prefix, 0.0, muted.clone());
    }

    let item = PathItem::with_directory_hint(PathBuf::from(file_name), is_dir);
    let stem = item.stem();
    let ext = item.ext();

    match path_type {
        PathType::Name => {
            job.append(file_name, 0.0, accent);
        }
        PathType::Stem => {
            if stem.is_empty() && ext.is_empty() {
                job.append(file_name, 0.0, active);
            } else {
                job.append(&stem, 0.0, active);
                if !ext.is_empty() {
                    job.append(&ext, 0.0, muted.clone());
                }
            }
        }
        PathType::Ext => {
            if stem.is_empty() && ext.is_empty() {
                job.append(file_name, 0.0, muted.clone());
            } else {
                job.append(&stem, 0.0, muted.clone());
                if !ext.is_empty() {
                    job.append(&ext, 0.0, accent);
                }
            }
        }
        PathType::Full => unreachable!(),
    }

    if !trailing_sep.is_empty() {
        job.append(trailing_sep, 0.0, muted);
    }
    job
}
