use eframe::egui::{self, CornerRadius, Margin, RichText, Stroke};

use crate::i18n::Language;

use super::OnomeditApp;
use super::icons::{Icon, draw_inline_icon};
use super::state::View;
use super::theme::{self, Palette};

impl OnomeditApp {
    pub(crate) fn show_confirmation(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();
        let View::Confirm(confirmation) = &mut self.view else {
            return;
        };

        let total = confirmation.rows.len();
        let selected = confirmation.rows.iter().filter(|row| row.checked).count();
        let changed = confirmation
            .rows
            .iter()
            .filter(|row| row.is_changed())
            .count();
        let unchanged = total.saturating_sub(changed);
        let conflict_count = confirmation
            .rows
            .iter()
            .filter(|row| row.requested_display.is_some())
            .count();

        let mut cancel = false;
        let mut execute = false;
        let mut unchecked_conflicts = confirmation.unchecked_source_conflicts();

        // Top Header & Controls Card
        theme::card_frame(palette).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(if confirmation.dry_run {
                    language.text("重命名预览")
                } else {
                    language.text("重命名确认")
                });
                if confirmation.dry_run {
                    theme::badge(
                        ui,
                        language.text("只读，不会修改文件"),
                        palette.success,
                        palette.success_soft,
                    );
                } else if confirmation.template_plan.is_some() {
                    theme::badge(
                        ui,
                        language.text("模板计划 · 已冻结目标"),
                        palette.accent,
                        palette.accent_soft,
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if !confirmation.dry_run
                        && theme::primary_button(ui, palette, language.text("执行重命名")).clicked()
                    {
                        execute = true;
                    }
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
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                if !confirmation.dry_run {
                    if ui.button(language.text("全选")).clicked() {
                        confirmation
                            .rows
                            .iter_mut()
                            .for_each(|row| row.checked = true);
                        unchecked_conflicts = confirmation.unchecked_source_conflicts();
                    }
                    if ui.button(language.text("全不选")).clicked() {
                        confirmation
                            .rows
                            .iter_mut()
                            .for_each(|row| row.checked = false);
                        unchecked_conflicts = confirmation.unchecked_source_conflicts();
                    }
                    ui.separator();
                }

                let summary = match language {
                    Language::ZhCn => format!("共 {total} 项，已选 {selected} 项"),
                    Language::EnUs => format!("{total} items; {selected} selected"),
                };
                theme::badge(ui, &summary, palette.text_primary, palette.bg_elevated);

                let changed_badge = match language {
                    Language::ZhCn => format!("变更 {changed}"),
                    Language::EnUs => format!("Changed {changed}"),
                };
                theme::badge(ui, &changed_badge, palette.accent, palette.accent_soft);

                if unchanged > 0 {
                    let unchanged_badge = match language {
                        Language::ZhCn => format!("无变化 {unchanged}"),
                        Language::EnUs => format!("Unchanged {unchanged}"),
                    };
                    theme::badge(
                        ui,
                        &unchanged_badge,
                        palette.text_muted,
                        palette.bg_elevated,
                    );
                }
                if conflict_count > 0 {
                    let conflict_badge = match language {
                        Language::ZhCn => format!("自动编号 {conflict_count}"),
                        Language::EnUs => format!("Numbered {conflict_count}"),
                    };
                    theme::badge(ui, &conflict_badge, palette.warning, palette.warning_soft);
                }
                if !unchecked_conflicts.is_empty() {
                    let badge_text = match language {
                        Language::ZhCn => format!("未勾选冲突 {}", unchecked_conflicts.len()),
                        Language::EnUs => {
                            format!("Unchecked conflicts {}", unchecked_conflicts.len())
                        }
                    };
                    theme::badge(ui, &badge_text, palette.danger, palette.danger_soft);
                }

                let filter_id = egui::Id::new("plan_filter");
                if ui.available_width() >= 360.0 {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if !confirmation.search.is_empty() && ui.small_button("×").clicked() {
                            confirmation.search.clear();
                        }
                        ui.add_sized(
                            [170.0, 22.0],
                            egui::TextEdit::singleline(&mut confirmation.search)
                                .id(filter_id)
                                .hint_text(language.text("筛选计划…")),
                        );
                        draw_inline_icon(ui, Icon::Search, 14.0, palette.text_muted);
                        ui.checkbox(&mut confirmation.changed_only, language.text("仅显示变更"));
                    });
                } else {
                    ui.checkbox(&mut confirmation.changed_only, language.text("仅显示变更"));
                    draw_inline_icon(ui, Icon::Search, 14.0, palette.text_muted);
                    ui.add_sized(
                        [120.0, 22.0],
                        egui::TextEdit::singleline(&mut confirmation.search)
                            .id(filter_id)
                            .hint_text(language.text("筛选计划…")),
                    );
                    if !confirmation.search.is_empty() && ui.small_button("×").clicked() {
                        confirmation.search.clear();
                    }
                }
            });
        });

        ui.add_space(8.0);

        if !unchecked_conflicts.is_empty() {
            let count = unchecked_conflicts.len();
            let banner = match language {
                Language::ZhCn => format!(
                    "检测到 {count} 项已勾选目标与未勾选源项目冲突：请重新勾选冲突项，或取消后重新生成计划（执行前将阻止移动）"
                ),
                Language::EnUs => format!(
                    "{count} checked target(s) conflict with unchecked source item(s): re-check the conflicting item(s) or cancel and regenerate the plan (execution is blocked)"
                ),
            };
            egui::Frame::new()
                .fill(palette.danger_soft)
                .stroke(Stroke::new(1.0_f32, palette.danger.linear_multiply(0.55)))
                .corner_radius(CornerRadius::same(7))
                .inner_margin(Margin::symmetric(10, 6))
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(banner).color(palette.danger).strong());
                    });
                });
            ui.add_space(8.0);
        }

        let search_query = confirmation.search.trim().to_ascii_lowercase();
        let has_template = confirmation.template_plan.is_some();
        let show_diff = confirmation.config.preview.diff;
        let show_distance = confirmation.config.preview.distance;

        theme::card_frame(palette).show(ui, |ui| {
            let table_height = ui.available_height().max(60.0);
            egui::ScrollArea::both()
                .id_salt("confirmation_scroll")
                .auto_shrink([false, false])
                .max_height(table_height)
                .show(ui, |ui| {
                    egui::Grid::new("confirmation_grid")
                        .striped(true)
                        .spacing([14.0, 7.0])
                        .min_col_width(48.0)
                        .show(ui, |ui| {
                            ui.strong(language.text("执行"));
                            ui.strong(language.text("原文件名"));
                            if has_template {
                                ui.strong(language.text("编辑模板"));
                                ui.strong(language.text("请求目标"));
                                ui.strong(language.text("实际目标"));
                                ui.strong(language.text("状态"));
                            } else {
                                ui.strong(language.text("新文件名"));
                            }
                            if show_diff {
                                ui.strong(language.text("差异"));
                            }
                            if show_distance {
                                ui.strong(language.text("距离"));
                            }
                            ui.end_row();

                            for row in &mut confirmation.rows {
                                if confirmation.changed_only && !row.is_changed() {
                                    continue;
                                }
                                if !search_query.is_empty() {
                                    let matched = row
                                        .old_display
                                        .to_ascii_lowercase()
                                        .contains(&search_query)
                                        || row
                                            .new_display
                                            .to_ascii_lowercase()
                                            .contains(&search_query)
                                        || row.template_display.as_deref().is_some_and(|tpl| {
                                            tpl.to_ascii_lowercase().contains(&search_query)
                                        });
                                    if !matched {
                                        continue;
                                    }
                                }

                                let is_changed = row.is_changed();
                                let is_conflict = unchecked_conflicts.contains(&row.id);
                                let conflict_tag = match language {
                                    Language::ZhCn => "与未勾选冲突",
                                    Language::EnUs => "Conflicts with unchecked",
                                };
                                ui.push_id(("checked", row.id), |ui| {
                                    ui.add_enabled(
                                        !confirmation.dry_run,
                                        egui::Checkbox::without_text(&mut row.checked),
                                    );
                                });
                                let old_text = RichText::new(&row.old_display).monospace().color(
                                    if is_conflict {
                                        palette.danger
                                    } else if is_changed {
                                        palette.text_secondary
                                    } else {
                                        palette.text_muted
                                    },
                                );
                                let old_text = if is_conflict {
                                    old_text.strong()
                                } else {
                                    old_text
                                };
                                ui.label(old_text)
                                    .on_hover_text(row.pair.old.display().to_string());

                                if has_template {
                                    let tpl = row.template_display.as_deref().unwrap_or_default();
                                    ui.label(
                                        RichText::new(tpl).monospace().color(palette.text_muted),
                                    );

                                    let req = row.requested_display.as_deref().unwrap_or_default();
                                    ui.label(RichText::new(req).monospace().color(
                                        if row.requested_display.is_some() {
                                            palette.warning
                                        } else {
                                            palette.text_muted
                                        },
                                    ));

                                    if is_conflict {
                                        ui.horizontal(|ui| {
                                            ui.label(
                                                RichText::new(&row.new_display)
                                                    .monospace()
                                                    .color(palette.danger)
                                                    .strong(),
                                            )
                                            .on_hover_text(
                                                row.pair.requested_new.display().to_string(),
                                            );
                                            theme::badge(
                                                ui,
                                                conflict_tag,
                                                palette.danger,
                                                palette.danger_soft,
                                            );
                                        });
                                    } else {
                                        ui.label(
                                            RichText::new(&row.new_display).monospace().color(
                                                if is_changed {
                                                    palette.accent
                                                } else {
                                                    palette.text_muted
                                                },
                                            ),
                                        )
                                        .on_hover_text(
                                            row.pair.requested_new.display().to_string(),
                                        );
                                    }

                                    let status = row.template_status.as_deref().unwrap_or_default();
                                    let status_color = if is_conflict {
                                        palette.danger
                                    } else if row.requested_display.is_some() {
                                        palette.warning
                                    } else if is_changed {
                                        palette.success
                                    } else {
                                        palette.text_muted
                                    };
                                    ui.label(RichText::new(status).color(status_color));
                                } else if is_conflict {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            RichText::new(&row.new_display)
                                                .monospace()
                                                .color(palette.danger)
                                                .strong(),
                                        )
                                        .on_hover_text(
                                            row.pair.requested_new.display().to_string(),
                                        );
                                        theme::badge(
                                            ui,
                                            conflict_tag,
                                            palette.danger,
                                            palette.danger_soft,
                                        );
                                    });
                                } else {
                                    ui.label(RichText::new(&row.new_display).monospace().color(
                                        if is_changed {
                                            palette.accent
                                        } else {
                                            palette.text_muted
                                        },
                                    ))
                                    .on_hover_text(row.pair.requested_new.display().to_string());
                                }

                                if show_diff {
                                    ui.label(
                                        RichText::new(&row.diff)
                                            .monospace()
                                            .color(palette.text_secondary),
                                    );
                                }
                                if show_distance {
                                    ui.label(
                                        RichText::new(row.distance.to_string())
                                            .monospace()
                                            .color(palette.text_muted),
                                    );
                                }
                                // Must end row on the Grid's parent UI (not inside push_id).
                                ui.end_row();
                            }
                        });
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
}
