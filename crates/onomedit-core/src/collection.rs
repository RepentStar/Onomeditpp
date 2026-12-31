use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Component, Path, PathBuf};
use std::time::Instant;

use glob::{MatchOptions, Pattern, PatternError};

use crate::config::ExcludeOptions;
use crate::path::PathItem;

pub const SORT_BY_CHOICES: [&str; 6] = ["default", "name", "path", "mtime", "ctime", "size"];

pub fn read_stream_paths(reader: impl BufRead) -> io::Result<Vec<String>> {
    reader
        .lines()
        .map(|line| line.map(|value| value.trim_end_matches(['\r', '\n']).to_owned()))
        .filter(|line| !matches!(line, Ok(value) if value.trim().is_empty()))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PathSource {
    Patterns,
    FileList,
}

/// `**` is recursive when it occupies a whole path segment. With `recursive`,
/// insert it before the final glob segment unless already present.
/// Explicit file and directory paths are left unchanged.
pub fn collect_paths(raw_paths: &[String], recursive: bool) -> Vec<PathBuf> {
    collect(raw_paths, recursive, false, PathSource::Patterns)
}

pub(crate) fn collect(
    raw_paths: &[String],
    recursive: bool,
    absolute: bool,
    source: PathSource,
) -> Vec<PathBuf> {
    let started = crate::debug_log::is_enabled().then(Instant::now);
    let options = MatchOptions {
        case_sensitive: !cfg!(windows),
        require_literal_separator: false,
        require_literal_leading_dot: true,
    };
    let mut output = Vec::new();
    let mut literal_count = 0usize;
    let mut glob_count = 0usize;
    let mut recursive_rewrites = 0usize;
    let exists = |path: &Path| {
        if absolute {
            fs::symlink_metadata(entry_path(path)).is_ok()
        } else {
            path.exists()
        }
    };
    let is_directory = |path: &Path| path.is_dir() && !(absolute && is_link(path));
    for raw in raw_paths {
        let literal = PathBuf::from(raw);
        if exists(&literal) {
            literal_count += 1;
            output.push(literal);
            continue;
        }
        // A vanished file-manager selection must never broaden into a pattern.
        if source == PathSource::Patterns && has_magic(raw) {
            glob_count += 1;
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
                pattern = rewrite_recursive_glob(&pattern);
                recursive_rewrites += 1;
                crate::debug_event!(
                    "core.collection",
                    "collect recursive_glob_rewrite raw={:?} pattern={:?}",
                    raw,
                    pattern
                );
            }
            let base = without_trailing_globstars(&pattern);
            if base.len() < pattern.len() {
                // In absolute mode a starting directory symlink is not treated as a directory,
                // so match the base prefix too; then use `**/*` for descendants.
                if absolute
                    && !base.is_empty()
                    && let Ok(matches) = glob_matches(base, options, absolute)
                {
                    output.extend(
                        matches
                            .into_iter()
                            .filter(|path| exists(path) && !is_directory(path)),
                    );
                }
                let end = pattern.trim_end_matches(std::path::is_separator).len();
                pattern.insert_str(end, "/*");
            }
            if let Ok(matches) = glob_matches(&pattern, options, absolute) {
                output.extend(
                    matches
                        .into_iter()
                        .filter(|path| exists(path) && (!recursive_glob || !is_directory(path))),
                );
            }
        }
    }
    crate::debug_event!(
        "core.collection",
        "collect patterns={} literals={} globs={} recursive={} rewrites={} absolute={} matched={} elapsed_ms={}",
        raw_paths.len(),
        literal_count,
        glob_count,
        recursive,
        recursive_rewrites,
        absolute,
        output.len(),
        started.map_or(0, |t| t.elapsed().as_millis())
    );
    output
}

fn has_magic(path: &str) -> bool {
    path.contains(['*', '?', '['])
}

fn rewrite_recursive_glob(pattern: &str) -> String {
    rewrite_recursive_glob_with_platform(pattern, cfg!(windows))
}

fn rewrite_recursive_glob_with_platform(pattern: &str, windows_drive_prefix: bool) -> String {
    let mut rewritten = pattern.to_owned();
    let is_sep = |ch| std::path::is_separator(ch) || (windows_drive_prefix && ch == '\\');
    let trimmed = rewritten.trim_end_matches(is_sep);
    let mut name_start = trimmed.rfind(is_sep).map_or(0, |index| index + 1);
    if name_start == 0 && windows_drive_prefix && has_windows_drive_prefix(trimmed) {
        name_start = 2;
    }
    rewritten.insert_str(name_start, "**/");
    rewritten
}

fn has_windows_drive_prefix(pattern: &str) -> bool {
    let bytes = pattern.as_bytes();
    bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'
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

enum GlobSegment {
    Literal(OsString),
    Pattern(Pattern),
    Globstar,
}

fn glob_matches(
    pattern: &str,
    options: MatchOptions,
    absolute: bool,
) -> Result<Vec<PathBuf>, PatternError> {
    let trailing_sep = pattern.ends_with(std::path::is_separator);
    let mut prefix = PathBuf::new();
    let mut segments = Vec::new();
    for component in Path::new(pattern).components() {
        match component {
            Component::Prefix(_)
            | Component::RootDir
            | Component::CurDir
            | Component::ParentDir => {
                if segments.is_empty() {
                    prefix.push(component.as_os_str());
                } else {
                    segments.push(GlobSegment::Literal(component.as_os_str().to_owned()));
                }
            }
            Component::Normal(part) => {
                if part == "**" {
                    if !matches!(segments.last(), Some(GlobSegment::Globstar)) {
                        segments.push(GlobSegment::Globstar);
                    }
                } else if let Some(text) = part.to_str()
                    && has_magic(text)
                {
                    segments.push(GlobSegment::Pattern(Pattern::new(text)?));
                } else if segments.is_empty() {
                    prefix.push(part);
                } else {
                    segments.push(GlobSegment::Literal(part.to_owned()));
                }
            }
        }
    }

    let mut output = Vec::new();
    if segments.is_empty() {
        if !prefix.as_os_str().is_empty()
            && fs::symlink_metadata(entry_path(&prefix)).is_ok()
            && (!trailing_sep || prefix.is_dir())
        {
            output.push(prefix);
        }
        return Ok(output);
    }

    if !prefix.as_os_str().is_empty() {
        if !prefix.is_dir() {
            return Ok(output);
        }
        if absolute && matches!(segments.first(), Some(GlobSegment::Globstar)) && is_link(&prefix) {
            return Ok(output);
        }
    }

    let mut seen = HashSet::new();
    walk_glob(
        &prefix,
        &segments,
        trailing_sep,
        options,
        &mut seen,
        &mut output,
    );
    Ok(output)
}

fn join_segment(dir: &Path, name: &OsStr) -> PathBuf {
    if dir.as_os_str().is_empty() {
        PathBuf::from(name)
    } else {
        dir.join(name)
    }
}

fn read_sorted_entries(dir: &Path) -> Vec<(OsString, PathBuf, bool, bool)> {
    let read_target = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    let Ok(entries) = fs::read_dir(read_target) else {
        return Vec::new();
    };
    let mut results = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name();
        let path = join_segment(dir, &name);
        let file_type = entry.file_type().ok();
        let is_symlink = file_type
            .as_ref()
            .map_or_else(|| path.is_symlink(), |ft| ft.is_symlink());
        let is_dir_entry = file_type
            .as_ref()
            .map_or_else(|| path.is_dir(), |ft| ft.is_dir());
        let is_redirect_link = if cfg!(windows) && is_dir_entry && !is_symlink {
            // On Windows, NTFS directory junctions report is_dir() == true and
            // is_symlink() == false from ReadDir; check reparse points directly.
            is_link(&path)
        } else {
            is_symlink
        };
        let is_real_dir = is_dir_entry && !is_redirect_link;
        let is_any_dir = if is_redirect_link {
            path.is_dir()
        } else {
            is_dir_entry
        };
        results.push((name, path, is_real_dir, is_any_dir));
    }
    results.sort_by(|left, right| left.0.cmp(&right.0));
    results
}

