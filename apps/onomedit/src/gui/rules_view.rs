use std::path::{Path, PathBuf};
use std::str::FromStr;

use eframe::egui::{self, AtomExt as _, CornerRadius, Margin, RichText, Stroke};
use onomedit_core::path::{PathItem, PathType};
use onomedit_core::presets::{DuplicatePolicy, PresetEntry, PresetSource};
use onomedit_core::rules::{CompiledRule, Rule, compile_rules, is_valid_regex};

use crate::i18n::Language;

use super::OnomeditApp;
use super::icons::{Icon, draw_inline_icon};
use super::state::{PresetFilter, RulesDraft, SavePresetForm, View};
use super::theme::{self, Palette};

const RULE_KINDS: [&str; 5] = ["replace", "replace_icase", "regex", "convert", "insert"];
const CONVERT_CHOICES: [&str; 7] = [
    "upper",
    "lower",
    "capitalize",
    "title",
    "fullwidth",
    "halfwidth",
    "urldecode",
];
const INSERT_POSITIONS: [&str; 2] = ["start", "end"];
const SYNTHETIC_SAMPLES: [&str; 3] = [
    "My Photo 01.JPG",
    "IMG_2025 draft.png",
    "report%20final.txt",
];

enum RuleListOp {
    Move { from: usize, to: usize },
    Duplicate(usize),
    Delete(usize),
}

struct DraggedRule(usize);

fn rule_drag_handle(ui: &mut egui::Ui, idx: usize, palette: &Palette, language: Language) {
    let (_, rect) = ui.allocate_space(egui::vec2(22.0, ui.spacing().interact_size.y));
    let handle = ui.interact(rect, egui::Id::new(("rule_drag", idx)), egui::Sense::drag());
    if handle.drag_started_by(egui::PointerButton::Primary) {
        egui::DragAndDrop::set_payload(ui.ctx(), DraggedRule(idx));
    }
    let color = if handle.hovered() || handle.dragged() {
        palette.accent
    } else {
        palette.text_muted
    };
    for y in [-5.0, 0.0, 5.0] {
        for x in [-2.5, 2.5] {
            ui.painter()
                .circle_filled(rect.center() + egui::vec2(x, y), 1.6, color);
        }
    }
    handle
        .on_hover_cursor(egui::CursorIcon::Grab)
        .on_hover_text(language.text("拖动调整规则顺序"));
}

fn rule_drop(
    ui: &egui::Ui,
    cards: &[egui::Rect],
    from: usize,
    palette: &Palette,
) -> Option<RuleListOp> {
    let source = cards.get(from)?;
    ui.painter().rect_stroke(
        *source,
        10,
        Stroke::new(1.5_f32, palette.accent),
        egui::StrokeKind::Inside,
    );
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    let bounds = cards.first()?.union(*cards.last()?);
    let pos = ui.input(|i| i.pointer.interact_pos())?;
    if !ui.rect_contains_pointer(bounds.expand2(egui::vec2(0.0, 6.0))) {
        return None;
    }

    // Use actual card heights: fields can wrap differently on narrow windows.
    let slot = cards.partition_point(|card| card.center().y < pos.y);
    let to = slot - usize::from(slot > from);
    if ui.input(|i| i.pointer.primary_released()) {
        return (from != to).then_some(RuleListOp::Move { from, to });
    }

    let clip = ui.clip_rect();
    let edge = 32.0_f32.min(clip.height() / 3.0);
    let scroll = if bounds.top() < clip.top() && pos.y < clip.top() + edge {
        clip.top() + edge - pos.y
    } else if bounds.bottom() > clip.bottom() && pos.y > clip.bottom() - edge {
        clip.bottom() - edge - pos.y
    } else {
        0.0
    };
    // Sense::drag starts on press, even if the handle is already at the edge.
    if scroll != 0.0
        && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        && origin.distance(pos) > 4.0
    {
        let dt = ui.input(|i| i.stable_dt.min(0.05));
        ui.scroll_with_delta_animation(
            egui::vec2(0.0, scroll * 16.0 * dt),
            egui::style::ScrollAnimation::none(),
        );
    }
    if from != to {
        let y = match slot {
            0 => bounds.top() - 2.0,
            n if n == cards.len() => bounds.bottom() + 2.0,
            n => (cards[n - 1].bottom() + cards[n].top()) / 2.0,
        };
        ui.painter()
            .hline(bounds.x_range(), y, Stroke::new(3.0_f32, palette.accent));
    }
    None
}

enum PresetAction {
    ToggleFavorite(String),
    SaveCurrent(DuplicatePolicy),
    DeleteUser(String),
    ImportFile(PathBuf),
    ExportFile(PathBuf, Option<String>),
    RollbackStore,
    ReloadStore,
}

fn disclosure(open: bool, label: &str) -> egui::Button<'_> {
    egui::Button::new((
        if open { "▼" } else { "▶" },
        RichText::new(label).strong().atom_shrink(true),
    ))
    .selected(open)
}

/// Returns true if the header's delete button was clicked.
fn rule_summary(
    ui: &mut egui::Ui,
    palette: &Palette,
    language: Language,
    rule: &Rule,
    expanded: &mut bool,
    is_mini: bool,
) -> bool {
    let summary = summarize_rule(language, rule);
    let show_summary = |ui: &mut egui::Ui| {
        let button = disclosure(*expanded, &summary)
            .truncate()
            .frame_when_inactive(false);
        if ui.add(button).on_hover_text(summary).clicked() {
            *expanded = !*expanded;
        }
    };
    if is_mini {
        show_summary(ui);
        return false;
    }

    // Reserve the action's actual width before truncating the summary.
    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
        let delete = theme::soft_danger_button(ui, palette, language.text("删除")).clicked();
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Center),
            show_summary,
        );
        delete
    })
    .inner
}

