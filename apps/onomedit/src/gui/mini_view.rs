use std::path::PathBuf;
use std::str::FromStr;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use onomedit_core::path::PathType;

use crate::i18n::Language;

use super::icons::{Icon, draw_inline_icon, paint_dashed_rect, paint_icon};
use super::main_view::{common_base_dir, highlighted_path_job, path_type_hint};
use super::theme::{self, Palette};
use super::{OnomeditApp, display_path};

pub(crate) const MINI_WIDTH_THRESHOLD: f32 = 760.0;
pub(crate) const MINI_HEIGHT_THRESHOLD: f32 = 520.0;
pub(crate) const MINI_DEFAULT_SIZE: [f32; 2] = [420.0, 440.0];
pub(crate) const FULL_DEFAULT_SIZE: [f32; 2] = [1020.0, 690.0];

pub(crate) fn is_mini_viewport(size: Vec2) -> bool {
    size.x < MINI_WIDTH_THRESHOLD || size.y < MINI_HEIGHT_THRESHOLD
}

impl OnomeditApp {
    pub(crate) fn show_main_mini(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();

        // Compact Top Controls Card (full-width)
        egui::Frame::new()
            .fill(palette.bg_card)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 7))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                // Row 1: Quick add actions
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                    if theme::tinted_button(ui, palette, language.text("+ 文件"))
                        .on_hover_text(language.text("添加文件…"))
                        .clicked()
                    {
                        self.close_at = None;
                        if let Some(paths) = rfd::FileDialog::new().pick_files() {
                            onomedit_core::debug_event!(
                                "gui.action",
                                "add_files picked={}",
                                paths.len()
                            );
                            self.add_paths_async(context, paths);
                        } else if let Some(hint) =
                            super::diagnose_empty_file_dialog("mini_add_files", language)
                        {
                            self.status = hint;
                        }
                    }
                    if ui
                        .button(language.text("+ 文件夹"))
                        .on_hover_text(language.text("添加文件夹…"))
                        .clicked()
                    {
                        self.close_at = None;
                        if let Some(path) = rfd::FileDialog::new().pick_folder() {
                            onomedit_core::debug_event!(
                                "gui.action",
                                "add_folder path={}",
                                path.display()
                            );
                            self.add_paths_async(context, [path]);
                        } else if let Some(hint) =
                            super::diagnose_empty_file_dialog("mini_add_folder", language)
                        {
                            self.status = hint;
                        }
                    }
                    if ui
                        .button(language.text("剪贴板"))
                        .on_hover_text(language.text("从剪贴板"))
                        .clicked()
                    {
                        self.start_clipboard_read(context);
                    }
                    if (!self.raw_paths.is_empty() || self.clipboard_pending())
                        && theme::soft_danger_button(ui, palette, language.text("清空")).clicked()
                    {
                        self.clear_paths();
                    }
                });

                ui.add_space(5.0);

                // Row 2: Compact PathType pills + Expand toggle
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    let previous_path_type = self.path_type;
                    egui::Frame::new()
                        .fill(palette.bg_panel)
                        .stroke(Stroke::new(1.0_f32, palette.border))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Margin::same(2))
                        .show(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 2.0;
                                for value in PathType::ALL {
                                    let path_type =
                                        PathType::from_str(value).expect("static path type");
                                    let active = self.path_type == path_type;
                                    let text = if active {
                                        RichText::new(value)
                                            .color(palette.accent_fg)
                                            .small()
                                            .strong()
                                    } else {
                                        RichText::new(value).color(palette.text_secondary).small()
                                    };
                                    let btn = egui::Button::new(text)
                                        .fill(if active {
                                            palette.accent
                                        } else {
                                            Color32::TRANSPARENT
                                        })
                                        .stroke(Stroke::NONE)
                                        .corner_radius(CornerRadius::same(4))
                                        .min_size(Vec2::new(38.0, 20.0));
                                    if ui
                                        .add(btn)
                                        .on_hover_text(path_type_hint(language, path_type))
                                        .clicked()
                                    {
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

                    if ui
                        .checkbox(&mut self.expand_subdirs, language.text("展开"))
                        .on_hover_text(language.text("展开子文件夹"))
                        .changed()
                    {
                        onomedit_core::debug_event!(
                            "gui.action",
                            "expand_subdirs_changed value={}",
                            self.expand_subdirs
                        );
                        self.start_refresh_paths(context);
                    }
                    if self.expand_subdirs
                        && ui
                            .add(egui::DragValue::new(&mut self.depth).range(0..=99))
                            .on_hover_text(language.text("展开层级"))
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
            });

        ui.add_space(6.0);

        // Bottom Compact Action Bar pinned dynamically so it never clips
        egui::TopBottomPanel::bottom("mini_action_dock")
            .frame(egui::Frame::NONE.inner_margin(Margin {
                left: 0,
                right: 0,
                top: 6,
                bottom: 0,
            }))
            .show_inside(ui, |ui| {
                egui::Frame::new()
                    .fill(palette.bg_panel)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(8))
                    .inner_margin(Margin::symmetric(8, 6))
                    .show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(5.0, 5.0);
                            if theme::primary_button(ui, palette, language.text("开始"))
                                .on_hover_text(language.text("开始（打开编辑器）"))
                                .clicked()
                            {
                                self.start_plan(context, false, false);
                            }
                            if theme::tinted_button(ui, palette, language.text("内置编辑"))
                                .clicked()
                            {
                                self.open_quick_edit(context);
                            }
                            if ui
                                .button(language.text("应用规则"))
                                .on_hover_text(language.text("直接应用规则（跳过编辑器）"))
                                .clicked()
                            {
                                self.start_plan(context, true, false);
                            }
                            if ui
                                .button(language.text("预览"))
                                .on_hover_text(language.text("预览（进入重命名确认）"))
                                .clicked()
                            {
                                self.start_plan(context, false, true);
                            }
                        });
                    });
            });

        // Middle Compact Drop Zone / File List filling remaining height without overflow
        let card_inner_height = (ui.available_height() - 18.0).max(56.0);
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

        egui::Frame::new()
            .fill(palette.bg_card)
            .stroke(Stroke::new(1.0_f32, palette.border))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Margin::symmetric(10, 8))
            .show(ui, |ui| {
                ui.set_min_height(card_inner_height);
                ui.set_max_height(card_inner_height);

                if self.shown_paths.is_empty() {
                    let zone_height = ui.available_height().max(80.0);
                    let (zone_rect, _) = ui.allocate_exact_size(
                        Vec2::new(ui.available_width(), zone_height),
                        egui::Sense::hover(),
                    );
                    let dashed = zone_rect.shrink(4.0);
                    ui.painter()
                        .rect_filled(dashed, CornerRadius::same(8), palette.bg_panel);
                    paint_dashed_rect(
                        ui.painter(),
                        dashed,
                        Stroke::new(1.5_f32, palette.border_strong),
                        7.0,
                        5.0,
                    );
                    ui.scope_builder(egui::UiBuilder::new().max_rect(dashed.shrink(8.0)), |ui| {
                        ui.vertical_centered(|ui| {
                            let show_hint = dashed.height() >= 92.0;
                            let content_h = if show_hint { 76.0 } else { 54.0 };
                            let pad = ((dashed.height() - content_h) * 0.42).max(2.0);
                            ui.add_space(pad);
                            let (icon_rect, _) =
                                ui.allocate_exact_size(Vec2::splat(26.0), egui::Sense::hover());
                            paint_icon(
                                ui.painter(),
                                icon_rect,
                                Icon::UploadDrop,
                                palette.accent,
                                2.0,
                            );
                            ui.add_space(4.0);
                            ui.label(
                                RichText::new(language.text("拖入文件或文件夹"))
                                    .color(palette.text_primary)
                                    .strong(),
                            );
                            if show_hint {
                                ui.label(
                                    RichText::new(language.text("拖大窗口可切换标准完整视图"))
                                        .color(palette.text_muted)
                                        .small(),
                                );
                            }
                        });
                    });
                } else {
                    // Compact list header
                    ui.horizontal(|ui| {
                        let count_text = if filter_query.is_empty() {
                            match language {
                                Language::ZhCn => format!("{} 项", self.shown_paths.len()),
                                Language::EnUs => format!("{} items", self.shown_paths.len()),
                            }
                        } else {
                            match language {
                                Language::ZhCn => {
                                    format!(
                                        "{} / {} 项",
                                        filtered_indices.len(),
                                        self.shown_paths.len()
                                    )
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

                        if ui.available_width() >= 150.0 {
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if !self.list_search.is_empty()
                                        && ui.small_button("×").clicked()
                                    {
                                        self.list_search.clear();
                                    }
                                    let search_w = (ui.available_width() - 24.0).clamp(80.0, 150.0);
                                    ui.add_sized(
                                        [search_w, 20.0],
                                        egui::TextEdit::singleline(&mut self.list_search)
                                            .id(egui::Id::new("file_filter"))
                                            .hint_text(language.text("筛选…")),
                                    );
                                    draw_inline_icon(ui, Icon::Search, 13.0, palette.text_muted);
                                },
                            );
                        }
                    });

                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(3.0);

                    let scroll_height = ui.available_height().max(50.0);
                    if filtered_indices.is_empty() {
                        ui.allocate_ui_with_layout(
                            Vec2::new(ui.available_width(), scroll_height),
                            egui::Layout::centered_and_justified(egui::Direction::TopDown),
                            |ui| {
                                ui.label(
                                    RichText::new(language.text("没有匹配当前筛选条件的文件"))
                                        .color(palette.text_muted)
                                        .small(),
                                );
                            },
                        );
                    } else {
                        let row_height = 25.0;
                        egui::ScrollArea::vertical()
                            .id_salt("mini_file_list_scroll")
                            .auto_shrink([false, false])
                            .max_height(scroll_height)
                            .show_rows(ui, row_height, filtered_indices.len(), |ui, row_range| {
                                for visible_idx in row_range {
                                    let original_idx = filtered_indices[visible_idx];
                                    let path = &self.shown_paths[original_idx];
                                    let is_dir = path.is_dir();
                                    let stripe = visible_idx % 2 == 1;
                                    let (row_rect, _) = ui.allocate_exact_size(
                                        Vec2::new(ui.available_width(), row_height),
                                        egui::Sense::hover(),
                                    );
                                    if stripe {
                                        ui.painter().rect_filled(
                                            row_rect,
                                            CornerRadius::same(4),
                                            palette.bg_stripe,
                                        );
                                    }

                                    let inner = row_rect.shrink2(egui::vec2(4.0, 1.5));
                                    ui.scope_builder(
                                        egui::UiBuilder::new().max_rect(inner),
                                        |ui| {
                                            ui.horizontal_centered(|ui| {
                                                draw_inline_icon(
                                                    ui,
                                                    if is_dir { Icon::Folder } else { Icon::File },
                                                    14.0,
                                                    if is_dir {
                                                        palette.folder
                                                    } else {
                                                        palette.file
                                                    },
                                                );
                                                let rel = display_path(path, &base_dir);
                                                let job = highlighted_path_job(
                                                    &rel,
                                                    is_dir,
                                                    self.path_type,
                                                    palette,
                                                );
                                                let full_display = path.display().to_string();
                                                let label_w =
                                                    (ui.available_width() - 28.0).max(60.0);
                                                ui.add_sized(
                                                    [label_w, 18.0],
                                                    egui::Label::new(job).truncate(),
                                                )
                                                .on_hover_text(full_display);

                                                let removable = self.raw_paths.contains(path);
                                                ui.with_layout(
                                                    egui::Layout::right_to_left(
                                                        egui::Align::Center,
                                                    ),
                                                    |ui| {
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
                                                        .min_size(Vec2::new(20.0, 18.0));
                                                        if ui
                                                            .add_enabled(removable, btn)
                                                            .on_hover_text(if removable {
                                                                language.text("从列表移除")
                                                            } else {
                                                                language
                                                                    .text("此项来自已展开的文件夹")
                                                            })
                                                            .clicked()
                                                        {
                                                            remove_path = Some(path.clone());
                                                        }
                                                    },
                                                );
                                            });
                                        },
                                    );
                                }
                            });
                    }
                }
            });

        if let Some(path) = remove_path {
            self.remove_raw_path(context, &path);
        }
    }
}