fn walk_glob(
    dir: &Path,
    segments: &[GlobSegment],
    trailing_sep: bool,
    options: MatchOptions,
    seen: &mut HashSet<PathBuf>,
    output: &mut Vec<PathBuf>,
) {
    let Some((first, rest)) = segments.split_first() else {
        if !dir.as_os_str().is_empty()
            && fs::symlink_metadata(entry_path(dir)).is_ok()
            && (!trailing_sep || dir.is_dir())
            && seen.insert(dir.to_owned())
        {
            output.push(dir.to_owned());
        }
        return;
    };

    match first {
        GlobSegment::Literal(name) => {
            let candidate = join_segment(dir, name);
            if rest.is_empty() {
                if fs::symlink_metadata(entry_path(&candidate)).is_ok()
                    && (!trailing_sep || candidate.is_dir())
                    && seen.insert(candidate.clone())
                {
                    output.push(candidate);
                }
            } else if candidate.is_dir() && !is_link(&candidate) {
                walk_glob(&candidate, rest, trailing_sep, options, seen, output);
            }
        }
        GlobSegment::Pattern(pat) => {
            for (name, child_path, is_real_dir, is_any_dir) in read_sorted_entries(dir) {
                if !name.to_str().is_some_and(|s| pat.matches_with(s, options)) {
                    continue;
                }
                if rest.is_empty() {
                    if (!trailing_sep || is_any_dir) && seen.insert(child_path.clone()) {
                        output.push(child_path);
                    }
                } else if is_real_dir {
                    walk_glob(&child_path, rest, trailing_sep, options, seen, output);
                }
            }
        }
        GlobSegment::Globstar => {
            walk_glob(dir, rest, trailing_sep, options, seen, output);
            for (name, child_path, is_real_dir, _is_any_dir) in read_sorted_entries(dir) {
                if !is_real_dir {
                    continue;
                }
                if options.require_literal_leading_dot && name.as_encoded_bytes().starts_with(b".")
                {
                    continue;
                }
                walk_glob(&child_path, segments, trailing_sep, options, seen, output);
            }
        }
    }
}

pub fn expand_subdirs(items: Vec<PathItem>, depth: i32) -> Vec<PathItem> {
    expand(items, depth, false)
}

pub(crate) fn expand(items: Vec<PathItem>, depth: i32, absolute: bool) -> Vec<PathItem> {
    let started = crate::debug_log::is_enabled().then(Instant::now);
    let before = items.len();
    if depth <= 0 {
        crate::debug_event!(
            "core.collection",
            "expand before={} after={} depth={} absolute={} elapsed_ms={}",
            before,
            before,
            depth,
            absolute,
            started.map_or(0, |t| t.elapsed().as_millis())
        );
        return items;
    }
    let mut output = Vec::new();
    for item in items {
        if item.is_dir() && !is_link(item.full()) {
            expand_directory(item.full(), 1, depth, &mut output);
        } else {
            output.push(item);
        }
    }
    crate::debug_event!(
        "core.collection",
        "expand before={} after={} depth={} absolute={} elapsed_ms={}",
        before,
        output.len(),
        depth,
        absolute,
        started.map_or(0, |t| t.elapsed().as_millis())
    );
    output
}

fn expand_directory(directory: &Path, level: i32, depth: i32, output: &mut Vec<PathItem>) {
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
        let file_type = entry.file_type().ok();
        let is_symlink = file_type
            .as_ref()
            .map_or_else(|| path.is_symlink(), |ft| ft.is_symlink());
        let is_dir_entry = file_type
            .as_ref()
            .map_or_else(|| path.is_dir(), |ft| ft.is_dir());
        let is_redirect_link = if cfg!(windows) && is_dir_entry && !is_symlink {
            // On Windows, NTFS directory junctions report is_dir() == true and
            // is_symlink() == false from ReadDir; check reparse points directly.
            is_link(&path)
        } else {
            is_symlink
        };
        if is_dir_entry && !is_redirect_link {
            directories.push(path);
        } else {
            let item_is_dir = if is_redirect_link {
                path.is_dir()
            } else {
                is_dir_entry
            };
            files.push((path, item_is_dir));
        }
    }
    output.extend(
        directories
            .iter()
            .cloned()
            .map(|path| PathItem::with_directory_hint(path, true)),
    );
    output.extend(
        files
            .into_iter()
            .map(|(path, is_dir)| PathItem::with_directory_hint(path, is_dir)),
    );
    for child in directories {
        expand_directory(&child, level + 1, depth, output);
    }
}

pub fn dedupe_items(items: Vec<PathItem>) -> Vec<PathItem> {
    let before = items.len();
    let current_dir = std::env::current_dir().unwrap_or_default();
    let mut seen = HashSet::new();
    let output: Vec<_> = items
        .into_iter()
        .filter(|item| seen.insert(path_key_with_cwd(item.full(), &current_dir)))
        .collect();
    crate::debug_event!(
        "core.collection",
        "dedupe_items before={} after={}",
        before,
        output.len()
    );
    output
}

/// Remove candidates ignored by Git, preserving the original item order and spelling.
///
/// Candidates are grouped by their containing working tree so each repository is checked
/// with one argument-safe, NUL-delimited Git invocation. Any repository discovery or check
/// failure leaves that repository's candidates unchanged.
pub fn filter_gitignored(items: Vec<PathItem>) -> Vec<PathItem> {
    filter_gitignored_with_ancestor_discovery(items, git_working_tree)
}

fn filter_gitignored_with_ancestor_discovery(
    items: Vec<PathItem>,
    discover: impl FnMut(&Path) -> Option<PathBuf>,
) -> Vec<PathItem> {
    let mut cache = GitRootCache::new(discover);
    filter_gitignored_with_discovery(items, |probe| cache.find(probe))
}

struct GitRootCache<F> {
    discover: F,
    force_discover: bool,
    cache: HashMap<PathBuf, Option<PathBuf>>,
}

impl<F: FnMut(&Path) -> Option<PathBuf>> GitRootCache<F> {
    fn new(discover: F) -> Self {
        let force_discover = std::env::var_os("GIT_DIR").is_some_and(|value| !value.is_empty())
            || std::env::var_os("GIT_WORK_TREE").is_some_and(|value| !value.is_empty())
            || std::env::var_os("GIT_CEILING_DIRECTORIES").is_some_and(|value| !value.is_empty());
        Self::with_force_discover(discover, force_discover)
    }

    fn with_force_discover(discover: F, force_discover: bool) -> Self {
        Self {
            discover,
            force_discover,
            cache: HashMap::new(),
        }
    }

    fn find(&mut self, probe: &Path) -> Option<PathBuf> {
        if let Some(cached) = self.cache.get(probe) {
            return cached.clone();
        }
        if self.force_discover
            || probe
                .components()
                .any(|component| matches!(component, Component::ParentDir))
        {
            let root = (self.discover)(probe);
            self.cache.insert(probe.to_owned(), root.clone());
            return root;
        }
        let mut visited = Vec::new();
        let mut discovered = None;
        let mut hit_link = false;
        for dir in probe.ancestors() {
            if dir.as_os_str().is_empty() {
                break;
            }
            if let Some(cached) = self.cache.get(dir) {
                discovered = cached.clone();
                break;
            }
            visited.push(dir.to_owned());
            if dir.file_name().is_some_and(|name| name == ".git") {
                discovered = None;
                break;
            }
            if is_link(dir) {
                hit_link = true;
                break;
            }
            if fs::symlink_metadata(dir.join(".git")).is_ok() {
                discovered = (self.discover)(dir);
                break;
            }
        }
        if hit_link {
            // Crossing a symlink or Windows junction changes the real ancestor chain;
            // resolve the physical path and cache only `probe` (plus canonical ancestors),
            // never polluting lexical ancestors outside the target tree.
            discovered = fs::canonicalize(probe)
                .ok()
                .and_then(|canonical| self.find_canonical(&canonical));
            self.cache.insert(probe.to_owned(), discovered.clone());
            return discovered;
        }
        for dir in visited {
            self.cache.insert(dir, discovered.clone());
        }
        discovered
    }