fn show_preview(
    ui: &mut egui::Ui,
    palette: &Palette,
    language: Language,
    draft: &mut RulesDraft,
    paths: &[PathBuf],
) {
    let available = ui.available_rect_before_wrap();
    let height = available.height();
    let open = draft
        .preview_open
        .unwrap_or(ui.available_width() >= 760.0 && height >= 500.0);
    // Bound the preview independently of wrapped filenames and the last panel size.
    let panel_limit = (height * 0.45).max(40.0);
    let panel = egui::TopBottomPanel::bottom("rules_preview_panel")
        .max_height(panel_limit)
        .frame(egui::Frame::NONE.inner_margin(Margin {
            top: 6,
            ..Margin::ZERO
        }))
        .show_inside(ui, |ui| {
            if ui
                .add(disclosure(open, language.text("实时规则预览")).truncate())
                .clicked()
            {
                draft.preview_open = Some(!open);
            }
            if !open {
                return;
            }

            let using_synthetic_samples = paths.is_empty();
            let preview_limit = if height < 340.0 {
                1
            } else if height < 460.0 {
                2
            } else {
                4
            };
            let preview_sources: Vec<(&Path, bool)> = if using_synthetic_samples {
                SYNTHETIC_SAMPLES
                    .into_iter()
                    .take(preview_limit)
                    .map(|sample| (Path::new(sample), false))
                    .collect()
            } else {
                paths
                    .iter()
                    .take(preview_limit)
                    .map(|path| (path.as_path(), path.is_dir()))
                    .collect()
            };

            let rules_active = draft.config.apply_rules && draft.config.enable_auto_rules;
            let sanitize = draft.config.safety.sanitize;
            let compiled_rules = if rules_active {
                compile_rules(&draft.config.auto_rules)
            } else {
                Vec::new()
            };

            let header_height = ui.next_widget_position().y - ui.max_rect().top() + 6.0;
            let body_height = (panel_limit - header_height).clamp(0.0, 165.0);
            egui::ScrollArea::vertical()
                .id_salt("rules_preview_scroll")
                .min_scrolled_height(body_height)
                .max_height(body_height)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if using_synthetic_samples || !rules_active {
                        ui.horizontal_wrapped(|ui| {
                            if using_synthetic_samples {
                                theme::badge(
                                    ui,
                                    language.text("示例文件名"),
                                    palette.text_muted,
                                    palette.bg_elevated,
                                );
                            }
                            if !rules_active {
                                theme::badge(
                                    ui,
                                    language.text("自动规则当前未启用"),
                                    palette.warning,
                                    palette.warning_soft,
                                );
                            }
                        });
                    }
                    for (path, is_dir) in preview_sources {
                        let (original, result) =
                            apply_rules_preview(path, is_dir, &compiled_rules, sanitize);
                        let changed = original != result;
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new(&original)
                                    .monospace()
                                    .color(palette.text_secondary),
                            );
                            draw_inline_icon(
                                ui,
                                Icon::ArrowRight,
                                13.0,
                                if changed {
                                    palette.accent
                                } else {
                                    palette.text_muted
                                },
                            );
                            ui.label(RichText::new(&result).monospace().color(if changed {
                                palette.accent
                            } else {
                                palette.text_muted
                            }));
                        });
                    }
                });
        });
    // The bottom panel starts at its previous height. Settle after a toggle or resize.
    if height > 40.0 && (panel.response.rect.bottom() - available.bottom()).abs() > 1.0 {
        ui.ctx().request_repaint();
    }
}

