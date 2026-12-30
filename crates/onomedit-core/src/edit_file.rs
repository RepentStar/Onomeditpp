use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tempfile::{Builder, TempPath};
use thiserror::Error;

use crate::path::{PathItem, PathType};

const FNV_OFFSET_BASIS: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    pub modified: SystemTime,
    pub size: u64,
    pub content_hash: u64,
}

#[derive(Debug, Error)]
pub enum EditFileError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("临时文件行数 {actual} 与文件数 {expected} 不一致，已中止（防止错位改名）")]
    LineCount { actual: usize, expected: usize },
}

pub struct EditFile {
    // TempPath 自动清理，但不阻止编辑器原子替换文件。
    path: TempPath,
    has_cr_originals: bool,
    initial_contents: Option<String>,
}

impl EditFile {
    pub fn create(
        items: &[PathItem],
        path_type: PathType,
        temp_dir: Option<&Path>,
    ) -> Result<Self, EditFileError> {
        let mut builder = Builder::new();
        builder.prefix("onomedit_").suffix(".txt");
        let mut file = match temp_dir {
            Some(directory) => builder.tempfile_in(directory)?,
            None => builder.tempfile()?,
        };
        let mut has_cr_originals = false;
        let mut serialized = Vec::with_capacity(items.len());
        for item in items {
            let line = item.serialize(path_type);
            if line.contains('\r') {
                has_cr_originals = true;
            }
            serialized.push(line);
        }
        let mut initial_contents = has_cr_originals.then(String::new);
        for line in &serialized {
            file.write_all(line.as_bytes())?;
            file.write_all(b"\n")?;
            if let Some(buf) = initial_contents.as_mut() {
                buf.push_str(line);
                buf.push('\n');
            }
        }
        file.flush()?;
        let path = file.into_temp_path();
        crate::debug_event!(
            "core.edit_file",
            "create path={:?} lines={} path_type={:?}",
            path.display(),
            items.len(),
            path_type
        );
        Ok(Self {
            path,
            has_cr_originals,
            initial_contents,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn signature(&self) -> Result<Signature, EditFileError> {
        signature(self.path()).map_err(Into::into)
    }

    pub fn read_lines(&self, expected: usize) -> Result<Vec<String>, EditFileError> {
        self.read_lines_for_path_type(expected, PathType::Stem)
    }

    pub fn read_lines_for_path_type(
        &self,
        expected: usize,
        path_type: PathType,
    ) -> Result<Vec<String>, EditFileError> {
        let (contents, bom_stripped) = read_utf8_text_with_bom(self.path())?;
        if contents.is_empty() && expected == 1 && path_type == PathType::Ext {
            crate::debug_event!(
                "core.edit_file",
                "read_lines status=ok path={:?} path_type={:?} bom_stripped={} actual=1 expected={}",
                self.path().display(),
                path_type,
                bom_stripped,
                expected
            );
            return Ok(vec![String::new()]);
        }
        let lines: Vec<String> = if self.has_cr_originals
            && (self.initial_contents.as_deref() == Some(contents.as_str())
                || !is_uniform_crlf(&contents))
        {
            if contents.is_empty() {
                Vec::new()
            } else {
                contents
                    .strip_suffix('\n')
                    .unwrap_or(&contents)
                    .split('\n')
                    .map(str::to_owned)
                    .collect()
            }
        } else {
            contents.lines().map(str::to_owned).collect()
        };
        if lines.len() != expected {
            crate::debug_warn!(
                "core.edit_file",
                "read_lines status=line_count_mismatch path={:?} path_type={:?} bom_stripped={} actual={} expected={}",
                self.path().display(),
                path_type,
                bom_stripped,
                lines.len(),
                expected
            );
            return Err(EditFileError::LineCount {
                actual: lines.len(),
                expected,
            });
        }
        crate::debug_event!(
            "core.edit_file",
            "read_lines status=ok path={:?} path_type={:?} bom_stripped={} actual={} expected={}",
            self.path().display(),
            path_type,
            bom_stripped,
            lines.len(),
            expected
        );
        Ok(lines)
    }

    pub fn into_path(self) -> PathBuf {
        self.path
            .keep()
            .unwrap_or_else(|error| error.path.to_owned())
    }
}

pub fn read_utf8_text(path: &Path) -> io::Result<String> {
    read_utf8_text_with_bom(path).map(|(contents, _)| contents)
}

fn read_utf8_text_with_bom(path: &Path) -> io::Result<(String, bool)> {
    let mut contents = fs::read_to_string(path)?;
    let bom_stripped = contents.starts_with('\u{feff}');
    if bom_stripped {
        contents.drain(..'\u{feff}'.len_utf8());
    }
    Ok((contents, bom_stripped))
}

fn is_uniform_crlf(contents: &str) -> bool {
    let bytes = contents.as_bytes();
    let mut saw_lf = false;
    for (index, &byte) in bytes.iter().enumerate() {
        if byte == b'\n' {
            saw_lf = true;
            if index == 0 || bytes[index - 1] != b'\r' {
                return false;
            }
        }
    }
    saw_lf
}

pub fn signature(path: &Path) -> io::Result<Signature> {
    let mut file = fs::File::open(path)?;
    let metadata = file.metadata()?;
    let mut hash = FNV_OFFSET_BASIS;
    let mut buffer = [0u8; 4096];
    loop {
        let read = match file.read(&mut buffer) {
            Ok(read) => read,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        };
        if read == 0 {
            break;
        }
        for &byte in &buffer[..read] {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(FNV_PRIME);
        }
    }
    Ok(Signature {
        modified: metadata.modified()?,
        size: metadata.len(),
        content_hash: hash,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_can_replace_the_file_while_session_is_alive() {
        let directory = tempfile::tempdir().unwrap();
        let item_path = directory.path().join("source.txt");
        fs::write(&item_path, "source").unwrap();
        let session = EditFile::create(&[PathItem::new(item_path)], PathType::Stem, None).unwrap();
        let edit_path = session.path().to_owned();

        // 模拟编辑器通过旁路文件原子保存。
        let replacement = edit_path.with_extension("replacement");
        fs::write(&replacement, "renamed\n").unwrap();
        fs::remove_file(&edit_path).unwrap();
        fs::rename(replacement, &edit_path).unwrap();

        assert_eq!(session.read_lines(1).unwrap(), ["renamed"]);
        drop(session);
        assert!(!edit_path.exists());
    }

    #[test]
    fn read_lines_accepts_utf8_and_removes_only_the_file_header_bom() {
        let directory = tempfile::tempdir().unwrap();
        let item_path = directory.path().join("source.txt");
        fs::write(&item_path, "source").unwrap();
        let session = EditFile::create(
            &[PathItem::new(&item_path), PathItem::new(&item_path)],
            PathType::Stem,
            None,
        )
        .unwrap();

        fs::write(
            session.path(),
            b"\xef\xbb\xbf\xe6\x97\x85\xe8\xa1\x8c-001\nsecond\n",
        )
        .unwrap();
        assert_eq!(session.read_lines(2).unwrap(), ["旅行-001", "second"]);

        fs::write(session.path(), "旅行-001\n\u{feff}second\n").unwrap();
        assert_eq!(
            session.read_lines(2).unwrap(),
            ["旅行-001", "\u{feff}second"]
        );

        fs::write(session.path(), "\u{feff}\u{feff}first\nsecond\n").unwrap();
        assert_eq!(session.read_lines(2).unwrap(), ["\u{feff}first", "second"]);
    }

    #[test]
    fn read_lines_rejects_invalid_utf8() {
        let directory = tempfile::tempdir().unwrap();
        let item_path = directory.path().join("source.txt");
        fs::write(&item_path, "source").unwrap();
        let session = EditFile::create(&[PathItem::new(item_path)], PathType::Stem, None).unwrap();
        fs::write(session.path(), [0xff, b'\n']).unwrap();

        assert!(matches!(
            session.read_lines(1),
            Err(EditFileError::Io(error)) if error.kind() == io::ErrorKind::InvalidData
        ));
    }

    #[test]
    fn read_lines_for_path_type_allows_empty_file_only_for_single_ext_item() {
        let directory = tempfile::tempdir().unwrap();
        let item_path = directory.path().join("source.txt");
        fs::write(&item_path, "source").unwrap();
        let session = EditFile::create(&[PathItem::new(&item_path)], PathType::Ext, None).unwrap();

        for empty in ["", "\u{feff}"] {
            fs::write(session.path(), empty).unwrap();
            assert_eq!(
                session.read_lines_for_path_type(1, PathType::Ext).unwrap(),
                [""]
            );
            assert!(matches!(
                session.read_lines_for_path_type(1, PathType::Stem),
                Err(EditFileError::LineCount {
                    actual: 0,
                    expected: 1
                })
            ));
            assert!(matches!(
                session.read_lines_for_path_type(2, PathType::Ext),
                Err(EditFileError::LineCount {
                    actual: 0,
                    expected: 2
                })
            ));
            assert!(matches!(
                session.read_lines(1),
                Err(EditFileError::LineCount {
                    actual: 0,
                    expected: 1
                })
            ));
        }
    }

    #[test]
    fn signature_detects_same_length_edit_with_identical_mtime() {
        let directory = tempfile::tempdir().unwrap();
        let file_path = directory.path().join("edit.txt");
        let fixed_time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);

        fs::write(&file_path, "alpha\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&file_path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(fixed_time))
            .unwrap();
        let before = signature(&file_path).unwrap();

        fs::write(&file_path, "omega\n").unwrap();
        fs::File::options()
            .write(true)
            .open(&file_path)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(fixed_time))
            .unwrap();
        let after = signature(&file_path).unwrap();

        assert_eq!(before.size, after.size);
        assert_eq!(before.modified, after.modified);
        assert_ne!(before.content_hash, after.content_hash);
        assert_ne!(before, after);
    }

    #[test]
    fn read_lines_preserves_trailing_cr_when_originals_contain_cr() {
        let icon = PathItem::with_directory_hint("Icon\r", false);
        let other = PathItem::with_directory_hint("readme.txt", false);

        let single = EditFile::create(std::slice::from_ref(&icon), PathType::Name, None).unwrap();
        assert_eq!(
            single.read_lines_for_path_type(1, PathType::Name).unwrap(),
            ["Icon\r"]
        );

        // If edited in a CRLF editor, uniform CRLF is stripped cleanly.
        fs::write(single.path(), "Renamed\r\n").unwrap();
        assert_eq!(
            single.read_lines_for_path_type(1, PathType::Name).unwrap(),
            ["Renamed"]
        );

        let multi = EditFile::create(&[icon, other], PathType::Name, None).unwrap();
        assert_eq!(
            multi.read_lines_for_path_type(2, PathType::Name).unwrap(),
            ["Icon\r", "readme.txt"]
        );

        fs::write(multi.path(), "Icon\r\nnotes.txt\n").unwrap();
        assert_eq!(
            multi.read_lines_for_path_type(2, PathType::Name).unwrap(),
            ["Icon\r", "notes.txt"]
        );
    }

    #[cfg(unix)]
    #[test]
    fn read_lines_preserves_trailing_cr_in_unix_filenames() {
        let directory = tempfile::tempdir().unwrap();
        let icon_path = directory.path().join("Icon\r");
        let other_path = directory.path().join("readme.txt");
        fs::write(&icon_path, "icon").unwrap();
        fs::write(&other_path, "readme").unwrap();

        let single = EditFile::create(&[PathItem::new(&icon_path)], PathType::Name, None).unwrap();
        assert_eq!(
            single.read_lines_for_path_type(1, PathType::Name).unwrap(),
            ["Icon\r"]
        );

        let multi = EditFile::create(
            &[PathItem::new(&icon_path), PathItem::new(&other_path)],
            PathType::Name,
            None,
        )
        .unwrap();
        assert_eq!(
            multi.read_lines_for_path_type(2, PathType::Name).unwrap(),
            ["Icon\r", "readme.txt"]
        );

        fs::write(multi.path(), "Icon\r\nnotes.txt\n").unwrap();
        assert_eq!(
            multi.read_lines_for_path_type(2, PathType::Name).unwrap(),
            ["Icon\r", "notes.txt"]
        );
    }
}