    fn find_canonical(&mut self, canonical: &Path) -> Option<PathBuf> {
        if let Some(cached) = self.cache.get(canonical) {
            return cached.clone();
        }
        let mut visited = Vec::new();
        let mut discovered = None;
        for dir in canonical.ancestors() {
            if dir.as_os_str().is_empty() {
                break;
            }
            if let Some(cached) = self.cache.get(dir) {
                discovered = cached.clone();
                break;
            }
            visited.push(dir.to_owned());
            if dir.file_name().is_some_and(|name| name == ".git") {
                discovered = None;
                break;
            }
            if fs::symlink_metadata(dir.join(".git")).is_ok() {
                discovered = (self.discover)(dir);
                break;
            }
        }
        for dir in visited {
            self.cache.insert(dir, discovered.clone());
        }
        discovered
    }
}

fn filter_gitignored_with_discovery(
    items: Vec<PathItem>,
    mut discover: impl FnMut(&Path) -> Option<PathBuf>,
) -> Vec<PathItem> {
    let started = crate::debug_log::is_enabled().then(Instant::now);
    let before = items.len();
    let current_dir = std::env::current_dir().unwrap_or_default();
    let mut batches: HashMap<String, (PathBuf, Vec<(usize, PathBuf)>)> = HashMap::new();
    let mut roots = HashMap::new();

    for (index, item) in items.iter().enumerate() {
        let absolute = resolve_with_cwd(item.full(), &current_dir);
        let is_real_dir = item.is_dir() && !is_link(&absolute);
        let probe = if is_real_dir {
            absolute.clone()
        } else {
            absolute.parent().unwrap_or(&absolute).to_owned()
        };
        // Cache only exact probe directories, never unchecked descendants: a child
        // directory can be the root of a separate nested working tree.
        let Some((root, prefix)) = roots.entry(probe).or_insert_with_key(|probe| {
            let root = discover(probe)?;
            let prefix = git_relative_directory(probe, &root)?;
            Some((root, prefix))
        }) else {
            continue;
        };
        let mut relative = prefix.clone();
        if !is_real_dir && let Some(name) = absolute.file_name() {
            relative.push(name);
        }
        if relative.as_os_str().is_empty() {
            relative.push(".");
        }
        let key = path_key(root);
        batches
            .entry(key)
            .or_insert_with(|| (root.clone(), Vec::new()))
            .1
            .push((index, relative));
    }

    let repo_count = batches.len();
    let mut ignored = HashSet::new();
    for (_, (root, candidates)) in batches {
        let Some(ignored_indices) = check_gitignored(&root, &candidates) else {
            crate::debug_warn!(
                "core.collection",
                "filter_gitignored repo_check_failed_fallback root={:?} candidates={}",
                root.display(),
                candidates.len()
            );
            continue;
        };
        ignored.extend(ignored_indices);
    }

    let kept: Vec<_> = items
        .into_iter()
        .enumerate()
        .filter_map(|(index, item)| (!ignored.contains(&index)).then_some(item))
        .collect();
    crate::debug_event!(
        "core.collection",
        "filter_gitignored repos={} before={} after={} ignored={} elapsed_ms={}",
        repo_count,
        before,
        kept.len(),
        ignored.len(),
        started.map_or(0, |t| t.elapsed().as_millis())
    );
    kept
}

fn git_relative_directory(probe: &Path, root: &Path) -> Option<PathBuf> {
    if let Ok(relative) = probe.strip_prefix(root)
        && !has_relative_link_or_parent(root, relative)
    {
        return Some(relative.to_owned());
    }
    // Git for Windows can expand 8.3 names or remove a verbatim prefix, and
    // intra-repo directory symlinks/junctions would make `git check-ignore`
    // abort with "beyond a symbolic link". Resolve only directories, keeping
    // leaf file names (including symlinks) intact.
    fs::canonicalize(probe)
        .ok()?
        .strip_prefix(fs::canonicalize(root).ok()?)
        .ok()
        .map(Path::to_owned)
}

fn has_relative_link_or_parent(root: &Path, relative: &Path) -> bool {
    let mut current = root.to_path_buf();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                current.push(part);
                if is_link(&current) {
                    return true;
                }
            }
            Component::CurDir => {}
            _ => return true,
        }
    }
    false
}

#[cfg(windows)]
fn git_command() -> std::process::Command {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = std::process::Command::new("git");
    command.creation_flags(CREATE_NO_WINDOW);
    command
}

#[cfg(not(windows))]
fn git_command() -> std::process::Command {
    std::process::Command::new("git")
}

fn git_working_tree(probe: &Path) -> Option<PathBuf> {
    let output = git_command()
        .arg("-C")
        .arg(probe)
        .args(["rev-parse", "--show-toplevel"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let root = String::from_utf8(output.stdout).ok()?;
    let root = root
        .strip_suffix("\r\n")
        .or_else(|| root.strip_suffix('\n'))
        .unwrap_or(&root);
    (!root.is_empty()).then(|| PathBuf::from(root))
}

fn check_gitignored(root: &Path, candidates: &[(usize, PathBuf)]) -> Option<Vec<usize>> {
    check_gitignored_with_runner(root, candidates, |input, literal_pathspecs| {
        let mut command = git_command();
        if literal_pathspecs {
            command.arg("--literal-pathspecs");
        }
        let mut child = command
            .arg("-C")
            .arg(root)
            .args(["check-ignore", "--stdin", "-z", "--"])
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .ok()?;
        let mut stdin = child.stdin.take()?;
        std::thread::scope(|scope| {
            // Git may emit results before consuming all its input. Drain stdout while
            // writing stdin so neither pipe can block the other. Always reap the child
            // and join the writer, including when Git exits early or a pipe fails.
            let writer = scope.spawn(move || stdin.write_all(&input));
            let output = child.wait_with_output().ok();
            let write_result = writer.join().ok()?;
            Some((output?, write_result))
        })
    })
}

fn check_gitignored_with_runner(
    root: &Path,
    candidates: &[(usize, PathBuf)],
    mut run: impl FnMut(Vec<u8>, bool) -> Option<(std::process::Output, io::Result<()>)>,
) -> Option<Vec<usize>> {
    let mut input = Vec::new();
    let mut by_path = HashMap::new();
    let mut has_pathspec_magic = false;
    for (index, path) in candidates {
        // Never send a replacement spelling to Git. Unsupported native encodings
        // leave the entire batch eligible, just like an unsuccessful Git check.
        let path = path.to_str()?;
        has_pathspec_magic |= has_pathspec_magic_path(path);
        let key = git_path_key(path);
        by_path.entry(key).or_insert_with(Vec::new).push(*index);
        input.extend_from_slice(path.as_bytes());
        input.push(0);
    }

    let (mut output, mut write_result) = run(input, has_pathspec_magic)?;
    let mut used_dot_slash_fallback = false;
    if has_pathspec_magic
        && !output.status.success()
        && output
            .stderr
            .windows(b"pathspec magic not supported by this command: 'literal'".len())
            .any(|window| window == b"pathspec magic not supported by this command: 'literal'")
    {
        // Older Git versions reject --literal-pathspecs for check-ignore. A ./
        // prefix protects the original relative spelling from pathspec parsing.
        used_dot_slash_fallback = true;
        crate::debug_event!(
            "core.collection",
            "filter_gitignored literal_pathspecs_fallback=./ root={:?} candidates={}",
            root.display(),
            candidates.len()
        );
        let mut fallback_input = Vec::new();
        for (_, path) in candidates {
            fallback_input.extend_from_slice(b"./");
            fallback_input.extend_from_slice(path.to_str()?.as_bytes());
            fallback_input.push(0);
        }
        (output, write_result) = run(fallback_input, false)?;
    }
    if (!output.status.success() && output.status.code() != Some(1)) || write_result.is_err() {
        crate::debug_warn!(
            "core.collection",
            "filter_gitignored git_exit_error root={:?} candidates={} status={} stdin_ok={}",
            root.display(),
            candidates.len(),
            output.status,
            write_result.is_ok()
        );
        return None;
    }

    let mut ignored = Vec::new();
    for path in output
        .stdout
        .split(|byte| *byte == 0)
        .filter(|path| !path.is_empty())
    {
        let key = git_path_key(std::str::from_utf8(path).ok()?);
        if let Some(indices) = by_path.get(&key) {
            ignored.extend(indices);
        }
    }
    crate::debug_event!(
        "core.collection",
        "filter_gitignored repo={:?} candidates={} ignored={} pathspec_mode={}",
        root.display(),
        candidates.len(),
        ignored.len(),
        if used_dot_slash_fallback {
            "dot_slash_fallback"
        } else if has_pathspec_magic {
            "literal_pathspecs"
        } else {
            "standard"
        }
    );
    Some(ignored)
}

fn has_pathspec_magic_path(path: &str) -> bool {
    path.starts_with(':')
}

fn git_path_key(path: &str) -> String {
    let path = path.replace('\\', "/");
    let path = path.strip_prefix("./").unwrap_or(&path);
    if cfg!(windows) {
        path.to_ascii_lowercase()
    } else {
        path.into()
    }
}

pub fn filter_overlapping_directories(items: Vec<PathItem>) -> Vec<PathItem> {
    let before = items.len();
    if !items.iter().any(PathItem::is_dir) {
        crate::debug_event!(
            "core.collection",
            "filter_overlapping_directories before={} after={}",
            before,
            before
        );
        return items;
    }
    let current_dir = std::env::current_dir().unwrap_or_default();
    let mut canonical_parents: HashMap<PathBuf, Option<PathBuf>> = HashMap::new();
    let identities: Vec<_> = items
        .iter()
        .map(|item| candidate_path_keys(item.full(), &current_dir, &mut canonical_parents))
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
                .map(|ancestor| path_key_with_cwd(ancestor, &current_dir))
                .filter(|ancestor| lexical_directories.contains(ancestor)),
        );
        resolved_overlaps.extend(
            Path::new(resolved)
                .ancestors()
                .skip(1)
                .map(|ancestor| path_key_with_cwd(ancestor, &current_dir))
                .filter(|ancestor| resolved_directories.contains(ancestor)),
        );
    }
    let output: Vec<_> = items
        .into_iter()
        .zip(identities)
        .filter(|(item, (lexical, resolved))| {
            !item.is_dir()
                || !lexical_overlaps.contains(lexical) && !resolved_overlaps.contains(resolved)
        })
        .map(|(item, _)| item)
        .collect();
    crate::debug_event!(
        "core.collection",
        "filter_overlapping_directories before={} after={}",
        before,
        output.len()
    );
    output
}