impl OnomeditApp {
    pub(crate) fn show_rules(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();
        let is_mini = super::mini_view::is_mini_viewport(context.screen_rect().size());
        let View::Rules(draft) = &mut self.view else {
            return;
        };

        show_preview(ui, palette, language, draft, &self.shown_paths);
        let mut added = false;
        let mut show_save_form = false;
        let mut save = false;
        let mut cancel = false;
        let mut preset_action: Option<PresetAction> = None;
        let mut dialog_hint: Option<String> = None;

        let all_entries = draft.preset_store.all_entries(language.code());
        let favorite_count = all_entries
            .iter()
            .filter(|entry| entry.preset.favorite)
            .count();

        let mut list_op: Option<RuleListOp> = None;

        let render_body = |ui: &mut egui::Ui| {
            ui.spacing_mut().item_spacing.y = 5.0;
            if ui.available_width() < 560.0 {
                ui.spacing_mut().button_padding.x = 7.0;
            }
            // Top header card
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.heading(language.text("自动规则管理"));

                    let enabled_count = draft
                        .config
                        .auto_rules
                        .iter()
                        .filter(|rule| rule.enabled)
                        .count();
                    let count_badge = match language {
                        Language::ZhCn => {
                            format!("{enabled_count} / {} 条启用", draft.config.auto_rules.len())
                        }
                        Language::EnUs => {
                            format!("{enabled_count} / {} active", draft.config.auto_rules.len())
                        }
                    };
                    theme::badge(ui, &count_badge, palette.accent, palette.accent_soft);
                });
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    if theme::primary_button(ui, palette, language.text("保存规则")).clicked() {
                        save = true;
                    }
                    if theme::tinted_button(ui, palette, language.text("添加规则")).clicked() {
                        draft.config.auto_rules.push(Rule::default());
                        draft.expanded_rules.push(true);
                        added = true;
                    }
                    if ui.button(language.text("取消")).clicked() {
                        cancel = true;
                    }
                    let mut presets_label = language.text("预设库").to_owned();
                    if favorite_count > 0 {
                        presets_label.push_str(&format!(" ★{favorite_count}"));
                    }
                    if ui
                        .add(disclosure(draft.preset_panel_open, &presets_label))
                        .on_hover_text(language.text("展开或收起常用预设与收藏面板"))
                        .clicked()
                    {
                        draft.preset_panel_open = !draft.preset_panel_open;
                    }
                    if ui
                        .add(disclosure(draft.options_open, language.text("规则选项")))
                        .clicked()
                    {
                        draft.options_open = !draft.options_open;
                    }
                });
                if !draft.config.apply_rules || !draft.config.enable_auto_rules {
                    ui.colored_label(palette.warning, language.text("自动规则当前未启用"));
                }
                if draft.options_open {
                    ui.separator();
                    ui.horizontal_wrapped(|ui| {
                        ui.checkbox(
                            &mut draft.config.apply_rules,
                            language.text("应用规则（模板与自动规则）"),
                        );
                        ui.add_enabled(
                            draft.config.apply_rules,
                            egui::Checkbox::new(
                                &mut draft.config.enable_auto_rules,
                                language.text("自动替换规则"),
                            ),
                        );
                    });
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing.x = 6.0;
                        let undo_steps = draft.undo_stack.len();
                        let undo_label = if undo_steps > 0 {
                            format!("{} ({undo_steps})", language.text("撤销套用"))
                        } else {
                            language.text("撤销套用").to_owned()
                        };
                        if ui
                            .add_enabled(undo_steps > 0, egui::Button::new(undo_label))
                            .on_hover_text(language.text("撤销上一次预设套用或清空操作"))
                            .clicked()
                            && draft.undo_last_apply()
                        {
                            draft.preset_notice =
                                Some((language.text("已撤销上一次规则套用").to_owned(), false));
                        }

                        if draft.config.auto_rules != draft.initial_rules
                            && ui
                                .button(language.text("恢复初始"))
                                .on_hover_text(language.text("恢复为打开规则管理时的规则列表"))
                                .clicked()
                            && draft.restore_initial_rules()
                        {
                            draft.preset_notice =
                                Some((language.text("已恢复为初始规则列表").to_owned(), false));
                        }

                        if !draft.config.auto_rules.is_empty()
                            && theme::soft_danger_button(ui, palette, language.text("清空"))
                                .clicked()
                            && draft.clear_all_rules()
                        {
                            draft.preset_notice = Some((
                                language.text("已清空规则列表（可撤销套用）").to_owned(),
                                false,
                            ));
                        }

                        if ui
                            .add_enabled(
                                !draft.config.auto_rules.is_empty(),
                                egui::Button::new(language.text("存为预设")),
                            )
                            .clicked()
                        {
                            draft.preset_panel_open = true;
                            draft.confirm_delete_preset = None;
                            draft.confirm_rollback_presets = false;
                            draft.save_preset_modal = Some(SavePresetForm::default());
                            show_save_form = true;
                        }
                    });
                }
            });

            // Errors and reload actions stay accessible even with the library collapsed.
            if let Some((notice_text, is_error)) = draft.preset_notice.clone()
                && (is_error || draft.preset_external_change)
            {
                let (fg, bg, stroke) = if is_error {
                    (
                        palette.danger,
                        palette.danger_soft,
                        palette.danger.linear_multiply(0.55),
                    )
                } else {
                    (
                        palette.accent,
                        palette.accent_soft,
                        palette.accent.linear_multiply(0.5),
                    )
                };
                egui::Frame::new()
                    .fill(bg)
                    .stroke(Stroke::new(1.0_f32, stroke))
                    .corner_radius(CornerRadius::same(7))
                    .inner_margin(Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.label(RichText::new(&notice_text).color(fg).small());
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("×").clicked() {
                                draft.preset_notice = None;
                                draft.preset_external_change = false;
                            }
                            if draft.preset_external_change
                                && ui.small_button(language.text("重新加载预设库")).clicked()
                            {
                                preset_action = Some(PresetAction::ReloadStore);
                            }
                        });
                    });
                ui.add_space(6.0);
            }

            let render_presets = |ui: &mut egui::Ui, draft: &mut RulesDraft| {
                ui.set_min_width(ui.available_width());

                // Preset filters and library actions
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    for filter in [
                        PresetFilter::All,
                        PresetFilter::Favorites,
                        PresetFilter::Builtin,
                        PresetFilter::User,
                    ] {
                        let active = draft.preset_filter == filter;
                        let label = if filter == PresetFilter::Favorites && favorite_count > 0 {
                            format!(
                                "{} ({favorite_count})",
                                preset_filter_label(language, filter)
                            )
                        } else {
                            preset_filter_label(language, filter).to_owned()
                        };
                        let text = if active {
                            RichText::new(label)
                                .color(palette.accent_fg)
                                .strong()
                                .small()
                        } else {
                            RichText::new(label).color(palette.text_secondary).small()
                        };
                        let pill = egui::Button::new(text)
                            .fill(if active {
                                palette.accent
                            } else {
                                palette.bg_elevated
                            })
                            .stroke(Stroke::new(
                                1.0_f32,
                                if active {
                                    palette.accent_hover
                                } else {
                                    palette.border
                                },
                            ))
                            .corner_radius(CornerRadius::same(6));
                        if ui.add(pill).clicked() {
                            draft.preset_filter = filter;
                        }
                    }

                    // Keep import and export together when they need a second row.
                    let pair_width = [language.text("导入…"), language.text("导出…")]
                        .into_iter()
                        .map(|label| {
                            egui::WidgetText::from(label)
                                .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Button)
                                .size()
                                .x
                                .ceil()
                                + 2.0 * ui.spacing().button_padding.x
                        })
                        .sum::<f32>()
                        + ui.spacing().item_spacing.x;
                    if ui.available_size_before_wrap().x < pair_width {
                        ui.end_row();
                    }
                    if ui.button(language.text("导入…")).clicked() {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("JSON", &["json"])
                            .pick_file()
                        {
                            preset_action = Some(PresetAction::ImportFile(path));
                        } else if let Some(hint) =
                            super::diagnose_empty_file_dialog("rules_import", language)
                        {
                            dialog_hint = Some(hint);
                        }
                    }
                    if ui
                        .add_enabled(
                            !draft.preset_store.presets.is_empty(),
                            egui::Button::new(language.text("导出…")),
                        )
                        .clicked()
                    {
                        if let Some(path) = rfd::FileDialog::new()
                            .add_filter("JSON", &["json"])
                            .set_file_name("onomedit_presets.json")
                            .save_file()
                        {
                            preset_action = Some(PresetAction::ExportFile(path, None));
                        } else if let Some(hint) =
                            super::diagnose_empty_file_dialog("rules_export_all", language)
                        {
                            dialog_hint = Some(hint);
                        }
                    }
                    if draft.has_previous_backup
                        && ui.button(language.text("恢复上次预设库")).clicked()
                    {
                        draft.confirm_rollback_presets = true;
                        draft.confirm_delete_preset = None;
                        draft.save_preset_modal = None;
                    }
                });

                // Inline delete confirmation bar
                if let Some((delete_id, delete_name)) = draft.confirm_delete_preset.clone() {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(palette.danger_soft)
                        .stroke(Stroke::new(1.0_f32, palette.danger.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                let prompt = match language {
                                    Language::ZhCn => {
                                        format!("确认删除自定义预设“{delete_name}”？")
                                    }
                                    Language::EnUs => {
                                        format!("Delete custom preset \"{delete_name}\"?")
                                    }
                                };
                                ui.label(RichText::new(prompt).color(palette.danger).strong());
                            });
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(language.text("取消")).clicked() {
                                    draft.confirm_delete_preset = None;
                                }
                                if theme::danger_button(ui, palette, language.text("确认删除"))
                                    .clicked()
                                {
                                    preset_action = Some(PresetAction::DeleteUser(delete_id));
                                }
                            });
                        });
                }

                // Inline rollback confirmation bar
                if draft.confirm_rollback_presets {
                    ui.add_space(6.0);
                    egui::Frame::new()
                        .fill(palette.warning_soft)
                        .stroke(Stroke::new(1.0_f32, palette.warning.linear_multiply(0.55)))
                        .corner_radius(CornerRadius::same(7))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(
                                    RichText::new(
                                        language
                                            .text("确认将预设库恢复到上一次保存/删除前的状态？"),
                                    )
                                    .color(palette.warning)
                                    .strong(),
                                );
                            });
                            ui.horizontal_wrapped(|ui| {
                                if ui.button(language.text("取消")).clicked() {
                                    draft.confirm_rollback_presets = false;
                                }
                                if theme::primary_button(ui, palette, language.text("确认恢复"))
                                    .clicked()
                                {
                                    preset_action = Some(PresetAction::RollbackStore);
                                }
                            });
                        });
                }

                // Inline "Save as Preset" form card
                let mut close_save_modal = false;
                if let Some(form) = draft.save_preset_modal.as_mut() {
                    ui.add_space(6.0);
                    if show_save_form {
                        ui.scroll_to_cursor(Some(egui::Align::Min));
                    }
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.label(
                            RichText::new(language.text("将当前规则存为预设"))
                                .color(palette.text_primary)
                                .strong(),
                        );
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            ui.label(
                                RichText::new(language.text("预设名称"))
                                    .color(palette.text_secondary),
                            );
                            let name_resp = ui.add_sized(
                                [ui.available_width().min(190.0), 24.0],
                                egui::TextEdit::singleline(&mut form.name)
                                    .hint_text(language.text("例如：照片日期整理")),
                            );
                            if name_resp.changed() {
                                form.duplicate_conflict = false;
                            }
                            ui.label(
                                RichText::new(language.text("预设说明（可选）"))
                                    .color(palette.text_secondary),
                            );
                            ui.add_sized(
                                [ui.available_width().min(220.0), 24.0],
                                egui::TextEdit::singleline(&mut form.description)
                                    .hint_text(language.text("简要说明此预设的用途")),
                            );
                        });
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing.x = 12.0;
                            ui.checkbox(&mut form.favorite, language.text("加入收藏"));
                            ui.checkbox(&mut form.enabled_only, language.text("仅保存已启用规则"));
                        });
                        ui.add_space(4.0);
                        if form.duplicate_conflict {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.label(
                                    RichText::new(
                                        language.text("已存在同名自定义预设，请选择处理方式："),
                                    )
                                    .color(palette.warning)
                                    .strong()
                                    .small(),
                                );
                                if theme::tinted_button(ui, palette, language.text("另存副本"))
                                    .clicked()
                                {
                                    preset_action =
                                        Some(PresetAction::SaveCurrent(DuplicatePolicy::SaveCopy));
                                }
                                if theme::soft_danger_button(
                                    ui,
                                    palette,
                                    language.text("覆盖已有预设"),
                                )
                                .clicked()
                                {
                                    preset_action =
                                        Some(PresetAction::SaveCurrent(DuplicatePolicy::Overwrite));
                                }
                                if ui.button(language.text("取消")).clicked() {
                                    close_save_modal = true;
                                }
                            });
                        } else {
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing.x = 6.0;
                                ui.add_enabled_ui(!form.name.trim().is_empty(), |ui| {
                                    if theme::primary_button(ui, palette, language.text("保存预设"))
                                        .clicked()
                                    {
                                        preset_action = Some(PresetAction::SaveCurrent(
                                            DuplicatePolicy::Reject,
                                        ));
                                    }
                                });
                                if ui.button(language.text("取消")).clicked() {
                                    close_save_modal = true;
                                }
                            });
                        }
                    });
                }
                if close_save_modal {
                    draft.save_preset_modal = None;
                }

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                // Filter and sort presets (favorites first)
                let mut visible_entries: Vec<PresetEntry> = all_entries
                    .into_iter()
                    .filter(|entry| match draft.preset_filter {
                        PresetFilter::All => true,
                        PresetFilter::Favorites => entry.preset.favorite,
                        PresetFilter::Builtin => entry.source == PresetSource::Builtin,
                        PresetFilter::User => entry.source == PresetSource::User,
                    })
                    .collect();
                visible_entries.sort_by_key(|entry| !entry.preset.favorite);

                egui::ScrollArea::vertical()
                    .id_salt("rules_presets_scroll")
                    .auto_shrink([false, true])
                    .min_scrolled_height(162.0)
                    .max_height(170.0)
                    .show(ui, |ui| {
                        if visible_entries.is_empty() {
                            ui.vertical_centered(|ui| {
                                ui.add_space(10.0);
                                let (title, hint) = match draft.preset_filter {
                                    PresetFilter::Favorites => (
                                        language.text("暂无收藏预设"),
                                        language.text("点击预设左侧的星标即可加入收藏"),
                                    ),
                                    PresetFilter::User => (
                                        language.text("暂无自定义预设"),
                                        language.text("点击上方“存为预设”或“导入…”添加自定义预设"),
                                    ),
                                    PresetFilter::All | PresetFilter::Builtin => {
                                        (language.text("暂无预设"), "")
                                    }
                                };
                                ui.label(RichText::new(title).color(palette.text_secondary));
                                if !hint.is_empty() {
                                    ui.label(RichText::new(hint).color(palette.text_muted).small());
                                }
                                ui.add_space(10.0);
                            });
                        } else {
                            preset_grid(ui, &visible_entries, |ui, entry| {
                                ui.push_id(&entry.preset.id, |ui| {
                                    egui::Frame::new()
                                        .fill(palette.bg_card)
                                        .stroke(Stroke::new(1.0_f32, palette.border))
                                        .corner_radius(CornerRadius::same(7))
                                        .inner_margin(Margin::symmetric(8, 5))
                                        .show(ui, |ui| {
                                            ui.set_min_width(ui.available_width());
                                            ui.spacing_mut().button_padding.x = 6.0;
                                            if preset_heading(ui, palette, language, entry) {
                                                preset_action = Some(PresetAction::ToggleFavorite(
                                                    entry.preset.id.clone(),
                                                ));
                                            }
                                            ui.horizontal_wrapped(|ui| {
                                                ui.spacing_mut().item_spacing.x = 4.0;
                                                if theme::tinted_button(
                                                    ui,
                                                    palette,
                                                    language.text("追加"),
                                                )
                                                .clicked()
                                                {
                                                    draft.apply_preset(&entry.preset.rules, false);
                                                    let msg = match language {
                                                        Language::ZhCn => format!(
                                                            "已追加预设规则: {}",
                                                            entry.preset.name
                                                        ),
                                                        Language::EnUs => format!(
                                                            "Appended rules from preset: {}",
                                                            entry.preset.name
                                                        ),
                                                    };
                                                    draft.preset_notice = Some((msg, false));
                                                }
                                                if ui.button(language.text("替换")).clicked() {
                                                    draft.apply_preset(&entry.preset.rules, true);
                                                    let msg = match language {
                                                        Language::ZhCn => format!(
                                                            "已用预设替换规则: {}",
                                                            entry.preset.name
                                                        ),
                                                        Language::EnUs => format!(
                                                            "Replaced rules with preset: {}",
                                                            entry.preset.name
                                                        ),
                                                    };
                                                    draft.preset_notice = Some((msg, false));
                                                }
                                                if entry.source == PresetSource::User {
                                                    if ui.button(language.text("导出…")).clicked()
                                                    {
                                                        if let Some(path) = rfd::FileDialog::new()
                                                            .add_filter("JSON", &["json"])
                                                            .set_file_name(format!(
                                                                "{}.json",
                                                                safe_export_stem(
                                                                    &entry.preset.name
                                                                )
                                                            ))
                                                            .save_file()
                                                        {
                                                            preset_action =
                                                                Some(PresetAction::ExportFile(
                                                                    path,
                                                                    Some(entry.preset.id.clone()),
                                                                ));
                                                        } else if let Some(hint) =
                                                            super::diagnose_empty_file_dialog(
                                                                "rules_export_preset",
                                                                language,
                                                            )
                                                        {
                                                            dialog_hint = Some(hint);
                                                        }
                                                    }
                                                    if theme::soft_danger_button(
                                                        ui,
                                                        palette,
                                                        language.text("删除"),
                                                    )
                                                    .clicked()
                                                    {
                                                        draft.confirm_delete_preset = Some((
                                                            entry.preset.id.clone(),
                                                            entry.preset.name.clone(),
                                                        ));
                                                        draft.confirm_rollback_presets = false;
                                                        draft.save_preset_modal = None;
                                                    }
                                                } else {
                                                    if ui.available_size_before_wrap().x < 115.0 {
                                                        ui.end_row();
                                                    }
                                                    ui.with_layout(
                                                        egui::Layout::right_to_left(
                                                            egui::Align::Center,
                                                        ),
                                                        |ui| {
                                                            preset_badge(
                                                                ui, palette, language, entry,
                                                            );
                                                        },
                                                    );
                                                }
                                            });
                                        });
                                });
                            });
                        }
                    });
            };
            if draft.preset_panel_open {
                theme::subtle_card_frame(palette).show(ui, |ui| render_presets(ui, draft));
            }

            // The toolbar, forms and rules share the same scroll area.
            let total_rules = draft.config.auto_rules.len();
            draft.expanded_rules.resize(total_rules, false);
            ui.scope(|ui| {
                if draft.config.auto_rules.is_empty() {
                    theme::subtle_card_frame(palette).show(ui, |ui| {
                        ui.set_min_width(ui.available_width());
                        ui.vertical_centered(|ui| {
                            ui.add_space(28.0);
                            ui.label(
                                RichText::new(language.text("暂无自动规则"))
                                    .size(15.0)
                                    .color(palette.text_primary)
                                    .strong(),
                            );
                            ui.add_space(6.0);
                            ui.label(
                                RichText::new(language.text(
                                    "点击上方“添加规则”创建常用替换、正则、大小写或插入规则",
                                ))
                                .color(palette.text_muted)
                                .small(),
                            );
                            ui.add_space(28.0);
                        });
                    });
                } else {
                    let drag = egui::DragAndDrop::payload::<DraggedRule>(context);
                    let mut cards = Vec::new();
                    for (idx, rule) in draft.config.auto_rules.iter_mut().enumerate() {
                        let frame = if rule.enabled {
                            theme::card_frame(palette)
                        } else {
                            theme::subtle_card_frame(palette)
                        };
                        let expanded = &mut draft.expanded_rules[idx];
                        let frame = frame.inner_margin(Margin::symmetric(10, 7));
                        let card = frame.show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.push_id(idx, |ui| {
                                ui.horizontal(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    if total_rules > 1 {
                                        rule_drag_handle(ui, idx, palette, language);
                                    }
                                    ui.add(egui::Checkbox::without_text(&mut rule.enabled))
                                        .on_hover_text(language.text("启用或停用此规则"));

                                    let (num_fg, num_bg) = if rule.enabled {
                                        (palette.accent, palette.accent_soft)
                                    } else {
                                        (palette.text_muted, palette.bg_elevated)
                                    };
                                    theme::badge(ui, &format!("#{}", idx + 1), num_fg, num_bg);

                                    if rule_summary(ui, palette, language, rule, expanded, is_mini)
                                    {
                                        list_op = Some(RuleListOp::Delete(idx));
                                    }
                                });
                                if !*expanded {
                                    if (rule.kind == "regex"
                                        && !rule.find.is_empty()
                                        && !is_valid_regex(&rule.find))
                                        || (!rule.condition.is_empty()
                                            && !is_valid_regex(&rule.condition))
                                    {
                                        theme::badge(
                                            ui,
                                            language.text("正则表达式无效"),
                                            palette.danger,
                                            palette.danger_soft,
                                        );
                                    }
                                    return;
                                }
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    egui::ComboBox::from_id_salt(("rule_scope", idx))
                                        .width(72.0)
                                        .selected_text(rule.scope.to_string())
                                        .show_ui(ui, |ui| {
                                            for value in PathType::ALL {
                                                let scope = PathType::from_str(value)
                                                    .expect("static path type");
                                                ui.selectable_value(&mut rule.scope, scope, value);
                                            }
                                        });

                                    let previous_kind = rule.kind.clone();
                                    egui::ComboBox::from_id_salt(("rule_kind", idx))
                                        .width(126.0)
                                        .selected_text(rule_kind_label(language, &rule.kind))
                                        .show_ui(ui, |ui| {
                                            for kind in RULE_KINDS {
                                                ui.selectable_value(
                                                    &mut rule.kind,
                                                    kind.to_owned(),
                                                    rule_kind_label(language, kind),
                                                );
                                            }
                                        });
                                    if rule.kind != previous_kind
                                        && rule.kind == "convert"
                                        && rule.convert.is_empty()
                                    {
                                        rule.convert = "lower".to_owned();
                                    }
                                    if ui.button(language.text("复制")).clicked() {
                                        list_op = Some(RuleListOp::Duplicate(idx));
                                    }
                                    if is_mini
                                        && theme::soft_danger_button(
                                            ui,
                                            palette,
                                            language.text("删除"),
                                        )
                                        .clicked()
                                    {
                                        list_op = Some(RuleListOp::Delete(idx));
                                    }
                                });

                                ui.add_space(4.0);

                                // Rule body row(s) by kind
                                match rule.kind.as_str() {
                                    "replace" | "replace_icase" | "regex" => {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(
                                                RichText::new(language.text("查找"))
                                                    .color(palette.text_secondary),
                                            );
                                            ui.add_sized(
                                                [ui.available_width().min(190.0), 24.0],
                                                egui::TextEdit::singleline(&mut rule.find)
                                                    .code_editor(),
                                            );
                                            ui.label(
                                                RichText::new(language.text("替换为"))
                                                    .color(palette.text_secondary),
                                            );
                                            ui.add_sized(
                                                [ui.available_width().min(190.0), 24.0],
                                                egui::TextEdit::singleline(&mut rule.replace)
                                                    .code_editor(),
                                            );
                                            if rule.kind == "regex"
                                                && !rule.find.is_empty()
                                                && !is_valid_regex(&rule.find)
                                            {
                                                theme::badge(
                                                    ui,
                                                    language.text("正则表达式无效"),
                                                    palette.danger,
                                                    palette.danger_soft,
                                                );
                                            }
                                        });
                                    }
                                    "convert" => {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(
                                                RichText::new(language.text("转换方式"))
                                                    .color(palette.text_secondary),
                                            );
                                            egui::ComboBox::from_id_salt(("rule_convert", idx))
                                                .width(150.0)
                                                .selected_text(convert_label(
                                                    language,
                                                    &rule.convert,
                                                ))
                                                .show_ui(ui, |ui| {
                                                    for choice in CONVERT_CHOICES {
                                                        ui.selectable_value(
                                                            &mut rule.convert,
                                                            choice.to_owned(),
                                                            convert_label(language, choice),
                                                        );
                                                    }
                                                });
                                        });
                                    }
                                    "insert" => {
                                        ui.horizontal_wrapped(|ui| {
                                            ui.spacing_mut().item_spacing.x = 6.0;
                                            ui.label(
                                                RichText::new(language.text("插入文本"))
                                                    .color(palette.text_secondary),
                                            );
                                            ui.add_sized(
                                                [ui.available_width().min(200.0), 24.0],
                                                egui::TextEdit::singleline(&mut rule.insert)
                                                    .code_editor(),
                                            );
                                            ui.label(
                                                RichText::new(language.text("位置"))
                                                    .color(palette.text_secondary),
                                            );
                                            egui::ComboBox::from_id_salt(("rule_insert_at", idx))
                                                .width(96.0)
                                                .selected_text(insert_at_label(
                                                    language,
                                                    &rule.insert_at,
                                                ))
                                                .show_ui(ui, |ui| {
                                                    for position in INSERT_POSITIONS {
                                                        ui.selectable_value(
                                                            &mut rule.insert_at,
                                                            position.to_owned(),
                                                            insert_at_label(language, position),
                                                        );
                                                    }
                                                });
                                        });
                                    }
                                    other => {
                                        ui.label(
                                            RichText::new(other)
                                                .monospace()
                                                .color(palette.text_muted),
                                        );
                                    }
                                }

                                ui.add_space(4.0);

                                // Optional condition row
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.label(
                                        RichText::new(language.text("条件正则（可选）"))
                                            .color(palette.text_muted)
                                            .small(),
                                    );
                                    ui.add_sized(
                                        [ui.available_width().min(240.0), 22.0],
                                        egui::TextEdit::singleline(&mut rule.condition)
                                            .code_editor()
                                            .hint_text(language.text("仅当匹配此正则时生效…")),
                                    );
                                    if !rule.condition.is_empty()
                                        && !is_valid_regex(&rule.condition)
                                    {
                                        theme::badge(
                                            ui,
                                            language.text("正则表达式无效"),
                                            palette.danger,
                                            palette.danger_soft,
                                        );
                                    }
                                });
                            });
                        });
                        if added && idx + 1 == total_rules {
                            card.response.scroll_to_me(Some(egui::Align::Min));
                        }
                        if drag.is_some() {
                            cards.push(card.response.rect);
                        }
                        ui.add_space(6.0);
                    }
                    if let Some(drag) = drag {
                        list_op = rule_drop(ui, &cards, drag.0, palette);
                    }
                }
            });
        };

        egui::ScrollArea::vertical()
            .id_salt("rules_page_scroll")
            .min_scrolled_height(0.0)
            .auto_shrink([false, false])
            .show(ui, render_body);

        if let Some(op) = list_op {
            match op {
                RuleListOp::Move { from, to } => {
                    let rule = draft.config.auto_rules.remove(from);
                    draft.config.auto_rules.insert(to, rule);
                    let expanded = draft.expanded_rules.remove(from);
                    draft.expanded_rules.insert(to, expanded);
                }
                RuleListOp::Duplicate(idx) => {
                    let copy = draft.config.auto_rules[idx].clone();
                    draft.config.auto_rules.insert(idx + 1, copy);
                    draft.expanded_rules.insert(idx + 1, true);
                }
                RuleListOp::Delete(idx) => {
                    draft.config.auto_rules.remove(idx);
                    draft.expanded_rules.remove(idx);
                }
            }
        }

        let save_draft = if save { Some((**draft).clone()) } else { None };

        if let Some(action) = preset_action {
            match action {
                PresetAction::ToggleFavorite(id) => self.toggle_preset_favorite(&id),
                PresetAction::SaveCurrent(policy) => self.save_current_as_preset(policy),
                PresetAction::DeleteUser(id) => self.delete_user_preset(&id),
                PresetAction::ImportFile(path) => self.import_presets_from_path(&path),
                PresetAction::ExportFile(path, id) => {
                    self.export_presets_to_path(&path, id.as_deref());
                }
                PresetAction::RollbackStore => self.rollback_preset_store(),
                PresetAction::ReloadStore => self.reload_presets(),
            }
        }

        if let View::Rules(draft) = &mut self.view
            && !draft.preset_external_change
            && let Some((message, _)) = draft.preset_notice.take_if(|(_, error)| !*error)
        {
            self.status = message;
            // The status bar has already been drawn for this frame.
            context.request_repaint();
        }
        if let Some(hint) = dialog_hint {
            self.status = hint;
        }

        if let Some(draft) = save_draft {
            self.save_rules(context, draft);
        } else if cancel {
            self.view = View::Main;
            self.status = language.text("规则未更改").to_owned();
        }
    }
}

