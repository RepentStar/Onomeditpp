use std::collections::HashSet;
use std::fs;
use std::path::Path;
use std::sync::mpsc;
use std::time::{Duration, Instant};

use eframe::egui;
use onomedit_core::config::{self, Config};
use onomedit_core::journal::RenameLogger;
use onomedit_core::path::PathType;
use onomedit_core::pipeline::{
    IdentitySnapshot, RenamePair, RenamePipeline, RenameResult, Renamer, restore_snapshot,
};
use onomedit_core::presets::{self, DuplicatePolicy, PresetSource};
use onomedit_core::rules::Rule;
use onomedit_platform::editor;

use crate::i18n::{ALL_LANGUAGES, Language};

use super::settings_view::{format_editor_path, select_gui_editor_from_candidates};
use super::state::{
    AddBaseline, ConfirmationState, MAX_RULES_UNDO_STEPS, Operation, PendingAddStatus,
    PresetFilter, QuickEditState, RulesDraft, SavePresetForm, SettingsDraft, View, WorkerEvent,
};
use super::theme::{
    ThemeMode, has_fc_list_entries, linux_user_font_candidates, parse_fc_match_path,
};
use super::{
    OnomeditApp, diagnose_empty_file_dialog_with_env, format_result, initial_status,
    is_error_status, is_linux_dbus_session_missing, is_terminal_only_editor,
    should_block_terminal_editor_in_gui, should_execute_without_confirmation,
    terminal_editor_blocked_message,
};

#[cfg(windows)]
use super::restore_failure;

fn test_app() -> OnomeditApp {
    let (sender, receiver) = mpsc::channel();
    OnomeditApp {
        window: Default::default(),
        logger: RenameLogger::new(tempfile::tempdir().unwrap().path().join("log")),
        config: Config {
            exit_after: true,
            ..Config::default()
        },
        raw_paths: Vec::new(),
        shown_paths: Vec::new(),
        path_type: PathType::Stem,
        expand_subdirs: false,
        depth: 0,
        respect_gitignore: true,
        sort_by: "default".into(),
        sort_reverse: false,
        list_search: String::new(),
        status: String::new(),
        busy: true,
        refresh_generation: 0,
        refresh_pending: false,
        clipboard_generation: None,
        pending_add_status: None,
        view: View::Main,
        theme_mode: ThemeMode::Dark,
        applied_theme: None,
        pending_titlebar_refresh: None,
        logo_texture: None,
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
        app.shown_paths.into_iter().collect::<HashSet<_>>(),
        HashSet::from([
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
    app.respect_gitignore = false;
    app.raw_paths = vec![album.clone()];
    app.expand_subdirs = true;
    app.depth = 2;

    app.refresh_paths();

    assert_eq!(
        app.shown_paths.into_iter().collect::<HashSet<_>>(),
        HashSet::from([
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

fn exercise_filter(mut app: OnomeditApp, size: [f32; 2], hint: &str) -> HashSet<String> {
    use eframe::App;

    app.busy = false;
    let ctx = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut render = |events| {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            events,
            ..Default::default()
        };
        ctx.run(input, |ctx| app.update(ctx, &mut frame))
    };
    render(vec![]);
    let pos = render(vec![])
        .shapes
        .iter()
        .find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == hint => {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing {hint}"));
    render(vec![
        egui::Event::PointerMoved(pos),
        rule_pointer(pos, true),
    ]);
    render(vec![rule_pointer(pos, false)]);
    let focus = ctx.memory(|m| m.focused()).expect("filter must have focus");
    let backspace = egui::Event::Key {
        key: egui::Key::Backspace,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::NONE,
    };
    for event in [
        egui::Event::Text("z".into()),
        backspace,
        egui::Event::Text("a".into()),
        egui::Event::Text("图".into()),
    ] {
        render(vec![event]);
        render(vec![]);
        assert_eq!(ctx.memory(|m| m.focused()), Some(focus), "{hint}");
    }
    let texts: HashSet<_> = render(vec![])
        .shapes
        .iter()
        .filter_map(|s| match &s.shape {
            egui::Shape::Text(t) => Some(t.galley.job.text.clone()),
            _ => None,
        })
        .collect();
    assert!(texts.contains("a图"), "{hint}");
    texts
}

#[test]
fn history_filter_keeps_focus_and_matches_either_path() {
    let mut app = test_app();
    app.view = View::History(super::state::HistoryViewState {
        last_entries: vec![
            ("A图.jpg".into(), "first.jpg".into()),
            ("second.jpg".into(), "a图.png".into()),
            ("other.jpg".into(), "third.jpg".into()),
        ],
        history_entries: vec![],
        show_all_history: false,
        search: String::new(),
    });
    let texts = exercise_filter(app, [1020.0, 690.0], "筛选历史…");
    assert!(texts.contains("first.jpg") && texts.contains("second.jpg"));
    assert!(!texts.contains("third.jpg"));
    assert!(!texts.contains("×"));
}

#[test]
fn history_filter_and_actions_fit_narrow_windows() {
    for language in ALL_LANGUAGES {
        let mut app = test_app();
        app.config.language = language.code().into();
        app.busy = false;
        app.view = View::History(super::state::HistoryViewState {
            last_entries: vec![],
            history_entries: vec![],
            show_all_history: false,
            search: String::new(),
        });
        let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(340.0, 440.0));
        let output = render_app(&mut app, screen);
        let label_rect = |label: &'static str| {
            let rect = output
                .shapes
                .iter()
                .find_map(|s| match &s.shape {
                    egui::Shape::Text(t) if t.galley.job.text == language.text(label) => {
                        Some(t.visual_bounding_rect())
                    }
                    _ => None,
                })
                .unwrap_or_else(|| panic!("missing {label}"));
            assert!(screen.contains_rect(rect), "{label} clipped: {rect:?}");
            rect
        };
        assert!(label_rect("恢复上次").top() > label_rect("重命名历史").bottom());
        assert!(label_rect("筛选历史…").top() > label_rect("全部历史").bottom());
    }
}

#[test]
fn file_filter_keeps_focus() {
    let mut app = test_app();
    app.shown_paths.push("example.jpg".into());
    exercise_filter(app, [1020.0, 690.0], "筛选文件名…");
}

#[test]
fn mini_filter_keeps_focus() {
    let mut app = test_app();
    app.shown_paths.push("example.jpg".into());
    exercise_filter(app, [400.0, 400.0], "筛选…");
}

#[test]
fn plan_filter_keeps_focus() {
    let (_root, app) = template_confirmation_fixture();
    exercise_filter(app, [1020.0, 690.0], "筛选计划…");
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
    let palette = app.palette();
    let mut rects = None;
    let _ = context.run(input, |context| {
        egui::CentralPanel::default().show(context, |ui| {
            rects = Some(app.show_clear_history_confirmation(ui, logger, &palette));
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
        Renamer::run_checked(&[RenamePair::new(&a, &b), RenamePair::new(&b, &a)], None).unwrap();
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
                details.contains(old.to_str().unwrap()) && details.contains(new.to_str().unwrap()),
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
    app.config.auto_rules = vec![Rule {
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
    let palette = app.palette();
    context.run(input, |context| {
        egui::CentralPanel::default().show(context, |ui| {
            app.show_confirmation(context, ui, &palette);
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
    let output = render_confirmation(&context, &mut app, Default::default());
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
        let palette = app.palette();
        let context = egui::Context::default();
        let output = context.run(Default::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.show_settings(context, ui, &palette);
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
    let mut app = test_app();
    app.config = stale;
    app.busy = false;
    app.expand_subdirs = true;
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
    assert!(format_result(Language::ZhCn, Operation::Rename, &incomplete).contains("日志不完整"));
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
    let draft = SettingsDraft::reset_defaults(&Config {
        loaded_bytes: Some(b"{}".to_vec()),
        ..Config::default()
    });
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
    let palette = app.palette();
    let context = egui::Context::default();
    let output = context.run(Default::default(), |context| {
        egui::CentralPanel::default().show(context, |ui| {
            app.show_settings(context, ui, &palette);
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
                    app.show_settings(context, ui, &palette);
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
    app.config.auto_rules = vec![Rule {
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
        app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
        HashSet::from([file_top.clone(), file_nested.clone()])
    );

    app.sender
        .send(WorkerEvent::PathsRefreshed {
            generation: stale_generation,
            paths: vec![album.join("stale.jpg")],
            baseline_shown: None,
        })
        .unwrap();
    app.receive_events();
    assert_eq!(
        app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
        HashSet::from([file_top, file_nested])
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
        app.config.auto_rules = vec![Rule {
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

    let mut preview_app = test_app();
    preview_app.busy = false;
    preview_app.config.apply_rules = false;
    preview_app.config.open_editor = false;
    preview_app.config.auto_rules = vec![Rule {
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
    start_app.config.editor = format!("\"{}\" set 1 \"${{seq(width=2)}}-$$\"", editor.display());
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
                        && (rect_shape.rect.center().y - label_rect.center().y).abs() < 12.0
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
        let palette = app.palette();
        let context = egui::Context::default();
        let output = context.run(Default::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.show_settings(context, ui, &palette);
            });
        });
        let auto_rules_pos = find_checkbox_pos_for_label(&output, "自动替换规则");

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
                        app.show_settings(context, ui, &palette);
                    });
                },
            );
        }
        let View::Settings(draft) = &app.view else {
            panic!("expected settings view");
        };
        assert!(!draft.config.apply_rules);
        assert_eq!(draft.config.enable_auto_rules, stored_auto_rules);

        let saved =
            config::commit_candidate_at(draft.clone().finish().unwrap(), &config_path).unwrap();
        assert!(!saved.apply_rules);
        assert_eq!(saved.enable_auto_rules, stored_auto_rules);
        let disk = config::try_load_from(&config_path).unwrap();
        assert!(!disk.apply_rules);
        assert_eq!(disk.enable_auto_rules, stored_auto_rules);

        let apply_rules_pos = find_checkbox_pos_for_label(&output, "应用规则（模板与自动规则）");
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
                        app.show_settings(context, ui, &palette);
                    });
                },
            );
        }
        let View::Settings(draft) = &app.view else {
            panic!("expected settings view");
        };
        assert!(draft.config.apply_rules);
        assert_eq!(draft.config.enable_auto_rules, stored_auto_rules);

        let output_enabled = context.run(Default::default(), |context| {
            egui::CentralPanel::default().show(context, |ui| {
                app.show_settings(context, ui, &palette);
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
                        app.show_settings(context, ui, &palette);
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

        app.add_paths([ignored_a.clone(), ignored_b.clone()]);
        assert!(app.shown_paths.is_empty());
        assert_eq!(app.raw_paths.len(), 2);
        assert_eq!(app.status, expected[0]);

        app.add_paths([ignored_dir.clone()]);
        assert!(app.shown_paths.is_empty());
        assert_eq!(app.status, expected[1]);

        app.add_paths([visible_a.clone(), ignored_a.clone()]);
        assert_eq!(app.shown_paths, vec![visible_a.clone()]);
        assert_eq!(app.status, expected[2]);

        app.add_paths([visible_a.clone(), ignored_b.clone()]);
        assert_eq!(app.shown_paths, vec![visible_a.clone()]);
        assert_eq!(app.status, expected[3]);

        app.add_paths([visible_b.clone()]);
        assert_eq!(app.shown_paths.len(), 2);
        assert_eq!(app.status, expected[4]);

        let ignored_c = root.path().join("c.log");
        fs::write(&ignored_c, "payload").unwrap();
        app.add_paths([ignored_c.clone()]);
        assert_eq!(app.shown_paths.len(), 2);
        assert_eq!(app.status, expected[5]);

        app.respect_gitignore = false;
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

    let mut excluded_app = test_app();
    excluded_app.busy = false;
    excluded_app.config.exclude.files = true;
    excluded_app.add_paths([visible_a.clone(), visible_b.clone()]);
    assert!(excluded_app.shown_paths.is_empty());
    assert_eq!(excluded_app.status, "已添加 0 项，共 0 项");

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

    app.add_paths_async(&context, [root.path().join("missing.txt")]);
    assert!(!app.refresh_pending);
    assert_eq!(app.status, "已添加 0 项，共 0 项");

    app.status = "就绪（可拖入文件或文件夹）".into();
    app.add_paths_async(&context, [ignored.clone()]);
    assert!(app.refresh_pending);
    assert_eq!(app.status, "就绪（可拖入文件或文件夹）");
    wait_for_refresh(&mut app);
    assert!(app.shown_paths.is_empty());
    assert_eq!(app.status, "已添加 0 项，共 0 项");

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

    app.add_clipboard_paths(&context, vec![ignored.clone()]);
    wait_for_refresh(&mut app);
    assert_eq!(app.shown_paths, vec![visible.clone()]);
    assert_eq!(app.status, "已添加 0 项，共 1 项");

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
fn clipboard_worker_coalesces_clicks_and_uses_existing_refresh() {
    let context = egui::Context::default();
    let mut app = test_app();
    app.busy = false;
    app.sort_by = "name".into();
    app.respect_gitignore = false;
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a.txt");
    let b = dir.path().join("b.txt");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();
    let paths = [&b, &a, &a].map(|p| p.to_string_lossy().into_owned());
    let ui_thread = std::thread::current().id();
    app.start_clipboard_read_with(&context, move || {
        assert_ne!(std::thread::current().id(), ui_thread);
        paths.into()
    });
    app.start_clipboard_read_with(&context, Vec::new);
    assert_eq!(app.worker_handles.len(), 1);
    assert!(app.clipboard_pending());
    assert!(app.raw_paths.is_empty());
    app.join_all_workers();
    app.receive_events_with_context(Some(&context));
    assert!(!app.clipboard_pending());
    wait_for_refresh(&mut app);
    assert_eq!(app.shown_paths, [a, b]);
    assert_eq!(app.status, "已添加 2 项，共 2 项");
}

#[test]
fn clipboard_worker_ignores_superseded_results_and_recovers_from_failure() {
    let mut app = test_app();
    app.busy = false;
    let context = egui::Context::default();
    let dir = tempfile::tempdir().unwrap();
    let old = dir.path().to_string_lossy().into_owned();
    app.start_clipboard_read_with(&context, move || vec![old]);
    app.clear_paths();
    app.join_all_workers();
    app.receive_events();
    assert!(!app.clipboard_pending());
    assert!(app.raw_paths.is_empty());
    assert_eq!(app.status, "已清空");

    app.start_clipboard_read_with(&context, Vec::new);
    app.refresh_paths();
    app.join_all_workers();
    app.receive_events();
    assert_eq!(app.status, "已清空");
    for fail in [true, false] {
        app.status.clear();
        app.start_clipboard_read_with(&context, move || {
            assert!(!fail, "simulated clipboard failure");
            Vec::new()
        });
        app.join_all_workers();
        app.receive_events();
        assert_eq!(app.status, "剪贴板为空或不可读");
        assert!(!app.clipboard_pending());
        assert!(!app.busy);
    }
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

    app.expand_subdirs = true;
    app.start_refresh_paths(&context);
    assert!(app.refresh_pending);
    assert!(app.pending_add_status.is_none());
    assert_eq!(app.shown_paths, vec![album.clone()]);

    app.add_paths_async(&context, [ignored.clone()]);
    wait_for_refresh(&mut app);
    assert_eq!(
        app.shown_paths.iter().cloned().collect::<HashSet<_>>(),
        HashSet::from([f1.clone(), f2.clone(), f3.clone()])
    );
    assert_eq!(app.status, "已添加 0 项，共 3 项");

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

    app.add_paths([child.clone()]);
    assert_eq!(app.shown_paths, vec![child.clone()]);
    assert_eq!(app.status, "已添加 1 项，共 1 项");

    app.add_paths([folder]);
    assert_eq!(app.shown_paths, vec![child.clone()]);
    assert_eq!(app.status, "已添加 0 项，共 1 项");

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

// --- New tests for refactored GUI features ---

#[test]
fn remove_raw_path_updates_shown_list_and_status() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    let b = root.path().join("b.txt");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();

    let context = egui::Context::default();
    let mut app = test_app();
    app.busy = false;
    app.add_paths([a.clone(), b.clone()]);
    assert_eq!(app.shown_paths.len(), 2);

    app.remove_raw_path(&context, &a);
    wait_for_refresh(&mut app);
    assert_eq!(app.raw_paths, vec![b.clone()]);
    assert_eq!(app.shown_paths, vec![b]);
    assert_eq!(app.status, "已移除 1 项");
    app.join_all_workers();
}

#[test]
fn quick_edit_date_buttons_apply_distinct_templates_to_all_rows() {
    let root = tempfile::tempdir().unwrap();
    let mut app = test_app();
    app.busy = false;
    app.view = View::QuickEdit(QuickEditState::new(
        vec![root.path().join("a.jpg"), root.path().join("b.tif")],
        PathType::Stem,
        IdentitySnapshot::default(),
    ));
    let context = egui::Context::default();
    let palette = app.palette();
    let render = |app: &mut OnomeditApp, events| {
        let input = egui::RawInput {
            events,
            ..Default::default()
        };
        context.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_quick_edit(ctx, ui, &palette);
            });
        })
    };
    for label in [
        r#"${date(taken_at, "yyyyMMdd")}"#,
        r#"${date(mtime, "yyyyMMdd")}"#,
    ] {
        let output = render(&mut app, vec![]);
        let pos = output
            .shapes
            .iter()
            .find_map(|shape| match &shape.shape {
                egui::Shape::Text(text) if text.galley.job.text == label => {
                    Some(text.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("date template button");
        for pressed in [true, false] {
            render(
                &mut app,
                vec![egui::Event::PointerMoved(pos), rule_pointer(pos, pressed)],
            );
        }
        let View::QuickEdit(state) = &app.view else {
            panic!("expected quick edit");
        };
        let row = format!("{label}-${{stem}}");
        assert_eq!(state.buffer, format!("{row}\n{row}"));
    }
}

#[test]
fn quick_edit_find_replace_and_template_plan_requires_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("photo-1.jpg");
    let b = root.path().join("photo-2.jpg");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();

    let mut state = QuickEditState::new(
        vec![a.clone(), b.clone()],
        PathType::Stem,
        IdentitySnapshot::default(),
    );
    assert_eq!(state.line_count(), 2);
    state.find_text = "photo-".into();
    state.replace_text = "trip-".into();
    state.apply_find_replace(Language::ZhCn);
    assert_eq!(state.buffer, "trip-1\ntrip-2");

    // Invalid regex sets inline error and does not corrupt buffer.
    state.use_regex = true;
    state.find_text = "(".into();
    state.apply_find_replace(Language::ZhCn);
    assert!(state.inline_error.is_some());
    assert_eq!(state.buffer, "trip-1\ntrip-2");

    // Template plan generated from quick edit goes to confirmation even when skip_confirmation = true.
    let context = egui::Context::default();
    let mut app = test_app();
    app.busy = false;
    app.config.skip_confirmation = true;
    app.raw_paths = vec![a.clone(), b.clone()];
    app.shown_paths = vec![a.clone(), b.clone()];
    app.start_quick_edit_plan(
        &context,
        vec![a.clone(), b.clone()],
        PathType::Stem,
        IdentitySnapshot::capture(app.raw_paths.iter().map(|path| path.as_path())).unwrap(),
        "${seq(width=3)}-img\n${seq(width=3)}-img".into(),
        false,
    );
    wait_for_worker(&mut app);
    let View::Confirm(confirm) = &app.view else {
        panic!("quick edit must go to confirmation view: {}", app.status);
    };
    assert!(!confirm.dry_run);
    assert!(confirm.template_plan.is_some());
    assert_eq!(
        confirm.rows[0].pair.requested_new,
        root.path().join("001-img.jpg")
    );
    assert_eq!(
        confirm.rows[1].pair.requested_new,
        root.path().join("002-img.jpg")
    );
    app.join_all_workers();
}

#[test]
fn rules_editor_saves_rules_atomically_and_preserves_unknown_fields() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    fs::write(
        &config_path,
        r#"{"editor":"notepad","unknown_future_flag":true}"#,
    )
    .unwrap();

    let mut app = test_app();
    app.busy = false;
    app.open_rules(&config_path);
    let View::Rules(mut draft) = app.view.clone() else {
        panic!("expected rules view");
    };
    draft.config.auto_rules.push(Rule {
        scope: PathType::Stem,
        kind: "replace".into(),
        find: " ".into(),
        replace: "-".into(),
        ..Rule::default()
    });
    app.save_rules_to(*draft, &config_path);
    assert!(matches!(app.view, View::Main));
    assert_eq!(app.status, "规则已保存");
    assert_eq!(app.config.auto_rules.len(), 1);

    let disk: serde_json::Value = serde_json::from_slice(&fs::read(&config_path).unwrap()).unwrap();
    assert_eq!(disk["unknown_future_flag"], true);
    assert_eq!(disk["auto_rules"].as_array().unwrap().len(), 1);
}

#[test]
fn all_refactored_views_render_cleanly_in_dark_and_light_modes() {
    let root = tempfile::tempdir().unwrap();
    let file_a = root.path().join("IMG_001.JPG");
    fs::write(&file_a, "data").unwrap();
    let logger = RenameLogger::new(root.path().join("logs"));
    let renamed = root.path().join("trip_001.JPG");
    Renamer::run_checked(&[RenamePair::new(&file_a, &renamed)], Some(logger.clone())).unwrap();

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let context = egui::Context::default();
        let mut app = test_app();
        app.busy = false;
        app.theme_mode = mode;
        app.add_paths([renamed.clone()]);
        let palette = app.palette();

        // Main view
        let _ = context.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_main(ctx, ui, &palette);
            });
        });

        // Quick edit view
        app.open_quick_edit(&egui::Context::default());
        wait_for_worker(&mut app);
        assert!(matches!(app.view, View::QuickEdit(_)));
        let _ = context.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_quick_edit(ctx, ui, &palette);
            });
        });

        // Rules view
        app.view = View::Rules(Box::new(RulesDraft::new(&app.config)));
        let _ = context.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_rules(ctx, ui, &palette);
            });
        });

        // History view
        app.open_history_from(&logger);
        assert!(matches!(app.view, View::History(_)));
        let _ = context.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_history(ui, &palette);
            });
        });

        // Restore confirm view (renders entry table)
        app.restore_last_from(&logger);
        assert!(matches!(app.view, View::RestoreConfirm(_)));
        let output = context.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_restore_confirm(ctx, ui, &palette);
            });
        });
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            texts.iter().any(|t| t.contains("trip_001.JPG")),
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t.contains("IMG_001.JPG")), "{texts:?}");
    }
}

