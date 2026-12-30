use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use thiserror::Error;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum PathType {
    Full,
    Name,
    #[default]
    Stem,
    Ext,
}

impl PathType {
    pub const ALL: [&'static str; 4] = ["full", "name", "stem", "ext"];
}

impl std::str::FromStr for PathType {
    type Err = PathError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "full" => Ok(Self::Full),
            "name" => Ok(Self::Name),
            "stem" => Ok(Self::Stem),
            "ext" => Ok(Self::Ext),
            _ => Err(PathError::UnknownType(value.to_owned())),
        }
    }
}

impl std::fmt::Display for PathType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Full => "full",
            Self::Name => "name",
            Self::Stem => "stem",
            Self::Ext => "ext",
        })
    }
}

#[derive(Debug, Error)]
pub enum PathError {
    #[error("未知路径类型: {0}")]
    UnknownType(String),
    #[error("路径缺少文件名: {0}")]
    MissingName(PathBuf),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PathItem {
    full: PathBuf,
    is_dir: bool,
}

impl PathItem {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        let full = path.into();
        let is_dir = full.is_dir();
        Self { full, is_dir }
    }

    pub fn with_directory_hint(path: impl Into<PathBuf>, is_dir: bool) -> Self {
        Self {
            full: path.into(),
            is_dir,
        }
    }

    pub fn full(&self) -> &Path {
        &self.full
    }

    pub(crate) fn is_dir(&self) -> bool {
        self.is_dir
    }

    pub fn directory(&self) -> &Path {
        self.full.parent().unwrap_or_else(|| Path::new(""))
    }

    pub fn name(&self) -> String {
        self.full
            .file_name()
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn stem(&self) -> String {
        if self.is_dir {
            return self.name();
        }
        self.full
            .file_stem()
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    pub fn ext(&self) -> String {
        if self.is_dir {
            return String::new();
        }
        self.full
            .extension()
            .map(|v| format!(".{}", v.to_string_lossy()))
            .unwrap_or_default()
    }

    pub fn field(&self, path_type: PathType) -> String {
        match path_type {
            PathType::Full => self.full.to_string_lossy().into_owned(),
            PathType::Name => self.name(),
            PathType::Stem => self.stem(),
            PathType::Ext => self.ext(),
        }
    }

    pub fn with_field(&self, path_type: PathType, value: &str) -> PathBuf {
        match path_type {
            PathType::Full => PathBuf::from(value),
            PathType::Name => self.directory().join(value),
            PathType::Stem => self.directory().join(format!("{}{}", value, self.ext())),
            PathType::Ext => self.directory().join(format!("{}{}", self.stem(), value)),
        }
    }

    pub fn serialize(&self, path_type: PathType) -> String {
        self.field(path_type)
    }
}

impl<T: Into<PathBuf>> From<T> for PathItem {
    fn from(value: T) -> Self {
        Self::new(value)
    }
}

fn validate_target_structure(raw: &str) -> std::io::Result<&Path> {
    if raw.is_empty() || raw.ends_with(std::path::is_separator) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "目标文件名不能为空或指向目录",
        ));
    }
    let tail = raw.rsplit(std::path::is_separator).next().unwrap_or("");
    if tail.is_empty() || matches!(tail, "." | "..") {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "目标文件名不能为空或指向目录",
        ));
    }
    let path = Path::new(raw);
    if path.file_name().is_none()
        || !matches!(
            path.components().next_back(),
            Some(std::path::Component::Normal(_))
        )
    {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            "目标文件名不能为空或指向目录",
        ));
    }
    Ok(path)
}

pub(crate) fn validate_unsanitized_target(raw: &str) -> std::io::Result<PathBuf> {
    let path = validate_target_structure(raw)?;
    #[cfg(windows)]
    {
        for component in path.components() {
            if let std::path::Component::Normal(part) = component
                && let Some(text) = part.to_str()
            {
                crate::safe_name::check_windows_component(text)?;
            }
        }
    }
    Ok(path.to_path_buf())
}