fn preset_grid(
    ui: &mut egui::Ui,
    entries: &[PresetEntry],
    mut show_card: impl FnMut(&mut egui::Ui, &PresetEntry),
) {
    // Reserve enough space for the four actions on custom presets.
    const MIN_CARD_WIDTH: f32 = 280.0;
    let gap = ui.spacing().item_spacing.x;
    let columns = ((ui.available_width() + gap) / (MIN_CARD_WIDTH + gap)).floor() as usize;
    let columns = columns.max(1);
    for row in entries.chunks(columns) {
        ui.columns(columns, |cells| {
            for (cell, entry) in cells.iter_mut().zip(row) {
                show_card(cell, entry);
            }
        });
    }
}

/// Returns true when the favorite star was clicked.
fn preset_heading(
    ui: &mut egui::Ui,
    palette: &Palette,
    language: Language,
    entry: &PresetEntry,
) -> bool {
    let preset = &entry.preset;
    let (star, color, tip) = if preset.favorite {
        ("★", palette.warning, language.text("取消收藏"))
    } else {
        ("☆", palette.text_muted, language.text("加入收藏"))
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 4.0;
        let clicked = ui
            .add(egui::Button::new(RichText::new(star).color(color)).frame_when_inactive(false))
            .on_hover_text(tip)
            .clicked();
        let name = |ui: &mut egui::Ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(&preset.name)
                        .color(palette.text_primary)
                        .strong(),
                )
                .truncate(),
            )
            .on_hover_text(preset_tooltip(language, entry));
        };
        // Custom cards need the whole second row for the four action buttons.
        if entry.source == PresetSource::User {
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                preset_badge(ui, palette, language, entry);
                ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), name);
            });
        } else {
            name(ui);
        }
        clicked
    })
    .inner
}

