use std::fs;

use onomedit_core::journal::RenameLogger;
use onomedit_core::pipeline::{RenamePair, Renamer, restore};

#[test]
fn identity_corruption_aborts_the_whole_batch_and_allows_repair() {
    for mode in ["default", "all", "partial"] {
        for corruption in ["json", "empty", "missing", "version", "identity", "read"] {
            for replacement in ["original", "file", "directory"] {
                let root = tempfile::tempdir().unwrap();
                let logger = RenameLogger::new(root.path().join("log"));
                let a = root.path().join("a");
                let b = root.path().join("b");
                let x = root.path().join("x");
                let y = root.path().join("y");
                let saved = root.path().join("saved");
                fs::write(&a, "original-a").unwrap();
                fs::write(&x, "original-x").unwrap();
                Renamer::run_checked(
                    &[RenamePair::new(&a, &b), RenamePair::new(&x, &y)],
                    Some(logger.clone()),
                )
                .unwrap();
                let valid = fs::read(&logger.identity_path).unwrap();
                let last = fs::read(&logger.last_path).unwrap();
                let undo = fs::read(&logger.undo_path).unwrap();
                if replacement != "original" {
                    fs::rename(&b, &saved).unwrap();
                    if replacement == "file" {
                        fs::write(&b, "replacement").unwrap();
                    } else {
                        fs::create_dir(&b).unwrap();
                        fs::write(b.join("child"), "replacement").unwrap();
                    }
                }
                let mut lines: Vec<serde_json::Value> = String::from_utf8(valid.clone())
                    .unwrap()
                    .lines()
                    .map(|line| serde_json::from_str(line).unwrap())
                    .collect();
                match corruption {
                    "json" => fs::write(&logger.identity_path, "{truncated").unwrap(),
                    "empty" => fs::write(&logger.identity_path, "").unwrap(),
                    "read" => {
                        fs::remove_file(&logger.identity_path).unwrap();
                        fs::create_dir(&logger.identity_path).unwrap();
                    }
                    _ => {
                        match corruption {
                            "missing" => {
                                lines[0].as_object_mut().unwrap().remove("old");
                            }
                            "version" => lines[0]["version"] = 99.into(),
                            "identity" => lines[0]["identity"] = serde_json::json!([1, 2, 3]),
                            _ => unreachable!(),
                        }
                        fs::write(
                            &logger.identity_path,
                            lines
                                .iter()
                                .map(|line| format!("{line}\n"))
                                .collect::<String>(),
                        )
                        .unwrap();
                    }
                }
                let selected = vec![format!("{}<-->{}", x.display(), y.display())];
                let result = restore(
                    &logger,
                    mode == "all",
                    (mode == "partial").then_some(selected.as_slice()),
                );
                assert!(
                    result.is_err(),
                    "{mode}/{corruption}/{replacement}: {result:?}"
                );
                let error = result.unwrap_err().to_string();
                assert!(error.contains("身份") && error.contains("中止"), "{error}");
                assert!(!a.exists() && !x.exists());
                assert_eq!(fs::read(&y).unwrap(), b"original-x");
                if replacement == "directory" {
                    assert_eq!(fs::read(b.join("child")).unwrap(), b"replacement");
                } else {
                    assert_eq!(
                        fs::read(&b).unwrap(),
                        if replacement == "file" {
                            b"replacement".as_slice()
                        } else {
                            b"original-a".as_slice()
                        }
                    );
                }
                assert_eq!(fs::read(&logger.last_path).unwrap(), last);
                assert_eq!(fs::read(&logger.undo_path).unwrap(), undo);
                if corruption == "read" {
                    fs::remove_dir(&logger.identity_path).unwrap();
                }
                fs::write(&logger.identity_path, valid).unwrap();
                let repaired = restore(&logger, mode == "all", None).unwrap();
                assert_eq!(
                    repaired.success.len(),
                    if replacement == "original" { 2 } else { 1 }
                );
                assert_eq!(
                    repaired.failed.len(),
                    usize::from(replacement != "original")
                );
                if replacement != "original" {
                    assert!(repaired.failed[0].2.contains("身份"));
                    assert_eq!(fs::read(saved).unwrap(), b"original-a");
                    assert_eq!(logger.snapshot(false).unwrap().entries(), &[(a, b)]);
                }
            }
        }
    }
}

