use eframe::egui::{
    self, CornerRadius, FontId, Margin, RichText, Stroke, TextFormat, text::LayoutJob,
};

use crate::i18n::Language;

use super::OnomeditApp;
use super::state::View;
use super::theme::{self, Palette};

impl OnomeditApp {
    pub(crate) fn show_quick_edit(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();
        let View::QuickEdit(state) = &mut self.view else {
            return;
        };

        let actual_lines = state.line_count();
        let expected_lines = state.originals.len();
        let line_count_matches = actual_lines == expected_lines;

        let mut plan_request: Option<bool> = None;
        let mut go_back = false;

        let compact_view = ui.available_width() < 560.0 || ui.available_height() < 460.0;

        // Top header card
        theme::card_frame(palette).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.heading(language.text("内置批量编辑器"));
                theme::badge(
                    ui,
                    &state.path_type.to_string(),
                    palette.accent,
                    palette.accent_soft,
                );

                let line_badge = match language {
                    Language::ZhCn => format!("{actual_lines} / {expected_lines} 行"),
                    Language::EnUs => format!("{actual_lines} / {expected_lines} lines"),
                };
                let (badge_fg, badge_bg) = if line_count_matches {
                    (palette.success, palette.success_soft)
                } else {
                    (palette.danger, palette.danger_soft)
                };
                theme::badge(ui, &line_badge, badge_fg, badge_bg);

                if !compact_view {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.spacing_mut().item_spacing.x = 8.0;
                        ui.add_enabled_ui(line_count_matches, |ui| {
                            if theme::primary_button(ui, palette, language.text("生成确认计划"))
                                .clicked()
                            {
                                plan_request = Some(false);
                            }
                        });
                        ui.add_enabled_ui(line_count_matches, |ui| {
                            if ui.button(language.text("预览计划")).clicked() {
                                plan_request = Some(true);
                            }
                        });
                        if ui.button(language.text("重置内容")).clicked() {
                            state.reset();
                        }
                        if ui.button(language.text("返回")).clicked() {
                            go_back = true;
                        }
                    });
                }
            });

            if compact_view {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(6.0, 4.0);
                    ui.add_enabled_ui(line_count_matches, |ui| {
                        if theme::primary_button(ui, palette, language.text("生成确认计划"))
                            .clicked()
                        {
                            plan_request = Some(false);
                        }
                    });
                    ui.add_enabled_ui(line_count_matches, |ui| {
                        if ui.button(language.text("预览计划")).clicked() {
                            plan_request = Some(true);
                        }
                    });
                    if ui.button(language.text("重置内容")).clicked() {
                        state.reset();
                    }
                    if ui.button(language.text("返回")).clicked() {
                        go_back = true;
                    }
                });
            }
        });

        ui.add_space(6.0);

        // Compact Tools Card (collapsible in mini/compact mode so editor retains generous height)
        let show_tools_body = |ui: &mut egui::Ui, state: &mut super::state::QuickEditState| {
            let field_w = if compact_view { 120.0 } else { 180.0 };
            // Row 1: Find & Replace
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_sized(
                    [field_w, 24.0],
                    egui::TextEdit::singleline(&mut state.find_text)
                        .hint_text(language.text("查找…")),
                );
                ui.add_sized(
                    [field_w, 24.0],
                    egui::TextEdit::singleline(&mut state.replace_text)
                        .hint_text(language.text("替换为…")),
                );
                ui.add_enabled_ui(!state.use_regex, |ui| {
                    ui.checkbox(&mut state.case_sensitive, language.text("区分大小写"));
                });
                ui.checkbox(&mut state.use_regex, language.text("正则"));
                if ui.button(language.text("全部替换")).clicked() {
                    state.apply_find_replace(language);
                }
            });

            if let Some(err) = &state.inline_error {
                ui.add_space(2.0);
                ui.label(RichText::new(err).color(palette.danger).small());
            }

            ui.add_space(4.0);

            // Row 2: Prefix & Suffix
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add_sized(
                    [field_w, 24.0],
                    egui::TextEdit::singleline(&mut state.prefix_text)
                        .hint_text(language.text("前缀…")),
                );
                ui.add_sized(
                    [field_w, 24.0],
                    egui::TextEdit::singleline(&mut state.suffix_text)
                        .hint_text(language.text("后缀…")),
                );
                if ui.button(language.text("应用前后缀")).clicked() {
                    state.apply_prefix_suffix();
                }
            });

            ui.add_space(4.0);
            ui.separator();
            ui.add_space(4.0);

            // Row 3: Quick template chips
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    RichText::new(language.text("快捷模板:"))
                        .color(palette.text_secondary)
                        .small()
                        .strong(),
                );

                if template_chip(ui, palette, "${seq(width=3)}")
                    .on_hover_text(language.text("在每行末尾追加 3 位递增序号（如 -001、-002）"))
                    .clicked()
                {
                    state.append_to_all_lines("-${seq(width=3)}");
                }
                if template_chip(ui, palette, "${date(mtime, \"yyyyMMdd\")}")
                    .on_hover_text(language.text("用修改日期加原主文件名替换全部行"))
                    .clicked()
                {
                    state.apply_template_to_all("${date(mtime, \"yyyyMMdd\")}-${stem}");
                }
                if template_chip(ui, palette, "${date(taken_at, \"yyyyMMdd\")}")
                    .on_hover_text(language.text(
                        "用拍摄日期加原主文件名替换全部行。无法读取 EXIF 拍摄时间时使用修改日期",
                    ))
                    .clicked()
                {
                    state.apply_template_to_all("${date(taken_at, \"yyyyMMdd\")}-${stem}");
                }
                if template_chip(ui, palette, "${upper(stem)}")
                    .on_hover_text(language.text("将全部行设为大写主文件名模板"))
                    .clicked()
                {
                    state.apply_template_to_all("${upper(stem)}");
                }
                if template_chip(ui, palette, "${lower(stem)}")
                    .on_hover_text(language.text("将全部行设为小写主文件名模板"))
                    .clicked()
                {
                    state.apply_template_to_all("${lower(stem)}");
                }
                if template_chip(ui, palette, "${parent}-${stem}")
                    .on_hover_text(language.text("用上级目录名加原主文件名替换全部行"))
                    .clicked()
                {
                    state.apply_template_to_all("${parent}-${stem}");
                }
            });
        };

        theme::card_frame(palette).show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            if compact_view {
                egui::CollapsingHeader::new(
                    RichText::new(language.text("批量工具（查找替换 / 前后缀 / 模板）"))
                        .color(palette.text_secondary)
                        .small()
                        .strong(),
                )
                .default_open(false)
                .show(ui, |ui| {
                    show_tools_body(ui, state);
                });
            } else {
                show_tools_body(ui, state);
            }
        });

        ui.add_space(6.0);

        // Split Editor Card filling remaining height
        theme::card_frame(palette).show(ui, |ui| {
            if !line_count_matches {
                egui::Frame::new()
                    .fill(palette.danger_soft)
                    .stroke(Stroke::new(1.0_f32, palette.danger.linear_multiply(0.5)))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                RichText::new(
                                    language.text("行数与文件数不一致，请保持每行对应一项"),
                                )
                                .color(palette.danger)
                                .strong(),
                            );
                        });
                    });
                ui.add_space(6.0);
            }

            let scroll_height = ui.available_height().max(60.0);
            let compact = ui.available_width() < 540.0;
            let rows = state.originals.len().max(if compact { 6 } else { 10 });
            let originals_job = build_originals_job(&state.originals, palette);

            egui::ScrollArea::vertical()
                .id_salt("quick_edit_scroll")
                .auto_shrink([false, false])
                .max_height(scroll_height)
                .show(ui, |ui| {
                    if compact {
                        egui::CollapsingHeader::new(
                            RichText::new(language.text("原值（只读参考）"))
                                .color(palette.text_secondary)
                                .strong(),
                        )
                        .default_open(false)
                        .show(ui, |ui| {
                            egui::Frame::new()
                                .fill(palette.bg_panel)
                                .stroke(Stroke::new(1.0_f32, palette.border))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(originals_job);
                                });
                        });
                        ui.add_space(4.0);
                        ui.label(
                            RichText::new(language.text("新值（每行对应一项）"))
                                .color(palette.text_secondary)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::TextEdit::multiline(&mut state.buffer)
                                .code_editor()
                                .desired_width(f32::INFINITY)
                                .desired_rows(rows),
                        );
                    } else {
                        ui.columns(2, |cols| {
                            cols[0].label(
                                RichText::new(language.text("原值（只读参考）"))
                                    .color(palette.text_secondary)
                                    .strong(),
                            );
                            cols[0].add_space(4.0);
                            egui::Frame::new()
                                .fill(palette.bg_panel)
                                .stroke(Stroke::new(1.0_f32, palette.border))
                                .corner_radius(CornerRadius::same(7))
                                .inner_margin(Margin::symmetric(8, 4))
                                .show(&mut cols[0], |ui| {
                                    ui.set_min_width(ui.available_width());
                                    ui.label(originals_job);
                                });

                            cols[1].label(
                                RichText::new(language.text("新值（每行对应一项）"))
                                    .color(palette.text_secondary)
                                    .strong(),
                            );
                            cols[1].add_space(4.0);
                            cols[1].add(
                                egui::TextEdit::multiline(&mut state.buffer)
                                    .code_editor()
                                    .desired_width(f32::INFINITY)
                                    .desired_rows(rows),
                            );
                        });
                    }
                });
        });

        if let Some(dry_run) = plan_request {
            let paths = state.paths.clone();
            let path_type = state.path_type;
            let buffer = state.buffer.clone();
            let identities = state.identities.clone();
            self.start_quick_edit_plan(context, paths, path_type, identities, buffer, dry_run);
        } else if go_back {
            self.view = View::Main;
        }
    }
}

fn template_chip(ui: &mut egui::Ui, palette: &Palette, label: &str) -> egui::Response {
    let text = RichText::new(label)
        .monospace()
        .small()
        .color(palette.accent);
    let button = egui::Button::new(text)
        .fill(palette.accent_soft)
        .stroke(Stroke::new(1.0_f32, palette.accent.linear_multiply(0.45)))
        .corner_radius(CornerRadius::same(6));
    ui.add(button)
}

fn build_originals_job(originals: &[String], palette: &Palette) -> LayoutJob {
    let mut job = LayoutJob::default();
    let mono = FontId::monospace(13.0);
    let index_fmt = TextFormat {
        font_id: mono.clone(),
        color: palette.text_muted,
        ..Default::default()
    };
    let value_fmt = TextFormat {
        font_id: mono,
        color: palette.text_secondary,
        ..Default::default()
    };
    let width = originals.len().max(1).to_string().len();

    for (idx, orig) in originals.iter().enumerate() {
        if idx > 0 {
            job.append("\n", 0.0, value_fmt.clone());
        }
        job.append(&format!("{:>width$}. ", idx + 1), 0.0, index_fmt.clone());
        job.append(orig, 0.0, value_fmt.clone());
    }
    job
}