fn preset_badge(ui: &mut egui::Ui, palette: &Palette, language: Language, entry: &PresetEntry) {
    let (source, fg, bg) = match entry.source {
        PresetSource::Builtin => (language.text("内置"), palette.accent, palette.accent_soft),
        PresetSource::User => (
            language.text("自定义"),
            palette.text_secondary,
            palette.bg_elevated,
        ),
    };
    let count = entry.preset.rules.len();
    let badge = match language {
        Language::ZhCn => format!("{source} · {count} 条"),
        Language::EnUs if count == 1 => format!("{source} · 1 rule"),
        Language::EnUs => format!("{source} · {count} rules"),
    };
    theme::badge(ui, &badge, fg, bg);
}

fn preset_filter_label(language: Language, filter: PresetFilter) -> &'static str {
    match filter {
        PresetFilter::All => language.text("全部"),
        PresetFilter::Favorites => language.text("收藏"),
        PresetFilter::Builtin => language.text("常用预设"),
        PresetFilter::User => language.text("我的预设"),
    }
}

fn preset_tooltip(language: Language, entry: &PresetEntry) -> String {
    let mut lines = Vec::new();
    if !entry.preset.description.is_empty() {
        lines.push(entry.preset.description.clone());
    }
    for (idx, rule) in entry.preset.rules.iter().enumerate() {
        lines.push(format!("{}. {}", idx + 1, summarize_rule(language, rule)));
    }
    lines.join("\n")
}

