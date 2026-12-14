use std::io;
use std::path::PathBuf;

use thiserror::Error;

use crate::edit_file::EditFileError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenamePair {
    pub old: PathBuf,
    pub requested_new: PathBuf,
}

impl RenamePair {
    pub fn new(old: impl Into<PathBuf>, new: impl Into<PathBuf>) -> Self {
        Self {
            old: old.into(),
            requested_new: new.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RenameResult {
    pub success: Vec<(PathBuf, PathBuf)>,
    pub failed: Vec<(PathBuf, PathBuf, String)>,
    pub skipped: Vec<PathBuf>,
    pub log_errors: Vec<String>,
    pub state_errors: Vec<String>,
    pub identity_warnings: Vec<String>,
}

impl RenameResult {
    pub fn total(&self) -> usize {
        self.success.len() + self.failed.len() + self.skipped.len()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DuplicateTargetError {
    pub conflicts: Vec<(PathBuf, Vec<PathBuf>)>,
}

impl DuplicateTargetError {
    pub fn summary(&self) -> String {
        let involved: usize = self
            .conflicts
            .iter()
            .map(|(_, sources)| sources.len())
            .sum();
        format!(
            "检测到目标重名，已中止（未执行任何重命名）: {} 组目标、涉及 {involved} 个文件",
            self.conflicts.len()
        )
    }
}

impl std::fmt::Display for DuplicateTargetError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(formatter, "检测到目标重名，已中止（未执行任何重命名）:")?;
        for (index, (target, sources)) in self.conflicts.iter().enumerate() {
            writeln!(formatter, "  目标: {}", target.display())?;
            for (source_index, source) in sources.iter().enumerate() {
                if index + 1 == self.conflicts.len() && source_index + 1 == sources.len() {
                    write!(formatter, "    <- {}", source.display())?;
                } else {
                    writeln!(formatter, "    <- {}", source.display())?;
                }
            }
        }
        Ok(())
    }
}

impl std::error::Error for DuplicateTargetError {}

#[derive(Debug, Error)]
pub enum PipelineError {
    #[error("没有可处理的文件（路径不存在或剪贴板为空）")]
    NoFiles,
    #[error("应用排除规则后没有可处理的文件")]
    NoFilesAfterExclude,
    #[error("路径包含不能无损表示的非 UTF-8 名称，未执行任何移动")]
    NonUtf8Path,
    #[error("--absolute 仅适用于 full 路径类型")]
    AbsoluteRequiresFull,
    #[error("{0}")]
    Absolute(String),
    #[error("{0}")]
    Template(String),
    #[error(transparent)]
    EditFile(#[from] EditFileError),
    #[error(transparent)]
    DuplicateTarget(#[from] DuplicateTargetError),
    #[error(transparent)]
    Io(#[from] io::Error),
}
