use std::cmp::Ordering;
use std::collections::HashSet;
use std::fs;
use std::io::{self, BufRead};
use std::path::{Component, Path, PathBuf};

use glob::{MatchOptions, glob_with};

use crate::config::ExcludeOptions;
use crate::path::PathItem;

pub const SORT_BY_CHOICES: [&str; 6] = ["default", "name", "path", "mtime", "ctime", "size"];

pub fn read_stream_paths(reader: impl BufRead) -> io::Result<Vec<String>> {
    reader
        .lines()
        .map(|line| line.map(|value| value.trim().to_owned()))
        .filter(|line| !matches!(line, Ok(value) if value.is_empty()))
        .collect()
}

/// `**` is recursive when it occupies a whole path segment. With `recursive`,
/// insert it before the final glob segment unless already present.
/// Explicit file and directory paths are left unchanged.
pub fn collect_paths(raw_paths: &[String], recursive: bool) -> Vec<PathBuf> {
    collect(raw_paths, recursive, false)
}

pub(crate) fn collect_absolute_paths(raw_paths: &[String], recursive: bool) -> Vec<PathBuf> {
    collect(raw_paths, recursive, true)
}

fn collect(raw_paths: &[String], recursive: bool, absolute: bool) -> Vec<PathBuf> {
    let options = MatchOptions {
        case_sensitive: !cfg!(windows),
        require_literal_separator: false,
        require_literal_leading_dot: true,
    };
    let mut output = Vec::new();
    let exists = |path: &Path| {
        if absolute {
            fs::symlink_metadata(entry_path(path)).is_ok()
        } else {
            path.exists()
        }
    };
    let is_directory = |path: &Path| path.is_dir() && !(absolute && is_link(path));
    for raw in raw_paths {
        if has_magic(raw) {
            let recursive_glob = recursive
                || Path::new(raw)
                    .components()
                    .any(|part| part.as_os_str() == "**");
            let mut pattern = normalize_glob(raw);
            if recursive
                && !Path::new(raw)
                    .components()
                    .any(|part| part.as_os_str() == "**")
            {
                let name_start = pattern
                    .trim_end_matches(std::path::is_separator)
                    .rfind(std::path::is_separator)
                    .map_or(0, |index| index + 1);
                pattern.insert_str(name_start, "**/");
            }
            let base = without_trailing_globstars(&pattern);
            if base.len() < pattern.len() {
                // The glob crate yields only descendant directories for a terminal `**`.
                // Match explicit starting directories, then use `**/*` for descendants.
                if !base.is_empty() {
                    if let Ok(matches) = glob_with(base, options) {
                        output.extend(matches.filter_map(Result::ok).filter(|path| {
                            exists(path) && (!recursive_glob || !is_directory(path))
                        }));
                    }
                }
                let end = pattern.trim_end_matches(std::path::is_separator).len();
                pattern.insert_str(end, "/*");
            }
            if let Ok(matches) = glob_with(&pattern, options) {
                output.extend(
                    matches
                        .filter_map(Result::ok)
                        .filter(|path| exists(path) && (!recursive_glob || !is_directory(path))),
                );
            }
        } else {
            let path = PathBuf::from(raw);
            if exists(&path) {
                output.push(path);
            }
        }
    }
    output
}

fn has_magic(path: &str) -> bool {
    path.contains(['*', '?', '['])
}

fn normalize_glob(pattern: &str) -> String {
    let mut normalized = String::with_capacity(pattern.len());
    for part in pattern.split_inclusive(std::path::is_separator) {
        if !part.contains("**") || part.trim_end_matches(std::path::is_separator) == "**" {
            normalized.push_str(part);
            continue;
        }
        let mut chars = part.chars().peekable();
        while let Some(ch) = chars.next() {
            normalized.push(ch);
            match ch {
                // Consecutive stars within a name pattern match the same as one star.
                '*' => while chars.next_if_eq(&'*').is_some() {},
                '[' => {
                    normalized.extend(chars.next_if_eq(&'!'));
                    // The first character in a class can be a literal `]`.
                    normalized.extend(chars.next());
                    for member in chars.by_ref() {
                        normalized.push(member);
                        if member == ']' {
                            break;
                        }
                    }
                }
                _ => {}
            }
        }
    }
    normalized
}