fn summarize_rule(language: Language, rule: &Rule) -> String {
    let scope = rule.scope.to_string();
    let detail = match rule.kind.as_str() {
        "replace" | "replace_icase" | "regex" => {
            format!(
                "{}: {:?} -> {:?}",
                rule_kind_label(language, &rule.kind),
                rule.find,
                rule.replace
            )
        }
        "convert" => format!(
            "{}: {}",
            rule_kind_label(language, &rule.kind),
            convert_label(language, &rule.convert)
        ),
        "insert" => format!(
            "{} ({}): {:?}",
            rule_kind_label(language, &rule.kind),
            insert_at_label(language, &rule.insert_at),
            rule.insert
        ),
        other => other.to_owned(),
    };
    let status = if rule.enabled {
        ""
    } else {
        match language {
            Language::ZhCn => " [已停用]",
            Language::EnUs => " [disabled]",
        }
    };
    format!("[{scope}] {detail}{status}")
}

fn safe_export_stem(name: &str) -> String {
    let sanitized = onomedit_core::safe_name::sanitize_name(name.trim(), "_");
    if sanitized.is_empty() {
        "preset".to_owned()
    } else {
        sanitized
    }
}

fn contains_template_syntax(text: &str) -> bool {
    text.contains("${") || text.contains("$$")
}

