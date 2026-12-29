use std::path::{Path, PathBuf};
use std::str::FromStr;

use eframe::egui::{self, RichText};
use onomedit_core::path::{PathItem, PathType};
use onomedit_core::rules::{CompiledRule, Rule, compile_rules, is_valid_regex};

use crate::i18n::Language;

use super::OnomeditApp;
use super::icons::{Icon, draw_inline_icon};
use super::state::View;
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
    MoveUp(usize),
    MoveDown(usize),
    Duplicate(usize),
    Delete(usize),
}

impl OnomeditApp {
    pub(crate) fn show_rules(
        &mut self,
        context: &egui::Context,
        ui: &mut egui::Ui,
        palette: &Palette,
    ) {
        let language = self.language();
        let using_synthetic_samples = self.shown_paths.is_empty();
        let preview_limit = if ui.available_height() < 340.0 {
            1
        } else if ui.available_height() < 460.0 {
            2
        } else {
            4
        };
        let preview_sources: Vec<(PathBuf, bool)> = if using_synthetic_samples {
            SYNTHETIC_SAMPLES
                .into_iter()
                .take(preview_limit)
                .map(|sample| (PathBuf::from(sample), false))
                .collect()
        } else {
            self.shown_paths
                .iter()
                .take(preview_limit)
                .map(|path| (path.clone(), path.is_dir()))
                .collect()
        };

        let View::Rules(draft) = &mut self.view else {
            return;
        };

        let mut save = false;
        let mut cancel = false;

        // Top header card
        theme::card_frame(palette).show(ui, |ui| {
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

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.spacing_mut().item_spacing.x = 8.0;
                    if theme::primary_button(ui, palette, language.text("保存规则")).clicked() {
                        save = true;
                    }
                    if theme::tinted_button(ui, palette, language.text("添加规则")).clicked() {
                        draft.config.auto_rules.push(Rule::default());
                    }
                    if ui.button(language.text("取消")).clicked() {
                        cancel = true;
                    }
                });
            });

            ui.add_space(6.0);
            ui.separator();
            ui.add_space(6.0);

            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 12.0;
                ui.checkbox(
                    &mut draft.config.apply_rules,
                    language.text("应用规则（模板与自动规则）"),
                );
                ui.add_enabled_ui(draft.config.apply_rules, |ui| {
                    ui.checkbox(
                        &mut draft.config.enable_auto_rules,
                        language.text("自动替换规则"),
                    );
                });
            });
        });

        ui.add_space(8.0);

        // Bottom Live Preview Card placed via TopBottomPanel::bottom so it never clips.
        let rules_active = draft.config.apply_rules && draft.config.enable_auto_rules;
        let sanitize = draft.config.safety.sanitize;
        let compiled_rules = if rules_active {
            compile_rules(&draft.config.auto_rules)
        } else {
            Vec::new()
        };

        egui::TopBottomPanel::bottom("rules_preview_panel")
            .frame(egui::Frame::NONE.inner_margin(egui::Margin {
                left: 0,
                right: 0,
                top: 8,
                bottom: 0,
            }))
            .show_inside(ui, |ui| {
                theme::subtle_card_frame(palette).show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            RichText::new(language.text("实时规则预览"))
                                .color(palette.text_primary)
                                .strong(),
                        );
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
                    ui.add_space(4.0);
                    ui.separator();
                    ui.add_space(4.0);

                    for (path, is_dir) in &preview_sources {
                        let (original, result) =
                            apply_rules_preview(path, *is_dir, &compiled_rules, sanitize);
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

        // Middle scrollable list of rule cards filling remaining space cleanly
        let list_height = ui.available_height().max(60.0);

        let mut list_op: Option<RuleListOp> = None;
        let total_rules = draft.config.auto_rules.len();

        egui::ScrollArea::vertical()
            .id_salt("rules_list_scroll")
            .auto_shrink([false, false])
            .min_scrolled_height(list_height)
            .max_height(list_height)
            .show(ui, |ui| {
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
                    for (idx, rule) in draft.config.auto_rules.iter_mut().enumerate() {
                        let frame = if rule.enabled {
                            theme::card_frame(palette)
                        } else {
                            theme::subtle_card_frame(palette)
                        };
                        frame.show(ui, |ui| {
                            ui.push_id(idx, |ui| {
                                // Rule header row
                                ui.horizontal_wrapped(|ui| {
                                    ui.spacing_mut().item_spacing.x = 6.0;
                                    ui.add(egui::Checkbox::without_text(&mut rule.enabled))
                                        .on_hover_text(language.text("启用或停用此规则"));

                                    let (num_fg, num_bg) = if rule.enabled {
                                        (palette.accent, palette.accent_soft)
                                    } else {
                                        (palette.text_muted, palette.bg_elevated)
                                    };
                                    theme::badge(ui, &format!("#{}", idx + 1), num_fg, num_bg);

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

                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.spacing_mut().item_spacing.x = 4.0;
                                            if theme::soft_danger_button(
                                                ui,
                                                palette,
                                                language.text("删除"),
                                            )
                                            .clicked()
                                            {
                                                list_op = Some(RuleListOp::Delete(idx));
                                            }
                                            if ui.button(language.text("复制")).clicked() {
                                                list_op = Some(RuleListOp::Duplicate(idx));
                                            }
                                            if ui
                                                .add_enabled(
                                                    idx + 1 < total_rules,
                                                    egui::Button::new("↓"),
                                                )
                                                .clicked()
                                            {
                                                list_op = Some(RuleListOp::MoveDown(idx));
                                            }
                                            if ui
                                                .add_enabled(idx > 0, egui::Button::new("↑"))
                                                .clicked()
                                            {
                                                list_op = Some(RuleListOp::MoveUp(idx));
                                            }
                                        },
                                    );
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
                                                [190.0, 24.0],
                                                egui::TextEdit::singleline(&mut rule.find)
                                                    .code_editor(),
                                            );
                                            ui.label(
                                                RichText::new(language.text("替换为"))
                                                    .color(palette.text_secondary),
                                            );
                                            ui.add_sized(
                                                [190.0, 24.0],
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
                                                [200.0, 24.0],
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
                                        [240.0, 22.0],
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
                        ui.add_space(6.0);
                    }
                }
            });

        if let Some(op) = list_op {
            match op {
                RuleListOp::MoveUp(idx) if idx > 0 => {
                    draft.config.auto_rules.swap(idx - 1, idx);
                }
                RuleListOp::MoveDown(idx) if idx + 1 < draft.config.auto_rules.len() => {
                    draft.config.auto_rules.swap(idx, idx + 1);
                }
                RuleListOp::Duplicate(idx) => {
                    let copy = draft.config.auto_rules[idx].clone();
                    draft.config.auto_rules.insert(idx + 1, copy);
                }
                RuleListOp::Delete(idx) => {
                    draft.config.auto_rules.remove(idx);
                }
                _ => {}
            }
        }

        if save {
            let draft = draft.clone();
            self.save_rules(context, draft);
        } else if cancel {
            self.view = View::Main;
            self.status = language.text("规则未更改").to_owned();
        }
    }
}

fn apply_rules_preview(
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
        return (
            original.field(PathType::Full),
            current.field(PathType::Full),
        );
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
    if sanitize {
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