#[test]
fn archived_identity_corruption_aborts_before_any_move() {
    for corruption in [
        "missing",
        "overflow",
        "truncated",
        "version",
        "empty",
        "null",
    ] {
        let root = tempfile::tempdir().unwrap();
        let logger = RenameLogger::new(root.path().join("log"));
        let a = root.path().join("a");
        let b = root.path().join("b");
        fs::write(&a, "payload").unwrap();
        Renamer::run_checked(&[RenamePair::new(&a, &b)], Some(logger.clone())).unwrap();
        Renamer::run_checked(&[RenamePair::new(&b, &b)], Some(logger.clone())).unwrap();
        let valid = fs::read(&logger.undo_path).unwrap();
        let mut state: serde_json::Value = serde_json::from_slice(&valid).unwrap();
        match corruption {
            "missing" => {
                state["sessions"][0]["entries"][0]
                    .as_object_mut()
                    .unwrap()
                    .remove("identity");
            }
            "overflow" => state["sessions"][0]["entries"][0]["identity"][2] = u64::MAX.into(),
            "version" => state["version"] = 99.into(),
            "null" => state["sessions"][0]["entries"][0]["identity"] = serde_json::Value::Null,
            "empty" => {}
            "truncated" => {}
            _ => unreachable!(),
        }
        fs::write(
            &logger.undo_path,
            if corruption == "empty" {
                Vec::new()
            } else if corruption == "truncated" {
                b"{".to_vec()
            } else {
                serde_json::to_vec(&state).unwrap()
            },
        )
        .unwrap();
        assert!(restore(&logger, true, None).is_err(), "{corruption}");
        assert_eq!(fs::read(&b).unwrap(), b"payload");
        assert!(!a.exists());
        fs::write(&logger.undo_path, valid).unwrap();
        assert_eq!(restore(&logger, false, None).unwrap().success, [(b, a)]);
    }
}

#[test]
fn legacy_logs_without_identity_restore_with_a_warning() {
    for archived in [false, true] {
        for mode in ["default", "all", "partial"] {
            let root = tempfile::tempdir().unwrap();
            let logger = RenameLogger::new(root.path().join("log"));
            fs::create_dir(&logger.log_dir).unwrap();
            let a = root.path().join("a");
            let b = root.path().join("b");
            fs::write(&b, "legacy").unwrap();
            let row = format!("{}<-->{}", a.display(), b.display());
            fs::write(&logger.last_path, format!("{row}\n")).unwrap();
            fs::write(&logger.history_path, format!("{row}\n")).unwrap();
            if archived {
                // Prior version's archived legacy records used explicit null.
                fs::write(&logger.undo_path, serde_json::to_vec(&serde_json::json!({
                    "version": 1, "next_session_id": 2, "cursor": {"Session": 1},
                    "sessions": [{"id": 1, "entries": [{"id": 0, "old": a, "new": b, "identity": null}]}],
                })).unwrap()).unwrap();
            }
            let selected = [row];
            let result = restore(
                &logger,
                mode == "all",
                (mode == "partial").then_some(selected.as_slice()),
            )
            .unwrap();
            assert_eq!(result.success, [(b, a.clone())]);
            assert!(!result.identity_warnings.is_empty());
            assert_eq!(fs::read(a).unwrap(), b"legacy");
            assert!(logger.snapshot(false).unwrap().entries().is_empty());
        }
    }
}

#[test]
fn writing_diagnostics_preserves_legacy_restore_compatibility() {
    let root = tempfile::tempdir().unwrap();
    let logger = RenameLogger::new(root.path().join("log"));
    fs::create_dir(&logger.log_dir).unwrap();
    let old = root.path().join("old");
    let new = root.path().join("new");
    fs::write(&new, "legacy").unwrap();
    fs::write(
        &logger.last_path,
        format!("{}<-->{}\n", old.display(), new.display()),
    )
    .unwrap();
    logger.record_error("diagnostic").unwrap();
    let result = restore(&logger, false, None).unwrap();
    assert_eq!(result.success, [(new, old)]);
    assert!(!result.identity_warnings.is_empty());
    assert!(
        fs::read_to_string(&logger.error_path)
            .unwrap()
            .contains("diagnostic")
    );
}