fn without_trailing_globstars(mut pattern: &str) -> &str {
    while let Some(parent) = pattern
        .trim_end_matches(std::path::is_separator)
        .strip_suffix("**")
        .filter(|parent| parent.is_empty() || parent.ends_with(std::path::is_separator))
    {
        pattern = parent;
    }
    pattern
}

pub fn expand_subdirs(items: Vec<PathItem>, depth: i32) -> Vec<PathItem> {
    expand(items, depth, false)
}

pub(crate) fn expand(items: Vec<PathItem>, depth: i32, absolute: bool) -> Vec<PathItem> {
    if depth <= 0 {
        return items;
    }
    let mut output = Vec::new();
    for item in items {
        if item.full().is_dir() && !(absolute && is_link(item.full())) {
            expand_directory(item.full(), 1, depth, &mut output, absolute);
        } else {
            output.push(item);
        }
    }
    output
}

fn expand_directory(
    directory: &Path,
    level: i32,
    depth: i32,
    output: &mut Vec<PathItem>,
    absolute: bool,
) {
    if level > depth {
        return;
    }
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut directories = Vec::new();
    let mut files = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir()
            && !(if absolute {
                is_link(&path)
            } else {
                path.is_symlink()
            })
        {
            directories.push(path);
        } else {
            files.push(path);
        }
    }
    output.extend(directories.iter().cloned().map(PathItem::new));
    output.extend(files.into_iter().map(PathItem::new));
    for child in directories {
        expand_directory(&child, level + 1, depth, output, absolute);
    }
}

pub fn dedupe_items(items: Vec<PathItem>) -> Vec<PathItem> {
    let mut seen = HashSet::new();
    items
        .into_iter()
        .filter(|item| seen.insert(path_key(item.full())))
        .collect()
}

pub fn filter_overlapping_directories(items: Vec<PathItem>) -> Vec<PathItem> {
    let identities: Vec<_> = items
        .iter()
        .map(|item| candidate_path_keys(item.full()))
        .collect();
    let lexical_directories: HashSet<_> = identities
        .iter()
        .zip(&items)
        .filter(|(_, item)| item.is_dir())
        .map(|(keys, _)| keys.0.clone())
        .collect();
    let resolved_directories: HashSet<_> = identities
        .iter()
        .zip(&items)
        .filter(|(_, item)| item.is_dir())
        .map(|(keys, _)| keys.1.clone())
        .collect();
    let mut lexical_overlaps = HashSet::new();
    let mut resolved_overlaps = HashSet::new();
    for (lexical, resolved) in &identities {
        lexical_overlaps.extend(
            Path::new(lexical)
                .ancestors()
                .skip(1)
                .map(path_key)
                .filter(|ancestor| lexical_directories.contains(ancestor)),
        );
        resolved_overlaps.extend(
            Path::new(resolved)
                .ancestors()
                .skip(1)
                .map(path_key)
                .filter(|ancestor| resolved_directories.contains(ancestor)),
        );
    }
    items
        .into_iter()
        .zip(identities)
        .filter(|(item, (lexical, resolved))| {
            !item.is_dir()
                || !lexical_overlaps.contains(lexical) && !resolved_overlaps.contains(resolved)
        })
        .map(|(item, _)| item)
        .collect()
}

fn candidate_path_keys(path: &Path) -> (String, String) {
    let lexical = PathBuf::from(path_key(path));
    let resolved_entry = match lexical.file_name() {
        Some(name) => lexical
            .parent()
            .and_then(|parent| fs::canonicalize(parent).ok())
            .unwrap_or_else(|| lexical.parent().unwrap_or_else(|| Path::new("")).to_owned())
            .join(name),
        None => lexical.clone(),
    };
    (path_key(&lexical), path_key(&resolved_entry))
}