fn candidate_path_keys(
    path: &Path,
    current_dir: &Path,
    canonical_parents: &mut HashMap<PathBuf, Option<PathBuf>>,
) -> (String, String) {
    let lexical_key = path_key_with_cwd(path, current_dir);
    let lexical = Path::new(&lexical_key);
    let resolved_key = match (lexical.parent(), lexical.file_name()) {
        (Some(parent), Some(name)) => {
            let canonical = canonical_parents
                .entry(parent.to_owned())
                .or_insert_with(|| fs::canonicalize(parent).ok());
            match canonical {
                Some(resolved_parent) => {
                    path_key_with_cwd(&resolved_parent.join(name), current_dir)
                }
                None => lexical_key.clone(),
            }
        }
        _ => lexical_key.clone(),
    };
    (lexical_key, resolved_key)
}

pub fn path_key(path: &Path) -> String {
    if path.is_absolute() {
        path_key_with_cwd(path, Path::new(""))
    } else {
        let current_dir = std::env::current_dir().unwrap_or_default();
        path_key_with_cwd(path, &current_dir)
    }
}

#[cfg(windows)]
fn resolve_with_cwd(path: &Path, current_dir: &Path) -> PathBuf {
    use std::path::Prefix;

    if path.is_absolute() {
        return path.to_owned();
    }
    let mut components = path.components();
    if let Some(Component::Prefix(prefix)) = components.next() {
        // Drive-relative path like `C:target.txt` (Prefix without RootDir).
        // `Path::join` drops `current_dir` when the right-hand side has a Prefix.
        let tail = components.as_path();
        let same_drive = match prefix.kind() {
            Prefix::Disk(drive) => current_dir.components().next().is_some_and(|component| {
                matches!(
                    component,
                    Component::Prefix(cwd_prefix)
                        if matches!(
                            cwd_prefix.kind(),
                            Prefix::Disk(cwd_drive) | Prefix::VerbatimDisk(cwd_drive)
                                if cwd_drive.eq_ignore_ascii_case(&drive)
                        )
                )
            }),
            _ => false,
        };
        if same_drive {
            return current_dir.join(tail);
        }
        if let Ok(resolved) = std::path::absolute(path) {
            return resolved;
        }
        return path.to_owned();
    }
    current_dir.join(path)
}

#[cfg(not(windows))]
fn resolve_with_cwd(path: &Path, current_dir: &Path) -> PathBuf {
    if path.is_absolute() {
        path.to_owned()
    } else {
        current_dir.join(path)
    }
}

fn path_key_with_cwd(path: &Path, current_dir: &Path) -> String {
    let absolute = resolve_with_cwd(path, current_dir);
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
    if cfg!(windows) || crate::native_move::path_is_case_insensitive(&normalized) {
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
    let before = items.len();
    if !exclude.files
        && !exclude.dirs
        && !exclude.symlinks
        && !exclude.readonly
        && !exclude.hidden
        && !exclude.system
    {
        crate::debug_event!(
            "core.collection",
            "filter flags=none before={} after={} absolute={}",
            before,
            before,
            absolute
        );
        return items;
    }
    let output: Vec<_> = items
        .into_iter()
        .filter(|item| {
            let path = item.full();
            let link_meta = fs::symlink_metadata(entry_path(path)).ok();
            let is_link_entry = link_meta
                .as_ref()
                .is_some_and(crate::native_move::is_redirect);
            if exclude.symlinks && is_link_entry {
                return false;
            }
            let target_meta = if is_link_entry && (exclude.files || exclude.dirs) {
                fs::metadata(path).ok()
            } else {
                None
            };
            let entry_meta = if is_link_entry {
                target_meta.as_ref()
            } else {
                link_meta.as_ref()
            };
            !(exclude.files && entry_meta.is_some_and(fs::Metadata::is_file)
                || exclude.dirs && entry_meta.is_some_and(fs::Metadata::is_dir)
                || exclude.readonly && is_readonly(path, link_meta.as_ref())
                || exclude.hidden && is_hidden(path, link_meta.as_ref(), absolute)
                || exclude.system && is_system(link_meta.as_ref()))
        })
        .collect();
    crate::debug_event!(
        "core.collection",
        "filter flags={} before={} after={} absolute={}",
        active_exclude_flags(exclude),
        before,
        output.len(),
        absolute
    );
    output
}

fn active_exclude_flags(exclude: &ExcludeOptions) -> String {
    let mut flags = Vec::new();
    if exclude.files {
        flags.push("files");
    }
    if exclude.dirs {
        flags.push("dirs");
    }
    if exclude.symlinks {
        flags.push("symlinks");
    }
    if exclude.readonly {
        flags.push("readonly");
    }
    if exclude.hidden {
        flags.push("hidden");
    }
    if exclude.system {
        flags.push("system");
    }
    if flags.is_empty() {
        "none".to_owned()
    } else {
        flags.join(",")
    }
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
    let started = crate::debug_log::is_enabled().then(Instant::now);
    if items.len() <= 1 {
        crate::debug_event!(
            "core.collection",
            "sort_items sort_by={:?} reverse={} count={} elapsed_ms={}",
            sort_by,
            reverse,
            items.len(),
            started.map_or(0, |t| t.elapsed().as_millis())
        );
        return items;
    }
    if sort_by == "default" || !SORT_BY_CHOICES.contains(&sort_by) {
        if reverse {
            items.reverse();
        }
        crate::debug_event!(
            "core.collection",
            "sort_items sort_by={:?} reverse={} count={} elapsed_ms={}",
            sort_by,
            reverse,
            items.len(),
            started.map_or(0, |t| t.elapsed().as_millis())
        );
        return items;
    }
    match sort_by {
        "name" => items.sort_by_cached_key(|item| item.name().to_lowercase()),
        "path" => {
            let current_dir = std::env::current_dir().unwrap_or_default();
            items.sort_by_cached_key(|item| path_key_with_cwd(item.full(), &current_dir));
        }
        "mtime" => items.sort_by_cached_key(|item| metadata_time(item.full(), true)),
        "ctime" => items.sort_by_cached_key(|item| metadata_time(item.full(), false)),
        "size" => items.sort_by_cached_key(|item| metadata_size(item.full())),
        _ => {}
    }
    if reverse {
        items.reverse();
    }
    crate::debug_event!(
        "core.collection",
        "sort_items sort_by={:?} reverse={} count={} elapsed_ms={}",
        sort_by,
        reverse,
        items.len(),
        started.map_or(0, |t| t.elapsed().as_millis())
    );
    items
}

fn system_time_key(time: std::time::SystemTime) -> (i64, u32) {
    use std::time::UNIX_EPOCH;
    match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => (
            i64::try_from(duration.as_secs()).unwrap_or(i64::MAX),
            duration.subsec_nanos(),
        ),
        Err(error) => {
            let duration = error.duration();
            let secs = i64::try_from(duration.as_secs()).unwrap_or(i64::MAX);
            let nanos = duration.subsec_nanos();
            if nanos == 0 {
                (-secs, 0)
            } else {
                (
                    secs.saturating_neg().saturating_sub(1),
                    1_000_000_000 - nanos,
                )
            }
        }
    }
}