#[test]
fn highlighted_path_job_handles_utf8_trailing_separators_and_roots_without_panic() {
    let palette = super::theme::Palette::for_mode(ThemeMode::Dark);
    for path_type in [
        PathType::Stem,
        PathType::Name,
        PathType::Ext,
        PathType::Full,
    ] {
        for sample in [
            r"C:\测试\",
            "中文/子目录/",
            "sub/dir/",
            "/",
            r"C:\",
            "report.tar.gz",
            ".gitignore",
        ] {
            let job = super::main_view::highlighted_path_job(
                sample,
                sample.ends_with(['/', '\\']),
                path_type,
                &palette,
            );
            assert!(
                !job.text.is_empty(),
                "empty job for {sample:?} ({path_type})"
            );
        }
    }
}

#[test]
fn quick_edit_preserves_trailing_empty_line_and_crlf_and_exact_item_order() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("z_first.txt");
    let b = root.path().join("a_extensionless");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();

    // 1. Ext mode with trailing empty line (extensionless file) must plan cleanly without LineCount mismatch.
    let mut state = QuickEditState::new(
        vec![a.clone(), b.clone()],
        PathType::Ext,
        IdentitySnapshot::default(),
    );
    assert_eq!(state.buffer, ".txt\n");
    assert_eq!(state.line_count(), 2);

    // 2. CRLF normalization in prefix/suffix helper does not leave stray '\r'.
    state.buffer = ".md\r\n".into();
    state.prefix_text = "".into();
    state.suffix_text = "".into();
    assert_eq!(state.line_count(), 2);

    let context = egui::Context::default();
    let mut app = test_app();
    app.busy = false;
    // Deliberately set sort_by = "name" even though paths are passed in [z_first, a_extensionless] order:
    // Quick Edit MUST preserve exact edited order rather than re-sorting!
    app.config.sort_by = "name".into();
    app.raw_paths = vec![a.clone(), b.clone()];
    app.shown_paths = vec![a.clone(), b.clone()];
    app.start_quick_edit_plan(
        &context,
        vec![a.clone(), b.clone()],
        PathType::Ext,
        IdentitySnapshot::capture(app.raw_paths.iter().map(|path| path.as_path())).unwrap(),
        ".md\r\n".into(),
        true,
    );
    wait_for_worker(&mut app);
    let View::Confirm(confirm) = &app.view else {
        panic!("expected preview confirmation: {}", app.status);
    };
    assert_eq!(confirm.rows.len(), 2);
    assert_eq!(confirm.rows[0].pair.old, a);
    assert_eq!(
        confirm.rows[0].pair.requested_new,
        root.path().join("z_first.md")
    );
    assert_eq!(confirm.rows[1].pair.old, b);
    assert_eq!(confirm.rows[1].pair.requested_new, b);
    app.join_all_workers();
}

#[test]
fn quick_edit_rejects_replacement_between_open_and_submit() {
    for (language, expected) in [("zh-CN", "身份已变化"), ("en-US", "identity changed")] {
        let root = tempfile::tempdir().unwrap();
        let original = root.path().join("a.txt");
        let moved = root.path().join("saved.txt");
        let other = root.path().join("other.txt");
        fs::write(&original, "original").unwrap();
        fs::write(&other, "unchanged").unwrap();
        let context = egui::Context::default();
        let mut app = test_app();
        app.logger = RenameLogger::new(root.path().join("logs"));
        app.config.language = language.into();
        app.busy = false;
        app.add_paths([original.clone(), other.clone()]);
        app.open_quick_edit(&context);
        wait_for_worker(&mut app);
        let View::QuickEdit(state) = app.view.clone() else {
            panic!("missing editor")
        };
        fs::rename(&original, &moved).unwrap();
        fs::write(&original, "replacement").unwrap();
        app.start_quick_edit_plan(
            &context,
            state.paths,
            state.path_type,
            state.identities,
            "changed\nchanged-other".into(),
            false,
        );
        wait_until_idle(&mut app);
        assert!(
            app.alert
                .as_deref()
                .is_some_and(|message| message.contains(expected)),
            "{:?}",
            app.alert
        );
        assert!(matches!(app.view, View::QuickEdit(_)));
        assert_eq!(fs::read(original).unwrap(), b"replacement");
        assert_eq!(fs::read(moved).unwrap(), b"original");
        assert_eq!(fs::read(other).unwrap(), b"unchanged");
        assert!(!app.logger.log_dir.exists());
        app.join_all_workers();
    }
}

#[test]
fn open_quick_edit_flushes_pending_refresh_before_capturing_paths() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("alpha.txt");
    fs::write(&a, "a").unwrap();
    let mut app = test_app();
    app.busy = false;
    app.raw_paths = vec![a.clone()];
    app.shown_paths.clear();
    app.refresh_pending = true;

    app.open_quick_edit(&egui::Context::default());
    wait_for_worker(&mut app);
    assert!(!app.refresh_pending);
    let View::QuickEdit(state) = &app.view else {
        panic!("expected quick edit view: {}", app.status);
    };
    assert_eq!(state.paths, vec![a]);
    assert_eq!(state.originals, vec!["alpha"]);
}

#[test]
fn apply_theme_syncs_native_viewport_title_bar_theme() {
    for (mode, expected) in [
        (ThemeMode::Light, egui::SystemTheme::Light),
        (ThemeMode::Dark, egui::SystemTheme::Dark),
    ] {
        let context = egui::Context::default();
        let output = context.run(Default::default(), |ctx| {
            super::theme::apply_theme(ctx, mode);
        });
        let commands = &output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .expect("root viewport output")
            .commands;
        assert!(
            commands.iter().any(
                |cmd| matches!(cmd, egui::ViewportCommand::SetTheme(theme) if *theme == expected)
            ),
            "expected SetTheme({expected:?}) in viewport commands: {commands:?}"
        );
    }
}

fn render_empty_main(language: Language, screen: egui::Rect) -> egui::FullOutput {
    let mut app = test_app();
    app.busy = false;
    app.config.language = language.code().into();
    render_app(&mut app, screen)
}

fn render_app(app: &mut OnomeditApp, screen: egui::Rect) -> egui::FullOutput {
    use eframe::App;

    let context = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut render = || {
        let mut input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        input
            .viewports
            .get_mut(&egui::ViewportId::ROOT)
            .unwrap()
            .native_pixels_per_point = Some(1.5);
        context.run(input, |ctx| app.update(ctx, &mut frame))
    };
    let _ = render();
    render()
}