pub fn path_key(path: &Path) -> String {
    let absolute = if path.is_absolute() {
        path.to_owned()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    let mut normalized = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    let key = normalized.to_string_lossy().into_owned();
    if cfg!(windows) {
        key.to_lowercase()
    } else {
        key
    }
}

pub fn apply_excludes(items: Vec<PathItem>, exclude: &ExcludeOptions) -> Vec<PathItem> {
    filter(items, exclude, false)
}

pub(crate) fn filter(
    items: Vec<PathItem>,
    exclude: &ExcludeOptions,
    absolute: bool,
) -> Vec<PathItem> {
    items
        .into_iter()
        .filter(|item| {
            let path = item.full();
            !(exclude.files && path.is_file()
                || exclude.dirs && path.is_dir()
                || exclude.symlinks
                    && (if absolute {
                        is_link(path)
                    } else {
                        path.is_symlink()
                    })
                || exclude.readonly && is_readonly(path)
                || exclude.hidden && is_hidden(path, absolute)
                || exclude.system && is_system(path))
        })
        .collect()
}

fn entry_path(path: &Path) -> &Path {
    let Some(text) = path.to_str() else {
        return path;
    };
    let trimmed = Path::new(text.trim_end_matches(std::path::is_separator));
    if trimmed.has_root() || !path.has_root() {
        trimmed
    } else {
        path
    }
}

fn is_link(path: &Path) -> bool {
    fs::symlink_metadata(entry_path(path))
        .is_ok_and(|metadata| crate::native_move::is_redirect(&metadata))
}

pub fn sort_items(mut items: Vec<PathItem>, sort_by: &str, reverse: bool) -> Vec<PathItem> {
    if sort_by == "default" || !SORT_BY_CHOICES.contains(&sort_by) {
        if reverse {
            items.reverse();
        }
        return items;
    }
    items.sort_by(|left, right| compare(left, right, sort_by));
    if reverse {
        items.reverse();
    }
    items
}

fn compare(left: &PathItem, right: &PathItem, sort_by: &str) -> Ordering {
    match sort_by {
        "name" => string_key(&left.name()).cmp(&string_key(&right.name())),
        "path" => path_key(left.full()).cmp(&path_key(right.full())),
        "mtime" => metadata_time(left.full(), true).total_cmp(&metadata_time(right.full(), true)),
        "ctime" => metadata_time(left.full(), false).total_cmp(&metadata_time(right.full(), false)),
        "size" => metadata_size(left.full()).cmp(&metadata_size(right.full())),
        _ => Ordering::Equal,
    }
}

fn string_key(value: &str) -> String {
    if cfg!(windows) {
        value.to_lowercase()
    } else {
        value.into()
    }
}

fn metadata_time(path: &Path, modified: bool) -> f64 {
    let Ok(metadata) = fs::metadata(path) else {
        return 0.0;
    };

    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let (seconds, nanoseconds) = if modified {
            (metadata.mtime(), metadata.mtime_nsec())
        } else {
            (metadata.ctime(), metadata.ctime_nsec())
        };
        seconds as f64 + nanoseconds as f64 / 1_000_000_000.0
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const WINDOWS_TO_UNIX_EPOCH_TICKS: i128 = 116_444_736_000_000_000;
        let ticks = if modified {
            metadata.last_write_time()
        } else {
            metadata.creation_time()
        };
        (i128::from(ticks) - WINDOWS_TO_UNIX_EPOCH_TICKS) as f64 / 10_000_000.0
    }

    #[cfg(not(any(unix, windows)))]
    {
        use std::time::UNIX_EPOCH;
        let time = if modified {
            metadata.modified()
        } else {
            metadata.created()
        };
        time.ok()
            .and_then(|value| value.duration_since(UNIX_EPOCH).ok())
            .map_or(0.0, |duration| duration.as_secs_f64())
    }
}

fn metadata_size(path: &Path) -> u64 {
    fs::metadata(path)
        .map(|metadata| metadata.len())
        .unwrap_or(0)
}

