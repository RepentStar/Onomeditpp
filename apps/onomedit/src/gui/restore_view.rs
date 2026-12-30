use std::path::PathBuf;

use eframe::egui::{self, Color32, CornerRadius, Margin, RichText, Stroke, Vec2};
use onomedit_core::journal::RenameLogger;

use crate::i18n::Language;

use super::icons::{Icon, draw_inline_icon};
use super::main_view::common_base_dir;
use super::state::View;
use super::theme::{self, Palette};
use super::{OnomeditApp, display_path};

impl OnomeditApp {
    pub(crate) fn show_history(&mut self, ui: &mut egui::Ui, palette: &Palette) {
        let language = self.language();
        let View::History(state) = &mut self.view else {
            return;
        };

        let mut restore_requested = false;
        let mut clear_requested = false;
        let mut back_requested = false;

        let total_active = if state.show_all_history {
            state.history_entries.len()
        } else {
            state.last_entries.len()
        };

        // Header card
        theme::card_frame(palette).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(language.text("重命名历史"));
                let count_text = match language {
                    Language::ZhCn => format!("{total_active} 条记录"),
                    Language::EnUs => format!("{total_active} entries"),
                };
                theme::badge(ui, &count_text, palette.accent, palette.accent_soft);

                // Keep the three actions together, clear of the title and record count.
                if ui.available_size_before_wrap().x < 280.0 {
                    ui.end_row();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(language.text("返回")).clicked() {
                        back_requested = true;
                    }
                    if theme::soft_danger_button(ui, palette, language.text("清空历史")).clicked()
                    {
                        clear_requested = true;
                    }
                    if theme::primary_button(ui, palette, language.text("恢复上次")).clicked() {
                        restore_requested = true;
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                egui::Frame::new()
                    .fill(palette.bg_panel)
                    .stroke(Stroke::new(1.0_f32, palette.border))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::same(2))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 2.0;
                            for (is_all, label) in [
                                (false, language.text("最近一次")),
                                (true, language.text("全部历史")),
                            ] {
                                let active = state.show_all_history == is_all;
                                let text = if active {
                                    RichText::new(label).color(palette.accent_fg).strong()
                                } else {
                                    RichText::new(label).color(palette.text_secondary)
                                };
                                let btn = egui::Button::new(text)
                                    .fill(if active {
                                        palette.accent
                                    } else {
                                        Color32::TRANSPARENT
                                    })
                                    .stroke(Stroke::NONE)
                                    .corner_radius(CornerRadius::same(5))
                                    .min_size(Vec2::new(72.0, 22.0));
                                if ui.add(btn).clicked() {
                                    state.show_all_history = is_all;
                                }
                            }
                        });
                    });

                let filter_width = 200.0;
                let icon_size = 14.0;
                if ui.available_size_before_wrap().x
                    < filter_width + icon_size + ui.spacing().item_spacing.x
                {
                    ui.end_row();
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.add_sized(
                        [filter_width, 22.0],
                        egui::TextEdit::singleline(&mut state.search)
                            .id(egui::Id::new("history_filter"))
                            .hint_text(language.text("筛选历史…")),
                    );
                    draw_inline_icon(ui, Icon::Search, icon_size, palette.text_muted);
                });
            });
        });

        ui.add_space(8.0);

        let entries: &[(PathBuf, PathBuf)] = if state.show_all_history {
            &state.history_entries
        } else {
            &state.last_entries
        };
        let search_query = state.search.trim().to_ascii_lowercase();
        let filtered: Vec<(usize, &(PathBuf, PathBuf))> = entries
            .iter()
            .enumerate()
            .filter(|(_, (old, new))| {
                if search_query.is_empty() {
                    true
                } else {
                    old.to_string_lossy()
                        .to_ascii_lowercase()
                        .contains(&search_query)
                        || new
                            .to_string_lossy()
                            .to_ascii_lowercase()
                            .contains(&search_query)
                }
            })
            .collect();

        let all_paths: Vec<PathBuf> = entries
            .iter()
            .flat_map(|(old, new)| [old.clone(), new.clone()])
            .collect();
        let base_dir = common_base_dir(&all_paths);

        // Body card
        theme::card_frame(palette).show(ui, |ui| {
            let body_height = ui.available_height().max(60.0);
            if entries.is_empty() {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), body_height),
                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.label(
                            RichText::new(language.text("暂无历史记录")).color(palette.text_muted),
                        );
                    },
                );
            } else if filtered.is_empty() {
                ui.allocate_ui_with_layout(
                    Vec2::new(ui.available_width(), body_height),
                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                    |ui| {
                        ui.label(
                            RichText::new(language.text("没有匹配当前筛选条件的记录"))
                                .color(palette.text_muted),
                        );
                    },
                );
            } else {
                egui::ScrollArea::both()
                    .id_salt("history_scroll")
                    .auto_shrink([false, false])
                    .max_height(body_height)
                    .show(ui, |ui| {
                        egui::Grid::new("history_grid")
                            .striped(true)
                            .spacing([14.0, 7.0])
                            .min_col_width(36.0)
                            .show(ui, |ui| {
                                let col_w = if ui.available_width() < 560.0 {
                                    120.0
                                } else {
                                    280.0
                                };
                                ui.strong("#");
                                ui.horizontal(|ui| {
                                    ui.set_min_width(col_w);
                                    ui.strong(language.text("原路径"));
                                });
                                ui.label("");
                                ui.horizontal(|ui| {
                                    ui.set_min_width(col_w);
                                    ui.strong(language.text("新路径"));
                                });
                                ui.end_row();

                                for (idx, (old, new)) in &filtered {
                                    ui.label(
                                        RichText::new(format!("{}", idx + 1))
                                            .monospace()
                                            .color(palette.text_muted)
                                            .small(),
                                    );
                                    let old_rel = display_path(old, &base_dir);
                                    ui.label(
                                        RichText::new(old_rel)
                                            .monospace()
                                            .color(palette.text_secondary),
                                    )
                                    .on_hover_text(old.display().to_string());

                                    draw_inline_icon(
                                        ui,
                                        Icon::ArrowRight,
                                        13.0,
                                        palette.text_muted,
                                    );

                                    let new_rel = display_path(new, &base_dir);
                                    ui.label(
                                        RichText::new(new_rel).monospace().color(palette.accent),
                                    )
                                    .on_hover_text(new.display().to_string());
                                    ui.end_row();
                                }
                            });
                    });
            }
        });

        if restore_requested {
            self.restore_last();
        } else if clear_requested {
            self.request_clear_history();
        } else if back_requested {
            self.view = View::Main;
        }
    }

    pub(crate) fn show_restore_confirm(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let View::RestoreConfirm(snapshot) = &self.view else {
            return;
        };
        let snapshot = snapshot.clone();
        let language = self.language();
        let entries = snapshot.entries();

        let mut confirm_requested = false;
        let mut cancel_requested = false;

        // Header card
        theme::card_frame(palette).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(language.text("恢复上次"));
                theme::badge(
                    ui,
                    language.text("将按记录把文件移回原路径"),
                    palette.warning,
                    palette.warning_soft,
                );
                let summary = match language {
                    Language::ZhCn => format!("本次将恢复 {} 条记录", entries.len()),
                    Language::EnUs => format!("Entries to restore: {}", entries.len()),
                };
                theme::badge(ui, &summary, palette.text_primary, palette.bg_elevated);

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if theme::primary_button(ui, palette, language.text("确认恢复")).clicked() {
                        confirm_requested = true;
                    }
                    if ui.button(language.text("取消")).clicked() {
                        cancel_requested = true;
                    }
                });
            });
        });

        ui.add_space(8.0);

        let all_paths: Vec<PathBuf> = entries
            .iter()
            .flat_map(|(old, new)| [old.clone(), new.clone()])
            .collect();
        let base_dir = common_base_dir(&all_paths);

        // Body card
        theme::card_frame(palette).show(ui, |ui| {
            let body_height = ui.available_height().max(60.0);
            egui::ScrollArea::both()
                .id_salt("restore_confirm_scroll")
                .auto_shrink([false, false])
                .max_height(body_height)
                .show(ui, |ui| {
                    egui::Grid::new("restore_confirm_grid")
                        .striped(true)
                        .spacing([14.0, 7.0])
                        .min_col_width(36.0)
                        .show(ui, |ui| {
                            let col_w = if ui.available_width() < 560.0 {
                                120.0
                            } else {
                                280.0
                            };
                            ui.strong("#");
                            ui.horizontal(|ui| {
                                ui.set_min_width(col_w);
                                ui.strong(language.text("当前位置"));
                            });
                            ui.label("");
                            ui.horizontal(|ui| {
                                ui.set_min_width(col_w);
                                ui.strong(language.text("恢复至原路径"));
                            });
                            ui.end_row();

                            for (idx, (old, new)) in entries.iter().enumerate() {
                                ui.label(
                                    RichText::new(format!("{}", idx + 1))
                                        .monospace()
                                        .color(palette.text_muted)
                                        .small(),
                                );
                                let current_rel = display_path(new, &base_dir);
                                ui.label(
                                    RichText::new(current_rel)
                                        .monospace()
                                        .color(palette.text_secondary),
                                )
                                .on_hover_text(new.display().to_string());

                                draw_inline_icon(ui, Icon::ArrowRight, 13.0, palette.warning);

                                let target_rel = display_path(old, &base_dir);
                                ui.label(
                                    RichText::new(target_rel).monospace().color(palette.accent),
                                )
                                .on_hover_text(old.display().to_string());
                                ui.end_row();
                            }
                        });
                });
        });

        if confirm_requested {
            self.execute_restore(context, snapshot);
        } else if cancel_requested {
            onomedit_core::debug_event!("gui.restore", "cancel");
            self.view = View::Main;
        }
    }

    pub(crate) fn show_clear_history_confirmation(
        &mut self,
        ui: &mut egui::Ui,
        logger: &RenameLogger,
        palette: &Palette,
    ) -> (egui::Rect, egui::Rect) {
        let language = self.language();
        let card_width = ui.available_width().min(480.0);
        let side_margin = ((ui.available_width() - card_width) * 0.5).max(0.0);
        let top_margin = ((ui.available_height() - 180.0) * 0.35).max(16.0);

        ui.add_space(top_margin);
        let (confirm_rect, cancel_rect, confirm, cancel) = ui
            .horizontal(|ui| {
                ui.add_space(side_margin);
                ui.allocate_ui(Vec2::new(card_width, 0.0), |ui| {
                    theme::card_frame(palette)
                        .show(ui, |ui| {
                            ui.set_width((card_width - 28.0).max(120.0));
                            ui.horizontal(|ui| {
                                ui.heading(language.text("清空历史"));
                                theme::badge(
                                    ui,
                                    language.text("不可撤销"),
                                    palette.danger,
                                    palette.danger_soft,
                                );
                            });
                            ui.add_space(8.0);
                            ui.label(
                                RichText::new(
                                    language.text("确认清空历史记录及撤销数据？此操作无法撤销。"),
                                )
                                .color(palette.text_secondary),
                            );
                            ui.add_space(16.0);
                            ui.horizontal(|ui| {
                                let confirm = theme::danger_button(
                                    ui,
                                    palette,
                                    language.text("确认清空历史"),
                                );
                                let cancel = ui.button(language.text("取消"));
                                (
                                    confirm.rect,
                                    cancel.rect,
                                    confirm.clicked(),
                                    cancel.clicked(),
                                )
                            })
                            .inner
                        })
                        .inner
                })
                .inner
            })
            .inner;

        if confirm {
            self.confirm_clear_history(logger);
        } else if cancel {
            self.cancel_clear_history();
        }
        (confirm_rect, cancel_rect)
    }
}
