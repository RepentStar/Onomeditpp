use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use tempfile::{Builder, TempPath};
use thiserror::Error;

use crate::path::{PathItem, PathType};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Signature {
    pub modified: SystemTime,
    pub size: u64,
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
        for item in items {
            file.write_all(item.serialize(path_type).as_bytes())?;
            file.write_all(b"\n")?;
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
        Ok(Self { path })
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
        let lines: Vec<String> = contents.lines().map(str::to_owned).collect();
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

pub fn signature(path: &Path) -> io::Result<Signature> {
    let metadata = fs::metadata(path)?;
    Ok(Signature {
        modified: metadata.modified()?,
        size: metadata.len(),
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
}