/// Validate the target shape and sanitize every normal component of a full path.
pub fn sanitize_full_target(raw: &str) -> std::io::Result<PathBuf> {
    let path = validate_target_structure(raw)?;
    let mut clean = PathBuf::new();
    for component in path.components() {
        match component {
            std::path::Component::Prefix(prefix) => clean.push(prefix.as_os_str()),
            std::path::Component::RootDir
            | std::path::Component::CurDir
            | std::path::Component::ParentDir => clean.push(component.as_os_str()),
            std::path::Component::Normal(part) => {
                clean.push(crate::safe_name::sanitize_non_empty(
                    &part.to_string_lossy(),
                    "_",
                ));
            }
        }
    }
    Ok(clean)
}

pub(crate) fn join_name_target(dir: &Path, name: &str, sanitize: bool) -> std::io::Result<PathBuf> {
    if sanitize {
        Ok(dir.join(crate::safe_name::sanitize_non_empty(name, "_")))
    } else {
        Ok(dir.join(validate_unsanitized_target(name)?))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn four_segments_and_dotfiles() {
        let item = PathItem::new("C:/x/y/report.tar.gz");
        assert_eq!(item.name(), "report.tar.gz");
        assert_eq!(item.stem(), "report.tar");
        assert_eq!(item.ext(), ".gz");
        let hidden = PathItem::new("/home/u/.gitignore");
        assert_eq!(hidden.stem(), ".gitignore");
        assert_eq!(hidden.ext(), "");
    }

    #[test]
    fn fields_round_trip() {
        let item = PathItem::new("/d/report.tar.gz");
        assert_eq!(
            item.with_field(PathType::Stem, "notes"),
            PathBuf::from("/d/notes.gz")
        );
        assert_eq!(
            item.with_field(PathType::Name, "full.txt"),
            PathBuf::from("/d/full.txt")
        );
        assert_eq!(
            item.with_field(PathType::Ext, ".md"),
            PathBuf::from("/d/report.tar.md")
        );
    }

    #[test]
    fn dotted_directory_has_no_extension() {
        let directory = tempfile::tempdir().unwrap();
        let dotted = directory.path().join("0ikj2.56234.345");
        std::fs::create_dir(&dotted).unwrap();
        let item = PathItem::new(&dotted);
        assert_eq!(item.stem(), "0ikj2.56234.345");
        assert_eq!(item.ext(), "");
        assert_eq!(
            item.with_field(PathType::Stem, "renamed.folder"),
            directory.path().join("renamed.folder")
        );
    }

    #[test]
    fn sanitize_full_target_rejects_empty_and_directory_targets() {
        let mut invalid = vec!["", ".", "..", "/", "sub/", "sub/.", "sub/.."];
        if cfg!(windows) {
            invalid.extend([r"C:\", "C:/", "C:", r"sub\", r"sub\.", r"sub\.."]);
        }
        for raw in invalid {
            let error = sanitize_full_target(raw).unwrap_err();
            assert_eq!(error.kind(), std::io::ErrorKind::InvalidInput, "{raw:?}");
            assert_eq!(error.to_string(), "目标文件名不能为空或指向目录", "{raw:?}");
        }
    }

    #[test]
    fn sanitize_full_target_sanitizes_parent_and_leaf_segments_while_keeping_relative_components() {
        assert_eq!(
            sanitize_full_target("../CON/sub./bad?/a*.txt").unwrap(),
            PathBuf::from("../_CON/sub/bad_/a_.txt")
        );
        assert_eq!(
            sanitize_full_target("./sub /file. ").unwrap(),
            PathBuf::from("./sub/file")
        );
        #[cfg(windows)]
        {
            assert_eq!(
                sanitize_full_target(r"C:\CON\sub.\bad?\a*.txt").unwrap(),
                PathBuf::from(r"C:\_CON\sub\bad_\a_.txt")
            );
            assert_eq!(
                sanitize_full_target(r"..\archive\sub.\a?.txt").unwrap(),
                PathBuf::from(r"..\archive\sub\a_.txt")
            );
        }
    }
}