pub fn display_base(paths: &[String]) -> PathBuf {
    if paths.is_empty() {
        return PathBuf::new();
    }
    let absolute: Vec<PathBuf> = paths
        .iter()
        .map(|path| {
            let path = PathBuf::from(path);
            if path.is_absolute() {
                path
            } else {
                std::env::current_dir().unwrap_or_default().join(path)
            }
        })
        .collect();
    let mut common: Vec<_> = absolute[0].components().collect();
    for path in &absolute[1..] {
        let components: Vec<_> = path.components().collect();
        let length = common
            .iter()
            .zip(&components)
            .take_while(|(a, b)| a == b)
            .count();
        common.truncate(length);
    }
    let mut base: PathBuf = common
        .iter()
        .map(|component| component.as_os_str())
        .collect();
    if paths.len() == 1 {
        base.pop();
    }
    base
}

#[cfg(windows)]
fn attributes(path: &Path) -> u32 {
    use std::os::windows::fs::MetadataExt;
    fs::metadata(path)
        .map(|metadata| metadata.file_attributes())
        .unwrap_or(0)
}

#[cfg(windows)]
fn is_readonly(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly())
}

#[cfg(unix)]
fn is_readonly(path: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
        // SAFETY: CString guarantees a valid NUL-terminated pointer for the duration of the call.
        unsafe { libc::access(path.as_ptr(), libc::W_OK) != 0 }
    })
}

#[cfg(not(any(unix, windows)))]
fn is_readonly(path: &Path) -> bool {
    fs::metadata(path).is_ok_and(|metadata| metadata.permissions().readonly())
}

fn is_hidden(path: &Path, absolute: bool) -> bool {
    #[cfg(windows)]
    {
        let _ = absolute;
        attributes(path) & 0x2 != 0
    }
    #[cfg(not(windows))]
    {
        let resolved = if absolute
            && entry_path(path)
                .to_str()
                .is_some_and(|text| matches!(text.rsplit('/').next(), Some("." | "..")))
        {
            fs::canonicalize(path).ok()
        } else {
            None
        };
        resolved
            .as_deref()
            .unwrap_or(path)
            .file_name()
            .is_some_and(|name| name.to_string_lossy().starts_with('.'))
    }
}