#[test]
fn empty_dropzone_keeps_all_three_buttons_inside_border() {
    use egui::epaint::Shape;

    for language in ALL_LANGUAGES {
        for size in [
            [1020.0, 574.0],
            [1020.0, 538.0],
            [760.0, 520.0],
            [1020.0, 690.0],
        ] {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
            let output = render_empty_main(language, screen);
            let rects: Vec<_> = output
                .shapes
                .iter()
                .filter_map(|shape| match &shape.shape {
                    Shape::Rect(rect) => Some(rect.rect),
                    _ => None,
                })
                .collect();
            // The dashed stroke follows the filled drop zone's outer rectangle.
            let border = output
                .shapes
                .iter()
                .find_map(|shape| match &shape.shape {
                    Shape::Rect(rect)
                        if rect.corner_radius == egui::CornerRadius::same(12)
                            && rect.rect.width() > screen.width() * 0.8 =>
                    {
                        Some(rect.rect)
                    }
                    _ => None,
                })
                .expect("empty drop zone");
            for label in ["添加文件…", "添加文件夹…", "从剪贴板"].map(|s| language.text(s))
            {
                let center = output
                    .shapes
                    .iter()
                    .rev()
                    .find_map(|shape| match &shape.shape {
                        Shape::Text(text) if text.galley.job.text == label => {
                            Some(text.pos + text.galley.size() * 0.5)
                        }
                        _ => None,
                    })
                    .unwrap();
                let button = rects
                    .iter()
                    .filter(|rect| rect.contains(center))
                    .min_by(|a, b| a.area().total_cmp(&b.area()))
                    .unwrap();
                assert!(
                    border.shrink(5.0).contains_rect(*button),
                    "{size:?} {label}: {button:?}, border {border:?}"
                );
            }
        }
    }
}

#[test]
fn scaled_window_keeps_main_actions_visible_in_both_languages() {
    // 1080p at 150% with room for the taskbar and window decorations.
    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(1020.0, 538.0));
    for language in ALL_LANGUAGES {
        let output = render_empty_main(language, screen);
        for action in [
            "开始（打开编辑器）",
            "内置编辑",
            "直接应用规则（跳过编辑器）",
            "预览（进入重命名确认）",
        ] {
            let label = language.text(action);
            assert!(
                output.shapes.iter().any(|shape| {
                    let egui::epaint::Shape::Text(text) = &shape.shape else {
                        return false;
                    };
                    let bounds = egui::Rect::from_min_size(text.pos, text.galley.size());
                    text.galley.job.text == label
                        && screen.intersect(shape.clip_rect).contains_rect(bounds)
                }),
                "missing or clipped action: {label}"
            );
        }
    }
}

#[test]
fn mini_viewport_threshold_and_mini_views_render_cleanly() {
    use super::mini_view::{MINI_HEIGHT_THRESHOLD, MINI_WIDTH_THRESHOLD, is_mini_viewport};

    assert!(is_mini_viewport(egui::vec2(
        MINI_WIDTH_THRESHOLD - 1.0,
        600.0
    )));
    assert!(is_mini_viewport(egui::vec2(
        900.0,
        MINI_HEIGHT_THRESHOLD - 1.0
    )));
    assert!(!is_mini_viewport(egui::vec2(
        MINI_WIDTH_THRESHOLD,
        MINI_HEIGHT_THRESHOLD
    )));

    let root = tempfile::tempdir().unwrap();
    let file_a = root.path().join("土木253 康桂铭.png");
    fs::write(&file_a, "data").unwrap();

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let context = egui::Context::default();
        let mut app = test_app();
        app.busy = false;
        app.theme_mode = mode;
        let palette = app.palette();
        let mini_input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(400.0, 420.0),
            )),
            ..Default::default()
        };

        // Empty mini mode renders compact top bar + dropzone + short action buttons
        let output = context.run(mini_input.clone(), |ctx| {
            app.show_top_bar(ctx, &palette, true);
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_main_mini(ctx, ui, &palette);
            });
        });
        let texts: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(texts.contains(&"迷你"), "{texts:?}");
        assert!(texts.contains(&"拖入文件或文件夹"), "{texts:?}");
        assert!(texts.contains(&"开始"), "{texts:?}");

        // Populated mini mode + compact quick edit + compact settings render without panicking
        app.add_paths([file_a.clone()]);
        let _ = context.run(mini_input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_main_mini(ctx, ui, &palette);
            });
        });
        app.open_quick_edit(&egui::Context::default());
        wait_for_worker(&mut app);
        let _ = context.run(mini_input.clone(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_quick_edit(ctx, ui, &palette);
            });
        });
        app.view = View::Settings(SettingsDraft::new(&app.config));
        let _ = context.run(mini_input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                app.show_settings(ctx, ui, &palette);
            });
        });
    }
}

// --- Auto-Rules Presets & Favorites GUI tests ---

fn render_rules_frame(
    context: &egui::Context,
    app: &mut OnomeditApp,
    input: egui::RawInput,
) -> egui::FullOutput {
    let palette = app.palette();
    context.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            app.show_rules(ctx, ui, &palette);
        });
    })
}

fn render_rules_texts(
    context: &egui::Context,
    app: &mut OnomeditApp,
    size: [f32; 2],
) -> Vec<String> {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(size[0], size[1]),
        )),
        ..Default::default()
    };
    // Run two frames so egui settles TopBottomPanel::bottom measured height on a fresh context.
    let _ = render_rules_frame(context, app, input.clone());
    let output = render_rules_frame(context, app, input);
    output
        .shapes
        .iter()
        .filter_map(|shape| match &shape.shape {
            egui::epaint::Shape::Text(text) => Some(text.galley.job.text.clone()),
            _ => None,
        })
        .collect()
}

fn rules_for_drag(count: usize) -> OnomeditApp {
    let mut app = test_app();
    app.config.auto_rules = (0..count)
        .map(|idx| Rule {
            kind: "insert".into(),
            insert: idx.to_string(),
            enabled: idx != 1,
            ..Rule::default()
        })
        .collect();
    app.view = View::Rules(Box::new(RulesDraft::new(&app.config)));
    app
}

fn rule_handle(ctx: &egui::Context, idx: usize) -> egui::Pos2 {
    ctx.read_response(egui::Id::new(("rule_drag", idx)))
        .expect("rule drag handle")
        .rect
        .center()
}

fn rule_pointer(pos: egui::Pos2, pressed: bool) -> egui::Event {
    egui::Event::PointerButton {
        pos,
        pressed,
        button: egui::PointerButton::Primary,
        modifiers: egui::Modifiers::NONE,
    }
}

fn press_rule_handle(ctx: &egui::Context, app: &mut OnomeditApp, pos: egui::Pos2) {
    render_rules_frame(
        ctx,
        app,
        egui::RawInput {
            events: vec![egui::Event::PointerMoved(pos), rule_pointer(pos, true)],
            ..Default::default()
        },
    );
    assert!(egui::DragAndDrop::has_any_payload(ctx));
}

fn rule_list_bottom(ctx: &egui::Context, app: &mut OnomeditApp) -> f32 {
    render_rules_frame(ctx, app, Default::default())
        .shapes
        .iter()
        .find(|shape| matches!(&shape.shape, egui::Shape::Text(t) if t.galley.job.text == "#1"))
        .expect("first rule badge")
        .clip_rect
        .bottom()
}

fn click_rules_text(ctx: &egui::Context, app: &mut OnomeditApp, label: &str) {
    let output = render_rules_frame(ctx, app, Default::default());
    let pos = output
        .shapes
        .iter()
        .find_map(|shape| {
            let egui::Shape::Text(text) = &shape.shape else {
                return None;
            };
            let rect = text.visual_bounding_rect();
            (text.galley.job.text.starts_with(label) && shape.clip_rect.contains(rect.center()))
                .then_some(rect.center())
        })
        .unwrap_or_else(|| panic!("no visible {label}"));
    for event in [
        egui::Event::PointerMoved(pos),
        rule_pointer(pos, true),
        rule_pointer(pos, false),
    ] {
        render_rules_frame(
            ctx,
            app,
            egui::RawInput {
                events: vec![event],
                ..Default::default()
            },
        );
    }
}

#[test]
fn compact_rules_panels_toggle_independently_without_changing_the_draft() {
    for language in ALL_LANGUAGES {
        let ctx = egui::Context::default();
        super::theme::apply_theme(&ctx, ThemeMode::Light);
        let mut app = rules_for_drag(3);
        app.config.language = language.code().into();
        // Space left in a mini window after the navigation and status bars.
        let size = [340.0, 250.0];
        let texts = render_rules_texts(&ctx, &mut app, size);
        for label in ["添加规则", "保存规则", "预设库", "规则选项", "实时规则预览"]
        {
            assert!(
                texts.iter().any(|t| t == language.text(label)),
                "{label}: {texts:?}"
            );
        }
        for label in ["常用预设", "撤销套用", "复制", "示例文件名"] {
            assert!(!texts.iter().any(|t| t == language.text(label)));
        }
        assert!(texts.iter().any(|t| t == "#1"));
        for label in ["预设库", "规则选项"] {
            click_rules_text(&ctx, &mut app, language.text(label));
        }
        let View::Rules(draft) = &app.view else {
            panic!("expected rules")
        };
        assert!(draft.options_open && draft.preset_panel_open);
        for label in ["规则选项", "预设库", "实时规则预览"] {
            click_rules_text(&ctx, &mut app, language.text(label));
        }
        let texts = render_rules_texts(&ctx, &mut app, size);
        assert!(
            texts.iter().any(|t| t == language.text("示例文件名")),
            "{texts:?}"
        );
        assert!(texts.iter().any(|t| t == language.text("添加规则")));
        click_rules_text(&ctx, &mut app, language.text("实时规则预览"));
        render_rules_texts(&ctx, &mut app, size);
        click_rules_text(&ctx, &mut app, "[name]");
        let View::Rules(draft) = &app.view else {
            panic!("expected rules")
        };
        assert_eq!(draft.expanded_rules, [true, false, false]);
        assert_eq!(draft.config.auto_rules, app.config.auto_rules);
        click_rules_text(&ctx, &mut app, "[name]");
        click_rules_text(&ctx, &mut app, language.text("添加规则"));
        let View::Rules(draft) = &app.view else {
            panic!("expected rules")
        };
        assert_eq!(draft.expanded_rules, [false, false, false, true]);
        assert_eq!(draft.config.auto_rules.last(), Some(&Rule::default()));
        for _ in 0..30 {
            render_rules_frame(&ctx, &mut app, Default::default());
        }
        let texts = render_rules_texts(&ctx, &mut app, size);
        assert!(texts.iter().any(|t| t == "#4"));
        assert!(texts.iter().any(|t| t == language.text("查找")));
        let texts = render_rules_texts(&ctx, &mut app, [1020.0, 690.0]);
        assert!(!texts.iter().any(|t| t == language.text("示例文件名")));
    }
}

#[test]
fn rule_delete_moves_between_header_and_editor_at_mini_thresholds() {
    for language in ALL_LANGUAGES {
        let ctx = egui::Context::default();
        super::theme::apply_theme(&ctx, ThemeMode::Dark);
        let mut app = rules_for_drag(2);
        app.config.language = language.code().into();
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules")
        };
        draft.config.auto_rules[0].insert = "long rule ".repeat(40);
        let delete = language.text("删除");
        for size in [[759.0, 600.0], [1020.0, 519.0]] {
            let texts = render_rules_texts(&ctx, &mut app, size);
            assert!(!texts.iter().any(|t| t == delete));
        }
        click_rules_text(&ctx, &mut app, "[name]");
        let texts = render_rules_texts(&ctx, &mut app, [1020.0, 519.0]);
        assert_eq!(texts.iter().filter(|t| *t == delete).count(), 1);

        for size in [[760.0, 520.0], [1280.0, 690.0]] {
            let texts = render_rules_texts(&ctx, &mut app, size);
            assert_eq!(texts.iter().filter(|t| *t == delete).count(), 2);
            let output = render_rules_frame(&ctx, &mut app, Default::default());
            let mut summaries = Vec::new();
            let mut buttons = Vec::new();
            for shape in &output.shapes {
                if let egui::Shape::Text(t) = &shape.shape {
                    if t.galley.job.text == delete {
                        buttons.push(t.visual_bounding_rect());
                    } else if t.galley.job.text.starts_with("[name]") {
                        summaries.push(t.visual_bounding_rect());
                    }
                }
            }
            assert_eq!(summaries.len(), 2);
            for (summary, button) in summaries.iter().zip(buttons) {
                assert!(summary.right() < button.left());
                assert!((summary.center().y - button.center().y).abs() < 5.0);
                assert!(button.right() > size[0] - 60.0 && button.right() < size[0]);
            }
        }
        click_rules_text(&ctx, &mut app, "[name]");
        click_rules_text(&ctx, &mut app, delete);
        let View::Rules(draft) = &app.view else {
            panic!("expected rules")
        };
        assert_eq!(draft.config.auto_rules, app.config.auto_rules[1..]);
        assert_eq!(draft.expanded_rules, [false]);
    }
}

#[test]
fn preset_toolbar_and_cards_adapt_to_the_window_width() {
    for language in ALL_LANGUAGES {
        for (width, columns) in [(1280.0, 4), (1020.0, 3), (760.0, 2), (420.0, 1), (340.0, 1)] {
            let mut app = rules_for_drag(2);
            app.busy = false;
            app.config.language = language.code().into();
            let View::Rules(draft) = &mut app.view else {
                panic!("expected rules")
            };
            draft.preset_panel_open = true;
            draft.has_previous_backup = true;
            let long = "Very long preset name 很长的自定义预设名称 ".repeat(10);
            draft.preset_store.presets.push(presets::RulePreset {
                id: "user.long".into(),
                name: long.clone(),
                description: String::new(),
                favorite: true,
                rules: vec![Rule::default()],
            });
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(width, 850.0));
            let output = render_app(&mut app, screen);
            let labels = |label: &str| {
                output
                    .shapes
                    .iter()
                    .filter_map(|shape| {
                        let egui::Shape::Text(t) = &shape.shape else {
                            return None;
                        };
                        let rect = t.visual_bounding_rect();
                        (t.galley.job.text == label && shape.clip_rect.contains(rect.center()))
                            .then_some((rect, t.galley.elided))
                    })
                    .collect::<Vec<_>>()
            };
            for preset in presets::builtin_presets(language.code())
                .iter()
                .take(2 * columns - 1)
            {
                let cells = labels(&preset.name);
                assert_eq!(cells.len(), 1, "missing {} at {width}", preset.name);
                assert!(!cells[0].1, "truncated {} at {width}", preset.name);
            }
            let import = labels(language.text("导入…"))[0].0;
            let export = labels(language.text("导出…"))[0].0;
            assert!((import.center().y - export.center().y).abs() < 4.0);
            assert!(import.right() < export.left() && export.right() < width);
            if columns > 1 {
                let filter = labels(language.text("我的预设"))[0].0;
                assert!((filter.center().y - import.center().y).abs() < 4.0);
                assert!(filter.right() < import.left());
            }

            let append = labels(language.text("追加"));
            let replace = labels(language.text("替换"));
            assert_eq!(
                append.len(),
                2 * columns,
                "{language:?} {width}: {append:?}"
            );
            assert_eq!(replace.len(), append.len());
            let (name, elided) = labels(&long)[0];
            assert!(elided && name.bottom() < append[0].0.top());
            assert!(name.left() < replace[0].0.left());
            for col in 0..columns {
                let top = append[col].0;
                let bottom = append[col + columns].0;
                assert!((top.left() - bottom.left()).abs() < 1.0);
                assert!((top.top() - append[0].0.top()).abs() < 1.0);
                assert!(top.bottom() < bottom.top());
                assert!(top.right() < replace[col].0.left());
                if col > 0 {
                    assert!(replace[col - 1].0.right() < top.left());
                    assert!(name.right() < top.left());
                }
            }
        }
    }
}