fn metadata_time(path: &Path, modified: bool) -> (i64, u32) {
    let Ok(metadata) = fs::metadata(path) else {
        return (0, 0);
    };
    let time = if modified {
        metadata.modified()
    } else {
        metadata.created().or_else(|_| metadata.modified())
    };
    time.map(system_time_key).unwrap_or((0, 0))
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
fn is_readonly(_path: &Path, link_meta: Option<&fs::Metadata>) -> bool {
    link_meta.is_some_and(|metadata| metadata.permissions().readonly())
}

#[cfg(unix)]
fn is_readonly(path: &Path, _link_meta: Option<&fs::Metadata>) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;

    CString::new(path.as_os_str().as_bytes()).is_ok_and(|path| {
        // SAFETY: CString guarantees a valid NUL-terminated pointer for the duration of the call.
        unsafe { libc::access(path.as_ptr(), libc::W_OK) != 0 }
    })
}

#[cfg(not(any(unix, windows)))]
fn is_readonly(_path: &Path, link_meta: Option<&fs::Metadata>) -> bool {
    link_meta.is_some_and(|metadata| metadata.permissions().readonly())
}

fn is_hidden(path: &Path, link_meta: Option<&fs::Metadata>, absolute: bool) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        let _ = (path, absolute);
        link_meta.is_some_and(|metadata| metadata.file_attributes() & 0x2 != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = link_meta;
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

fn is_system(link_meta: Option<&fs::Metadata>) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        link_meta.is_some_and(|metadata| metadata.file_attributes() & 0x4 != 0)
    }
    #[cfg(not(windows))]
    {
        let _ = link_meta;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(root: &Path, args: &[&str]) {
        let output = std::process::Command::new("git")
            .arg("-C")
            .arg(root)
            .args(args)
            .output()
            .expect("git must be installed for ignore-filter tests");
        assert!(
            output.status.success(),
            "git {args:?} failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    fn git_repo() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        git(root.path(), &["init", "-q"]);
        root
    }

    #[cfg(windows)]
    #[test]
    fn gitignore_filter_handles_a_different_spelling_of_the_worktree() {
        let repo = git_repo();
        fs::write(repo.path().join(".gitignore"), "sub/*.log\nignored/\n").unwrap();
        fs::create_dir(repo.path().join("sub")).unwrap();
        fs::create_dir(repo.path().join("ignored")).unwrap();
        // The verbatim prefix differs from Git's spelling even on volumes without 8.3 names.
        let alias = fs::canonicalize(repo.path()).unwrap();
        let kept = PathItem::new(alias.join("sub/keep.txt"));
        let items = vec![
            PathItem::new(alias.join("sub/drop.log")),
            kept.clone(),
            PathItem::new(alias.join("ignored")),
        ];
        assert_eq!(filter_gitignored(items), [kept]);
    }

    #[test]
    fn gitignore_filter_caches_discovery_by_exact_probe_including_failures() {
        let repo = git_repo();
        let nested = repo.path().join("nested");
        fs::create_dir(&nested).unwrap();
        git(&nested, &["init", "-q"]);
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let mut items: Vec<_> = (0..10_000)
            .map(|index| PathItem::new(repo.path().join(format!("{index}.log"))))
            .collect();
        let retained = vec![
            PathItem::new(nested.join("keep.log")),
            PathItem::new(outside.path().join("one.log")),
            PathItem::new(outside.path().join("two.log")),
        ];
        items.extend(retained.clone());
        let mut probes = HashMap::new();
        let filtered = filter_gitignored_with_discovery(items, |probe| {
            *probes.entry(probe.to_owned()).or_insert(0) += 1;
            git_working_tree(probe)
        });
        assert_eq!(filtered, retained);
        assert_eq!(probes.len(), 3);
        assert!(probes.values().all(|count| *count == 1), "{probes:?}");
    }

    #[test]
    fn gitignore_filter_large_batch_finishes_without_pipe_deadlock() {
        const CHILD_ROOT: &str = "ONOMEDIT_R1_LARGE_BATCH_ROOT";
        if let Some(root) = std::env::var_os(CHILD_ROOT) {
            // Exercise one real Git batch directly: repository discovery is unrelated
            // to pipe backpressure, and would add thousands of subprocesses here.
            let candidates: Vec<_> = (0..20_000)
                .map(|index| {
                    (
                        index,
                        PathBuf::from(format!("{index}-{}.log", "x".repeat(180))),
                    )
                })
                .collect();
            assert_eq!(
                check_gitignored(Path::new(&root), &candidates),
                Some((0..20_000).collect())
            );
            return;
        }

        let repo = git_repo();
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "collection::tests::gitignore_filter_large_batch_finishes_without_pipe_deadlock",
                "--nocapture",
            ])
            .env(CHILD_ROOT, repo.path())
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        loop {
            if let Some(status) = child.try_wait().unwrap() {
                assert!(
                    status.success(),
                    "large Git batch subprocess failed: {status}"
                );
                break;
            }
            if std::time::Instant::now() >= deadline {
                // Closing the test child's pipes also releases a blocked Git process.
                child.kill().unwrap();
                child.wait().unwrap();
                panic!("large Git batch timed out after 15s (possible pipe deadlock)");
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(unix)]
    #[test]
    fn gitignore_filter_preserves_trailing_whitespace_in_repository_root() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("repository \t");
        fs::create_dir(&root).unwrap();
        git(&root, &["init", "-q"]);
        fs::write(root.join(".gitignore"), "*.log\n").unwrap();
        fs::write(root.join("ignored.log"), "content").unwrap();
        assert!(filter_gitignored(vec![PathItem::new(root.join("ignored.log"))]).is_empty());
    }

    #[cfg(unix)]
    #[test]
    fn gitignore_filter_non_utf8_candidate_preserves_entire_batch() {
        use std::os::unix::ffi::OsStringExt;

        let repo = git_repo();
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let native = PathBuf::from(std::ffi::OsString::from_vec(b"non-utf8-\xff.log".to_vec()));
        let candidates = vec![(0, PathBuf::from("ignored.log")), (1, native)];
        assert_eq!(check_gitignored(repo.path(), &candidates), None);
    }

    #[test]
    fn gitignore_filter_failed_git_batch_discards_partial_output() {
        let repo = git_repo();
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let candidates = vec![
            (0, PathBuf::from("ignored.log")),
            (1, PathBuf::from("../outside.log")),
        ];
        assert_eq!(check_gitignored(repo.path(), &candidates), None);
    }

    #[test]
    fn gitignore_filter_honors_nested_negation_and_keeps_order_and_spelling() {
        let repo = git_repo();
        fs::create_dir_all(repo.path().join("nested")).unwrap();
        let ignored = repo.path().join("ignored.log");
        let ordinary = repo.path().join("ordinary.txt");
        let nested_ignored = repo.path().join("nested/drop.log");
        let nested_kept = repo.path().join("nested/keep.log");
        let tracked = repo.path().join("tracked.log");
        for path in [&ignored, &ordinary, &nested_ignored, &nested_kept, &tracked] {
            fs::write(path, "content").unwrap();
        }
        git(repo.path(), &["add", "tracked.log"]);
        fs::write(repo.path().join(".gitignore"), "*.log\n!nested/keep.log\n").unwrap();

        let input = vec![
            PathItem::new(&ordinary),
            PathItem::new(&ignored),
            PathItem::new(&nested_kept),
            PathItem::new(&nested_ignored),
            PathItem::new(&tracked),
        ];
        let filtered = filter_gitignored(input);

        assert_eq!(
            filtered.iter().map(PathItem::full).collect::<Vec<_>>(),
            [&ordinary, &nested_kept, &tracked]
        );
    }

    #[test]
    fn gitignore_filter_treats_colon_prefixed_candidate_as_literal_path() {
        let repo = git_repo();
        fs::write(repo.path().join(".gitignore"), ":(top)ignored.log\n").unwrap();

        assert_eq!(
            check_gitignored(repo.path(), &[(0, PathBuf::from(":(top)ignored.log"))]),
            Some(vec![0])
        );
    }

    #[test]
    fn gitignore_filter_detects_long_and_short_pathspec_magic_forms() {
        assert!(has_pathspec_magic_path(":(top)name"));
        assert!(has_pathspec_magic_path(":!name"));
        assert!(has_pathspec_magic_path(":/name"));
        assert!(!has_pathspec_magic_path("ordinary:name"));
    }

    #[cfg(unix)]
    #[test]
    fn gitignore_filter_uses_nul_delimited_paths_for_newlines() {
        let repo = git_repo();
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let newline = repo.path().join("line\nbreak.log");
        let ordinary = repo.path().join("keep.txt");
        fs::write(&newline, "ignored").unwrap();
        fs::write(&ordinary, "kept").unwrap();

        let filtered = filter_gitignored(vec![PathItem::new(&newline), PathItem::new(&ordinary)]);

        assert_eq!(
            filtered.iter().map(PathItem::full).collect::<Vec<_>>(),
            [&ordinary]
        );
    }

    #[test]
    fn gitignore_filter_leaves_paths_outside_repositories_unchanged() {
        let outside = tempfile::tempdir().unwrap();
        let candidate = outside.path().join("candidate.log");
        fs::write(&candidate, "content").unwrap();
        let items = vec![PathItem::new(&candidate)];

        assert_eq!(filter_gitignored(items.clone()), items);
    }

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

        let paths = collect(
            &[root.join("**").to_string_lossy().into_owned()],
            false,
            true,
            PathSource::Patterns,
        );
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

    #[test]
    fn collect_paths_prefers_literal_paths_containing_glob_metacharacters() {
        let dir = tempfile::tempdir().unwrap();
        let bracketed = dir.path().join("[2026] photo.jpg");
        let photo_bracket = dir.path().join("photo[1].jpg");
        let photo_plain = dir.path().join("photo1.jpg");
        let photo_two = dir.path().join("photo2.jpg");
        let bracket_dir = dir.path().join("[album]");
        fs::write(&bracketed, "a").unwrap();
        fs::write(&photo_bracket, "b").unwrap();
        fs::write(&photo_plain, "c").unwrap();
        fs::write(&photo_two, "d").unwrap();
        fs::create_dir(&bracket_dir).unwrap();

        for recursive in [false, true] {
            assert_eq!(
                collect_paths(&[bracketed.to_string_lossy().into_owned()], recursive),
                vec![bracketed.clone()],
                "recursive={recursive}"
            );
            assert_eq!(
                collect_paths(&[photo_bracket.to_string_lossy().into_owned()], recursive),
                vec![photo_bracket.clone()],
                "recursive={recursive}"
            );
            assert_eq!(
                collect_paths(&[bracket_dir.to_string_lossy().into_owned()], recursive),
                vec![bracket_dir.clone()],
                "recursive={recursive}"
            );
        }

        let mut globbed = collect_paths(
            &[dir
                .path()
                .join("photo[1-2].jpg")
                .to_string_lossy()
                .into_owned()],
            false,
        );
        globbed.sort();
        assert_eq!(globbed, vec![photo_plain, photo_two]);
    }

    #[test]
    fn gitignore_ancestor_discovery_caches_repo_root_and_respects_nested_repos() {
        let repo = git_repo();
        let sub_a = repo.path().join("a/b");
        let sub_c = repo.path().join("a/c");
        let nested = repo.path().join("a/nested");
        let nested_sub = nested.join("deep");
        fs::create_dir_all(&sub_a).unwrap();
        fs::create_dir_all(&sub_c).unwrap();
        fs::create_dir_all(&nested_sub).unwrap();
        git(&nested, &["init", "-q"]);
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let outside = tempfile::tempdir().unwrap();
        let outside_sub = outside.path().join("x/y");
        fs::create_dir_all(&outside_sub).unwrap();

        let kept_nested = PathItem::new(nested_sub.join("keep.log"));
        let kept_outside = PathItem::new(outside_sub.join("out.log"));
        let kept_inside_git = PathItem::new(repo.path().join(".git/hooks/sample.log"));
        let items = vec![
            PathItem::new(sub_a.join("drop1.log")),
            PathItem::new(sub_c.join("drop2.log")),
            kept_nested.clone(),
            kept_outside.clone(),
            kept_inside_git.clone(),
        ];

        let mut discovered = HashMap::new();
        let filtered = filter_gitignored_with_ancestor_discovery(items, |root| {
            *discovered.entry(root.to_owned()).or_insert(0) += 1;
            git_working_tree(root)
        });

        assert_eq!(filtered, vec![kept_nested, kept_outside, kept_inside_git]);
        assert_eq!(discovered.len(), 2, "{discovered:?}");
        assert_eq!(discovered.get(repo.path()), Some(&1), "{discovered:?}");
        assert_eq!(discovered.get(&nested), Some(&1), "{discovered:?}");
    }

    #[test]
    fn git_root_cache_honors_force_discover_when_git_dir_is_set() {
        let outside = tempfile::tempdir().unwrap();
        let sub = outside.path().join("sub");
        fs::create_dir(&sub).unwrap();
        let mut calls = 0usize;
        let mut cache = GitRootCache::with_force_discover(
            |probe| {
                calls += 1;
                Some(probe.to_owned())
            },
            true,
        );
        assert_eq!(cache.find(&sub), Some(sub.clone()));
        assert_eq!(cache.find(&sub), Some(sub));
        assert_eq!(calls, 1);
    }

    fn create_dir_link(link: &Path, target: &Path) -> bool {
        #[cfg(windows)]
        {
            std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(link)
                .arg(target)
                .output()
                .is_ok_and(|output| output.status.success())
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(not(any(windows, unix)))]
        {
            let _ = (link, target);
            false
        }
    }

    #[test]
    fn gitignore_filters_files_through_external_and_cross_repo_dir_links() {
        let workspace = tempfile::tempdir().unwrap();
        let repo = workspace.path().join("repo");
        let sub = repo.join("sub");
        fs::create_dir_all(&sub).unwrap();
        git(&repo, &["init", "-q"]);
        fs::write(repo.join(".gitignore"), "*.log\nlink_out\n").unwrap();
        fs::write(sub.join("ignored.log"), "drop").unwrap();
        fs::write(sub.join("keep.txt"), "keep").unwrap();

        let outside = workspace.path().join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("outside.log"), "keep outside").unwrap();

        let link_sub = outside.join("link_sub");
        if !create_dir_link(&link_sub, &sub) {
            return;
        }
        let link_out = repo.join("link_out");
        assert!(create_dir_link(&link_out, &outside));

        // Cross-repo link inside an outer repo pointing to an inner repo subdirectory.
        let outer = workspace.path().join("outer");
        fs::create_dir_all(&outer).unwrap();
        git(&outer, &["init", "-q"]);
        fs::write(outer.join(".gitignore"), "*.outer\n").unwrap();
        fs::write(sub.join("keep.outer"), "keep in inner").unwrap();
        let cross_link = outer.join("cross_sub");
        assert!(create_dir_link(&cross_link, &sub));

        let kept_via_link = PathItem::new(link_sub.join("keep.txt"));
        let kept_link_entry = PathItem::new(&link_sub);
        let kept_outside = PathItem::new(outside.join("outside.log"));
        let kept_via_out_link = PathItem::new(link_out.join("outside.log"));
        let kept_cross_outer = PathItem::new(cross_link.join("keep.outer"));
        let items = vec![
            PathItem::new(link_sub.join("ignored.log")),
            kept_via_link.clone(),
            kept_link_entry.clone(),
            kept_outside.clone(),
            PathItem::new(&link_out),
            kept_via_out_link.clone(),
            PathItem::new(cross_link.join("ignored.log")),
            kept_cross_outer.clone(),
        ];

        assert_eq!(
            filter_gitignored(items),
            vec![
                kept_via_link,
                kept_link_entry,
                kept_outside,
                kept_via_out_link,
                kept_cross_outer,
            ]
        );
    }

    #[test]
    fn stream_paths_preserve_leading_and_trailing_spaces_while_skipping_blank_lines() {
        let stream = &b"  leading.txt\ntrailing.txt  \r\n   \t \r\n\n both \r\n"[..];
        assert_eq!(
            read_stream_paths(stream).unwrap(),
            vec!["  leading.txt", "trailing.txt  ", " both "]
        );
    }

    #[test]
    fn sort_items_name_is_case_insensitive_and_timestamps_preserve_nanoseconds() {
        let items = vec![
            PathItem::with_directory_hint("b.txt", false),
            PathItem::with_directory_hint("A.txt", false),
            PathItem::with_directory_hint("c.txt", false),
        ];
        let sorted = sort_items(items, "name", false);
        let names: Vec<_> = sorted.iter().map(PathItem::name).collect();
        assert_eq!(names, vec!["A.txt", "b.txt", "c.txt"]);

        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        assert!(
            system_time_key(base + std::time::Duration::from_nanos(100))
                < system_time_key(base + std::time::Duration::from_nanos(200))
        );
        let pre_older = std::time::UNIX_EPOCH - std::time::Duration::from_millis(1200);
        let pre_exact = std::time::UNIX_EPOCH - std::time::Duration::from_secs(1);
        let pre_newer = std::time::UNIX_EPOCH - std::time::Duration::from_millis(200);
        let epoch = std::time::UNIX_EPOCH;
        let post = std::time::UNIX_EPOCH + std::time::Duration::from_millis(100);
        assert!(system_time_key(pre_older) < system_time_key(pre_exact));
        assert!(system_time_key(pre_exact) < system_time_key(pre_newer));
        assert!(system_time_key(pre_newer) < system_time_key(epoch));
        assert!(system_time_key(epoch) < system_time_key(post));
    }

    #[test]
    fn sort_items_mtime_distinguishes_sub_microsecond_timestamps() {
        let dir = tempfile::tempdir().unwrap();
        let older = dir.path().join("older.txt");
        let newer = dir.path().join("newer.txt");
        fs::write(&older, "a").unwrap();
        fs::write(&newer, "b").unwrap();
        let base = std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_700_000_000);
        let t1 = base + std::time::Duration::from_nanos(100);
        let t2 = base + std::time::Duration::from_nanos(200);
        fs::File::options()
            .write(true)
            .open(&older)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(t1))
            .unwrap();
        fs::File::options()
            .write(true)
            .open(&newer)
            .unwrap()
            .set_times(fs::FileTimes::new().set_modified(t2))
            .unwrap();
        if fs::metadata(&older).unwrap().modified().unwrap()
            != fs::metadata(&newer).unwrap().modified().unwrap()
        {
            let sorted = sort_items(
                vec![PathItem::new(&newer), PathItem::new(&older)],
                "mtime",
                false,
            );
            assert_eq!(sorted[0].full(), older);
            assert_eq!(sorted[1].full(), newer);
        }
    }

    #[test]
    fn overlapping_directory_filter_early_returns_when_no_directories_present() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.txt");
        let b = dir.path().join("b.txt");
        fs::write(&a, "a").unwrap();
        fs::write(&b, "b").unwrap();
        let items = vec![PathItem::new(&a), PathItem::new(&b)];
        assert_eq!(filter_overlapping_directories(items.clone()), items);
    }

    #[cfg(any(windows, unix))]
    #[test]
    fn top_level_directory_link_is_never_expanded_after_glob_or_literal_collection() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("selected");
        let outside = dir.path().join("outside");
        fs::create_dir(&root).unwrap();
        fs::create_dir(&outside).unwrap();
        let child = outside.join("external.txt");
        fs::write(&child, "external").unwrap();
        let link = root.join("linked");
        assert!(create_dir_link(&link, &outside));
        for input in [root.join("*"), link.clone()] {
            let paths = collect_paths(&[input.to_string_lossy().into_owned()], false);
            let items = expand_subdirs(paths.into_iter().map(PathItem::new).collect(), 1);
            assert_eq!(items, [PathItem::new(&link)]);
            assert!(apply_excludes(items, &ExcludeOptions::default()).is_empty());
        }
        assert_eq!(fs::read(child).unwrap(), b"external");
    }

    #[cfg(windows)]
    #[test]
    fn windows_junction_is_not_expanded_and_respects_symlink_exclusion() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let target = dir.path().join("target");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&target).unwrap();
        fs::write(target.join("inside.txt"), "inside").unwrap();
        let junction = root.join("linked-junction");
        let status = std::process::Command::new("cmd")
            .args(["/C", "mklink", "/J"])
            .arg(&junction)
            .arg(&target)
            .output();
        if !status.is_ok_and(|output| output.status.success()) {
            return;
        }

        let expanded = expand_subdirs(vec![PathItem::new(&root)], 2);
        assert_eq!(
            expanded.iter().map(PathItem::full).collect::<Vec<_>>(),
            vec![junction.as_path()]
        );

        let excluded = apply_excludes(
            expanded.clone(),
            &ExcludeOptions {
                symlinks: true,
                hidden: false,
                system: false,
                ..ExcludeOptions::default()
            },
        );
        assert!(excluded.is_empty());

        let kept = apply_excludes(
            expanded,
            &ExcludeOptions {
                symlinks: false,
                hidden: false,
                system: false,
                ..ExcludeOptions::default()
            },
        );
        assert_eq!(kept.len(), 1);
    }

    #[cfg(windows)]
    #[test]
    fn windows_hidden_exclude_inspects_symlink_entry_not_target() {
        use std::os::windows::ffi::OsStrExt;
        unsafe extern "system" {
            fn SetFileAttributesW(file_name: *const u16, file_attributes: u32) -> i32;
        }
        let dir = tempfile::tempdir().unwrap();
        let hidden_target = dir.path().join("target.txt");
        fs::write(&hidden_target, "secret").unwrap();
        let wide: Vec<u16> = hidden_target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: wide is NUL-terminated and valid for the duration of the call.
        assert_ne!(unsafe { SetFileAttributesW(wide.as_ptr(), 0x2) }, 0);

        let visible_link = dir.path().join("visible-link.txt");
        if std::os::windows::fs::symlink_file(&hidden_target, &visible_link).is_err() {
            return;
        }

        let exclude = ExcludeOptions {
            symlinks: false,
            hidden: true,
            system: false,
            ..ExcludeOptions::default()
        };
        let kept = apply_excludes(vec![PathItem::new(&visible_link)], &exclude);
        assert_eq!(kept.len(), 1);
        assert_eq!(kept[0].full(), visible_link);
    }

    #[test]
    fn recursive_glob_skips_dir_links_and_breaks_cycles() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        let real_sub = root.join("sub");
        let external = dir.path().join("external");
        fs::create_dir_all(&real_sub).unwrap();
        fs::create_dir_all(&external).unwrap();
        let kept_file = real_sub.join("kept.txt");
        let external_file = external.join("secret.txt");
        fs::write(&kept_file, "kept").unwrap();
        fs::write(&external_file, "secret").unwrap();

        let ext_link = root.join("ext-link");
        let loop_link = real_sub.join("loop-back");
        if !create_dir_link(&ext_link, &external) || !create_dir_link(&loop_link, &root) {
            return;
        }

        for (pattern, recursive) in [
            ("*.txt", true),
            ("**/*.txt", false),
            ("**", false),
            ("*/*.txt", false),
        ] {
            let paths = collect_paths(
                &[root.join(pattern).to_string_lossy().into_owned()],
                recursive,
            );
            assert!(
                paths.contains(&kept_file),
                "{pattern} (recursive={recursive}) should match {kept_file:?}, got {paths:?}"
            );
            assert!(
                !paths.iter().any(|path| path.starts_with(&ext_link)),
                "{pattern} (recursive={recursive}) must not descend into dir link: {paths:?}"
            );
            assert!(
                !paths.iter().any(|path| path.starts_with(&loop_link)),
                "{pattern} (recursive={recursive}) must not descend into cyclic link: {paths:?}"
            );
        }
    }

    #[test]
    fn gitignore_filter_handles_intra_repo_dir_link_without_poisoning_batch() {
        let repo = git_repo();
        let sub = repo.path().join("sub");
        fs::create_dir(&sub).unwrap();
        fs::write(repo.path().join(".gitignore"), "*.log\n").unwrap();
        let ignored_root = repo.path().join("root.log");
        let ignored_sub = sub.join("nested.log");
        let kept_sub = sub.join("keep.txt");
        fs::write(&ignored_root, "drop").unwrap();
        fs::write(&ignored_sub, "drop").unwrap();
        fs::write(&kept_sub, "keep").unwrap();

        let link_sub = repo.path().join("link_sub");
        if !create_dir_link(&link_sub, &sub) {
            return;
        }

        let kept_via_link = PathItem::new(link_sub.join("keep.txt"));
        let items = vec![
            PathItem::new(&ignored_root),
            PathItem::new(link_sub.join("nested.log")),
            kept_via_link.clone(),
        ];

        assert_eq!(filter_gitignored(items), vec![kept_via_link]);
    }

    #[cfg(windows)]
    #[test]
    fn path_key_with_cwd_resolves_windows_drive_relative_paths() {
        let cwd = Path::new(r"C:\work");
        assert_eq!(
            path_key_with_cwd(Path::new("C:target.txt"), cwd),
            path_key_with_cwd(Path::new(r"C:\work\target.txt"), cwd)
        );
        assert_eq!(
            path_key_with_cwd(Path::new(r"c:sub\..\target.txt"), cwd),
            path_key_with_cwd(Path::new(r"C:\work\target.txt"), cwd)
        );
    }

    #[test]
    fn recursive_glob_rewrite_preserves_windows_drive_relative_prefix() {
        assert_eq!(
            rewrite_recursive_glob_with_platform("C:*.txt", true),
            "C:**/*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform("c:*.txt", true),
            "c:**/*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform("C:d*r/", true),
            "C:**/d*r/"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform(r"C:\*.txt", true),
            r"C:\**/*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform(r"C:\dir\*.txt", true),
            r"C:\dir\**/*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform(r"C:sub\*.txt", true),
            r"C:sub\**/*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform("*.txt", true),
            "**/*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform("a:*.txt", false),
            "**/a:*.txt"
        );
        assert_eq!(
            rewrite_recursive_glob_with_platform("sub/*.txt", false),
            "sub/**/*.txt"
        );
    }

    #[cfg(any(unix, windows))]
    fn fake_exit_status(code: i32) -> std::process::ExitStatus {
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            std::process::ExitStatus::from_raw(code << 8)
        }
        #[cfg(windows)]
        {
            use std::os::windows::process::ExitStatusExt;
            std::process::ExitStatus::from_raw(u32::try_from(code).unwrap())
        }
    }

    #[cfg(any(unix, windows))]
    #[test]
    fn check_gitignored_falls_back_after_broken_pipe_and_rejects_truncated_stdin() {
        let root = Path::new(".");
        let candidates = vec![
            (0, PathBuf::from(":(top)ignored.log")),
            (1, PathBuf::from("keep.txt")),
        ];

        // Older Git rejects --literal-pathspecs immediately, causing BrokenPipe on stdin.
        let mut calls = 0usize;
        let result = check_gitignored_with_runner(root, &candidates, |input, literal| {
            calls += 1;
            if calls == 1 {
                assert!(literal);
                assert_eq!(input, b":(top)ignored.log\0keep.txt\0");
                Some((
                    std::process::Output {
                        status: fake_exit_status(128),
                        stdout: Vec::new(),
                        stderr: b"fatal: pathspec magic not supported by this command: 'literal'\n"
                            .to_vec(),
                    },
                    Err(io::Error::from(io::ErrorKind::BrokenPipe)),
                ))
            } else {
                assert!(!literal);
                assert_eq!(input, b"./:(top)ignored.log\0./keep.txt\0");
                Some((
                    std::process::Output {
                        status: fake_exit_status(0),
                        stdout: b"./:(top)ignored.log\0".to_vec(),
                        stderr: Vec::new(),
                    },
                    Ok(()),
                ))
            }
        });
        assert_eq!(calls, 2);
        assert_eq!(result, Some(vec![0]));

        // Truncated stdin must never return a partial ignore list, even with exit code 0 or 1.
        for code in [0, 1] {
            let truncated = check_gitignored_with_runner(
                root,
                &[(0, PathBuf::from("a.log"))],
                |_input, _literal| {
                    Some((
                        std::process::Output {
                            status: fake_exit_status(code),
                            stdout: b"a.log\0".to_vec(),
                            stderr: Vec::new(),
                        },
                        Err(io::Error::from(io::ErrorKind::BrokenPipe)),
                    ))
                },
            );
            assert_eq!(truncated, None, "exit code {code}");
        }

        // BrokenPipe during fallback retry must also return None.
        let mut retry_calls = 0usize;
        let retry_truncated = check_gitignored_with_runner(root, &candidates, |_input, literal| {
            retry_calls += 1;
            if literal {
                Some((
                    std::process::Output {
                        status: fake_exit_status(128),
                        stdout: Vec::new(),
                        stderr: b"fatal: pathspec magic not supported by this command: 'literal'\n"
                            .to_vec(),
                    },
                    Err(io::Error::from(io::ErrorKind::BrokenPipe)),
                ))
            } else {
                Some((
                    std::process::Output {
                        status: fake_exit_status(0),
                        stdout: b"./:(top)ignored.log\0".to_vec(),
                        stderr: Vec::new(),
                    },
                    Err(io::Error::from(io::ErrorKind::BrokenPipe)),
                ))
            }
        });
        assert_eq!(retry_calls, 2);
        assert_eq!(retry_truncated, None);
    }
}