pub(crate) fn apply_rules_preview(
    path: &Path,
    is_dir: bool,
    compiled: &[CompiledRule],
    sanitize: bool,
) -> (String, String) {
    let original = PathItem::with_directory_hint(path, is_dir);
    let has_full_rule = compiled.iter().any(|rule| rule.scope() == PathType::Full);
    if has_full_rule {
        let mut current = original.clone();
        for rule in compiled {
            let scope = rule.scope();
            if is_dir && scope == PathType::Ext {
                continue;
            }
            let value = current.field(scope);
            let updated = rule.apply(&value);
            if updated != value {
                let next_path = current.with_field(scope, &updated);
                current = PathItem::with_directory_hint(next_path, is_dir);
            }
        }
        let mut result = current.field(PathType::Full);
        if sanitize
            && !contains_template_syntax(&result)
            && let Ok(sanitized) = onomedit_core::path::sanitize_full_target(&result)
        {
            result = sanitized.to_string_lossy().into_owned();
        }
        return (original.field(PathType::Full), result);
    }

    // Keep stem and extension separated across non-Full rules, matching core pipeline semantics.
    let mut stem = original.stem();
    let mut ext = original.ext();
    for rule in compiled {
        match rule.scope() {
            PathType::Stem => {
                stem = rule.apply(&stem);
            }
            PathType::Ext => {
                if !is_dir {
                    ext = rule.apply(&ext);
                }
            }
            PathType::Name => {
                let combined = format!("{stem}{ext}");
                let updated = rule.apply(&combined);
                let reparsed = PathItem::with_directory_hint(PathBuf::from(&updated), is_dir);
                stem = reparsed.stem();
                ext = reparsed.ext();
            }
            PathType::Full => {}
        }
    }
    let mut final_name = format!("{stem}{ext}");
    if sanitize && !contains_template_syntax(&final_name) {
        let sanitized = onomedit_core::safe_name::sanitize_name(&final_name, "_");
        final_name = if sanitized.is_empty() {
            "_".to_owned()
        } else {
            sanitized
        };
    }
    (original.name(), final_name)
}