#[test]
fn expanded_rules_remain_reachable_below_presets_in_short_windows() {
    for (language, size) in [
        (Language::ZhCn, [340.0, 250.0]),
        (Language::EnUs, [340.0, 250.0]),
        (Language::EnUs, [760.0, 520.0]),
    ] {
        let ctx = egui::Context::default();
        super::theme::apply_theme(&ctx, ThemeMode::Dark);
        let mut app = rules_for_drag(2);
        app.config.language = language.code().into();
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules")
        };
        draft.options_open = true;
        draft.preset_panel_open = true;
        draft.preview_open = Some(true);
        draft.has_previous_backup = true;
        draft.save_preset_modal = Some(SavePresetForm::default());
        draft.preset_filter = PresetFilter::User;
        draft.preset_store.presets.push(presets::RulePreset {
            id: "user.test".into(),
            name: "long preset ".repeat(15),
            description: String::new(),
            favorite: false,
            rules: vec![Rule::default()],
        });
        draft.expanded_rules[1] = true;
        draft.config.auto_rules[0].insert = "long summary ".repeat(20);
        draft.config.auto_rules[1].kind = "replace_icase".into();
        render_rules_texts(&ctx, &mut app, size);
        let mut seen = HashSet::new();
        for _ in 0..50 {
            let output = render_rules_frame(
                &ctx,
                &mut app,
                egui::RawInput {
                    events: vec![
                        egui::Event::PointerMoved(egui::pos2(12.0, 80.0)),
                        egui::Event::MouseWheel {
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -40.0),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                    ..Default::default()
                },
            );
            let mut visible = Vec::new();
            for shape in &output.shapes {
                let egui::Shape::Text(text) = &shape.shape else {
                    continue;
                };
                let rect = text.visual_bounding_rect();
                let label = &text.galley.job.text;
                if !shape.clip_rect.contains(rect.center()) || text.galley.rows.len() > 1 {
                    continue;
                }
                assert!(
                    rect.left() >= 0.0 && rect.right() <= size[0],
                    "{label} at {rect:?}"
                );
                for (other, bounds) in &visible {
                    assert!(
                        !rect.shrink(1.0).intersects(*bounds),
                        "{label} at {rect:?} overlaps {other} at {bounds:?}"
                    );
                }
                visible.push((label, rect));
                seen.insert(label.clone());
            }
            assert!(
                visible
                    .iter()
                    .any(|(label, _)| *label == language.text("实时规则预览"))
            );
        }
        for label in [
            "保存规则",
            "存为预设",
            "导入…",
            "保存预设",
            "追加",
            "#1",
            "#2",
            "复制",
            "查找",
            "条件正则（可选）",
        ] {
            assert!(
                seen.contains(language.text(label)),
                "missing {label} at {size:?}: {seen:?}"
            );
        }
    }
}

#[test]
fn rule_drag_moves_whole_rules_only_on_drop_and_updates_preview() {
    let ctx = egui::Context::default();
    let mut app = rules_for_drag(3);
    let size = [900.0, 900.0];
    let original = app.config.auto_rules.clone();
    let texts = render_rules_texts(&ctx, &mut app, size);
    assert!(texts.iter().any(|text| text == "20My Photo 01.JPG"));
    let first = rule_handle(&ctx, 0);
    let last = rule_handle(&ctx, 2);
    let after_last = last + (last - first) * 0.25;
    let frame = |app: &mut OnomeditApp, events| {
        render_rules_frame(
            &ctx,
            app,
            egui::RawInput {
                events,
                ..Default::default()
            },
        );
    };
    let check = |app: &OnomeditApp, order: [usize; 3]| {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view")
        };
        assert_eq!(
            draft.config.auto_rules,
            order.map(|idx| original[idx].clone())
        );
        assert_eq!(app.config.auto_rules, original);
    };

    press_rule_handle(&ctx, &mut app, first);
    frame(&mut app, vec![egui::Event::PointerMoved(after_last)]);
    check(&app, [0, 1, 2]);
    frame(&mut app, vec![rule_pointer(after_last, false)]);
    check(&app, [1, 2, 0]);
    let texts = render_rules_texts(&ctx, &mut app, size);
    assert!(texts.iter().any(|text| text == "02My Photo 01.JPG"));

    for (end, escape, expected) in [
        (first, true, [1, 2, 0]),
        (egui::pos2(2.0, 2.0), false, [1, 2, 0]),
        (last, false, [1, 2, 0]),
        (first, false, [0, 1, 2]),
    ] {
        press_rule_handle(&ctx, &mut app, last);
        frame(&mut app, vec![egui::Event::PointerMoved(end)]);
        if escape {
            frame(
                &mut app,
                vec![egui::Event::Key {
                    key: egui::Key::Escape,
                    physical_key: None,
                    pressed: true,
                    repeat: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
        }
        frame(&mut app, vec![rule_pointer(end, false)]);
        check(&app, expected);
    }
}

#[test]
fn holding_rule_handle_at_edge_without_moving_does_not_scroll() {
    let ctx = egui::Context::default();
    let mut app = rules_for_drag(12);
    render_rules_texts(&ctx, &mut app, [900.0, 720.0]);
    // Put a handle just inside the auto-scroll zone.
    let height = 720.0 + rule_handle(&ctx, 3).y + 12.0 - rule_list_bottom(&ctx, &mut app);
    render_rules_texts(&ctx, &mut app, [900.0, height]);
    let start = rule_handle(&ctx, 3);
    press_rule_handle(&ctx, &mut app, start);
    for _ in 0..20 {
        render_rules_frame(&ctx, &mut app, Default::default());
    }
    assert_eq!(rule_handle(&ctx, 3), start);
}

#[test]
fn rule_drag_scrolls_at_list_edge_in_both_layouts() {
    for width in [520.0, 900.0] {
        let ctx = egui::Context::default();
        let mut app = rules_for_drag(20);
        render_rules_texts(&ctx, &mut app, [width, 720.0]);
        let first = rule_handle(&ctx, 0);
        let edge = egui::pos2(first.x, rule_list_bottom(&ctx, &mut app) - 8.0);
        assert!(rule_handle(&ctx, 19).y > edge.y + 8.0);
        press_rule_handle(&ctx, &mut app, first);
        render_rules_frame(
            &ctx,
            &mut app,
            egui::RawInput {
                events: vec![egui::Event::PointerMoved(edge)],
                ..Default::default()
            },
        );
        for _ in 0..8 {
            render_rules_frame(&ctx, &mut app, Default::default());
        }
        assert!(rule_handle(&ctx, 0).y < first.y - 10.0, "width {width}");
    }
}

#[test]
fn open_rules_loads_all_builtins_without_creating_presets_file() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let presets_path = dir.path().join("rule_presets.json");
    fs::write(&config_path, r#"{"editor":"notepad","auto_rules":[]}"#).unwrap();

    let mut app = test_app();
    app.busy = false;
    app.open_rules_with_presets(&config_path, &presets_path);

    let View::Rules(draft) = &app.view else {
        panic!("expected rules view");
    };
    let entries = draft.preset_store.all_entries("zh-CN");
    assert_eq!(
        entries
            .iter()
            .map(|entry| entry.preset.id.as_str())
            .collect::<Vec<_>>(),
        presets::builtin_preset_ids()
    );
    assert!(
        entries
            .iter()
            .all(|entry| entry.source == PresetSource::Builtin)
    );
    assert!(!draft.has_previous_backup);
    assert!(!draft.preset_panel_open);
    assert_eq!(draft.preset_filter, PresetFilter::All);
    assert!(
        !presets_path.exists(),
        "opening rules view must not create rule_presets.json on disk"
    );
}

#[test]
fn applying_builtin_preset_updates_draft_and_preview_without_touching_config_and_supports_undo() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let presets_path = dir.path().join("rule_presets.json");
    let initial_config_json = r#"{"editor":"notepad","apply_rules":true,"enable_auto_rules":true,"auto_rules":[{"scope":"stem","kind":"replace","find":"draft","replace":"final","enabled":true}]}"#;
    fs::write(&config_path, initial_config_json).unwrap();
    let original_bytes = fs::read(&config_path).unwrap();

    let mut app = test_app();
    app.busy = false;
    app.open_rules_with_presets(&config_path, &presets_path);

    let space_lower = presets::builtin_presets("zh-CN")
        .into_iter()
        .find(|preset| preset.id == "builtin.space_to_hyphen_lower")
        .unwrap();
    let lower_ext = presets::builtin_presets("zh-CN")
        .into_iter()
        .find(|preset| preset.id == "builtin.lowercase_ext")
        .unwrap();

    // Append built-in preset rules
    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        assert_eq!(draft.config.auto_rules.len(), 1);
        draft.apply_preset(&space_lower.rules, false);
        assert_eq!(draft.config.auto_rules.len(), 3);
        assert_eq!(draft.undo_stack.len(), 1);
    }

    // Live preview reflects appended rules ("My Photo 01.JPG" -> "my-photo-01.JPG")
    let context = egui::Context::default();
    let texts = render_rules_texts(&context, &mut app, [1020.0, 690.0]);
    assert!(
        texts.iter().any(|t| t == "my-photo-01.JPG"),
        "live preview should reflect appended rules: {texts:?}"
    );
    assert_eq!(fs::read(&config_path).unwrap(), original_bytes);

    // Replace with another built-in preset ("My Photo 01.JPG" -> "My Photo 01.jpg")
    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        draft.apply_preset(&lower_ext.rules, true);
        assert_eq!(draft.config.auto_rules.len(), 1);
        assert_eq!(draft.undo_stack.len(), 2);
    }
    let texts = render_rules_texts(&context, &mut app, [1020.0, 690.0]);
    assert!(
        texts.iter().any(|t| t == "My Photo 01.jpg"),
        "live preview should reflect replaced rules: {texts:?}"
    );

    // Undo restores previous 3-rule state, then initial 1-rule state
    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        assert!(draft.undo_last_apply());
        assert_eq!(draft.config.auto_rules.len(), 3);
        assert!(draft.undo_last_apply());
        assert_eq!(draft.config.auto_rules.len(), 1);
        assert_eq!(draft.config.auto_rules, draft.initial_rules);
        assert!(!draft.undo_last_apply());

        // Clear all + restore initial + bounded undo cap
        assert!(draft.clear_all_rules());
        assert!(draft.config.auto_rules.is_empty());
        assert!(draft.restore_initial_rules());
        assert_eq!(draft.config.auto_rules, draft.initial_rules);

        for idx in 0..(MAX_RULES_UNDO_STEPS + 5) {
            draft.apply_preset(
                &[Rule {
                    scope: PathType::Stem,
                    kind: "replace".into(),
                    find: format!("k{idx}"),
                    replace: "v".into(),
                    ..Rule::default()
                }],
                true,
            );
        }
        assert_eq!(draft.undo_stack.len(), MAX_RULES_UNDO_STEPS);
    }

    // Cancel discards all unsaved changes and never writes config.json
    app.view = View::Main;
    assert_eq!(fs::read(&config_path).unwrap(), original_bytes);
    assert!(!presets_path.exists());
}

#[test]
fn saving_user_preset_handles_enabled_only_and_duplicate_conflict_policies_without_touching_config()
{
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let presets_path = dir.path().join("rule_presets.json");
    fs::write(&config_path, r#"{"editor":"notepad","auto_rules":[]}"#).unwrap();
    let original_config_bytes = fs::read(&config_path).unwrap();

    let mut app = test_app();
    app.busy = false;
    app.open_rules_with_presets(&config_path, &presets_path);

    let rule_enabled = Rule {
        scope: PathType::Stem,
        kind: "replace".into(),
        find: "IMG_".into(),
        replace: "trip_".into(),
        enabled: true,
        ..Rule::default()
    };
    let rule_disabled = Rule {
        scope: PathType::Ext,
        kind: "convert".into(),
        convert: "lower".into(),
        enabled: false,
        ..Rule::default()
    };

    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        draft.config.auto_rules = vec![rule_enabled.clone(), rule_disabled.clone()];
        draft.save_preset_modal = Some(SavePresetForm {
            name: "照片整理".into(),
            description: "仅保留启用规则".into(),
            favorite: true,
            enabled_only: true,
            duplicate_conflict: false,
        });
    }

    app.save_current_as_preset(DuplicatePolicy::Reject);

    assert_eq!(fs::read(&config_path).unwrap(), original_config_bytes);
    assert!(presets_path.exists());
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(draft.save_preset_modal.is_none());
        assert_eq!(draft.preset_store.presets.len(), 1);
        assert_eq!(draft.preset_store.presets[0].name, "照片整理");
        assert!(draft.preset_store.presets[0].favorite);
        assert_eq!(draft.preset_store.presets[0].rules, vec![rule_enabled]);
        assert!(!draft.has_previous_backup);
    }

    // Submitting a duplicate name with Reject triggers conflict instead of overwriting
    let new_rule = Rule {
        scope: PathType::Stem,
        kind: "convert".into(),
        convert: "upper".into(),
        enabled: true,
        ..Rule::default()
    };
    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        draft.config.auto_rules = vec![new_rule.clone()];
        draft.save_preset_modal = Some(SavePresetForm {
            name: "照片整理".into(),
            description: "新版本".into(),
            favorite: false,
            enabled_only: false,
            duplicate_conflict: false,
        });
    }

    app.save_current_as_preset(DuplicatePolicy::Reject);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(
            draft
                .save_preset_modal
                .as_ref()
                .is_some_and(|form| form.duplicate_conflict),
            "duplicate name must set duplicate_conflict=true"
        );
        assert_eq!(draft.preset_store.presets.len(), 1);
    }

    // Choosing SaveCopy creates "照片整理 (2)" and preserves original
    app.save_current_as_preset(DuplicatePolicy::SaveCopy);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(draft.save_preset_modal.is_none());
        assert_eq!(draft.preset_store.presets.len(), 2);
        assert_eq!(draft.preset_store.presets[0].name, "照片整理");
        assert_eq!(draft.preset_store.presets[1].name, "照片整理 (2)");
        assert_eq!(draft.preset_store.presets[1].rules, vec![new_rule.clone()]);
    }

    // Choosing Overwrite updates original in place and writes .prev backup
    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        draft.save_preset_modal = Some(SavePresetForm {
            name: "照片整理".into(),
            description: "覆盖后的说明".into(),
            favorite: false,
            enabled_only: false,
            duplicate_conflict: true,
        });
    }
    app.save_current_as_preset(DuplicatePolicy::Overwrite);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(draft.save_preset_modal.is_none());
        assert_eq!(draft.preset_store.presets.len(), 2);
        assert_eq!(draft.preset_store.presets[0].description, "覆盖后的说明");
        assert_eq!(draft.preset_store.presets[0].rules, vec![new_rule]);
        assert!(draft.has_previous_backup);
        assert!(presets::previous_backup_path(&presets_path).exists());
    }
    assert_eq!(fs::read(&config_path).unwrap(), original_config_bytes);
}