fn is_system(path: &Path) -> bool {
    #[cfg(windows)]
    return attributes(path) & 0x4 != 0;
    #[cfg(not(windows))]
    return false;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stream_paths_reject_invalid_utf8() {
        let stream = &b"first.txt\n\xff.txt\nsecond.txt\n"[..];
        assert_eq!(
            read_stream_paths(stream).unwrap_err().kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn recursive_globs_match_reports_beyond_directory_expansion_depth() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("test_files");
        let deep = (0..12).fold(root.clone(), |path, level| {
            path.join(format!("level{level}"))
        });
        fs::create_dir_all(&deep).unwrap();
        let expected = vec![root.join("report1.docx"), deep.join("report2.docx")];
        for path in expected
            .iter()
            .chain([deep.join("other.docx"), deep.join("report3.txt")].iter())
        {
            fs::write(path, "content").unwrap();
        }
        for (pattern, recursive) in [("report*.docx", true), ("**/report*.docx", false)] {
            let paths = collect_paths(
                &[root.join(pattern).to_string_lossy().into_owned()],
                recursive,
            );
            assert_eq!(paths.len(), expected.len());
            assert_eq!(
                paths.into_iter().collect::<HashSet<_>>(),
                HashSet::from_iter(expected.clone())
            );
        }
        assert_eq!(
            collect_paths(
                &[root.join("report*.docx").to_string_lossy().into_owned()],
                false
            ),
            vec![expected[0].clone()]
        );
    }

    #[test]
    fn recursive_globs_exclude_directories_but_keep_non_recursive_and_explicit_dirs() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let matching_dir = root.join("report-folder.docx");
        fs::create_dir_all(&matching_dir).unwrap();
        let root_file = root.join("report-root.docx");
        let nested_file = matching_dir.join("report-nested.docx");
        fs::write(&root_file, "content").unwrap();
        fs::write(&nested_file, "content").unwrap();

        let cases = [("report*.docx", true), ("**/report*.docx", false)];
        for (pattern, recursive) in cases {
            let paths = collect_paths(
                &[root.join(pattern).to_string_lossy().into_owned()],
                recursive,
            );
            assert_eq!(
                paths.iter().cloned().collect::<HashSet<_>>(),
                HashSet::from([root_file.clone(), nested_file.clone()])
            );
            assert_eq!(paths.len(), 2);
        }

        let ordinary_glob = collect_paths(&[root.join("*").to_string_lossy().into_owned()], false);
        assert!(ordinary_glob.contains(&matching_dir));
        assert!(
            collect_paths(&[matching_dir.to_string_lossy().into_owned()], true)
                .contains(&matching_dir)
        );
    }

    #[test]
    fn absolute_recursive_globs_preserve_directory_symlink_matches() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let real_dir = root.join("real-dir");
        fs::create_dir(&real_dir).unwrap();
        let file = real_dir.join("file.txt");
        fs::write(&file, "content").unwrap();
        let link = root.join("linked-dir");
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink(&real_dir, &link);
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_dir(&real_dir, &link);
        if let Err(error) = result {
            eprintln!("directory symlink unavailable: {error}");
            return;
        }

        let paths =
            collect_absolute_paths(&[root.join("**").to_string_lossy().into_owned()], false);
        assert!(paths.contains(&link));
        assert!(paths.contains(&file));
        assert!(!paths.contains(&real_dir));
    }

    #[test]
    fn globstars_recurse_only_as_whole_segments() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir_all(root.join("sub/deep")).unwrap();
        for name in ["root.txt", "sub/one.txt", "sub/deep/two.txt"] {
            fs::write(root.join(name), "content").unwrap();
        }
        let files = &["sub/deep/two.txt", "sub/one.txt"];
        let cases: &[(&str, bool, &[&str])] = &[
            ("**.txt", false, &["root.txt"]),
            ("**/sub/*.txt", true, &["sub/one.txt"]),
            ("sub/**", false, files),
            ("sub/**/**", false, files),
            ("s?b/**/", false, &[]),
            ("s?b/*/", true, &[]),
            #[cfg(windows)]
            (r"sub\**\*.txt", false, &["sub/one.txt", "sub/deep/two.txt"]),
        ];
        for &(pattern, recursive, expected) in cases {
            let input = root.join(pattern).to_string_lossy().into_owned();
            let mut actual = collect_paths(&[input], recursive);
            actual.sort();
            let mut expected: Vec<_> = expected.iter().map(|name| root.join(name)).collect();
            expected.sort();
            assert_eq!(actual, expected, "{pattern}");
        }
        assert_eq!(normalize_glob("x***[]**]**.txt"), "x*[]**]*.txt");
    }

    #[test]
    fn recursive_relative_globs_support_wildcard_parents() {
        let dir = tempfile::tempdir_in(".").unwrap();
        let root = Path::new(dir.path().file_name().unwrap());
        fs::create_dir_all(dir.path().join("sub/deep")).unwrap();
        for name in [
            "a.txt",
            "sub/b.txt",
            "sub/deep/c.txt",
            "sub/deep/other.docx",
        ] {
            fs::write(dir.path().join(name), "content").unwrap();
        }
        for pattern in ["*.txt", "sub/*.txt", "s?b/[bc].txt"] {
            let paths = collect_paths(&[root.join(pattern).to_string_lossy().into_owned()], true);
            let names: HashSet<_> = paths
                .iter()
                .map(|path| path.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            let expected = if pattern == "*.txt" {
                HashSet::from(["a.txt".into(), "b.txt".into(), "c.txt".into()])
            } else {
                HashSet::from(["b.txt".into(), "c.txt".into()])
            };
            assert_eq!(names, expected, "{pattern}");
        }
    }

    #[test]
    fn recursive_collection_preserves_explicit_paths_and_ignores_missing_matches() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.txt");
        let sub = dir.path().join("sub");
        fs::write(&file, "content").unwrap();
        fs::create_dir(&sub).unwrap();
        let paths = vec![file, sub];
        let inputs: Vec<_> = paths
            .iter()
            .map(|path| path.to_string_lossy().into_owned())
            .collect();
        assert_eq!(collect_paths(&inputs, true), paths);
        assert!(
            collect_paths(
                &[dir
                    .path()
                    .join("missing*.docx")
                    .to_string_lossy()
                    .into_owned()],
                true
            )
            .is_empty()
        );
    }

    #[test]
    fn expands_with_depth_and_deduplicates() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "a").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();
        fs::write(dir.path().join("sub").join("b.txt"), "b").unwrap();
        let depth_one = expand_subdirs(vec![PathItem::new(dir.path())], 1);
        assert!(depth_one.iter().any(|item| item.name() == "a.txt"));
        assert!(depth_one.iter().any(|item| item.name() == "sub"));
        assert!(!depth_one.iter().any(|item| item.name() == "b.txt"));
        let duplicate = PathItem::new(dir.path().join("a.txt"));
        assert_eq!(dedupe_items(vec![duplicate.clone(), duplicate]).len(), 1);
    }

    #[test]
    fn overlapping_directory_filter_uses_component_ancestors() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("foo");
        let child = parent.join("bar");
        let sibling = dir.path().join("foobar");
        fs::create_dir_all(&child).unwrap();
        fs::create_dir(&sibling).unwrap();
        let file = child.join("image.tif");
        fs::write(&file, "image").unwrap();
        let items = vec![
            PathItem::new(&parent),
            PathItem::new(&child),
            PathItem::new(&file),
            PathItem::new(&sibling),
        ];

        let filtered = filter_overlapping_directories(items);

        assert_eq!(
            filtered.iter().map(PathItem::full).collect::<Vec<_>>(),
            [&file, &sibling]
        );
    }

    #[test]
    fn overlapping_directory_filter_keeps_boundary_and_independent_directories() {
        let dir = tempfile::tempdir().unwrap();
        let boundary = dir.path().join("boundary");
        let independent = dir.path().join("independent");
        fs::create_dir(&boundary).unwrap();
        fs::create_dir(&independent).unwrap();
        fs::write(boundary.join("not-selected.txt"), "content").unwrap();
        let items = vec![PathItem::new(&boundary), PathItem::new(&independent)];

        assert_eq!(filter_overlapping_directories(items.clone()), items);
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn overlapping_directory_filter_recognizes_symlink_parent_entries() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real");
        fs::create_dir(&real).unwrap();
        let child = real.join("child.txt");
        fs::write(&child, "content").unwrap();
        let alias = dir.path().join("alias");
        #[cfg(unix)]
        let result = std::os::unix::fs::symlink(&real, &alias);
        #[cfg(windows)]
        let result = std::os::windows::fs::symlink_dir(&real, &alias);
        if result.is_err() {
            eprintln!("directory symlink unavailable: {:?}", result.err());
            return;
        }

        let real_directory = PathItem::new(&real);
        let aliased_child = PathItem::new(alias.join("child.txt"));
        assert_eq!(
            filter_overlapping_directories(vec![real_directory, aliased_child.clone(),]),
            [aliased_child]
        );

        let alias_directory = PathItem::new(&alias);
        let real_child = PathItem::new(&child);
        assert_eq!(
            filter_overlapping_directories(vec![alias_directory.clone(), real_child.clone()]),
            [alias_directory, real_child]
        );
    }

    #[cfg(windows)]
    #[test]
    fn overlapping_directory_filter_uses_case_insensitive_windows_identity() {
        let dir = tempfile::tempdir().unwrap();
        let parent = dir.path().join("Parent");
        let child = parent.join("Child");
        fs::create_dir_all(&child).unwrap();
        let lowercase_child = PathBuf::from(format!(
            "{}\\child",
            parent.to_string_lossy().to_lowercase()
        ));
        let items = vec![PathItem::new(&parent), PathItem::new(&lowercase_child)];

        let filtered = filter_overlapping_directories(items);

        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].full(), lowercase_child);
    }
}
