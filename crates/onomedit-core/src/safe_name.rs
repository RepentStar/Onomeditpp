use std::path::{Path, PathBuf};

const RESERVED: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8",
    "COM9", "LPT1", "LPT2", "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

pub fn sanitize_name(name: &str, replacement: &str) -> String {
    if name.is_empty() {
        return String::new();
    }
    let mut cleaned = String::with_capacity(name.len());
    for ch in name.chars() {
        if ch <= '\u{1f}' || matches!(ch, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*') {
            cleaned.push_str(replacement);
        } else {
            cleaned.push(ch);
        }
    }
    let cleaned = cleaned.trim().trim_end_matches(['.', ' ']);
    if cleaned.is_empty() {
        return replacement.to_owned();
    }
    if is_windows_device_name(cleaned) {
        format!("_{cleaned}")
    } else {
        cleaned.to_owned()
    }
}

pub(crate) fn sanitize_non_empty(name: &str, replacement: &str) -> String {
    let sanitized = sanitize_name(name, replacement);
    if sanitized.is_empty() {
        replacement.to_owned()
    } else {
        sanitized
    }
}

pub fn unique_path(target: &Path) -> PathBuf {
    if !path_entry_exists(target) {
        return target.to_owned();
    }
    for n in 1_u64.. {
        let candidate = numbered_path(target, n);
        if !path_entry_exists(&candidate) {
            return candidate;
        }
    }
    unreachable!()
}

fn path_entry_exists(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

pub(crate) fn numbered_path(target: &Path, number: u64) -> PathBuf {
    numbered_path_for(target, number, false)
}

pub(crate) fn numbered_path_for(target: &Path, number: u64, is_dir: bool) -> PathBuf {
    let parent = target.parent().unwrap_or_else(|| Path::new(""));
    if is_dir {
        let name = target
            .file_name()
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default();
        return parent.join(format!("{name} ({number})"));
    }
    let stem = target
        .file_stem()
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    let suffix = target
        .extension()
        .map(|v| format!(".{}", v.to_string_lossy()))
        .unwrap_or_default();
    parent.join(format!("{stem} ({number}){suffix}"))
}

pub(crate) fn is_windows_device_name(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end_matches(' ');
    RESERVED
        .iter()
        .any(|value| stem.eq_ignore_ascii_case(value))
        || matches!(
            stem.to_ascii_uppercase().as_str(),
            "CONIN$" | "CONOUT$" | "COM¹" | "COM²" | "COM³" | "LPT¹" | "LPT²" | "LPT³"
        )
}

#[cfg(windows)]
pub(crate) fn check_windows_component(name: &str) -> std::io::Result<()> {
    if name.ends_with(['.', ' ']) || is_windows_device_name(name) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("无效的 Windows 路径段 {name:?}"),
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitizes_windows_names_everywhere() {
        assert_eq!(
            sanitize_name("a<b>:c\"d/e\\f|g?h*i.txt", "_"),
            "a_b__c_d_e_f_g_h_i.txt"
        );
        assert_eq!(sanitize_name("  name... ", "_"), "name");
        assert_eq!(sanitize_name("CON.txt", "_"), "_CON.txt");
        assert_eq!(sanitize_name("...", "_"), "_");
        assert_eq!(sanitize_name("", "_"), "");
    }

    #[test]
    fn sanitizes_extended_windows_device_names_and_trailing_spaces() {
        for (input, expected) in [
            ("CONIN$", "_CONIN$"),
            ("conout$.txt", "_conout$.txt"),
            ("COM¹", "_COM¹"),
            ("com².log", "_com².log"),
            ("LPT³.txt", "_LPT³.txt"),
            ("CON .txt", "_CON .txt"),
            ("nul  .txt", "_nul  .txt"),
        ] {
            assert_eq!(sanitize_name(input, "_"), expected, "{input}");
        }
    }

    #[test]
    fn numbered_path_for_preserves_dots_in_directory_names() {
        assert_eq!(
            numbered_path_for(Path::new("parent/v1.2"), 1, true),
            PathBuf::from("parent/v1.2 (1)")
        );
        assert_eq!(
            numbered_path_for(Path::new("parent/v1.2"), 1, false),
            PathBuf::from("parent/v1 (1).2")
        );
    }

    #[test]
    fn numbers_conflicts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("x.tar.gz"), "x").unwrap();
        assert_eq!(
            unique_path(&dir.path().join("x.tar.gz"))
                .file_name()
                .unwrap(),
            "x.tar (1).gz"
        );
    }

    #[cfg(unix)]
    #[test]
    fn unique_path_treats_dangling_symlinks_as_occupied() {
        use std::os::unix::fs::symlink;

        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("x.txt");
        symlink(dir.path().join("missing"), &target).unwrap();
        assert_eq!(unique_path(&target), dir.path().join("x (1).txt"));
    }
}