#[test]
fn toggling_favorite_persists_builtin_and_user_presets_without_touching_config() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let presets_path = dir.path().join("rule_presets.json");
    fs::write(&config_path, r#"{"editor":"notepad"}"#).unwrap();
    let original_config_bytes = fs::read(&config_path).unwrap();

    let mut app = test_app();
    app.busy = false;
    app.open_rules_with_presets(&config_path, &presets_path);

    // Toggle built-in favorite on
    app.toggle_preset_favorite("builtin.url_decode");
    assert!(presets_path.exists());
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(draft.preset_store.is_favorite("builtin.url_decode"));
    }

    // Save a user preset (not favorite) then toggle favorite on
    {
        let View::Rules(draft) = &mut app.view else {
            panic!("expected rules view");
        };
        draft.config.auto_rules = vec![Rule {
            scope: PathType::Stem,
            kind: "convert".into(),
            convert: "lower".into(),
            ..Rule::default()
        }];
        draft.save_preset_modal = Some(SavePresetForm {
            name: "Custom Fav".into(),
            description: String::new(),
            favorite: false,
            enabled_only: false,
            duplicate_conflict: false,
        });
    }
    app.save_current_as_preset(DuplicatePolicy::Reject);
    let user_id = {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        draft.preset_store.presets[0].id.clone()
    };
    app.toggle_preset_favorite(&user_id);

    // Reload from disk and verify both persisted while config.json remained untouched
    let reloaded = presets::try_load_from(&presets_path).unwrap();
    assert!(reloaded.is_favorite("builtin.url_decode"));
    assert!(reloaded.is_favorite(&user_id));
    assert_eq!(fs::read(&config_path).unwrap(), original_config_bytes);
}

#[test]
fn import_export_delete_rollback_and_external_change_flow() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let presets_path = dir.path().join("rule_presets.json");
    fs::write(&config_path, r#"{"editor":"notepad"}"#).unwrap();

    let mut app = test_app();
    app.busy = false;
    app.open_rules_with_presets(&config_path, &presets_path);

    // 1. Import bundle with regex warning
    let bundle_path = dir.path().join("bundle.json");
    fs::write(
        &bundle_path,
        r#"{"version":1,"presets":[{"name":"Shared","rules":[{"scope":"stem","kind":"regex","find":"(","replace":""}]}]}"#,
    )
    .unwrap();
    app.import_presets_from_path(&bundle_path);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert_eq!(draft.preset_store.presets.len(), 1);
        assert_eq!(draft.preset_store.presets[0].name, "Shared");
        assert!(draft.has_previous_backup);
        let (notice, is_error) = draft.preset_notice.as_ref().unwrap();
        assert!(!is_error);
        assert!(notice.contains("无效正则警告"), "{notice}");
    }

    // 2. Import single preset with duplicate name -> saved as "Shared (2)"
    let single_path = dir.path().join("single.json");
    fs::write(
        &single_path,
        r#"{"name":"Shared","description":"copy","rules":[{"scope":"stem","kind":"replace","find":"a","replace":"b"}]}"#,
    )
    .unwrap();
    app.import_presets_from_path(&single_path);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert_eq!(draft.preset_store.presets.len(), 2);
        assert_eq!(draft.preset_store.presets[1].name, "Shared (2)");
        let (notice, is_error) = draft.preset_notice.as_ref().unwrap();
        assert!(!is_error);
        assert!(notice.contains("Shared -> Shared (2)"), "{notice}");
    }

    // 3. Import bare auto_rules array -> named after file stem
    let bare_path = dir.path().join("camera_cleanup.json");
    fs::write(
        &bare_path,
        r#"[{"scope":"ext","kind":"convert","convert":"lower"}]"#,
    )
    .unwrap();
    app.import_presets_from_path(&bare_path);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert_eq!(draft.preset_store.presets.len(), 3);
        assert_eq!(draft.preset_store.presets[2].name, "camera_cleanup");
    }

    // 4. Export all user presets and single preset
    let export_all = dir.path().join("export_all.json");
    app.export_presets_to_path(&export_all, None);
    let parsed_all =
        presets::parse_import_bytes(&fs::read(&export_all).unwrap(), "fallback").unwrap();
    assert_eq!(parsed_all.len(), 3);

    let first_id = {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        draft.preset_store.presets[0].id.clone()
    };
    let export_one = dir.path().join("export_one.json");
    app.export_presets_to_path(&export_one, Some(&first_id));
    let parsed_one =
        presets::parse_import_bytes(&fs::read(&export_one).unwrap(), "fallback").unwrap();
    assert_eq!(parsed_one.len(), 1);
    assert_eq!(parsed_one[0].name, "Shared");

    // 5. Delete user preset creates .prev, rollback restores deleted preset
    app.delete_user_preset(&first_id);
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert_eq!(draft.preset_store.presets.len(), 2);
        assert!(draft.has_previous_backup);
    }
    app.rollback_preset_store();
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert_eq!(draft.preset_store.presets.len(), 3);
        assert_eq!(draft.preset_store.presets[0].name, "Shared");
    }

    // 6. External modification sets preset_external_change and reload_presets recovers cleanly
    let mut external = presets::try_load_from(&presets_path).unwrap();
    external
        .set_favorite("builtin.seq_suffix", true, "zh-CN")
        .unwrap();
    presets::commit_at(external, &presets_path, false).unwrap();

    app.toggle_preset_favorite("builtin.url_decode");
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(draft.preset_external_change);
        assert!(draft.preset_notice.as_ref().is_some_and(|(_, err)| *err));
        assert!(!draft.preset_store.is_favorite("builtin.url_decode"));
    }

    app.reload_presets();
    {
        let View::Rules(draft) = &app.view else {
            panic!("expected rules view");
        };
        assert!(!draft.preset_external_change);
        assert!(draft.preset_store.is_favorite("builtin.seq_suffix"));
    }
}

