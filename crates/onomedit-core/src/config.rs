use std::env;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
#[cfg(windows)]
use std::process::Command;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;

use crate::path::PathType;
use crate::rules::Rule;

pub const CONFIG_VERSION: u32 = 1;
pub const DEFAULT_LANGUAGE: &str = "zh-CN";
pub const SUPPORTED_LANGUAGES: [&str; 2] = ["zh-CN", "en-US"];
pub const EXCLUDE_CHOICES: [&str; 12] = [
    "f", "file", "d", "dir", "l", "link", "r", "readonly", "h", "hidden", "s", "system",
];

pub fn keys() -> Vec<String> {
    let value =
        serde_json::to_value(Config::default()).expect("default configuration is serializable");
    let mut keys = Vec::new();
    for (key, value) in value.as_object().expect("configuration object") {
        if let Some(fields) = value.as_object() {
            keys.extend(fields.keys().map(|field| format!("{key}.{field}")));
        } else {
            keys.push(key.clone());
        }
    }
    keys
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExcludeOptions {
    pub files: bool,
    pub dirs: bool,
    pub symlinks: bool,
    pub readonly: bool,
    pub hidden: bool,
    pub system: bool,
}

impl Default for ExcludeOptions {
    fn default() -> Self {
        Self {
            files: false,
            dirs: false,
            symlinks: true,
            readonly: false,
            hidden: true,
            system: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct PreviewOptions {
    pub diff: bool,
    pub distance: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SafetyOptions {
    pub sanitize: bool,
}

impl Default for SafetyOptions {
    fn default() -> Self {
        Self { sanitize: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub version: u32,
    pub language: String,
    pub editor: String,
    pub editor_alt: String,
    pub editor_timeout: f64,
    pub multi_tab: bool,
    pub open_editor: bool,
    pub apply_rules: bool,
    pub respect_gitignore: bool,
    pub path_type: PathType,
    pub sort_by: String,
    pub sort_reverse: bool,
    pub enable_envvars: bool,
    pub enable_auto_rules: bool,
    pub expand_subdirs: bool,
    pub subdirs_depth: i32,
    pub exclude: ExcludeOptions,
    pub preview: PreviewOptions,
    pub safety: SafetyOptions,
    pub exit_after: bool,
    pub skip_confirmation: bool,
    pub shell_props: Vec<Value>,
    pub auto_rules: Vec<Rule>,
    pub temp_dir: String,
    /// Values retained for compatibility when loading older documents.
    #[serde(skip)]
    pub legacy_values: serde_json::Map<String, Value>,
    #[serde(skip)]
    pub loaded_bytes: Option<Vec<u8>>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            version: CONFIG_VERSION,
            language: DEFAULT_LANGUAGE.into(),
            editor: String::new(),
            editor_alt: String::new(),
            editor_timeout: 120.0,
            multi_tab: false,
            open_editor: true,
            apply_rules: true,
            respect_gitignore: true,
            path_type: PathType::Stem,
            sort_by: "default".into(),
            sort_reverse: false,
            enable_envvars: true,
            enable_auto_rules: true,
            expand_subdirs: true,
            subdirs_depth: 0,
            exclude: ExcludeOptions::default(),
            preview: PreviewOptions::default(),
            safety: SafetyOptions::default(),
            exit_after: true,
            skip_confirmation: true,
            shell_props: Vec::new(),
            auto_rules: Vec::new(),
            temp_dir: String::new(),
            legacy_values: serde_json::Map::new(),
            loaded_bytes: None,
        }
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("配置 I/O 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("配置 JSON 错误: {0}")]
    Json(#[from] serde_json::Error),
    #[error("未知配置键 '{0}'")]
    UnknownKey(String),
    #[error("{0}")]
    InvalidValue(String),
}

pub fn config_dir() -> PathBuf {
    if cfg!(windows) {
        let appdata = env::var_os("APPDATA");
        let home = env::var_os("USERPROFILE");
        config_dir_from(appdata.as_deref(), None, home.as_deref())
    } else if cfg!(target_os = "macos") {
        let home = env::var_os("HOME");
        config_dir_from(None, None, home.as_deref())
    } else {
        let xdg = env::var_os("XDG_CONFIG_HOME");
        let home = env::var_os("HOME");
        config_dir_from(None, xdg.as_deref(), home.as_deref())
    }
}

fn config_dir_from(
    appdata: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> PathBuf {
    config_dir_for_platform(
        cfg!(windows),
        cfg!(target_os = "macos"),
        appdata,
        xdg_config_home,
        home,
    )
}

fn config_dir_for_platform(
    is_windows: bool,
    is_macos: bool,
    appdata: Option<&OsStr>,
    xdg_config_home: Option<&OsStr>,
    home: Option<&OsStr>,
) -> PathBuf {
    let home = home_dir_from(home);
    if is_windows {
        let base = non_empty_path(appdata).unwrap_or_else(|| home.join("AppData").join("Roaming"));
        base.join("Onomedit")
    } else if is_macos {
        home.join("Library")
            .join("Application Support")
            .join("Onomedit")
    } else {
        non_empty_path(xdg_config_home)
            .unwrap_or_else(|| home.join(".config"))
            .join("Onomedit")
    }
}

fn non_empty_path(value: Option<&OsStr>) -> Option<PathBuf> {
    value.filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn home_dir_from(home: Option<&OsStr>) -> PathBuf {
    non_empty_path(home).unwrap_or_else(|| PathBuf::from("."))
}

pub fn config_path() -> PathBuf {
    config_dir().join("config.json")
}

pub fn log_dir() -> PathBuf {
    config_dir().join("log")
}

pub fn from_value(value: Value) -> Result<Config, ConfigError> {
    let fields = value
        .as_object()
        .ok_or_else(|| ConfigError::InvalidValue("config root is not an object".into()))?;
    let mut accepted = serde_json::to_value(Config::default())?;
    let mut legacy = serde_json::Map::new();
    for (key, value) in fields {
        if accepted.get(key).is_none() {
            legacy.insert(key.clone(), value.clone());
            continue;
        }
        let mut candidate = accepted.clone();
        candidate[key] = value.clone();
        if key == "auto_rules" && value.is_array() {
            let rules: Vec<Rule> = value
                .as_array()
                .unwrap()
                .iter()
                .filter_map(|raw| serde_json::from_value::<Rule>(raw.clone()).ok())
                .filter(|rule| rule.validate().is_ok())
                .collect();
            let serialized = serde_json::to_value(&rules)?;
            if rules.len() != value.as_array().unwrap().len()
                || value
                    .as_array()
                    .unwrap()
                    .iter()
                    .zip(serialized.as_array().unwrap())
                    .any(|(raw, modeled)| unknown_fields(raw, modeled).is_some())
            {
                legacy.insert(key.clone(), value.clone());
            }
            candidate[key] = serialized;
        }
        if serde_json::from_value::<Config>(candidate.clone()).is_ok() {
            if !legacy.contains_key(key) {
                let modeled =
                    serde_json::to_value(serde_json::from_value::<Config>(candidate.clone())?)?;
                if let Some(extra) = unknown_fields(value, &modeled[key]) {
                    legacy.insert(key.clone(), extra);
                }
            }
            accepted = candidate;
        } else {
            legacy.insert(key.clone(), value.clone());
        }
    }
    let mut config: Config = serde_json::from_value(accepted)?;
    config.legacy_values = legacy;
    config.language = normalize_language(&config.language).into();
    Ok(config)
}

pub fn load() -> Config {
    load_from(&config_path())
}

pub(crate) fn strip_utf8_bom(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes)
}

/// Read language for help and parse errors without creating or repairing files.
pub fn read_language() -> String {
    read_language_from(&config_path())
}

fn read_language_from(path: &Path) -> String {
    fs::read(path)
        .ok()
        .and_then(|bytes| serde_json::from_slice::<Value>(strip_utf8_bom(&bytes)).ok())
        .and_then(|value| {
            value
                .get("language")
                .and_then(Value::as_str)
                .map(str::to_owned)
        })
        .map_or_else(
            || DEFAULT_LANGUAGE.into(),
            |language| normalize_language(&language).into(),
        )
}

pub fn load_from(path: &Path) -> Config {
    try_load_from(path).unwrap_or_default()
}

pub fn try_load() -> Result<Config, ConfigError> {
    try_load_from(&config_path())
}

pub fn try_load_from(path: &Path) -> Result<Config, ConfigError> {
    let _lock = lock_config(path)?;
    load_unlocked(path)
}

fn load_unlocked(path: &Path) -> Result<Config, ConfigError> {
    load_unlocked_with_detector(path, detect_default_editor)
}

fn load_unlocked_with_detector(
    path: &Path,
    detect_editor: impl FnOnce() -> String,
) -> Result<Config, ConfigError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            let mut config = Config::default();
            let detected = detect_editor();
            if !detected.is_empty() {
                config.editor = detected;
            }
            save_unlocked(&config, path)?;
            config.loaded_bytes = Some(fs::read(path)?);
            crate::debug_event!(
                "core.config",
                "load status=created_default path={:?} editor={:?}",
                path.display(),
                config.editor
            );
            return Ok(config);
        }
        Err(error) => {
            crate::debug_warn!(
                "core.config",
                "load status=io_error path={:?} err={}",
                path.display(),
                error
            );
            return Err(error.into());
        }
    };
    let parsed = std::str::from_utf8(strip_utf8_bom(&bytes))
        .ok()
        .and_then(|raw| serde_json::from_str::<Value>(raw).ok())
        .and_then(|value| from_value(value).ok());
    match parsed {
        Some(mut config) => {
            let mut changed = false;
            let mut migrated_from = None;
            let mut editor_detected = false;
            if config.version < CONFIG_VERSION {
                migrated_from = Some(config.version);
                config.version = CONFIG_VERSION;
                changed = true;
            }
            if config.editor.trim().is_empty() {
                let detected = detect_editor();
                if !detected.is_empty() && detected != config.editor {
                    config.editor = detected;
                    editor_detected = true;
                    changed = true;
                }
            }
            if changed {
                save_unlocked(&config, path)?;
                config.loaded_bytes = Some(fs::read(path)?);
            } else {
                config.loaded_bytes = Some(bytes);
            }
            crate::debug_event!(
                "core.config",
                "load status=loaded path={:?} version={} migrated_from={:?} editor_detected={} saved={}",
                path.display(),
                config.version,
                migrated_from,
                editor_detected,
                changed
            );
            Ok(config)
        }
        None => {
            let backup = path.with_extension("json.bak");
            fs::rename(path, &backup)?;
            let mut config = Config::default();
            let detected = detect_editor();
            if !detected.is_empty() {
                config.editor = detected;
            }
            save_unlocked(&config, path)?;
            config.loaded_bytes = Some(fs::read(path)?);
            crate::debug_warn!(
                "core.config",
                "load status=corrupt_backed_up path={:?} backup={:?} editor={:?}",
                path.display(),
                backup.display(),
                config.editor
            );
            Ok(config)
        }
    }
}

pub fn save(config: &Config) -> Result<(), ConfigError> {
    save_to(config, &config_path())
}

pub fn save_to(config: &Config, path: &Path) -> Result<(), ConfigError> {
    let _lock = lock_config(path)?;
    save_unlocked(config, path)
}

fn lock_config(path: &Path) -> Result<crate::native_move::LockedFile, ConfigError> {
    lock_json_file(path).map_err(Into::into)
}

pub(crate) fn lock_json_file(path: &Path) -> std::io::Result<crate::native_move::LockedFile> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let lock_path = path.with_extension("json.lock");
    let started = Instant::now();
    let mut retries = 0usize;
    loop {
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        crate::native_move::log_options(&mut options);
        let attempt = options.open(&lock_path).and_then(|file| {
            crate::native_move::check_log_file(&file)?;
            crate::native_move::lock_log(file)
        });
        match attempt {
            Ok(file) => {
                crate::debug_event!(
                    "core.config",
                    "lock_config status=acquired path={:?} retries={} elapsed_ms={}",
                    lock_path.display(),
                    retries,
                    started.elapsed().as_millis()
                );
                return Ok(file);
            }
            Err(error)
                if started.elapsed() < Duration::from_secs(2)
                    && (error.kind() == std::io::ErrorKind::WouldBlock
                        || (cfg!(windows) && matches!(error.raw_os_error(), Some(32 | 33)))) =>
            {
                retries += 1;
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => {
                crate::debug_warn!(
                    "core.config",
                    "lock_config status=failed path={:?} retries={} elapsed_ms={} err={}",
                    lock_path.display(),
                    retries,
                    started.elapsed().as_millis(),
                    error
                );
                return Err(error);
            }
        }
    }
}

pub(crate) fn write_bytes_atomically(
    path: &Path,
    prefix: &str,
    bytes: &[u8],
) -> std::io::Result<()> {
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    fs::create_dir_all(parent)?;
    let mut temporary = tempfile::Builder::new()
        .prefix(prefix)
        .tempfile_in(parent)?;
    temporary.write_all(bytes)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|error| error.error)?;
    Ok(())
}

fn document_value(config: &Config) -> Result<Value, ConfigError> {
    let mut value = serde_json::to_value(config)?;
    for (key, legacy) in &config.legacy_values {
        overlay(&mut value[key], legacy);
    }
    Ok(value)
}

fn overlay(target: &mut Value, retained: &Value) {
    if let (Some(target), Some(retained)) = (target.as_object_mut(), retained.as_object()) {
        for (key, value) in retained {
            overlay(target.entry(key.clone()).or_insert(Value::Null), value);
        }
    } else {
        *target = retained.clone();
    }
}

fn unknown_fields(raw: &Value, modeled: &Value) -> Option<Value> {
    let (raw, modeled) = (raw.as_object()?, modeled.as_object()?);
    let extra: serde_json::Map<String, Value> = raw
        .iter()
        .filter_map(|(key, value)| {
            if let Some(known) = modeled.get(key) {
                unknown_fields(value, known).map(|extra| (key.clone(), extra))
            } else {
                Some((key.clone(), value.clone()))
            }
        })
        .collect();
    (!extra.is_empty()).then_some(Value::Object(extra))
}

fn save_unlocked(config: &Config, path: &Path) -> Result<(), ConfigError> {
    let mut json = serde_json::to_string_pretty(&document_value(config)?)?;
    json.push('\n');
    write_bytes_atomically(path, ".onomedit-config-", json.as_bytes())?;
    crate::debug_event!(
        "core.config",
        "save_unlocked path={:?} bytes={}",
        path.display(),
        json.len()
    );
    Ok(())
}

/// Hold the lock across reading, validation and atomic replacement.
pub fn update_at(path: &Path, key: &str, raw: &str) -> Result<(Config, String), ConfigError> {
    let _lock = lock_config(path)?;
    let mut config = match fs::read(path) {
        Ok(bytes) => from_value(serde_json::from_slice(strip_utf8_bom(&bytes))?)?,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Config::default(),
        Err(error) => return Err(error.into()),
    };
    let description = set_value(&mut config, key, raw)?;
    if key != "editor" {
        ensure_default_editor(&mut config);
    }
    save_unlocked(&config, path)?;
    config.loaded_bytes = Some(fs::read(path)?);
    crate::debug_event!(
        "core.config",
        "update_at status=ok path={:?} key={:?} result={:?}",
        path.display(),
        key,
        description
    );
    Ok((config, description))
}

/// Commit a settings draft only if the document it was based on is still current.
pub fn commit_candidate_at(mut config: Config, path: &Path) -> Result<Config, ConfigError> {
    let _lock = lock_config(path)?;
    if let Some(expected) = &config.loaded_bytes
        && fs::read(path)? != *expected
    {
        crate::debug_warn!(
            "core.config",
            "commit_candidate_at status=external_change path={:?}",
            path.display()
        );
        return Err(ConfigError::InvalidValue(
            "Configuration changed externally; reopen Settings before saving".into(),
        ));
    }
    validate(&config)?;
    save_unlocked(&config, path)?;
    config.loaded_bytes = Some(fs::read(path)?);
    crate::debug_event!(
        "core.config",
        "commit_candidate_at status=ok path={:?}",
        path.display()
    );
    Ok(config)
}

pub fn editor_timeout(seconds: f64) -> Result<Duration, ConfigError> {
    if !seconds.is_finite() || seconds <= 0.0 {
        return Err(ConfigError::InvalidValue(
            "editor_timeout must be a finite number greater than 0".into(),
        ));
    }
    Duration::try_from_secs_f64(seconds)
        .map_err(|_| ConfigError::InvalidValue("editor_timeout is out of range".into()))
}

pub fn validate(config: &Config) -> Result<(), ConfigError> {
    for key in ["path_type", "sort_by", "subdirs_depth", "editor_timeout"] {
        if config.legacy_values.contains_key(key) {
            return Err(ConfigError::InvalidValue(format!(
                "{key} contains an unsupported legacy value; update it with config set"
            )));
        }
    }
    validate_field("sort_by", &Value::String(config.sort_by.clone()))?;
    validate_field("subdirs_depth", &Value::from(config.subdirs_depth))?;
    editor_timeout(config.editor_timeout)?;
    for rule in &config.auto_rules {
        rule.validate()
            .map_err(|error| ConfigError::InvalidValue(error.to_string()))?;
    }
    Ok(())
}

/// Discard overrides for edited fields without validating unrelated settings.
/// Keep unknown nested keys for compatibility with newer configuration files.
pub fn clear_legacy_values_for_fields(config: &mut Config, fields: &[&str]) {
    let modeled =
        serde_json::to_value(Config::default()).expect("default configuration is serializable");
    for field in fields {
        if let Some(retained) = config.legacy_values.remove(*field)
            && let Some(extras) = unknown_fields(&retained, &modeled[*field])
        {
            config.legacy_values.insert((*field).into(), extras);
        }
    }
}

/// Form submission replaces known values while retaining extension fields.
pub fn validate_user_update(config: &mut Config, fields: &[&str]) -> Result<(), ConfigError> {
    let mut candidate = config.clone();
    clear_legacy_values_for_fields(&mut candidate, fields);
    validate(&candidate)?;
    *config = candidate;
    Ok(())
}

fn validate_field(key: &str, value: &Value) -> Result<(), ConfigError> {
    let invalid = |message: &str| ConfigError::InvalidValue(format!("{key} {message}"));
    match key {
        "sort_by"
            if !value
                .as_str()
                .is_some_and(|key| crate::collection::SORT_BY_CHOICES.contains(&key)) =>
        {
            return Err(invalid(
                "must be one of default, name, path, mtime, ctime, size",
            ));
        }
        "subdirs_depth" if !value.as_i64().is_some_and(|depth| depth >= 0) => {
            return Err(invalid("must be an integer >= 0"));
        }
        "editor_timeout" => {
            editor_timeout(value.as_f64().ok_or_else(|| invalid("must be a number"))?)?;
        }
        "auto_rules" => {
            let rules: Vec<Rule> = serde_json::from_value(value.clone())?;
            for rule in rules {
                rule.validate()
                    .map_err(|error| invalid(&error.to_string()))?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub fn ensure_default_editor(config: &mut Config) {
    if config.editor.trim().is_empty() {
        let detected = detect_default_editor();
        if !detected.is_empty() {
            config.editor = detected;
        }
    }
}

pub fn detect_default_editor() -> String {
    let editor_from_env = env::var("EDITOR").unwrap_or_default();
    let editor_from_env = editor_from_env.trim();
    if !editor_from_env.is_empty() {
        crate::debug_event!(
            "core.config",
            "detect_default_editor source=env matched={:?}",
            editor_from_env
        );
        return editor_from_env.into();
    }

    if cfg!(windows) {
        for (command, result) in [("notepad", "notepad"), ("code", "code -w")] {
            if command_exists(command) {
                crate::debug_event!(
                    "core.config",
                    "detect_default_editor source=windows candidate={:?} matched={:?}",
                    command,
                    result
                );
                return result.into();
            }
        }
    } else if cfg!(target_os = "macos") {
        if Path::new("/System/Applications/TextEdit.app").exists() {
            crate::debug_event!(
                "core.config",
                "detect_default_editor source=macos candidate=\"TextEdit.app\" matched=\"open -W -a TextEdit\""
            );
            return "open -W -a TextEdit".into();
        }
        for command in ["subl", "code"] {
            if command_exists(command) {
                let result = format!("{command} -w");
                crate::debug_event!(
                    "core.config",
                    "detect_default_editor source=macos candidate={:?} matched={:?}",
                    command,
                    result
                );
                return result;
            }
        }
        if command_exists("vim") {
            crate::debug_event!(
                "core.config",
                "detect_default_editor source=macos candidate=\"vim\" matched=\"vim\""
            );
            return "vim".into();
        }
    } else {
        for command in ["nano", "vi", "kate"] {
            if command_exists(command) {
                crate::debug_event!(
                    "core.config",
                    "detect_default_editor source=unix candidate={:?} matched={:?}",
                    command,
                    command
                );
                return command.into();
            }
        }
    }
    crate::debug_event!("core.config", "detect_default_editor source=none");
    String::new()
}

#[cfg(windows)]
fn command_exists(command: &str) -> bool {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut cmd = Command::new("where");
    cmd.arg(command);
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd.output().is_ok_and(|output| output.status.success())
}

#[cfg(not(windows))]
fn command_exists(command: &str) -> bool {
    command_exists_in_path(command, env::var_os("PATH").as_deref())
}

#[cfg(any(not(windows), test))]
fn command_exists_in_path(command: &str, path_var: Option<&OsStr>) -> bool {
    if command.is_empty() {
        return false;
    }
    if command.contains('/') {
        return is_executable_file(Path::new(command));
    }
    let Some(path_var) = path_var else {
        return false;
    };
    env::split_paths(path_var)
        .filter(|dir| !dir.as_os_str().is_empty())
        .any(|dir| is_executable_file(&dir.join(command)))
}

#[cfg(any(not(windows), test))]
fn is_executable_file(path: &Path) -> bool {
    let Ok(metadata) = fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        metadata.is_file() && metadata.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        metadata.is_file()
    }
}

pub fn merge_exclude_tags(base: &ExcludeOptions, tags: &[String]) -> ExcludeOptions {
    let mut result = base.clone();
    for tag in tags {
        match tag.as_str() {
            "f" | "file" => result.files = true,
            "d" | "dir" => result.dirs = true,
            "l" | "link" => result.symlinks = true,
            "r" | "readonly" => result.readonly = true,
            "h" | "hidden" => result.hidden = true,
            "s" | "system" => result.system = true,
            _ => {}
        }
    }
    result
}

pub fn set_value(config: &mut Config, dotted: &str, raw: &str) -> Result<String, ConfigError> {
    let mut root = serde_json::to_value(&*config)?;
    let parts: Vec<&str> = dotted.split('.').collect();
    let mut current = &mut root;
    for part in &parts[..parts.len().saturating_sub(1)] {
        current = current
            .get_mut(*part)
            .ok_or_else(|| ConfigError::UnknownKey(dotted.into()))?;
    }
    let key = parts
        .last()
        .ok_or_else(|| ConfigError::UnknownKey(dotted.into()))?;
    let old = current
        .get(*key)
        .ok_or_else(|| ConfigError::UnknownKey(dotted.into()))?;
    let mut value = coerce(raw, old)?;
    if dotted == "language" {
        let normalized = normalize_language(raw);
        let supplied = raw.trim().replace('_', "-").to_ascii_lowercase();
        if !matches!(
            supplied.as_str(),
            "zh" | "zh-cn" | "zh-hans" | "en" | "en-us"
        ) {
            return Err(ConfigError::InvalidValue(format!(
                "unsupported language {raw:?}; choose from: {}",
                SUPPORTED_LANGUAGES.join(", ")
            )));
        }
        value = Value::String(normalized.into());
    }
    current[*key] = value.clone();
    validate_field(dotted, &value)?;
    let mut candidate: Config = serde_json::from_value(root)?;
    candidate.legacy_values = config.legacy_values.clone();
    candidate.loaded_bytes = config.loaded_bytes.clone();
    let mut parts = dotted.splitn(2, '.');
    let field = parts.next().unwrap_or(dotted);
    if let Some(child) = parts.next() {
        if let Some(Value::Object(retained)) = candidate.legacy_values.get_mut(field) {
            retained.remove(child);
        } else {
            candidate.legacy_values.remove(field);
        }
    } else {
        candidate.legacy_values.remove(field);
    }
    *config = candidate;
    Ok(format!("{dotted} = {}", serde_json::to_string(&value)?))
}

pub fn normalize_language(language: &str) -> &'static str {
    match language
        .trim()
        .replace('_', "-")
        .to_ascii_lowercase()
        .as_str()
    {
        "en" | "en-us" => "en-US",
        "zh" | "zh-cn" | "zh-hans" => "zh-CN",
        _ => DEFAULT_LANGUAGE,
    }
}

fn coerce(raw: &str, current: &Value) -> Result<Value, ConfigError> {
    match current {
        Value::Bool(_) => match raw.trim().to_ascii_lowercase().as_str() {
            "true" | "1" | "yes" | "on" => Ok(Value::Bool(true)),
            "false" | "0" | "no" | "off" => Ok(Value::Bool(false)),
            _ => Err(ConfigError::InvalidValue(
                "需要布尔值（true/false/1/0）".into(),
            )),
        },
        Value::Number(number) if number.is_i64() || number.is_u64() => raw
            .trim()
            .parse::<i64>()
            .map(Value::from)
            .map_err(|error| ConfigError::InvalidValue(error.to_string())),
        Value::Number(_) => raw
            .trim()
            .parse::<f64>()
            .map(Value::from)
            .map_err(|error| ConfigError::InvalidValue(error.to_string())),
        Value::Array(_) | Value::Object(_) => Ok(serde_json::from_str(raw)?),
        _ => Ok(Value::String(raw.into())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_and_missing_fields() {
        assert!(Config::default().expand_subdirs);
        assert!(Config::default().respect_gitignore);
        assert_eq!(Config::default().subdirs_depth, 0);
        let config = from_value(serde_json::json!({"editor": "vim", "unknown": 1})).unwrap();
        assert_eq!(config.editor, "vim");
        assert!(config.respect_gitignore);
        assert_eq!(config.path_type, PathType::Stem);
        assert!(config.exclude.hidden);
        assert_eq!(config.subdirs_depth, 0);
        assert_eq!(config.language, "zh-CN");
    }

    #[test]
    fn language_is_normalized_and_validated() {
        let mut config = Config::default();
        set_value(&mut config, "language", "en_US").unwrap();
        assert_eq!(config.language, "en-US");
        assert!(set_value(&mut config, "language", "fr-FR").is_err());
    }

    #[test]
    fn setters_infer_types() {
        let mut config = Config::default();
        assert_eq!(
            set_value(&mut config, "exclude.hidden", "false").unwrap(),
            "exclude.hidden = false"
        );
        set_value(&mut config, "subdirs_depth", "3").unwrap();
        set_value(&mut config, "editor_timeout", "45.5").unwrap();
        assert!(!config.exclude.hidden);
        assert_eq!(config.subdirs_depth, 3);
        assert_eq!(config.editor_timeout, 45.5);
    }

    #[test]
    fn respect_gitignore_setter_accepts_both_boolean_values() {
        let mut config = Config::default();
        set_value(&mut config, "respect_gitignore", "false").unwrap();
        assert!(!config.respect_gitignore);
        set_value(&mut config, "respect_gitignore", "true").unwrap();
        assert!(config.respect_gitignore);
    }

    #[test]
    fn corrupt_file_is_backed_up() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, "{broken").unwrap();
        let config = load_from(&path);
        assert_eq!(config.path_type, PathType::Stem);
        assert!(dir.path().join("config.json.bak").exists());
    }

    #[test]
    fn clearing_legacy_fields_keeps_unknown_keys_even_with_invalid_rules() {
        let mut config = Config {
            auto_rules: vec![Rule {
                kind: "invalid".into(),
                ..Rule::default()
            }],
            legacy_values: serde_json::from_value(serde_json::json!({
                "editor": "legacy",
                "exclude": {"hidden": false, "future": 1},
                "preview": {"diff": true, "custom": {"level": 2}},
                "safety": {"sanitize": false, "extra": 3},
                "unrelated": true
            }))
            .unwrap(),
            ..Config::default()
        };
        let fields = &["editor", "exclude", "preview", "safety"];
        assert!(validate_user_update(&mut config, fields).is_err());
        assert!(config.legacy_values.contains_key("editor"));
        clear_legacy_values_for_fields(&mut config, fields);
        assert!(validate(&config).is_err());
        assert_eq!(
            Value::Object(config.legacy_values),
            serde_json::json!({
                "exclude": {"future": 1},
                "preview": {"custom": {"level": 2}},
                "safety": {"extra": 3},
                "unrelated": true
            })
        );
    }

    #[test]
    fn user_updates_reject_invalid_semantics_without_mutation() {
        for (key, raw) in [
            ("sort_by", "invalid"),
            ("subdirs_depth", "-1"),
            ("editor_timeout", "0"),
            ("editor_timeout", "-0.5"),
            ("editor_timeout", "NaN"),
            ("editor_timeout", "inf"),
            ("editor_timeout", "1e300"),
            ("auto_rules", r#"[{"kind":"unknown"}]"#),
            ("auto_rules", r#"[{"insert_at":"middle"}]"#),
        ] {
            let mut config = Config::default();
            let before = serde_json::to_value(&config).unwrap();
            assert!(set_value(&mut config, key, raw).is_err(), "{key}={raw}");
            assert_eq!(serde_json::to_value(&config).unwrap(), before);
        }
    }

    #[test]
    fn legacy_fields_and_valid_rules_survive_unrelated_update() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = br#"{"editor":"configured","path_type":"legacy-custom","sort_by":"mtime","unknown":42,"auto_rules":[{"scope":"legacy"},{"scope":"stem","find":"a","replace":"b"}]}"#;
        fs::write(&path, original).unwrap();
        let mut config = load_from(&path);
        assert_eq!(fs::read(&path).unwrap(), original);
        assert_eq!(config.sort_by, "mtime");
        assert_eq!(config.auto_rules.len(), 1);
        set_value(&mut config, "preview.diff", "true").unwrap();
        save_to(&config, &path).unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["path_type"], "legacy-custom");
        assert_eq!(saved["unknown"], 42);
        assert_eq!(saved["auto_rules"].as_array().unwrap().len(), 2);
        assert_eq!(saved["preview"]["diff"], true);
    }

    #[test]
    fn failed_save_cleans_unique_temporary_file() {
        let dir = tempfile::tempdir().unwrap();
        let target = dir.path().join("config.json");
        fs::create_dir(&target).unwrap();
        assert!(save_to(&Config::default(), &target).is_err());
        assert!(fs::read_dir(dir.path()).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".onomedit-config-")
        }));
    }

    #[test]
    fn nested_unknown_fields_survive_known_field_updates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(
            &path,
            r#"{"editor":"configured","exclude":{"future":42,"hidden":true}}"#,
        )
        .unwrap();
        let (config, _) = update_at(&path, "exclude.hidden", "false").unwrap();
        assert!(!config.exclude.hidden);
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["exclude"]["future"], 42);
        assert_eq!(saved["exclude"]["hidden"], false);
    }

    #[test]
    fn unknown_rule_fields_survive_unrelated_updates() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        fs::write(&path, r#"{"editor":"configured","auto_rules":[{"scope":"stem","find":"a","future":{"preserve":42}}]}"#).unwrap();
        update_at(&path, "preview.diff", "true").unwrap();
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(saved["auto_rules"][0]["future"]["preserve"], 42);
    }

    #[test]
    fn concurrent_updates_keep_both_fields() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        save_to(
            &Config {
                editor: "configured".into(),
                ..Config::default()
            },
            &path,
        )
        .unwrap();
        std::thread::scope(|scope| {
            let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
            for (key, raw) in [("preview.diff", "true"), ("sort_by", "size")] {
                let barrier = barrier.clone();
                let path = &path;
                scope.spawn(move || {
                    barrier.wait();
                    update_at(path, key, raw).unwrap();
                });
            }
        });
        let result = try_load_from(&path).unwrap();
        assert!(result.preview.diff);
        assert_eq!(result.sort_by, "size");
    }

    #[test]
    fn draft_commit_rejects_external_updates_and_preserves_file_on_failure() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        save_to(
            &Config {
                editor: "configured".into(),
                ..Config::default()
            },
            &path,
        )
        .unwrap();
        let mut draft = try_load_from(&path).unwrap();
        draft.preview.diff = true;
        update_at(&path, "sort_by", "size").unwrap();
        let before = fs::read(&path).unwrap();
        assert!(commit_candidate_at(draft, &path).is_err());
        assert_eq!(fs::read(&path).unwrap(), before);
        let mut draft = try_load_from(&path).unwrap();
        draft.editor_timeout = 0.0;
        assert!(commit_candidate_at(draft, &path).is_err());
        assert_eq!(fs::read(path).unwrap(), before);
    }

    #[test]
    fn utf8_bom_config_loads_updates_reads_language_and_commits_without_backup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let content =
            "\u{feff}{\"editor\":\"configured\",\"language\":\"en-US\",\"sort_by\":\"mtime\"}";
        fs::write(&path, content.as_bytes()).unwrap();

        assert_eq!(read_language_from(&path), "en-US");

        let mut loaded = try_load_from(&path).unwrap();
        assert!(!path.with_extension("json.bak").exists());
        assert_eq!(loaded.editor, "configured");
        assert_eq!(loaded.language, "en-US");
        assert_eq!(loaded.sort_by, "mtime");
        assert_eq!(fs::read(&path).unwrap(), content.as_bytes());

        loaded.preview.diff = true;
        let committed = commit_candidate_at(loaded, &path).unwrap();
        assert!(committed.preview.diff);

        // Write a BOM-prefixed file again and verify update_at handles it cleanly.
        fs::write(&path, content.as_bytes()).unwrap();
        let (updated, _) = update_at(&path, "sort_by", "size").unwrap();
        assert_eq!(updated.sort_by, "size");
        assert_eq!(updated.language, "en-US");
        assert!(!path.with_extension("json.bak").exists());
    }

    #[test]
    fn load_skips_redundant_save_when_editor_detection_returns_empty() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.json");
        let original = br#"{"version":1,"editor":"","sort_by":"mtime"}"#;
        fs::write(&path, original).unwrap();

        let loaded = load_unlocked_with_detector(&path, String::new).unwrap();
        assert!(loaded.editor.is_empty());
        assert_eq!(
            fs::read(&path).unwrap(),
            original,
            "load should not rewrite config when default editor detection yields empty string"
        );

        let detected = load_unlocked_with_detector(&path, || "vim".into()).unwrap();
        assert_eq!(detected.editor, "vim");
        let saved: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved["editor"], "vim");
    }

    #[cfg(unix)]
    fn set_unix_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    #[test]
    fn command_exists_in_path_finds_executable_and_skips_directories_and_missing() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();

        let executable = bin.join("my-editor");
        fs::write(&executable, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        set_unix_mode(&executable, 0o755);

        let subdir = bin.join("dir-editor");
        fs::create_dir(&subdir).unwrap();

        let path_var = env::join_paths([bin.as_path()]).unwrap();
        assert!(command_exists_in_path(
            "my-editor",
            Some(path_var.as_os_str())
        ));
        assert!(!command_exists_in_path(
            "dir-editor",
            Some(path_var.as_os_str())
        ));
        assert!(!command_exists_in_path(
            "missing-editor",
            Some(path_var.as_os_str())
        ));
        assert!(!command_exists_in_path("", Some(path_var.as_os_str())));
        assert!(!command_exists_in_path("my-editor", None));

        // Direct path containing '/' bypasses PATH lookup.
        let direct_exec = executable.to_string_lossy().replace('\\', "/");
        let direct_dir = subdir.to_string_lossy().replace('\\', "/");
        let direct_missing = bin.join("nope").to_string_lossy().replace('\\', "/");
        assert!(command_exists_in_path(&direct_exec, None));
        assert!(!command_exists_in_path(&direct_dir, None));
        assert!(!command_exists_in_path(&direct_missing, None));
    }

    #[test]
    fn command_exists_in_path_handles_empty_segments() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();

        let executable = bin.join("tool");
        fs::write(&executable, b"#!/bin/sh\n").unwrap();
        #[cfg(unix)]
        set_unix_mode(&executable, 0o755);

        let sep = if cfg!(windows) { ";" } else { ":" };
        let with_empty = format!("{sep}{sep}{}{sep}", bin.display());
        assert!(command_exists_in_path(
            "tool",
            Some(OsStr::new(&with_empty))
        ));
        assert!(!command_exists_in_path(
            "missing",
            Some(OsStr::new(&with_empty))
        ));

        let only_empty = format!("{sep}{sep}");
        assert!(!command_exists_in_path("tool", Some(OsStr::new(""))));
        assert!(!command_exists_in_path(
            "tool",
            Some(OsStr::new(&only_empty))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn command_exists_in_path_ignores_non_executable_files_on_unix() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("bin");
        fs::create_dir(&bin).unwrap();

        let non_exec = bin.join("plain-file");
        fs::write(&non_exec, b"not executable\n").unwrap();
        set_unix_mode(&non_exec, 0o644);

        let path_var = env::join_paths([bin.as_path()]).unwrap();
        assert!(!command_exists_in_path(
            "plain-file",
            Some(path_var.as_os_str())
        ));
        assert!(!command_exists_in_path(
            non_exec.to_str().unwrap(),
            Some(path_var.as_os_str())
        ));
    }

    #[test]
    fn config_dir_and_home_dir_ignore_empty_environment_values() {
        let empty = Some(OsStr::new(""));
        let win_home = Some(OsStr::new(r"C:\Users\alice"));
        let win_appdata = Some(OsStr::new(r"C:\Custom\Roaming"));
        let unix_home = Some(OsStr::new("/home/alice"));
        let unix_xdg = Some(OsStr::new("/var/config"));

        // Windows: empty APPDATA falls back to USERPROFILE, empty USERPROFILE falls back to ".".
        assert_eq!(
            config_dir_for_platform(true, false, win_appdata, None, win_home),
            PathBuf::from(r"C:\Custom\Roaming").join("Onomedit")
        );
        assert_eq!(
            config_dir_for_platform(true, false, empty, None, win_home),
            PathBuf::from(r"C:\Users\alice")
                .join("AppData")
                .join("Roaming")
                .join("Onomedit")
        );
        assert_eq!(
            config_dir_for_platform(true, false, empty, None, empty),
            PathBuf::from(".")
                .join("AppData")
                .join("Roaming")
                .join("Onomedit")
        );

        // Linux: empty XDG_CONFIG_HOME falls back to HOME/.config, empty HOME falls back to ".".
        assert_eq!(
            config_dir_for_platform(false, false, None, unix_xdg, unix_home),
            PathBuf::from("/var/config").join("Onomedit")
        );
        assert_eq!(
            config_dir_for_platform(false, false, None, empty, unix_home),
            PathBuf::from("/home/alice")
                .join(".config")
                .join("Onomedit")
        );
        assert_eq!(
            config_dir_for_platform(false, false, None, empty, empty),
            PathBuf::from(".").join(".config").join("Onomedit")
        );

        // macOS: empty HOME falls back to ".".
        assert_eq!(
            config_dir_for_platform(false, true, None, None, unix_home),
            PathBuf::from("/home/alice")
                .join("Library")
                .join("Application Support")
                .join("Onomedit")
        );
        assert_eq!(
            config_dir_for_platform(false, true, None, None, empty),
            PathBuf::from(".")
                .join("Library")
                .join("Application Support")
                .join("Onomedit")
        );

        assert_eq!(home_dir_from(empty), PathBuf::from("."));
        assert_eq!(home_dir_from(None), PathBuf::from("."));
        assert_eq!(
            config_dir_from(empty, empty, empty),
            config_dir_for_platform(
                cfg!(windows),
                cfg!(target_os = "macos"),
                empty,
                empty,
                empty
            )
        );
    }
}