fn rule_kind_label(language: Language, kind: &str) -> &str {
    match (language, kind) {
        (Language::ZhCn, "replace") => "替换",
        (Language::ZhCn, "replace_icase") => "替换（忽略大小写）",
        (Language::ZhCn, "regex") => "正则替换",
        (Language::ZhCn, "convert") => "大小写/字符转换",
        (Language::ZhCn, "insert") => "插入文本",
        (Language::EnUs, "replace") => "Replace",
        (Language::EnUs, "replace_icase") => "Replace (ignore case)",
        (Language::EnUs, "regex") => "Regex replace",
        (Language::EnUs, "convert") => "Convert",
        (Language::EnUs, "insert") => "Insert",
        _ => kind,
    }
}

fn convert_label(language: Language, convert: &str) -> &str {
    match (language, convert) {
        (Language::ZhCn, "upper") => "全大写 (upper)",
        (Language::ZhCn, "lower") => "全小写 (lower)",
        (Language::ZhCn, "capitalize") => "首字母大写 (capitalize)",
        (Language::ZhCn, "title") => "单词首字母大写 (title)",
        (Language::ZhCn, "fullwidth") => "转全角 (fullwidth)",
        (Language::ZhCn, "halfwidth") => "转半角 (halfwidth)",
        (Language::ZhCn, "urldecode") => "URL 解码 (urldecode)",
        (Language::EnUs, "upper") => "UPPERCASE (upper)",
        (Language::EnUs, "lower") => "lowercase (lower)",
        (Language::EnUs, "capitalize") => "Capitalize (capitalize)",
        (Language::EnUs, "title") => "Title Case (title)",
        (Language::EnUs, "fullwidth") => "Fullwidth (fullwidth)",
        (Language::EnUs, "halfwidth") => "Halfwidth (halfwidth)",
        (Language::EnUs, "urldecode") => "URL decode (urldecode)",
        _ => convert,
    }
}

fn insert_at_label(language: Language, position: &str) -> &str {
    match (language, position) {
        (Language::ZhCn, "start") => "开头",
        (Language::ZhCn, "end") => "末尾",
        (Language::EnUs, "start") => "Start",
        (Language::EnUs, "end") => "End",
        _ => position,
    }
}