#[test]
fn rules_view_with_presets_forms_and_confirmations_renders_cleanly_in_both_languages_and_sizes() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.json");
    let presets_path = dir.path().join("rule_presets.json");
    fs::write(&config_path, r#"{"editor":"notepad","auto_rules":[]}"#).unwrap();

    for language in ALL_LANGUAGES {
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            for size in [
                [1020.0, 690.0],
                [760.0, 520.0],
                [420.0, 420.0],
                [340.0, 340.0],
            ] {
                let context = egui::Context::default();
                let mut app = test_app();
                app.busy = false;
                app.theme_mode = mode;
                app.config.language = language.code().into();
                app.open_rules_with_presets(&config_path, &presets_path);

                // 1. Save-as-preset form with duplicate conflict + external-change notice
                {
                    let View::Rules(draft) = &mut app.view else {
                        panic!("expected rules view");
                    };
                    draft.config.auto_rules.push(Rule {
                        scope: PathType::Stem,
                        kind: "replace".into(),
                        find: " ".into(),
                        replace: "-".into(),
                        ..Rule::default()
                    });
                    draft.preset_panel_open = true;
                    draft.has_previous_backup = true;
                    draft.preset_external_change = true;
                    draft.preset_notice =
                        Some((language.text("已重新加载预设库").to_owned(), true));
                    draft.confirm_delete_preset = None;
                    draft.confirm_rollback_presets = false;
                    draft.save_preset_modal = Some(SavePresetForm {
                        name: "Demo Preset".into(),
                        description: "desc".into(),
                        favorite: true,
                        enabled_only: true,
                        duplicate_conflict: true,
                    });
                }

                let texts = render_rules_texts(&context, &mut app, size);
                assert!(
                    texts.iter().any(|t| t == language.text("自动规则管理")),
                    "missing heading for {language:?} {size:?}: {texts:?}"
                );
                assert!(
                    texts.iter().any(|t| t == language.text("实时规则预览")),
                    "live preview must never clip for {language:?} {size:?}: {texts:?}"
                );
                let is_compact = size[0] < 560.0 || size[1] < 460.0;
                assert!(texts.iter().any(|t| t == language.text("重新加载预设库")));
                if !is_compact {
                    assert!(
                        texts.iter().any(|t| t == language.text("另存副本")),
                        "duplicate conflict save-copy button must render for {language:?} {size:?}"
                    );
                    assert!(
                        texts.iter().any(|t| t == language.text("覆盖已有预设")),
                        "duplicate conflict overwrite button must render for {language:?} {size:?}"
                    );
                }

                // 2. Delete and rollback confirmation bars
                {
                    let View::Rules(draft) = &mut app.view else {
                        panic!("expected rules view");
                    };
                    draft.save_preset_modal = None;
                    draft.preset_notice = None;
                    draft.preset_external_change = false;
                    draft.confirm_delete_preset = Some(("user.demo".into(), "Demo Preset".into()));
                    draft.confirm_rollback_presets = true;
                }
                let confirm_texts = render_rules_texts(&context, &mut app, size);
                assert!(
                    confirm_texts
                        .iter()
                        .any(|t| t == language.text("实时规则预览")),
                    "live preview must stay visible during confirmations for {language:?} {size:?}"
                );
                if !is_compact {
                    assert!(
                        confirm_texts.iter().any(|t| t == language.text("确认删除")),
                        "delete confirmation bar must render for {language:?} {size:?}"
                    );
                    assert!(
                        confirm_texts.iter().any(|t| t == language.text("确认恢复")),
                        "rollback confirmation bar must render for {language:?} {size:?}"
                    );
                }

                // 3. Cycle through all filter tabs without panicking
                {
                    let View::Rules(draft) = &mut app.view else {
                        panic!("expected rules view");
                    };
                    draft.confirm_delete_preset = None;
                    draft.confirm_rollback_presets = false;
                }
                for filter in [
                    PresetFilter::All,
                    PresetFilter::Favorites,
                    PresetFilter::Builtin,
                    PresetFilter::User,
                ] {
                    if let View::Rules(draft) = &mut app.view {
                        draft.preset_filter = filter;
                    }
                    let _ = render_rules_texts(&context, &mut app, size);
                }

                // 4. Success appears only in the bottom status bar with the library closed.
                {
                    let View::Rules(draft) = &mut app.view else {
                        panic!("expected rules view");
                    };
                    draft.preset_panel_open = false;
                    draft.preset_notice =
                        Some((language.text("已撤销上一次规则套用").to_owned(), false));
                }
                let collapsed_texts = render_rules_texts(&context, &mut app, size);
                assert!(
                    collapsed_texts
                        .iter()
                        .any(|t| t == language.text("实时规则预览")),
                    "live preview must stay visible when preset panel is collapsed for {language:?} {size:?}"
                );
                let notice = language.text("已撤销上一次规则套用");
                assert!(!collapsed_texts.iter().any(|t| t == notice));
                let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, size.into());
                let output = render_app(&mut app, screen);
                let notices: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|shape| match &shape.shape {
                        egui::Shape::Text(t) if t.galley.job.text == notice => {
                            Some(t.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .collect();
                assert_eq!(notices.len(), 1, "{language:?} {size:?}");
                assert!(notices[0].top() > screen.bottom() - 34.0);
                assert!(screen.contains_rect(notices[0]));
            }
        }
    }
}

#[test]
fn fontconfig_parsing_helpers_handle_valid_empty_and_whitespace_outputs() {
    assert!(has_fc_list_entries(
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc: \n"
    ));
    assert!(has_fc_list_entries(
        "\n  /home/user/.local/share/fonts/NotoSansCJKsc-Regular.otf:\n"
    ));
    assert!(!has_fc_list_entries(""));
    assert!(!has_fc_list_entries("   \n\t\r\n"));
    assert!(!has_fc_list_entries(":\n  :  \n"));

    assert_eq!(
        parse_fc_match_path("/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc"),
        Some((
            "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc".into(),
            0
        ))
    );
    assert_eq!(
        parse_fc_match_path("  /home/user/.local/share/fonts/My CJK Font.otf \r\n"),
        Some(("/home/user/.local/share/fonts/My CJK Font.otf".into(), 0))
    );
    assert_eq!(parse_fc_match_path(""), None);
    assert_eq!(parse_fc_match_path("   \n\t  "), None);
    // Reject bitmap/non-SFNT font formats unsupported by ab_glyph/egui.
    assert_eq!(
        parse_fc_match_path("/usr/share/fonts/X11/misc/unifont.pcf.gz"),
        None
    );
    assert_eq!(
        parse_fc_match_path("/usr/share/fonts/X11/misc/wenquanyi_10pt.pcf"),
        None
    );
    assert_eq!(parse_fc_match_path("/usr/share/fonts/misc/song.bdf"), None);
    assert_eq!(
        parse_fc_match_path("/usr/share/fonts/truetype/MyFont.TTF"),
        Some(("/usr/share/fonts/truetype/MyFont.TTF".into(), 0))
    );

    let user_candidates = linux_user_font_candidates(Path::new("/home/demo"));
    assert!(user_candidates.contains(&std::path::PathBuf::from(
        "/home/demo/.local/share/fonts/NotoSansCJK-Regular.ttc"
    )));
    assert!(user_candidates.contains(&std::path::PathBuf::from(
        "/home/demo/.local/share/fonts/NotoSansCJKsc-Regular.otf"
    )));
}

#[test]
fn fontconfig_preserves_collection_face_and_rejects_unavailable_indices() {
    use super::theme::fontconfig_data;
    let path = "/fonts/My CJK Font.ttc";
    assert_eq!(
        parse_fc_match_path(&format!("{path}\t2\r\n")),
        Some((path.into(), 2))
    );
    assert_eq!(
        parse_fc_match_path("font.otf\t\n"),
        Some(("font.otf".into(), 0))
    );
    for invalid in ["-1", "NaN", "65536", "4294967296", "2.5"] {
        assert_eq!(parse_fc_match_path(&format!("{path}\t{invalid}")), None);
    }
    let mut sfnt = vec![0; 12];
    sfnt[..4].copy_from_slice(b"OTTO");
    assert_eq!(fontconfig_data(sfnt.clone(), 0).unwrap().index, 0);
    assert!(fontconfig_data(sfnt.clone(), 1).is_none());
    let mut ttc = b"ttcf\0\x01\0\0".to_vec();
    for word in [3u32, 24, 36, 48] {
        ttc.extend(word.to_be_bytes());
    }
    assert!(fontconfig_data(ttc.clone(), 2).is_none());
    ttc.extend(sfnt.repeat(3));
    assert_eq!(fontconfig_data(ttc.clone(), 2).unwrap().index, 2);
    assert!(fontconfig_data(ttc, 3).is_none());
}

#[test]
fn terminal_only_editor_detection_and_gui_guard() {
    for terminal_cmd in [
        "nano",
        "vi",
        "/usr/bin/vim",
        "vim -f",
        "vim -- -g",
        "gvim -v",
        "mvim -v",
        "nvim -g -f",
        "nvim",
        "micro",
        "pico",
        "joe",
        "jed",
        "hx",
        "helix",
        "emacs -nw",
        "/usr/bin/emacs --no-window-system",
        "\"/usr/bin/emacs\" -q -nw",
        "emacs -t",
        "emacsclient -nw",
        "emacsclient --tty",
    ] {
        assert!(
            is_terminal_only_editor(terminal_cmd),
            "expected terminal-only editor: {terminal_cmd}"
        );
        assert!(
            should_block_terminal_editor_in_gui(terminal_cmd, false),
            "expected GUI guard to block without TTY: {terminal_cmd}"
        );
        assert!(
            !should_block_terminal_editor_in_gui(terminal_cmd, true),
            "expected GUI guard to allow when stdin is a TTY: {terminal_cmd}"
        );
    }

    for gui_or_invalid_cmd in [
        "vim -g -f",
        "/usr/bin/vim -g",
        "vim -fg",
        "gvim",
        "mvim -- -v",
        "emacs",
        "/usr/bin/emacs -q",
        "code -w",
        "kate",
        "gedit",
        "subl -w",
        "",
        "   ",
    ] {
        assert!(
            !is_terminal_only_editor(gui_or_invalid_cmd),
            "expected non-terminal editor: {gui_or_invalid_cmd}"
        );
        assert!(!should_block_terminal_editor_in_gui(
            gui_or_invalid_cmd,
            false
        ));
        assert!(!should_block_terminal_editor_in_gui(
            gui_or_invalid_cmd,
            true
        ));
    }
}

#[test]
fn terminal_editor_blocked_message_is_localized_without_cjk_in_english() {
    let is_cjk = |ch: char| {
        matches!(
            ch,
            '\u{3000}'..='\u{303F}' | '\u{4E00}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}'
        )
    };

    let zh = terminal_editor_blocked_message(Language::ZhCn, "nano");
    assert!(zh.contains("nano"), "{zh}");
    assert!(zh.contains("终端"), "{zh}");
    assert!(zh.contains("内置编辑"), "{zh}");
    assert!(
        zh.contains("code -w") && zh.contains("kate") && zh.contains("gedit"),
        "{zh}"
    );

    let en = terminal_editor_blocked_message(Language::EnUs, "nano");
    assert!(en.contains("nano"), "{en}");
    assert!(en.contains("terminal"), "{en}");
    assert!(en.contains("Quick edit"), "{en}");
    assert!(
        en.contains("code -w") && en.contains("kate") && en.contains("gedit"),
        "{en}"
    );
    assert!(
        !en.chars().any(is_cjk),
        "English message must not contain CJK characters: {en}"
    );
}

#[test]
fn select_gui_editor_from_candidates_prefers_gui_over_terminal_editors() {
    for command in ["vim -g -f", "vim -g", "/usr/bin/vim -gf"] {
        assert_eq!(
            select_gui_editor_from_candidates(
                Some(command),
                Some("kate"),
                |_| true,
                || "nano".into()
            ),
            command
        );
    }
    // VISUAL GUI editor wins over EDITOR
    assert_eq!(
        select_gui_editor_from_candidates(
            Some("code -w"),
            Some("kate"),
            |_| true,
            || "nano".into(),
        ),
        "code -w"
    );

    // Terminal-only VISUAL is skipped in favor of GUI EDITOR
    assert_eq!(
        select_gui_editor_from_candidates(Some("nvim"), Some("kate"), |_| false, || "nano".into()),
        "kate"
    );

    // Terminal-only EDITOR is skipped when a GUI editor exists in PATH
    assert_eq!(
        select_gui_editor_from_candidates(
            None,
            Some("nano"),
            |binary| binary == "gedit",
            || "nano".into(),
        ),
        "gedit"
    );

    // Blank VISUAL + terminal-only EDITOR picks highest-priority GUI editor with -w flag
    assert_eq!(
        select_gui_editor_from_candidates(
            Some("   "),
            Some("/usr/bin/vim"),
            |binary| matches!(binary, "code" | "gedit"),
            || "vi".into(),
        ),
        "code -w"
    );

    // Terminal-only emacs -nw is skipped, whereas GUI emacs is accepted
    assert_eq!(
        select_gui_editor_from_candidates(
            Some("emacs -nw"),
            None,
            |binary| binary == "subl",
            || "nano".into(),
        ),
        "subl -w"
    );
    assert_eq!(
        select_gui_editor_from_candidates(
            Some("emacs"),
            None,
            |binary| binary == "code",
            || "nano".into(),
        ),
        "emacs"
    );

    // Falls back to CLI default when no GUI editor is available
    assert_eq!(
        select_gui_editor_from_candidates(None, Some("nano"), |_| false, || "nano".into()),
        "nano"
    );
}

#[test]
fn linux_file_dialog_dbus_diagnostics_handles_missing_and_present_session() {
    let is_cjk = |ch: char| {
        matches!(
            ch,
            '\u{3000}'..='\u{303F}' | '\u{4E00}'..='\u{9FFF}' | '\u{FF00}'..='\u{FFEF}'
        )
    };

    assert!(is_linux_dbus_session_missing(None));
    assert!(is_linux_dbus_session_missing(Some("")));
    assert!(is_linux_dbus_session_missing(Some("   ")));
    assert!(!is_linux_dbus_session_missing(Some(
        "unix:path=/run/user/1000/bus"
    )));

    let zh_hint =
        diagnose_empty_file_dialog_with_env("settings_browse_editor", None, Language::ZhCn)
            .expect("missing D-Bus should return a status hint");
    assert!(zh_hint.contains("D-Bus"), "{zh_hint}");
    assert!(zh_hint.contains("文件对话框"), "{zh_hint}");

    let en_hint =
        diagnose_empty_file_dialog_with_env("settings_browse_editor", Some(" "), Language::EnUs)
            .expect("blank D-Bus address should return a status hint");
    assert!(en_hint.contains("D-Bus"), "{en_hint}");
    assert!(
        !en_hint.chars().any(is_cjk),
        "English D-Bus hint must not contain CJK characters: {en_hint}"
    );

    assert_eq!(
        diagnose_empty_file_dialog_with_env(
            "settings_browse_editor",
            Some("unix:path=/run/user/1000/bus"),
            Language::EnUs,
        ),
        None
    );
}

fn wait_until_idle(app: &mut OnomeditApp) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.busy && Instant::now() < deadline {
        app.receive_events();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.busy, "worker timed out: {}", app.status);
}

#[test]
fn vanished_glob_like_selection_does_not_match_unrelated_files_in_gui_planning() {
    let root = tempfile::tempdir().unwrap();
    let vanished = root.path().join("photo[1].jpg");
    let unrelated = root.path().join("photo1.jpg");
    let kept = root.path().join("keep.txt");
    fs::write(&vanished, "vanished").unwrap();
    fs::write(&unrelated, "unrelated").unwrap();
    fs::write(&kept, "kept").unwrap();
    let vanished_snapshot = IdentitySnapshot::capture([vanished.as_path()]).unwrap();
    fs::remove_file(&vanished).unwrap();

    let context = egui::Context::default();
    let mut app = test_app();
    app.config.exit_after = false;
    app.config.apply_rules = true;
    app.config.auto_rules = vec![Rule {
        scope: PathType::Stem,
        find: "photo".into(),
        replace: "renamed".into(),
        ..Default::default()
    }];
    app.busy = false;

    // 1. start_plan with only vanished glob-like path must fail instead of matching photo1.jpg.
    app.raw_paths = vec![vanished.clone()];
    app.shown_paths = vec![vanished.clone()];
    app.start_plan(&context, true, true);
    wait_until_idle(&mut app);
    assert!(app.alert.is_some());
    assert!(matches!(app.view, View::Main));
    assert!(unrelated.exists());
    assert!(!root.path().join("renamed1.jpg").exists());

    // 2. start_plan with vanished glob-like path alongside another file only plans the existing one.
    app.alert = None;
    app.raw_paths = vec![vanished.clone(), kept.clone()];
    app.shown_paths = vec![vanished.clone(), kept.clone()];
    app.start_plan(&context, true, true);
    wait_for_worker(&mut app);
    let View::Confirm(state) = &app.view else {
        panic!("expected confirmation view: {}", app.status);
    };
    assert_eq!(state.rows.len(), 1);
    assert_eq!(state.rows[0].pair.old, kept);

    // 3. start_quick_edit_plan must also treat paths literally and never broaden photo[1].jpg.
    app.view = View::Main;
    app.alert = None;
    app.start_quick_edit_plan(
        &context,
        vec![vanished],
        PathType::Stem,
        vanished_snapshot,
        "renamed".into(),
        true,
    );
    wait_until_idle(&mut app);
    assert!(app.alert.is_some());
    assert!(matches!(app.view, View::Main));
    assert!(unrelated.exists());
    assert!(!root.path().join("renamed1.jpg").exists());

    app.join_all_workers();
}

#[test]
fn refresh_failure_while_busy_preserves_busy_and_close_at() {
    let mut app = test_app();
    let deadline = Instant::now() + Duration::from_secs(30);
    app.busy = true;
    app.refresh_generation = 9;
    app.refresh_pending = true;
    app.close_at = Some(deadline);
    app.pending_add_status = Some(PendingAddStatus {
        generation: 9,
        baseline: AddBaseline::Shown(Vec::new()),
    });

    app.sender
        .send(WorkerEvent::RefreshFailed {
            generation: 9,
            error: "refresh worker panic".into(),
        })
        .unwrap();
    app.receive_events();

    assert!(app.busy, "RefreshFailed must not clear busy state");
    assert_eq!(app.close_at, Some(deadline));
    assert!(!app.refresh_pending);
    assert!(app.pending_add_status.is_none());
    assert_eq!(app.alert.as_deref(), Some("refresh worker panic"));
    assert!(app.status.contains("refresh worker panic"));
    assert!(is_error_status(&app.status));
}

#[test]
fn execute_confirmation_and_restore_invalidate_stale_refresh_events() {
    let root = tempfile::tempdir().unwrap();
    let logger = RenameLogger::new(root.path().join("logs"));
    let old = root.path().join("a.txt");
    let new = root.path().join("b.txt");
    fs::write(&old, "payload").unwrap();

    let context = egui::Context::default();
    let mut app = test_app();
    app.config.exit_after = false;
    app.busy = false;
    app.raw_paths = vec![old.clone()];
    app.shown_paths = vec![old.clone()];
    app.refresh_generation = 11;
    app.refresh_pending = true;
    app.view = View::Confirm(ConfirmationState::new(
        vec![RenamePair::new(&old, &new)],
        root.path(),
        Config::default(),
        false,
        IdentitySnapshot::default(),
        None,
    ));

    app.execute_confirmation_with_logger(&context, logger.clone());
    assert!(app.busy);
    assert!(!app.refresh_pending);
    assert_eq!(app.refresh_generation, 12);
    app.sender
        .send(WorkerEvent::RefreshFailed {
            generation: 11,
            error: "stale refresh error".into(),
        })
        .unwrap();
    wait_for_worker(&mut app);
    assert!(!old.exists() && new.exists());
    assert_eq!(app.shown_paths, vec![new.clone()]);

    let snapshot = logger.snapshot(false).unwrap();
    app.refresh_generation = 20;
    app.refresh_pending = true;
    app.execute_restore_with_logger(&context, snapshot, logger);
    assert!(app.busy);
    assert!(!app.refresh_pending);
    assert_eq!(app.refresh_generation, 21);
    app.sender
        .send(WorkerEvent::RefreshFailed {
            generation: 20,
            error: "stale restore refresh error".into(),
        })
        .unwrap();
    wait_for_worker(&mut app);
    assert!(old.exists() && !new.exists());
    assert_eq!(app.shown_paths, vec![old]);

    app.join_all_workers();
}

#[test]
fn format_editor_path_round_trips_special_characters_through_split_command() {
    #[cfg(windows)]
    {
        let plain = r"C:\Tools\editor.exe";
        assert_eq!(format_editor_path(Path::new(plain)), plain);
        for raw in [
            plain,
            r"C:\Program Files\Notepad++\notepad++.exe",
            r"C:\Users\O'Brien\Tools\notepad++.exe",
            r"C:\Users\O'Brien\My Tools\notepad++.exe",
        ] {
            let formatted = format_editor_path(Path::new(raw));
            assert_eq!(
                editor::split_command(&formatted).unwrap(),
                vec![raw.to_owned()],
                "failed round-trip for {raw:?} -> {formatted:?}"
            );
        }
    }

    #[cfg(not(windows))]
    {
        let plain = "/usr/bin/kate";
        assert_eq!(format_editor_path(Path::new(plain)), plain);
        for raw in [
            plain,
            "/opt/My Editor/bin/edit",
            "/home/o'brien/bin/edit",
            r#"/tmp/dir\sub/edit"#,
            r#"/tmp/say"hi"/edit"#,
            r#"/home/o'brien/a\b "c"/edit"#,
            r#"/tmp/dir\"#,
        ] {
            let formatted = format_editor_path(Path::new(raw));
            assert_eq!(
                editor::split_command(&formatted).unwrap(),
                vec![raw.to_owned()],
                "failed round-trip for {raw:?} -> {formatted:?}"
            );
        }
    }
}