#[test]
fn legacy_append_preserves_the_identity_status_of_existing_records() {
    let root = tempfile::tempdir().unwrap();
    let logger = RenameLogger::new(root.path().join("log"));
    fs::create_dir(&logger.log_dir).unwrap();
    let old = root.path().join("old");
    let new = root.path().join("new");
    let other_old = root.path().join("other-old");
    let other_new = root.path().join("other-new");
    fs::write(&new, "legacy").unwrap();
    fs::write(&other_new, "current").unwrap();
    let row = format!("{}<-->{}\n", old.display(), new.display());
    fs::write(&logger.last_path, &row).unwrap();
    fs::write(&logger.history_path, &row).unwrap();
    logger.record(&other_old, &other_new).unwrap();
    let result = restore(&logger, false, None).unwrap();
    assert_eq!(result.success.len(), 2);
    assert!(!result.identity_warnings.is_empty());
    assert_eq!(fs::read(old).unwrap(), b"legacy");
    assert_eq!(fs::read(other_old).unwrap(), b"current");
}

#[cfg(any(unix, windows))]
#[test]
fn dangling_identity_sidecar_aborts_instead_of_moving_a_replacement() {
    let root = tempfile::tempdir().unwrap();
    let logger = RenameLogger::new(root.path().join("log"));
    let old = root.path().join("old");
    let new = root.path().join("new");
    let saved = root.path().join("saved");
    fs::write(&old, "original").unwrap();
    Renamer::run_checked(&[RenamePair::new(&old, &new)], Some(logger.clone())).unwrap();
    fs::rename(&new, &saved).unwrap();
    fs::write(&new, "replacement").unwrap();
    fs::remove_file(&logger.identity_path).unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(root.path().join("missing-sidecar"), &logger.identity_path).unwrap();
    #[cfg(windows)]
    if let Err(error) = std::os::windows::fs::symlink_file(
        root.path().join("missing-sidecar"),
        &logger.identity_path,
    ) {
        if error.raw_os_error() == Some(1314) {
            eprintln!("symlink privilege unavailable: {error}");
            return;
        }
        panic!("symlink fixture: {error}");
    }
    let before = fs::read(&logger.undo_path).unwrap();
    let result = restore(&logger, false, None);
    assert!(result.is_err(), "{result:?}");
    assert!(result.unwrap_err().to_string().contains("身份校验失败"));
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"replacement");
    assert_eq!(fs::read(saved).unwrap(), b"original");
    assert_eq!(fs::read(&logger.undo_path).unwrap(), before);
}

#[cfg(unix)]
#[test]
fn dangling_sidecar_changed_after_confirmation_invalidates_the_snapshot() {
    use std::os::unix::fs::symlink;
    let root = tempfile::tempdir().unwrap();
    let logger = RenameLogger::new(root.path().join("log"));
    let old = root.path().join("old");
    let new = root.path().join("new");
    fs::write(&old, "original").unwrap();
    Renamer::run_checked(&[RenamePair::new(&old, &new)], Some(logger.clone())).unwrap();
    let snapshot = logger.snapshot(false).unwrap();
    let saved = root.path().join("saved");
    fs::rename(&new, &saved).unwrap();
    fs::write(&new, "replacement").unwrap();
    fs::remove_file(&logger.identity_path).unwrap();
    symlink(root.path().join("missing-sidecar"), &logger.identity_path).unwrap();
    assert!(onomedit_core::pipeline::restore_snapshot(&logger, &snapshot, None).is_err());
    assert!(!old.exists());
    assert_eq!(fs::read(&new).unwrap(), b"replacement");
    assert_eq!(fs::read(saved).unwrap(), b"original");
}
