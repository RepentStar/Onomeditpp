use std::fs::{self, File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::path::Path;

use onomedit_core::journal::RenameLogger;
use onomedit_core::pipeline::{RenamePair, Renamer};

// Allow the real reader/writer to open undo.json, but deny atomic replacement.
// Archiving first ensures that the failure happens after the restore move.
pub fn prepare(root: &Path, logger: &RenameLogger, count: usize, failed: bool) -> File {
    let pairs: Vec<_> = (0..count + usize::from(failed))
        .map(|index| {
            let old = root.join(format!("old-{index}"));
            let new = root.join(format!("new-{index}"));
            fs::write(&old, format!("payload-{index}")).unwrap();
            RenamePair::new(old, new)
        })
        .collect();
    Renamer::run_checked(&pairs, Some(logger.clone())).unwrap();
    Renamer::run_checked(
        &[RenamePair::new(
            &pairs[0].requested_new,
            &pairs[0].requested_new,
        )],
        Some(logger.clone()),
    )
    .unwrap();
    if failed {
        fs::rename(&pairs[count].requested_new, root.join("saved-original")).unwrap();
        fs::write(&pairs[count].requested_new, "replacement").unwrap();
    }
    OpenOptions::new()
        .read(true)
        .share_mode(3)
        .open(&logger.undo_path)
        .unwrap()
}