#[test]
fn followup_user_actions_clear_exit_after_timer() {
    let root = tempfile::tempdir().unwrap();
    let config_path = root.path().join("config.json");
    let presets_path = root.path().join("rule_presets.json");
    let logger = RenameLogger::new(root.path().join("logs"));
    let file_a = root.path().join("a.txt");
    let file_b = root.path().join("b.txt");
    fs::write(&config_path, r#"{"editor":"notepad"}"#).unwrap();
    fs::write(&file_a, "payload").unwrap();

    let context = egui::Context::default();
    let mut app = test_app();
    app.config.exit_after = false;
    app.config.apply_rules = true;
    app.busy = false;
    let arm = |app: &mut OnomeditApp| {
        app.close_at = Some(Instant::now() + Duration::from_secs(60));
    };

    arm(&mut app);
    app.open_settings(&config_path);
    assert!(app.close_at.is_none());

    arm(&mut app);
    app.open_rules_with_presets(&config_path, &presets_path);
    assert!(app.close_at.is_none());

    arm(&mut app);
    app.open_history_from(&logger);
    assert!(app.close_at.is_none());

    arm(&mut app);
    app.restore_last_from(&logger);
    assert!(app.close_at.is_none());

    arm(&mut app);
    app.request_clear_history();
    assert!(app.close_at.is_none());

    app.view = View::Main;
    arm(&mut app);
    app.add_paths_async(&context, [file_a.clone()]);
    assert!(app.close_at.is_none());
    wait_for_refresh(&mut app);

    arm(&mut app);
    app.open_quick_edit(&egui::Context::default());
    wait_for_worker(&mut app);
    assert!(app.close_at.is_none());

    arm(&mut app);
    app.start_quick_edit_plan(
        &context,
        vec![file_a.clone()],
        PathType::Stem,
        IdentitySnapshot::capture(app.raw_paths.iter().map(|path| path.as_path())).unwrap(),
        "b".into(),
        true,
    );
    assert!(app.close_at.is_none());
    wait_for_worker(&mut app);

    app.view = View::Main;
    arm(&mut app);
    app.start_plan(&context, true, true);
    assert!(app.close_at.is_none());
    wait_for_worker(&mut app);

    app.view = View::Main;
    arm(&mut app);
    app.start_clipboard_read_with(&context, Vec::new);
    assert!(app.close_at.is_none());
    let deadline = Instant::now() + Duration::from_secs(10);
    while app.clipboard_pending() && Instant::now() < deadline {
        app.receive_events();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!app.clipboard_pending());

    arm(&mut app);
    app.clear_paths();
    assert!(app.close_at.is_none());

    app.view = View::Confirm(ConfirmationState::new(
        vec![RenamePair::new(&file_a, &file_b)],
        root.path(),
        Config::default(),
        false,
        IdentitySnapshot::default(),
        None,
    ));
    arm(&mut app);
    app.execute_confirmation_with_logger(&context, logger.clone());
    assert!(app.close_at.is_none());
    wait_for_worker(&mut app);

    let snapshot = logger.snapshot(false).unwrap();
    arm(&mut app);
    app.execute_restore_with_logger(&context, snapshot, logger);
    assert!(app.close_at.is_none());
    wait_for_worker(&mut app);

    app.join_all_workers();
}

#[test]
fn exit_after_update_clears_close_at_once_and_suppresses_close_while_busy() {
    use eframe::App;

    let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, [800.0, 600.0].into());
    let run_frame = |app: &mut OnomeditApp, context: &egui::Context, frame: &mut eframe::Frame| {
        let input = egui::RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        context.run(input, |ctx| app.update(ctx, frame))
    };

    // 1. When busy, elapsed close_at is cleared without sending ViewportCommand::Close.
    let context = egui::Context::default();
    let mut frame = eframe::Frame::_new_kittest();
    let mut app = test_app();
    app.busy = true;
    app.close_at = Some(Instant::now());
    let output = run_frame(&mut app, &context, &mut frame);
    assert!(app.close_at.is_none());
    assert!(
        !output.viewport_output[&egui::ViewportId::ROOT]
            .commands
            .iter()
            .any(|cmd| matches!(cmd, egui::ViewportCommand::Close))
    );

    // 2. When idle and elapsed, ViewportCommand::Close fires once and close_at is cleared.
    app.busy = false;
    app.close_at = Some(Instant::now());
    let first = run_frame(&mut app, &context, &mut frame);
    assert!(app.close_at.is_none());
    let first_closes = first.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, egui::ViewportCommand::Close))
        .count();
    assert_eq!(first_closes, 1);

    let second = run_frame(&mut app, &context, &mut frame);
    assert!(app.close_at.is_none());
    let second_closes = second.viewport_output[&egui::ViewportId::ROOT]
        .commands
        .iter()
        .filter(|cmd| matches!(cmd, egui::ViewportCommand::Close))
        .count();
    assert_eq!(second_closes, 0);
}

#[test]
fn start_plan_preserves_shown_paths_order_when_sort_reverse_is_enabled() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    let b = root.path().join("b.txt");
    let c = root.path().join("c.txt");
    fs::write(&a, "1234").unwrap();
    fs::write(&b, "5678").unwrap();
    fs::write(&c, "0123456789").unwrap();

    let context = egui::Context::default();

    // 1. sort_by = "default", sort_reverse = true must NOT double-reverse.
    let mut app = test_app();
    app.busy = false;
    app.config.open_editor = false;
    app.config.skip_confirmation = false;
    app.config.sort_by = "default".into();
    app.config.sort_reverse = true;
    app.sort_by = "default".into();
    app.sort_reverse = true;
    app.respect_gitignore = false;
    app.config.auto_rules = vec![Rule {
        scope: PathType::Stem,
        kind: "insert".into(),
        insert: "${seq(width=2)}-".into(),
        insert_at: "start".into(),
        ..Rule::default()
    }];
    app.raw_paths = vec![a.clone(), b.clone(), c.clone()];
    app.refresh_paths();
    assert_eq!(app.shown_paths, vec![c.clone(), b.clone(), a.clone()]);

    app.start_plan(&context, true, true);
    wait_for_worker(&mut app);
    let View::Confirm(confirm) = &app.view else {
        panic!("expected confirmation view: {}", app.status);
    };
    let actual_old: Vec<_> = confirm
        .rows
        .iter()
        .map(|row| row.pair.old.clone())
        .collect();
    let actual_new: Vec<_> = confirm
        .rows
        .iter()
        .map(|row| row.pair.requested_new.clone())
        .collect();
    assert_eq!(actual_old, vec![c.clone(), b.clone(), a.clone()]);
    assert_eq!(
        actual_new,
        vec![
            root.path().join("01-c.txt"),
            root.path().join("02-b.txt"),
            root.path().join("03-a.txt"),
        ]
    );
    app.join_all_workers();

    // 2. sort_by = "size", sort_reverse = true with equal-size ties preserves exact shown_paths order.
    let mut tie_app = test_app();
    tie_app.busy = false;
    tie_app.config.open_editor = false;
    tie_app.config.skip_confirmation = false;
    tie_app.config.sort_by = "size".into();
    tie_app.config.sort_reverse = true;
    tie_app.sort_by = "size".into();
    tie_app.sort_reverse = true;
    tie_app.respect_gitignore = false;
    tie_app.config.auto_rules = vec![Rule {
        scope: PathType::Stem,
        kind: "insert".into(),
        insert: "${seq(width=2)}-".into(),
        insert_at: "start".into(),
        ..Rule::default()
    }];
    tie_app.raw_paths = vec![a.clone(), b.clone(), c.clone()];
    tie_app.refresh_paths();
    // Ascending by size: [a (4), b (4), c (10)] -> reversed: [c, b, a].
    assert_eq!(tie_app.shown_paths, vec![c.clone(), b.clone(), a.clone()]);

    tie_app.start_plan(&context, true, true);
    wait_for_worker(&mut tie_app);
    let View::Confirm(confirm) = &tie_app.view else {
        panic!("expected confirmation view: {}", tie_app.status);
    };
    let actual_old: Vec<_> = confirm
        .rows
        .iter()
        .map(|row| row.pair.old.clone())
        .collect();
    let actual_new: Vec<_> = confirm
        .rows
        .iter()
        .map(|row| row.pair.requested_new.clone())
        .collect();
    assert_eq!(actual_old, tie_app.shown_paths);
    assert_eq!(
        actual_new,
        vec![
            root.path().join("01-c.txt"),
            root.path().join("02-b.txt"),
            root.path().join("03-a.txt"),
        ]
    );
    tie_app.join_all_workers();
}

#[test]
fn settings_reset_defaults_preserves_non_settings_fields_and_unknown_legacy_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.json");
    let raw = r#"{
        "language": "en-US",
        "editor": 123,
        "sort_by": 456,
        "sort_reverse": true,
        "editor_timeout": 45.0,
        "skip_confirmation": false,
        "enable_envvars": false,
        "temp_dir": "/custom/tmp",
        "shell_props": ["Title", "Author"],
        "auto_rules": [{"scope": "stem", "kind": "replace", "find": "a", "replace": "b", "enabled": true}],
        "exclude": {"files": true, "hidden": "legacy", "future_exclude": 99},
        "unknown_extension": "keep-me"
    }"#;
    fs::write(&path, raw).unwrap();

    let source = config::try_load_from(&path).unwrap();
    assert_eq!(source.auto_rules.len(), 1);
    assert_eq!(source.temp_dir, "/custom/tmp");
    assert_eq!(source.shell_props.len(), 2);
    assert!(!source.enable_envvars);
    assert!(source.legacy_values.contains_key("unknown_extension"));
    assert!(source.legacy_values.contains_key("editor"));
    assert!(source.legacy_values.contains_key("sort_by"));

    let reset = SettingsDraft::reset_defaults(&source);
    let defaults = Config::default();
    assert_eq!(reset.config.language, defaults.language);
    assert_eq!(reset.config.editor, config::detect_default_editor());
    assert_eq!(reset.config.sort_by, defaults.sort_by);
    assert_eq!(reset.config.sort_reverse, defaults.sort_reverse);
    assert_eq!(reset.config.editor_timeout, defaults.editor_timeout);
    assert_eq!(reset.config.skip_confirmation, defaults.skip_confirmation);
    assert_eq!(reset.config.exclude, defaults.exclude);
    assert_eq!(reset.config.auto_rules, source.auto_rules);
    assert_eq!(reset.config.temp_dir, "/custom/tmp");
    assert_eq!(reset.config.shell_props, source.shell_props);
    assert!(!reset.config.enable_envvars);
    assert_eq!(reset.config.loaded_bytes, source.loaded_bytes);
    assert_eq!(
        reset.config.legacy_values.get("unknown_extension"),
        Some(&serde_json::json!("keep-me"))
    );
    assert!(!reset.config.legacy_values.contains_key("editor"));
    assert!(!reset.config.legacy_values.contains_key("sort_by"));

    let committed = config::commit_candidate_at(reset.finish().unwrap(), &path).unwrap();
    assert_eq!(committed.auto_rules, source.auto_rules);
    let disk: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    assert_eq!(disk["language"], "zh-CN");
    assert_eq!(disk["editor"], committed.editor);
    assert_eq!(disk["sort_by"], "default");
    assert_eq!(disk["sort_reverse"], false);
    assert_eq!(disk["skip_confirmation"], true);
    assert_eq!(disk["exclude"]["files"], false);
    assert_eq!(disk["exclude"]["hidden"], true);
    assert_eq!(disk["exclude"]["future_exclude"], 99);
    assert_eq!(disk["unknown_extension"], "keep-me");
    assert_eq!(disk["temp_dir"], "/custom/tmp");
    assert_eq!(disk["shell_props"], serde_json::json!(["Title", "Author"]));
    assert_eq!(disk["enable_envvars"], false);
    assert_eq!(disk["auto_rules"].as_array().unwrap().len(), 1);
}

#[test]
fn settings_reset_preserves_nested_extensions_with_an_invalid_rule() {
    let source = Config {
        auto_rules: vec![Rule {
            kind: "unknown".into(),
            ..Rule::default()
        }],
        legacy_values: serde_json::from_value(serde_json::json!({
            "exclude": {"hidden": "legacy", "future_exclude": 99},
            "preview": {"diff": "legacy", "custom": true}
        }))
        .unwrap(),
        ..Config::default()
    };
    let draft = SettingsDraft::reset_defaults(&source);
    assert_eq!(draft.config.auto_rules, source.auto_rules);
    assert_eq!(
        draft.config.legacy_values["exclude"],
        serde_json::json!({"future_exclude": 99})
    );
    assert_eq!(
        draft.config.legacy_values["preview"],
        serde_json::json!({"custom": true})
    );
    assert!(draft.finish().is_err());
}

#[test]
fn confirmation_allows_moving_into_an_unchecked_unchanged_directory() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("dir_a");
    let source = root.path().join("file_b");
    let target = dir.join("file_b");
    fs::create_dir(&dir).unwrap();
    fs::write(&source, "payload").unwrap();
    let logger = RenameLogger::new(root.path().join("logs"));
    let mut state = ConfirmationState::new(
        vec![
            RenamePair::new(&dir, &dir),
            RenamePair::new(&source, &target),
        ],
        root.path(),
        Config::default(),
        false,
        IdentitySnapshot::default(),
        None,
    );
    state.rows[0].checked = false;
    assert!(state.unchecked_source_conflicts().is_empty());

    let mut app = test_app();
    app.busy = false;
    app.view = View::Confirm(state);
    app.execute_confirmation_with_logger(&egui::Context::default(), logger.clone());
    wait_for_worker(&mut app);
    app.join_all_workers();
    assert!(!source.exists());
    assert_eq!(fs::read(&target).unwrap(), b"payload");
    assert_eq!(logger.read_last(), [(source, target)]);
}

#[test]
fn template_confirmation_blocks_an_unchecked_chain_before_starting_a_worker() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    let b = root.path().join("b.txt");
    fs::write(&a, "a").unwrap();
    fs::write(&b, "b").unwrap();
    let context = egui::Context::default();
    let mut app = test_app();
    app.busy = false;
    app.raw_paths = vec![a.clone(), b.clone()];
    app.start_quick_edit_plan(
        &context,
        app.raw_paths.clone(),
        PathType::Name,
        IdentitySnapshot::capture(app.raw_paths.iter().map(|path| path.as_path())).unwrap(),
        "b${ext}\nc${ext}".into(),
        false,
    );
    wait_for_worker(&mut app);
    app.join_all_workers();
    let View::Confirm(state) = &mut app.view else {
        panic!("expected template confirmation")
    };
    assert!(state.template_plan.is_some());
    state.rows[1].checked = false;
    assert_eq!(state.unchecked_source_conflicts(), HashSet::from([0]));

    let logger = RenameLogger::new(root.path().join("logs"));
    app.execute_confirmation_with_logger(&context, logger.clone());
    assert!(!app.busy);
    assert!(app.worker_handles.is_empty());
    assert!(app.alert.as_ref().is_some_and(|msg| msg.contains("冲突")));
    assert!(matches!(app.view, View::Confirm(_)));
    assert_eq!(fs::read(&a).unwrap(), b"a");
    assert_eq!(fs::read(&b).unwrap(), b"b");
    assert!(!root.path().join("c.txt").exists());
    assert!(logger.read_last().is_empty());
}

#[test]
fn confirm_view_detects_highlights_and_blocks_unchecked_swap_and_directory_conflicts() {
    let root = tempfile::tempdir().unwrap();
    let a = root.path().join("a.txt");
    let b = root.path().join("b.txt");
    fs::write(&a, "content-A").unwrap();
    fs::write(&b, "content-B").unwrap();

    let logger = RenameLogger::new(root.path().join("logs"));
    let pipeline = RenamePipeline::new(Config {
        open_editor: false,
        expand_subdirs: false,
        respect_gitignore: false,
        ..Config::default()
    });
    let session = pipeline
        .prepare(&[
            a.to_string_lossy().into_owned(),
            b.to_string_lossy().into_owned(),
        ])
        .unwrap();
    let identities = session.identity_snapshot();
    drop(session);

    // 1. Conflict detection on swap, chain, and unchecked directory descendant.
    let mut swap = ConfirmationState::new(
        vec![RenamePair::new(&a, &b), RenamePair::new(&b, &a)],
        root.path(),
        Config::default(),
        false,
        identities.clone(),
        None,
    );
    assert!(swap.unchecked_source_conflicts().is_empty());
    swap.rows[1].checked = false;
    assert_eq!(swap.unchecked_source_conflicts(), HashSet::from([0]));

    let dir_path = root.path().join("folder");
    let moved_dir = root.path().join("folder_moved");
    let descendant_target = dir_path.join("a.txt");
    let mut dir_state = ConfirmationState::new(
        vec![
            RenamePair::new(&dir_path, &moved_dir),
            RenamePair::new(&a, &descendant_target),
        ],
        root.path(),
        Config::default(),
        false,
        IdentitySnapshot::default(),
        None,
    );
    dir_state.rows[0].checked = false;
    assert_eq!(dir_state.unchecked_source_conflicts(), HashSet::from([1]));

    // 2. Confirm view renders warning banner and conflict tag in both languages.
    let context = egui::Context::default();
    for (language, expected_banner, expected_tag) in [
        ("zh-CN", "未勾选源项目冲突", "与未勾选冲突"),
        (
            "en-US",
            "conflict with unchecked source",
            "Conflicts with unchecked",
        ),
    ] {
        let mut app = test_app();
        app.busy = false;
        app.config.language = language.into();
        app.view = View::Confirm(swap.clone());
        let output = render_confirmation(&context, &mut app, Default::default());
        let rendered: Vec<_> = output
            .shapes
            .iter()
            .filter_map(|shape| match &shape.shape {
                egui::epaint::Shape::Text(text) => Some(text.galley.job.text.as_str()),
                _ => None,
            })
            .collect();
        assert!(
            rendered.iter().any(|text| text.contains(expected_banner)),
            "missing banner ({language}): {rendered:?}"
        );
        assert!(
            rendered.contains(&expected_tag),
            "missing row conflict tag ({language}): {rendered:?}"
        );
    }

    // 3. Executing an ordinary swap with one side unchecked aborts BEFORE moving or auto-numbering.
    let mut app = test_app();
    app.busy = false;
    app.config.exit_after = false;
    app.view = View::Confirm(swap);
    app.execute_confirmation_with_logger(&context, logger.clone());
    assert!(
        !app.busy,
        "execution must abort synchronously before worker"
    );
    assert!(app.worker_handles.is_empty());
    assert!(is_error_status(&app.status), "{}", app.status);
    assert!(app.alert.as_ref().is_some_and(|msg| msg.contains("冲突")));
    assert!(matches!(app.view, View::Confirm(_)));
    assert_eq!(fs::read_to_string(&a).unwrap(), "content-A");
    assert_eq!(fs::read_to_string(&b).unwrap(), "content-B");
    assert!(!root.path().join("b (1).txt").exists());

    // 4. Re-checking the conflicting row allows the swap to execute cleanly.
    app.alert = None;
    if let View::Confirm(state) = &mut app.view {
        state.rows[1].checked = true;
        assert!(state.unchecked_source_conflicts().is_empty());
    }
    app.execute_confirmation_with_logger(&context, logger);
    wait_for_worker(&mut app);
    assert_eq!(fs::read_to_string(&a).unwrap(), "content-B");
    assert_eq!(fs::read_to_string(&b).unwrap(), "content-A");
    app.join_all_workers();
}

#[test]
fn saving_auto_rules_preserves_main_view_session_gitignore_and_sort_overrides() {
    let root = tempfile::tempdir().unwrap();
    init_git_repo(root.path());
    fs::write(root.path().join(".gitignore"), "*.log\n").unwrap();
    let config_path = root.path().join("config.json");
    fs::write(
        &config_path,
        r#"{"editor":"notepad","respect_gitignore":true,"sort_by":"default","sort_reverse":false}"#,
    )
    .unwrap();
    let a = root.path().join("a.txt");
    let ignored = root.path().join("ignored.log");
    let z = root.path().join("z.txt");
    for path in [&a, &ignored, &z] {
        fs::write(path, "payload").unwrap();
    }

    let mut app = test_app();
    app.busy = false;
    app.config = config::try_load_from(&config_path).unwrap();
    app.respect_gitignore = false;
    app.sort_by = "name".into();
    app.sort_reverse = true;
    app.raw_paths = vec![a.clone(), ignored.clone(), z.clone()];
    app.refresh_paths();
    assert_eq!(app.shown_paths, vec![z.clone(), ignored.clone(), a.clone()]);

    app.open_rules(&config_path);
    let View::Rules(mut draft) = app.view.clone() else {
        panic!("expected rules view");
    };
    draft.config.auto_rules.push(Rule {
        scope: PathType::Stem,
        kind: "replace".into(),
        find: "a".into(),
        replace: "b".into(),
        ..Rule::default()
    });
    assert!(app.save_rules_to(*draft, &config_path));

    // Main-view session overrides must survive saving Auto Rules.
    assert!(!app.respect_gitignore);
    assert_eq!(app.sort_by, "name");
    assert!(app.sort_reverse);
    assert_eq!(app.config.auto_rules.len(), 1);
    app.refresh_paths();
    assert_eq!(app.shown_paths, vec![z, ignored, a]);
}

#[test]
fn quick_edit_preserves_a_literal_carriage_return_before_a_row_separator() {
    let mut state = QuickEditState::new(
        vec!["Icon\r".into(), "second.txt".into()],
        PathType::Name,
        IdentitySnapshot::default(),
    );
    assert_eq!(state.normalized_buffer(), "Icon\r\nsecond.txt");
    state.prefix_text = "pre-".into();
    state.apply_prefix_suffix();
    assert_eq!(state.normalized_buffer(), "pre-Icon\r\npre-second.txt");
    state.buffer = "Icon\r\r\nsecond.txt".into();
    assert_eq!(state.normalized_buffer(), "Icon\r\nsecond.txt");
}

#[cfg(unix)]
#[test]
fn quick_edit_plan_keeps_unchanged_carriage_return_row_when_renaming_a_sibling() {
    let root = tempfile::tempdir().unwrap();
    let icon = root.path().join("Icon\r");
    let second = root.path().join("second.txt");
    fs::write(&icon, "icon").unwrap();
    fs::write(&second, "second").unwrap();
    let mut app = test_app();
    app.busy = false;
    app.config.safety.sanitize = false;
    app.raw_paths = vec![icon, second];
    app.start_quick_edit_plan(
        &egui::Context::default(),
        app.raw_paths.clone(),
        PathType::Name,
        IdentitySnapshot::capture(app.raw_paths.iter().map(|path| path.as_path())).unwrap(),
        "Icon\r\nrenamed.txt".into(),
        true,
    );
    wait_for_worker(&mut app);
    app.join_all_workers();
    let View::Confirm(state) = &app.view else {
        panic!("expected preview confirmation")
    };
    assert!(!state.rows[0].is_changed());
    assert_eq!(
        state.rows[1].pair.requested_new,
        root.path().join("renamed.txt")
    );
}

#[test]
fn quick_edit_preserves_standalone_carriage_return_while_normalizing_crlf() {
    let mut state = QuickEditState::new(
        vec![std::path::PathBuf::from("Icon\r")],
        PathType::Name,
        IdentitySnapshot::default(),
    );
    assert_eq!(state.normalized_buffer(), "Icon\r");
    assert_eq!(state.line_count(), 1);

    state.buffer = "a\rb\nsecond".into();
    assert_eq!(state.normalized_buffer(), "a\rb\nsecond");
    assert_eq!(state.line_count(), 2);

    state.buffer = "first\r\nsecond".into();
    assert_eq!(state.normalized_buffer(), "first\nsecond");
    assert_eq!(state.line_count(), 2);

    state.buffer = "Icon\r\r\nsecond".into();
    assert_eq!(state.normalized_buffer(), "Icon\r\nsecond");
    assert_eq!(state.line_count(), 2);

    state.prefix_text = "pre-".into();
    state.apply_prefix_suffix();
    assert_eq!(state.buffer, "pre-Icon\r\npre-second");
}

#[test]
fn show_failure_clears_refresh_pending_and_busy() {
    let mut app = test_app();
    app.busy = true;
    app.refresh_pending = true;
    app.close_at = Some(Instant::now() + Duration::from_secs(30));
    app.pending_add_status = Some(PendingAddStatus {
        generation: 1,
        baseline: AddBaseline::Shown(Vec::new()),
    });

    app.show_failure("inline refresh panicked".into());

    assert!(!app.busy);
    assert!(!app.refresh_pending);
    assert!(app.close_at.is_none());
    assert!(app.pending_add_status.is_none());
    assert_eq!(app.alert.as_deref(), Some("inline refresh panicked"));
    assert!(is_error_status(&app.status));
}

#[test]
fn apply_rules_preview_preserves_template_syntax_and_sanitizes_full_mode_consistent_with_core() {
    use super::rules_view::apply_rules_preview;
    use onomedit_core::rules::compile_rules;

    // 1. Non-Full rule introducing template syntax must NOT mangle quotes via sanitize_name.
    let template_rules = compile_rules(&[Rule {
        scope: PathType::Stem,
        kind: "insert".into(),
        insert: r#"${date(mtime, "yyyyMMdd-HHmmss")}-"#.into(),
        insert_at: "start".into(),
        ..Rule::default()
    }]);
    let (orig, result) =
        apply_rules_preview(Path::new("My Photo 01.JPG"), false, &template_rules, true);
    assert_eq!(orig, "My Photo 01.JPG");
    assert_eq!(
        result,
        r#"${date(mtime, "yyyyMMdd-HHmmss")}-My Photo 01.JPG"#
    );

    // 2. Non-Full rule introducing `$$` template escape also skips sanitize_name.
    let escape_rules = compile_rules(&[Rule {
        scope: PathType::Stem,
        kind: "insert".into(),
        insert: "$$:".into(),
        insert_at: "start".into(),
        ..Rule::default()
    }]);
    let (_, result) = apply_rules_preview(Path::new("photo.jpg"), false, &escape_rules, true);
    assert_eq!(result, "$$:photo.jpg");

    // 3. Non-Full rule without template syntax still sanitizes illegal characters.
    let illegal_rules = compile_rules(&[Rule {
        scope: PathType::Stem,
        kind: "replace".into(),
        find: "Photo".into(),
        replace: "Photo:01".into(),
        ..Rule::default()
    }]);
    let (_, result) = apply_rules_preview(Path::new("My Photo.JPG"), false, &illegal_rules, true);
    assert_eq!(result, "My Photo_01.JPG");

    // 4. Full-scope rule without template syntax sanitizes the filename when sanitize == true.
    let full_illegal = compile_rules(&[Rule {
        scope: PathType::Full,
        kind: "replace".into(),
        find: "Photo".into(),
        replace: "Photo:01".into(),
        ..Rule::default()
    }]);
    let sample_full = Path::new("dir").join("My Photo.JPG");
    let (orig_full, result_full) = apply_rules_preview(&sample_full, false, &full_illegal, true);
    assert_eq!(orig_full, sample_full.to_string_lossy().as_ref());
    assert_eq!(
        result_full,
        Path::new("dir")
            .join("My Photo_01.JPG")
            .to_string_lossy()
            .as_ref()
    );

    // 5. Full-scope rule with sanitize == false keeps raw characters.
    let (_, raw_full) = apply_rules_preview(&sample_full, false, &full_illegal, false);
    assert_eq!(
        raw_full,
        Path::new("dir")
            .join("My Photo:01.JPG")
            .to_string_lossy()
            .as_ref()
    );

    let parent_and_leaf = compile_rules(&[Rule {
        scope: PathType::Full,
        find: "bad".into(),
        replace: "bad?".into(),
        ..Rule::default()
    }]);
    let sample = Path::new("baddir").join("badfile.txt");
    let (_, sanitized) = apply_rules_preview(&sample, false, &parent_and_leaf, true);
    assert_eq!(
        sanitized,
        Path::new("bad_dir").join("bad_file.txt").to_string_lossy()
    );

    // 6. Full-scope rule containing template syntax does NOT sanitize quotes.
    let full_template = compile_rules(&[Rule {
        scope: PathType::Full,
        kind: "replace".into(),
        find: "Photo".into(),
        replace: r#"${date(mtime, "yyyyMMdd")}"#.into(),
        ..Rule::default()
    }]);
    let (_, tpl_full) = apply_rules_preview(&sample_full, false, &full_template, true);
    assert_eq!(
        tpl_full,
        Path::new("dir")
            .join(r#"My ${date(mtime, "yyyyMMdd")}.JPG"#)
            .to_string_lossy()
            .as_ref()
    );
}
