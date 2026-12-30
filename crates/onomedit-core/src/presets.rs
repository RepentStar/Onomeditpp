use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::Value;
use thiserror::Error;
use uuid::Uuid;

use crate::config::{self, lock_json_file, strip_utf8_bom, write_bytes_atomically};
use crate::path::PathType;
use crate::rules::{self, Rule};

pub const PRESET_STORE_VERSION: u32 = 1;
pub const MAX_IMPORT_BYTES: usize = 1024 * 1024;
pub const BUILTIN_PREFIX: &str = "builtin.";
pub const USER_PREFIX: &str = "user.";

const BUILTIN_IDS: &[&str] = &[
    "builtin.space_to_hyphen_lower",
    "builtin.lowercase_ext",
    "builtin.url_decode",
    "builtin.fullwidth_to_halfwidth",
    "builtin.normalize_whitespace",
    "builtin.mtime_date_prefix",
    "builtin.seq_suffix",
    "builtin.taken_at_prefix",
    "builtin.taken_at_daily_seq",
    "builtin.parent_prefix",
    "builtin.seq_prefix",
    "builtin.normalize_separators",
];

const DEFAULT_IMPORT_FALLBACK_NAME: &str = "Imported preset";

pub fn presets_path() -> PathBuf {
    config::config_dir().join("rule_presets.json")
}

pub fn previous_backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.prev")
}

pub fn corrupt_backup_path(path: &Path) -> PathBuf {
    path.with_extension("json.bak")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PresetSource {
    Builtin,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RulePreset {
    pub id: String,
    pub name: String,
    pub description: String,
    pub favorite: bool,
    pub rules: Vec<Rule>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetEntry {
    pub source: PresetSource,
    pub preset: RulePreset,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum LoadedState {
    #[default]
    Missing,
    Bytes(Vec<u8>),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct PresetStore {
    pub version: u32,
    pub favorite_builtins: Vec<String>,
    pub presets: Vec<RulePreset>,
    #[serde(skip)]
    pub legacy_values: serde_json::Map<String, Value>,
    #[serde(skip)]
    pub loaded_state: LoadedState,
}

impl Default for PresetStore {
    fn default() -> Self {
        Self {
            version: PRESET_STORE_VERSION,
            favorite_builtins: Vec::new(),
            presets: Vec::new(),
            legacy_values: serde_json::Map::new(),
            loaded_state: LoadedState::Missing,
        }
    }
}

#[derive(Debug, Error)]
pub enum PresetError {
    #[error("预设 I/O 错误: {0}")]
    Io(#[from] std::io::Error),
    #[error("预设 JSON 错误: {0}")]
    Json(#[from] serde_json::Error),
    #[error("未找到预设: {0}")]
    NotFound(String),
    #[error("预设名称或标识存在歧义: {0}")]
    Ambiguous(String),
    #[error("已存在同名预设: {0}")]
    DuplicateName(String),
    #[error("内置预设为只读，不能修改或删除: {0}")]
    ReadOnlyBuiltin(String),
    #[error("{0}")]
    Invalid(String),
    #[error("预设文件已被外部修改，请重新加载后再保存")]
    ExternalChange,
    #[error("没有可回退的上一次预设备份")]
    NoPreviousBackup,
    #[error("导入文件过大（{actual} 字节，上限 {max} 字节）")]
    ImportTooLarge { actual: usize, max: usize },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DuplicatePolicy {
    Reject,
    Overwrite,
    SaveCopy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SaveOutcome {
    pub preset: RulePreset,
    pub overwritten: bool,
    pub renamed_from: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedPresetItem {
    pub id: String,
    pub original_name: String,
    pub saved_name: String,
    pub rule_count: usize,
    pub regex_warning_rules: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportReport {
    pub items: Vec<ImportedPresetItem>,
}

struct BuiltinSpec {
    id: &'static str,
    zh_name: &'static str,
    zh_description: &'static str,
    en_name: &'static str,
    en_description: &'static str,
    build_rules: fn() -> Vec<Rule>,
}

fn stem_prefix(text: &str) -> Vec<Rule> {
    vec![Rule {
        scope: PathType::Stem,
        kind: "insert".into(),
        insert: text.into(),
        ..Rule::default()
    }]
}

fn builtin_specs() -> &'static [BuiltinSpec] {
    static SPECS: [BuiltinSpec; BUILTIN_IDS.len()] = [
        BuiltinSpec {
            id: "builtin.space_to_hyphen_lower",
            zh_name: "空格转连字符并小写",
            zh_description: "将主文件名中的空格替换为 - 并转为全小写",
            en_name: "Spaces to hyphens & lowercase",
            en_description: "Replace spaces with - and convert stem to lowercase",
            build_rules: || {
                vec![
                    Rule {
                        scope: PathType::Stem,
                        kind: "replace".into(),
                        find: " ".into(),
                        replace: "-".into(),
                        enabled: true,
                        ..Rule::default()
                    },
                    Rule {
                        scope: PathType::Stem,
                        kind: "convert".into(),
                        convert: "lower".into(),
                        enabled: true,
                        ..Rule::default()
                    },
                ]
            },
        },
        BuiltinSpec {
            id: "builtin.lowercase_ext",
            zh_name: "扩展名统一小写",
            zh_description: "将文件扩展名转为小写（如 .JPG → .jpg）",
            en_name: "Lowercase extension",
            en_description: "Convert file extensions to lowercase (for example .JPG -> .jpg)",
            build_rules: || {
                vec![Rule {
                    scope: PathType::Ext,
                    kind: "convert".into(),
                    convert: "lower".into(),
                    enabled: true,
                    ..Rule::default()
                }]
            },
        },
        BuiltinSpec {
            id: "builtin.url_decode",
            zh_name: "URL 百分号解码",
            zh_description: "将主文件名中的 %20 等百分号编码还原为正常字符",
            en_name: "URL percent-decode",
            en_description: "Decode percent-encoded sequences such as %20 in the file stem",
            build_rules: || {
                vec![Rule {
                    scope: PathType::Stem,
                    kind: "convert".into(),
                    convert: "urldecode".into(),
                    enabled: true,
                    ..Rule::default()
                }]
            },
        },
        BuiltinSpec {
            id: "builtin.fullwidth_to_halfwidth",
            zh_name: "全角字符转半角",
            zh_description: "将主文件名中的全角 ASCII 字母、数字与符号转为半角",
            en_name: "Fullwidth to halfwidth",
            en_description: "Convert fullwidth ASCII characters in the file stem to halfwidth",
            build_rules: || {
                vec![Rule {
                    scope: PathType::Stem,
                    kind: "convert".into(),
                    convert: "halfwidth".into(),
                    enabled: true,
                    ..Rule::default()
                }]
            },
        },
        BuiltinSpec {
            id: "builtin.normalize_whitespace",
            zh_name: "清理多余空格",
            zh_description: "合并主文件名中的连续空白并去除首尾空格",
            en_name: "Clean extra spaces",
            en_description: "Collapse repeated whitespace and trim leading or trailing spaces in the stem",
            build_rules: || {
                vec![
                    Rule {
                        scope: PathType::Stem,
                        kind: "regex".into(),
                        find: r"\s+".into(),
                        replace: " ".into(),
                        enabled: true,
                        ..Rule::default()
                    },
                    Rule {
                        scope: PathType::Stem,
                        kind: "regex".into(),
                        find: r"^\s+|\s+$".into(),
                        replace: String::new(),
                        enabled: true,
                        ..Rule::default()
                    },
                ]
            },
        },
        BuiltinSpec {
            id: "builtin.mtime_date_prefix",
            zh_name: "添加修改日期前缀",
            zh_description: "在主文件名开头插入 yyyyMMdd- 修改日期模板（执行前须确认）",
            en_name: "Add modified-date prefix",
            en_description: "Insert a yyyyMMdd- modified-date template before the stem (requires confirmation)",
            build_rules: || stem_prefix(r#"${date(mtime, "yyyyMMdd")}-"#),
        },
        BuiltinSpec {
            id: "builtin.seq_suffix",
            zh_name: "追加三位序号后缀",
            zh_description: "在主文件名末尾追加 -001 递增编号模板（执行前须确认）",
            en_name: "Append 3-digit sequence",
            en_description: "Append a -001 sequential counter template to the stem (requires confirmation)",
            build_rules: || {
                vec![Rule {
                    scope: PathType::Stem,
                    kind: "insert".into(),
                    insert: "-${seq(width=3)}".into(),
                    insert_at: "end".into(),
                    enabled: true,
                    ..Rule::default()
                }]
            },
        },
        BuiltinSpec {
            id: "builtin.taken_at_prefix",
            zh_name: "添加 EXIF 拍摄时间前缀",
            zh_description: "在主文件名前加 yyyyMMdd-HHmmss-，缺少拍摄时间时用修改时间（执行前须确认）",
            en_name: "Prefix EXIF capture time",
            en_description: "Prefix the stem with yyyyMMdd-HHmmss- using capture time or, if unavailable, modification time (requires confirmation)",
            build_rules: || stem_prefix(r#"${date(taken_at, "yyyyMMdd-HHmmss")}-"#),
        },
        BuiltinSpec {
            id: "builtin.taken_at_daily_seq",
            zh_name: "按 EXIF 拍摄日期编号",
            zh_description: "主文件名改为 yyyyMMdd-001，每天从 001 开始，缺少拍摄日期时用修改日期（执行前须确认）",
            en_name: "Number by EXIF date",
            en_description: "Replace the stem with yyyyMMdd-001, counting separately for each capture date or, if unavailable, modification date (requires confirmation)",
            build_rules: || {
                vec![Rule {
                    scope: PathType::Stem,
                    kind: "regex".into(),
                    find: "^.+$".into(),
                    replace: r#"${date(taken_at, "yyyyMMdd")}-${seq(name=date(taken_at, "yyyyMMdd"), width=3)}"#.into(),
                    ..Rule::default()
                }]
            },
        },
        BuiltinSpec {
            id: "builtin.parent_prefix",
            zh_name: "添加父目录名前缀",
            zh_description: "在主文件名前加父目录名和连字符（执行前须确认）",
            en_name: "Prefix parent folder",
            en_description: "Prefix the stem with the parent folder name and a hyphen (requires confirmation)",
            build_rules: || stem_prefix("${parent}-"),
        },
        BuiltinSpec {
            id: "builtin.seq_prefix",
            zh_name: "添加三位序号前缀",
            zh_description: "在主文件名前加 001-、002- 等递增序号（执行前须确认）",
            en_name: "Prefix 3-digit sequence",
            en_description: "Prefix the stem with 001-, 002-, and so on (requires confirmation)",
            build_rules: || stem_prefix("${seq(width=3)}-"),
        },
        BuiltinSpec {
            id: "builtin.normalize_separators",
            zh_name: "统一分隔符为连字符",
            zh_description: "将主文件名中连续的空白、下划线和连字符合并为一个连字符",
            en_name: "Normalize separators",
            en_description: "Replace each run of whitespace, underscores and hyphens in the stem with one hyphen",
            build_rules: || {
                vec![Rule {
                    scope: PathType::Stem,
                    kind: "regex".into(),
                    find: r"[\s_-]+".into(),
                    replace: "-".into(),
                    ..Rule::default()
                }]
            },
        },
    ];
    &SPECS
}

pub fn builtin_preset_ids() -> &'static [&'static str] {
    BUILTIN_IDS
}

pub fn builtin_presets(language: &str) -> Vec<RulePreset> {
    let english = config::normalize_language(language) == "en-US";
    builtin_specs()
        .iter()
        .map(|spec| RulePreset {
            id: spec.id.into(),
            name: if english { spec.en_name } else { spec.zh_name }.into(),
            description: if english {
                spec.en_description
            } else {
                spec.zh_description
            }
            .into(),
            favorite: false,
            rules: (spec.build_rules)(),
        })
        .collect()
}

fn normalize_key(value: &str) -> String {
    value.trim().to_lowercase()
}

fn find_builtin_spec(id: &str) -> Option<&'static BuiltinSpec> {
    let target = normalize_key(id);
    builtin_specs()
        .iter()
        .find(|spec| spec.id.to_lowercase() == target)
}

fn is_builtin_identifier(value: &str) -> bool {
    let normalized = normalize_key(value);
    normalized.starts_with(BUILTIN_PREFIX)
        || builtin_specs().iter().any(|spec| {
            spec.id
                .strip_prefix(BUILTIN_PREFIX)
                .is_some_and(|slug| slug.to_lowercase() == normalized)
        })
}

fn is_builtin_name(value: &str) -> bool {
    let normalized = normalize_key(value);
    builtin_specs().iter().any(|spec| {
        spec.zh_name.to_lowercase() == normalized || spec.en_name.to_lowercase() == normalized
    })
}

pub fn validate_preset(preset: &RulePreset) -> Result<(), PresetError> {
    if preset.name.trim().is_empty() {
        return Err(PresetError::Invalid("预设名称不能为空".into()));
    }
    if preset.rules.is_empty() {
        return Err(PresetError::Invalid("预设至少需要包含一条规则".into()));
    }
    for (index, rule) in preset.rules.iter().enumerate() {
        rule.validate().map_err(|error| {
            PresetError::Invalid(format!("第 {} 条规则无效: {error}", index + 1))
        })?;
    }
    Ok(())
}

pub fn collect_regex_warnings(preset: &RulePreset) -> Vec<usize> {
    let mut warnings = Vec::new();
    for (index, rule) in preset.rules.iter().enumerate() {
        let invalid_find =
            rule.kind == "regex" && !rule.find.is_empty() && !rules::is_valid_regex(&rule.find);
        let invalid_condition =
            !rule.condition.is_empty() && !rules::is_valid_regex(&rule.condition);
        if invalid_find || invalid_condition {
            warnings.push(index + 1);
        }
    }
    warnings
}

pub fn next_copy_name(existing_names: &[String], desired: &str) -> String {
    let base = desired.trim();
    let existing_lower: HashSet<String> = existing_names
        .iter()
        .map(|existing| existing.trim().to_lowercase())
        .collect();
    let mut next_index = 2usize;
    next_copy_name_in_set(&existing_lower, base, &mut next_index)
}

fn next_copy_name_in_set(
    existing_lower: &HashSet<String>,
    base: &str,
    next_index: &mut usize,
) -> String {
    let base_lower = base.to_lowercase();
    if !existing_lower.contains(&base_lower) {
        return base.to_owned();
    }
    for index in *next_index.. {
        let candidate_lower = format!("{base_lower} ({index})");
        if !existing_lower.contains(&candidate_lower) {
            *next_index = index.saturating_add(1);
            return format!("{base} ({index})");
        }
    }
    unreachable!("usize iteration covers more copy names than memory can hold")
}

pub fn apply_preset_rules(current: &[Rule], preset_rules: &[Rule], replace: bool) -> Vec<Rule> {
    if replace {
        preset_rules.to_vec()
    } else {
        let mut combined = Vec::with_capacity(current.len() + preset_rules.len());
        combined.extend_from_slice(current);
        combined.extend_from_slice(preset_rules);
        combined
    }
}

fn generate_unique_user_id(used_ids_lower: &HashSet<String>) -> String {
    loop {
        let candidate = format!("{USER_PREFIX}{}", Uuid::new_v4());
        if !used_ids_lower.contains(&normalize_key(&candidate)) {
            return candidate;
        }
    }
}

impl PresetStore {
    pub fn all_entries(&self, language: &str) -> Vec<PresetEntry> {
        let mut entries: Vec<PresetEntry> = builtin_presets(language)
            .into_iter()
            .map(|mut preset| {
                preset.favorite = self.is_favorite(&preset.id);
                PresetEntry {
                    source: PresetSource::Builtin,
                    preset,
                }
            })
            .collect();
        entries.extend(self.presets.iter().cloned().map(|preset| PresetEntry {
            source: PresetSource::User,
            preset,
        }));
        entries
    }

    pub fn resolve(&self, query: &str, language: &str) -> Result<PresetEntry, PresetError> {
        let trimmed = query.trim();
        if trimmed.is_empty() {
            return Err(PresetError::NotFound(String::new()));
        }
        let target = trimmed.to_lowercase();
        let entries = self.all_entries(language);

        let id_matches: Vec<PresetEntry> = entries
            .iter()
            .filter(|entry| {
                if entry.preset.id.trim().to_lowercase() == target {
                    return true;
                }
                entry.source == PresetSource::Builtin
                    && entry
                        .preset
                        .id
                        .strip_prefix(BUILTIN_PREFIX)
                        .is_some_and(|slug| slug.to_lowercase() == target)
            })
            .cloned()
            .collect();
        if id_matches.len() == 1 {
            return Ok(id_matches.into_iter().next().expect("single match"));
        }
        if id_matches.len() > 1 {
            return Err(PresetError::Ambiguous(trimmed.to_owned()));
        }

        let name_matches: Vec<PresetEntry> = entries
            .into_iter()
            .filter(|entry| match entry.source {
                PresetSource::Builtin => find_builtin_spec(&entry.preset.id).is_some_and(|spec| {
                    spec.zh_name.to_lowercase() == target || spec.en_name.to_lowercase() == target
                }),
                PresetSource::User => entry.preset.name.trim().to_lowercase() == target,
            })
            .collect();
        if name_matches.len() == 1 {
            return Ok(name_matches.into_iter().next().expect("single match"));
        }
        if name_matches.len() > 1 {
            return Err(PresetError::Ambiguous(trimmed.to_owned()));
        }

        Err(PresetError::NotFound(trimmed.to_owned()))
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        let target = normalize_key(id);
        if target.starts_with(BUILTIN_PREFIX) {
            return self
                .favorite_builtins
                .iter()
                .any(|fav| normalize_key(fav) == target);
        }
        self.presets
            .iter()
            .find(|preset| normalize_key(&preset.id) == target)
            .is_some_and(|preset| preset.favorite)
    }

    pub fn set_favorite(
        &mut self,
        query: &str,
        favorite: bool,
        language: &str,
    ) -> Result<PresetEntry, PresetError> {
        let mut entry = self.resolve(query, language)?;
        let target_id = normalize_key(&entry.preset.id);
        match entry.source {
            PresetSource::Builtin => {
                if favorite {
                    if !self
                        .favorite_builtins
                        .iter()
                        .any(|fav| normalize_key(fav) == target_id)
                    {
                        self.favorite_builtins.push(entry.preset.id.clone());
                    }
                } else {
                    self.favorite_builtins
                        .retain(|fav| normalize_key(fav) != target_id);
                }
                entry.preset.favorite = favorite;
                Ok(entry)
            }
            PresetSource::User => {
                let preset = self
                    .presets
                    .iter_mut()
                    .find(|preset| normalize_key(&preset.id) == target_id)
                    .ok_or_else(|| PresetError::NotFound(query.trim().to_owned()))?;
                preset.favorite = favorite;
                entry.preset.favorite = favorite;
                Ok(entry)
            }
        }
    }

    pub fn toggle_favorite(
        &mut self,
        id: &str,
        language: &str,
    ) -> Result<PresetEntry, PresetError> {
        let entry = self.resolve(id, language)?;
        self.set_favorite(&entry.preset.id, !entry.preset.favorite, language)
    }

    pub fn save_user_preset(
        &mut self,
        name: &str,
        description: &str,
        rules: Vec<Rule>,
        favorite: bool,
        policy: DuplicatePolicy,
    ) -> Result<SaveOutcome, PresetError> {
        let trimmed_name = name.trim();
        let trimmed_description = description.trim();
        let candidate = RulePreset {
            id: String::new(),
            name: trimmed_name.to_owned(),
            description: trimmed_description.to_owned(),
            favorite,
            rules,
        };
        validate_preset(&candidate)?;

        let existing_index = self
            .presets
            .iter()
            .position(|preset| preset.name.trim().to_lowercase() == trimmed_name.to_lowercase());

        if let Some(index) = existing_index {
            match policy {
                DuplicatePolicy::Reject => {
                    return Err(PresetError::DuplicateName(trimmed_name.to_owned()));
                }
                DuplicatePolicy::Overwrite => {
                    let target = &mut self.presets[index];
                    target.name = trimmed_name.to_owned();
                    target.description = trimmed_description.to_owned();
                    target.favorite = candidate.favorite;
                    target.rules = candidate.rules;
                    return Ok(SaveOutcome {
                        preset: target.clone(),
                        overwritten: true,
                        renamed_from: None,
                    });
                }
                DuplicatePolicy::SaveCopy => {
                    let existing_names: Vec<String> = self
                        .presets
                        .iter()
                        .map(|preset| preset.name.clone())
                        .collect();
                    let used_ids: HashSet<String> = self
                        .presets
                        .iter()
                        .map(|preset| normalize_key(&preset.id))
                        .collect();
                    let copy_name = next_copy_name(&existing_names, trimmed_name);
                    let saved = RulePreset {
                        id: generate_unique_user_id(&used_ids),
                        name: copy_name,
                        description: candidate.description,
                        favorite: candidate.favorite,
                        rules: candidate.rules,
                    };
                    self.presets.push(saved.clone());
                    return Ok(SaveOutcome {
                        preset: saved,
                        overwritten: false,
                        renamed_from: Some(trimmed_name.to_owned()),
                    });
                }
            }
        }

        let used_ids: HashSet<String> = self
            .presets
            .iter()
            .map(|preset| normalize_key(&preset.id))
            .collect();
        let saved = RulePreset {
            id: generate_unique_user_id(&used_ids),
            name: candidate.name,
            description: candidate.description,
            favorite: candidate.favorite,
            rules: candidate.rules,
        };
        self.presets.push(saved.clone());
        Ok(SaveOutcome {
            preset: saved,
            overwritten: false,
            renamed_from: None,
        })
    }

    pub fn rename_user_preset(
        &mut self,
        id: &str,
        new_name: &str,
        new_description: &str,
    ) -> Result<RulePreset, PresetError> {
        let trimmed_id = id.trim();
        if is_builtin_identifier(trimmed_id) {
            return Err(PresetError::ReadOnlyBuiltin(trimmed_id.to_owned()));
        }
        let trimmed_name = new_name.trim();
        if trimmed_name.is_empty() {
            return Err(PresetError::Invalid("预设名称不能为空".into()));
        }
        let target_id = normalize_key(trimmed_id);
        let index = self
            .presets
            .iter()
            .position(|preset| normalize_key(&preset.id) == target_id)
            .ok_or_else(|| PresetError::NotFound(trimmed_id.to_owned()))?;
        let target_lower = trimmed_name.to_lowercase();
        let duplicate = self
            .presets
            .iter()
            .enumerate()
            .any(|(i, preset)| i != index && preset.name.trim().to_lowercase() == target_lower);
        if duplicate {
            return Err(PresetError::DuplicateName(trimmed_name.to_owned()));
        }
        let preset = &mut self.presets[index];
        preset.name = trimmed_name.to_owned();
        preset.description = new_description.trim().to_owned();
        Ok(preset.clone())
    }

    pub fn delete_user_preset(
        &mut self,
        query: &str,
        language: &str,
    ) -> Result<RulePreset, PresetError> {
        let entry = self.resolve(query, language)?;
        if entry.source == PresetSource::Builtin {
            return Err(PresetError::ReadOnlyBuiltin(entry.preset.id));
        }
        let target_id = normalize_key(&entry.preset.id);
        let index = self
            .presets
            .iter()
            .position(|preset| normalize_key(&preset.id) == target_id)
            .ok_or_else(|| PresetError::NotFound(query.trim().to_owned()))?;
        Ok(self.presets.remove(index))
    }

    pub fn import_as_copies(
        &mut self,
        incoming: Vec<RulePreset>,
    ) -> Result<ImportReport, PresetError> {
        if incoming.is_empty() {
            return Err(PresetError::Invalid("导入文件不包含任何预设".into()));
        }
        for preset in &incoming {
            validate_preset(preset)?;
        }

        let mut existing_lower: HashSet<String> = self
            .presets
            .iter()
            .map(|preset| normalize_key(&preset.name))
            .collect();
        let mut next_copy_indices: HashMap<String, usize> = HashMap::new();
        let mut used_ids: HashSet<String> = self
            .presets
            .iter()
            .map(|preset| normalize_key(&preset.id))
            .collect();

        let mut prepared = Vec::with_capacity(incoming.len());
        let mut items = Vec::with_capacity(incoming.len());

        for mut preset in incoming {
            let original_name = preset.name.trim().to_owned();
            let base_lower = original_name.to_lowercase();
            let next_index = next_copy_indices.entry(base_lower).or_insert(2);
            let saved_name = next_copy_name_in_set(&existing_lower, &original_name, next_index);

            let trimmed_id = preset.id.trim().to_owned();
            let id_key = normalize_key(&trimmed_id);
            let needs_fresh_id = trimmed_id.is_empty()
                || !id_key.starts_with(USER_PREFIX)
                || id_key.len() == USER_PREFIX.len()
                || is_builtin_identifier(&trimmed_id)
                || is_builtin_name(&trimmed_id)
                || used_ids.contains(&id_key)
                || existing_lower.contains(&id_key);
            existing_lower.insert(normalize_key(&saved_name));
            let assigned_id = if needs_fresh_id {
                generate_unique_user_id(&used_ids)
            } else {
                trimmed_id
            };
            used_ids.insert(normalize_key(&assigned_id));

            let regex_warning_rules = collect_regex_warnings(&preset);
            let rule_count = preset.rules.len();

            preset.id = assigned_id.clone();
            preset.name = saved_name.clone();
            preset.description = preset.description.trim().to_owned();

            items.push(ImportedPresetItem {
                id: assigned_id,
                original_name,
                saved_name,
                rule_count,
                regex_warning_rules,
            });
            prepared.push(preset);
        }

        self.presets.extend(prepared);
        Ok(ImportReport { items })
    }
}

fn from_value(value: Value) -> Result<PresetStore, PresetError> {
    let fields = value
        .as_object()
        .ok_or_else(|| PresetError::Invalid("预设文件根节点必须是 JSON 对象".into()))?;
    let mut store = PresetStore::default();
    let mut legacy = serde_json::Map::new();

    for (key, value) in fields {
        match key.as_str() {
            "version" => {
                let version: u32 = serde_json::from_value(value.clone())?;
                store.version = version;
            }
            "favorite_builtins" => {
                let raw: Vec<String> = serde_json::from_value(value.clone())?;
                let mut seen = HashSet::new();
                store.favorite_builtins = raw
                    .into_iter()
                    .filter(|item| seen.insert(normalize_key(item)))
                    .collect();
            }
            "presets" => {
                let presets: Vec<RulePreset> = serde_json::from_value(value.clone())?;
                store.presets = presets;
            }
            _ => {
                legacy.insert(key.clone(), value.clone());
            }
        }
    }

    store.legacy_values = legacy;
    Ok(store)
}

fn document_value(store: &PresetStore) -> Result<Value, PresetError> {
    let mut value = serde_json::to_value(store)?;
    if let Some(object) = value.as_object_mut() {
        for (key, legacy) in &store.legacy_values {
            object.entry(key.clone()).or_insert_with(|| legacy.clone());
        }
    }
    Ok(value)
}

fn serialize_store_bytes(store: &PresetStore) -> Result<Vec<u8>, PresetError> {
    let mut json = serde_json::to_string_pretty(&document_value(store)?)?;
    json.push('\n');
    Ok(json.into_bytes())
}

fn parse_store_bytes(bytes: &[u8]) -> Result<PresetStore, PresetError> {
    let text = std::str::from_utf8(strip_utf8_bom(bytes))
        .map_err(|error| PresetError::Invalid(format!("预设文件不是有效的 UTF-8 文本: {error}")))?;
    let value: Value = serde_json::from_str(text)?;
    let store = from_value(value)?;
    for preset in &store.presets {
        validate_preset(preset)?;
    }
    Ok(store)
}

pub fn try_load() -> Result<PresetStore, PresetError> {
    try_load_from(&presets_path())
}

pub fn try_load_from(path: &Path) -> Result<PresetStore, PresetError> {
    if !path.exists() {
        crate::debug_event!(
            "core.presets",
            "load status=missing path={:?}",
            path.display()
        );
        return Ok(PresetStore::default());
    }
    let _lock = lock_json_file(path)?;
    load_unlocked(path)
}

fn load_unlocked(path: &Path) -> Result<PresetStore, PresetError> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            crate::debug_event!(
                "core.presets",
                "load status=missing path={:?}",
                path.display()
            );
            return Ok(PresetStore::default());
        }
        Err(error) => {
            crate::debug_warn!(
                "core.presets",
                "load status=io_error path={:?} err={}",
                path.display(),
                error
            );
            return Err(error.into());
        }
    };

    match parse_store_bytes(&bytes) {
        Ok(mut store) => {
            store.loaded_state = LoadedState::Bytes(bytes);
            crate::debug_event!(
                "core.presets",
                "load status=loaded path={:?} version={} user_presets={} favorite_builtins={}",
                path.display(),
                store.version,
                store.presets.len(),
                store.favorite_builtins.len()
            );
            Ok(store)
        }
        Err(error) => {
            let backup = corrupt_backup_path(path);
            fs::rename(path, &backup)?;
            crate::debug_warn!(
                "core.presets",
                "load status=corrupt_backed_up path={:?} backup={:?} err={}",
                path.display(),
                backup.display(),
                error
            );
            Ok(PresetStore::default())
        }
    }
}

pub fn commit(store: PresetStore, write_prev_backup: bool) -> Result<PresetStore, PresetError> {
    commit_at(store, &presets_path(), write_prev_backup)
}

pub fn commit_at(
    mut store: PresetStore,
    path: &Path,
    write_prev_backup: bool,
) -> Result<PresetStore, PresetError> {
    let _lock = lock_json_file(path)?;
    let current_on_disk = match fs::read(path) {
        Ok(bytes) => LoadedState::Bytes(bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => LoadedState::Missing,
        Err(error) => return Err(error.into()),
    };
    if current_on_disk != store.loaded_state {
        crate::debug_warn!(
            "core.presets",
            "commit_at status=external_change path={:?}",
            path.display()
        );
        return Err(PresetError::ExternalChange);
    }

    for preset in &store.presets {
        validate_preset(preset)?;
    }

    let new_bytes = serialize_store_bytes(&store)?;
    if write_prev_backup {
        let prev_bytes = match &current_on_disk {
            LoadedState::Bytes(bytes) => bytes.clone(),
            LoadedState::Missing => serialize_store_bytes(&PresetStore::default())?,
        };
        write_bytes_atomically(
            &previous_backup_path(path),
            ".onomedit-presets-prev-",
            &prev_bytes,
        )?;
    }
    write_bytes_atomically(path, ".onomedit-presets-", &new_bytes)?;
    store.loaded_state = LoadedState::Bytes(new_bytes);
    crate::debug_event!(
        "core.presets",
        "commit_at status=ok path={:?} user_presets={} write_prev_backup={}",
        path.display(),
        store.presets.len(),
        write_prev_backup
    );
    Ok(store)
}

pub fn has_previous_backup(path: &Path) -> bool {
    let prev_path = previous_backup_path(path);
    let Ok(prev_bytes) = fs::read(&prev_path) else {
        return false;
    };
    if prev_bytes.is_empty() {
        return false;
    }
    let Ok(parsed) = parse_store_bytes(&prev_bytes) else {
        return false;
    };
    if parsed
        .presets
        .iter()
        .any(|preset| validate_preset(preset).is_err())
    {
        return false;
    }
    match fs::read(path) {
        Ok(current_bytes) => prev_bytes != current_bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => true,
        Err(_) => false,
    }
}

pub fn restore_previous() -> Result<PresetStore, PresetError> {
    restore_previous_at(&presets_path())
}

pub fn restore_previous_at(path: &Path) -> Result<PresetStore, PresetError> {
    let _lock = lock_json_file(path)?;
    let prev_path = previous_backup_path(path);
    let prev_bytes = match fs::read(&prev_path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(PresetError::NoPreviousBackup);
        }
        Err(error) => return Err(error.into()),
    };

    let mut restored = parse_store_bytes(&prev_bytes).map_err(|_| PresetError::NoPreviousBackup)?;
    for preset in &restored.presets {
        if validate_preset(preset).is_err() {
            return Err(PresetError::NoPreviousBackup);
        }
    }

    let (current_exists, current_bytes) = match fs::read(path) {
        Ok(bytes) => (true, bytes),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            (false, serialize_store_bytes(&PresetStore::default())?)
        }
        Err(error) => return Err(error.into()),
    };
    if current_exists && prev_bytes == current_bytes {
        return Err(PresetError::NoPreviousBackup);
    }

    write_bytes_atomically(&prev_path, ".onomedit-presets-prev-", &current_bytes)?;
    write_bytes_atomically(path, ".onomedit-presets-", &prev_bytes)?;
    restored.loaded_state = LoadedState::Bytes(prev_bytes);
    crate::debug_event!(
        "core.presets",
        "restore_previous_at status=ok path={:?} user_presets={}",
        path.display(),
        restored.presets.len()
    );
    Ok(restored)
}

#[derive(Serialize)]
struct ExportBundle<'a> {
    version: u32,
    presets: &'a [RulePreset],
}

pub fn export_bundle_json(presets: &[RulePreset]) -> Result<String, PresetError> {
    let mut json = serde_json::to_string_pretty(&ExportBundle {
        version: PRESET_STORE_VERSION,
        presets,
    })?;
    json.push('\n');
    Ok(json)
}

pub fn export_to_file(path: &Path, presets: &[RulePreset]) -> Result<(), PresetError> {
    let json = export_bundle_json(presets)?;
    write_bytes_atomically(path, ".onomedit-presets-export-", json.as_bytes())?;
    Ok(())
}

pub fn parse_import_bytes(
    bytes: &[u8],
    fallback_name: &str,
) -> Result<Vec<RulePreset>, PresetError> {
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(PresetError::ImportTooLarge {
            actual: bytes.len(),
            max: MAX_IMPORT_BYTES,
        });
    }
    let text = std::str::from_utf8(strip_utf8_bom(bytes))
        .map_err(|error| PresetError::Invalid(format!("导入文件不是有效的 UTF-8 文本: {error}")))?;
    let root: Value = serde_json::from_str(text)?;
    let fallback = fallback_name.trim();
    let fallback = if fallback.is_empty() {
        DEFAULT_IMPORT_FALLBACK_NAME
    } else {
        fallback
    };

    match root {
        Value::Object(ref map) if map.contains_key("presets") => {
            let raw_presets = map
                .get("presets")
                .and_then(Value::as_array)
                .ok_or_else(|| PresetError::Invalid("presets 字段必须是 JSON 数组".into()))?;
            if raw_presets.is_empty() {
                return Err(PresetError::Invalid("导入文件不包含任何预设".into()));
            }
            let mut parsed = Vec::with_capacity(raw_presets.len());
            for item in raw_presets {
                let mut preset: RulePreset = serde_json::from_value(item.clone())?;
                if preset.name.trim().is_empty() {
                    preset.name = fallback.to_owned();
                } else {
                    preset.name = preset.name.trim().to_owned();
                }
                preset.description = preset.description.trim().to_owned();
                validate_preset(&preset)?;
                parsed.push(preset);
            }
            Ok(parsed)
        }
        Value::Object(ref map) if map.contains_key("rules") => {
            if !map.get("rules").is_some_and(Value::is_array) {
                return Err(PresetError::Invalid("rules 字段必须是 JSON 数组".into()));
            }
            let mut preset: RulePreset = serde_json::from_value(root)?;
            if preset.name.trim().is_empty() {
                preset.name = fallback.to_owned();
            } else {
                preset.name = preset.name.trim().to_owned();
            }
            preset.description = preset.description.trim().to_owned();
            validate_preset(&preset)?;
            Ok(vec![preset])
        }
        Value::Array(ref items) => {
            if items.is_empty() {
                return Err(PresetError::Invalid("导入的规则数组不能为空".into()));
            }
            let rules: Vec<Rule> = serde_json::from_value(root)?;
            let preset = RulePreset {
                id: String::new(),
                name: fallback.to_owned(),
                description: String::new(),
                favorite: false,
                rules,
            };
            validate_preset(&preset)?;
            Ok(vec![preset])
        }
        _ => Err(PresetError::Invalid(
            "无法识别的预设导入格式，需要包含 presets 或 rules 的 JSON 对象或规则数组".into(),
        )),
    }
}

pub fn import_from_file(
    store: &mut PresetStore,
    file_path: &Path,
) -> Result<ImportReport, PresetError> {
    let file = fs::File::open(file_path)?;
    let mut bytes = Vec::new();
    file.take((MAX_IMPORT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_IMPORT_BYTES {
        return Err(PresetError::ImportTooLarge {
            actual: bytes.len(),
            max: MAX_IMPORT_BYTES,
        });
    }
    let fallback_name = file_path
        .file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default();
    let parsed = parse_import_bytes(&bytes, &fallback_name)?;
    store.import_as_copies(parsed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_rule(find: &str, replace: &str) -> Rule {
        Rule {
            scope: PathType::Stem,
            kind: "replace".into(),
            find: find.into(),
            replace: replace.into(),
            enabled: true,
            ..Rule::default()
        }
    }

    #[test]
    fn builtins_are_valid_localized_and_resolvable() {
        assert_eq!(builtin_preset_ids().len(), 12);

        let zh = builtin_presets("zh-CN");
        let en = builtin_presets("en-US");
        assert_eq!(zh.len(), 12);
        assert_eq!(en.len(), 12);

        for (index, (zh_preset, en_preset)) in zh.iter().zip(&en).enumerate() {
            assert_eq!(zh_preset.id, builtin_preset_ids()[index]);
            assert_eq!(en_preset.id, builtin_preset_ids()[index]);
            assert!(validate_preset(zh_preset).is_ok(), "{}", zh_preset.id);
            assert!(validate_preset(en_preset).is_ok(), "{}", en_preset.id);
            assert!(
                collect_regex_warnings(zh_preset).is_empty(),
                "{}",
                zh_preset.id
            );
            assert_ne!(zh_preset.name, en_preset.name);
            assert_ne!(zh_preset.description, en_preset.description);
        }

        // Verify built-in rules perform expected transformations.
        let space_lower = &zh[0];
        let mut text = "My Photo Final".to_owned();
        for rule in &space_lower.rules {
            text = rules::apply(&text, rule);
        }
        assert_eq!(text, "my-photo-final");
        assert_eq!(rules::apply("JPG", &zh[1].rules[0]), "jpg");
        assert_eq!(
            rules::apply("hello%20world", &zh[2].rules[0]),
            "hello world"
        );
        assert_eq!(rules::apply("ＡＢＣ１２３", &zh[3].rules[0]), "ABC123");
        let mut ws = "  foo   bar\t baz  ".to_owned();
        for rule in &zh[4].rules {
            ws = rules::apply(&ws, rule);
        }
        assert_eq!(ws, "foo bar baz");

        let mut store = PresetStore::default();
        // Resolve by full ID, short slug, zh name, en name regardless of active language.
        let by_id = store
            .resolve("BUILTIN.SPACE_TO_HYPHEN_LOWER", "en-US")
            .unwrap();
        assert_eq!(by_id.source, PresetSource::Builtin);
        assert_eq!(by_id.preset.name, "Spaces to hyphens & lowercase");

        let by_slug = store.resolve("space_to_hyphen_lower", "zh-CN").unwrap();
        assert_eq!(by_slug.preset.id, "builtin.space_to_hyphen_lower");
        assert_eq!(by_slug.preset.name, "空格转连字符并小写");

        let by_zh = store.resolve("扩展名统一小写", "en-US").unwrap();
        assert_eq!(by_zh.preset.id, "builtin.lowercase_ext");
        assert_eq!(by_zh.preset.name, "Lowercase extension");

        let by_en = store.resolve("url percent-decode", "zh-CN").unwrap();
        assert_eq!(by_en.preset.id, "builtin.url_decode");
        assert_eq!(by_en.preset.name, "URL 百分号解码");

        assert!(matches!(
            store.resolve("   ", "zh-CN"),
            Err(PresetError::NotFound(_))
        ));
        assert!(matches!(
            store.resolve("does_not_exist", "zh-CN"),
            Err(PresetError::NotFound(_))
        ));

        // Ambiguous name resolution when a user preset shares a built-in preset name.
        store
            .save_user_preset(
                "Lowercase extension",
                "custom",
                vec![sample_rule("a", "b")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap();
        assert!(matches!(
            store.resolve("Lowercase extension", "en-US"),
            Err(PresetError::Ambiguous(_))
        ));
        // Full ID still resolves unambiguously.
        assert_eq!(
            store
                .resolve("builtin.lowercase_ext", "en-US")
                .unwrap()
                .source,
            PresetSource::Builtin
        );
    }

    #[test]
    fn missing_file_loads_empty_without_creating_presets_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rule_presets.json");

        let store = try_load_from(&path).unwrap();
        assert_eq!(store.version, PRESET_STORE_VERSION);
        assert!(store.presets.is_empty());
        assert!(store.favorite_builtins.is_empty());
        assert_eq!(store.loaded_state, LoadedState::Missing);
        assert!(
            !path.exists(),
            "loading missing presets store must not create rule_presets.json"
        );
    }

    #[test]
    fn user_preset_save_policies_rename_and_delete() {
        let mut store = PresetStore::default();
        let first = store
            .save_user_preset(
                "  Photo Cleanup  ",
                "  remove prefix  ",
                vec![sample_rule("IMG_", "")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap();
        assert!(!first.overwritten);
        assert_eq!(first.renamed_from, None);
        assert!(first.preset.id.starts_with(USER_PREFIX));
        assert_eq!(first.preset.name, "Photo Cleanup");
        assert_eq!(first.preset.description, "remove prefix");

        // Reject duplicate (case-insensitive).
        let rejected = store.save_user_preset(
            "photo cleanup",
            "other",
            vec![sample_rule("x", "y")],
            true,
            DuplicatePolicy::Reject,
        );
        assert!(matches!(rejected, Err(PresetError::DuplicateName(_))));

        // Overwrite keeps the existing ID.
        let overwritten = store
            .save_user_preset(
                "Photo Cleanup",
                "updated",
                vec![sample_rule("DSC_", "")],
                true,
                DuplicatePolicy::Overwrite,
            )
            .unwrap();
        assert!(overwritten.overwritten);
        assert_eq!(overwritten.renamed_from, None);
        assert_eq!(overwritten.preset.id, first.preset.id);
        assert_eq!(overwritten.preset.description, "updated");
        assert!(overwritten.preset.favorite);
        assert_eq!(store.presets.len(), 1);

        // SaveCopy generates (2) and (3).
        let copy2 = store
            .save_user_preset(
                "Photo Cleanup",
                "copy 2",
                vec![sample_rule("a", "b")],
                false,
                DuplicatePolicy::SaveCopy,
            )
            .unwrap();
        assert!(!copy2.overwritten);
        assert_eq!(copy2.renamed_from.as_deref(), Some("Photo Cleanup"));
        assert_eq!(copy2.preset.name, "Photo Cleanup (2)");
        assert_ne!(copy2.preset.id, first.preset.id);

        let copy3 = store
            .save_user_preset(
                "photo cleanup",
                "copy 3",
                vec![sample_rule("c", "d")],
                false,
                DuplicatePolicy::SaveCopy,
            )
            .unwrap();
        assert_eq!(copy3.preset.name, "photo cleanup (3)");
        assert_eq!(store.presets.len(), 3);

        // Rename validations.
        assert!(matches!(
            store.rename_user_preset("builtin.url_decode", "New", ""),
            Err(PresetError::ReadOnlyBuiltin(_))
        ));
        assert!(matches!(
            store.rename_user_preset(&copy2.preset.id, "   ", ""),
            Err(PresetError::Invalid(_))
        ));
        assert!(matches!(
            store.rename_user_preset(&copy2.preset.id, "PHOTO CLEANUP", ""),
            Err(PresetError::DuplicateName(_))
        ));
        let renamed = store
            .rename_user_preset(&copy2.preset.id, "Renamed Cleanup", "new desc")
            .unwrap();
        assert_eq!(renamed.name, "Renamed Cleanup");
        assert_eq!(renamed.description, "new desc");

        // Delete rejects built-ins and deletes user presets.
        assert!(matches!(
            store.delete_user_preset("builtin.url_decode", "zh-CN"),
            Err(PresetError::ReadOnlyBuiltin(_))
        ));
        assert!(matches!(
            store.delete_user_preset("URL 百分号解码", "zh-CN"),
            Err(PresetError::ReadOnlyBuiltin(_))
        ));
        let deleted = store
            .delete_user_preset("Renamed Cleanup", "zh-CN")
            .unwrap();
        assert_eq!(deleted.id, copy2.preset.id);
        assert_eq!(store.presets.len(), 2);
    }

    #[test]
    fn favorite_set_and_toggle_for_builtin_and_user_presets() {
        let mut store = PresetStore::default();
        let saved = store
            .save_user_preset(
                "My Preset",
                "",
                vec![sample_rule("a", "b")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap()
            .preset;

        // Built-in favorite is idempotent.
        let fav1 = store.set_favorite("url_decode", true, "zh-CN").unwrap();
        assert!(fav1.preset.favorite);
        let fav2 = store
            .set_favorite("builtin.url_decode", true, "en-US")
            .unwrap();
        assert!(fav2.preset.favorite);
        assert_eq!(store.favorite_builtins.len(), 1);
        assert!(store.is_favorite("builtin.url_decode"));
        assert!(
            store
                .all_entries("zh-CN")
                .iter()
                .find(|entry| entry.preset.id == "builtin.url_decode")
                .unwrap()
                .preset
                .favorite
        );

        let toggled_off = store
            .toggle_favorite("builtin.url_decode", "zh-CN")
            .unwrap();
        assert!(!toggled_off.preset.favorite);
        assert!(!store.is_favorite("builtin.url_decode"));
        assert!(store.favorite_builtins.is_empty());

        // User preset favorite toggle and idempotent set.
        let toggled_on = store.toggle_favorite(&saved.id, "zh-CN").unwrap();
        assert!(toggled_on.preset.favorite);
        assert!(store.is_favorite(&saved.id));

        let still_on = store.set_favorite("My Preset", true, "en-US").unwrap();
        assert!(still_on.preset.favorite);

        let off = store.set_favorite(&saved.id, false, "en-US").unwrap();
        assert!(!off.preset.favorite);
        assert!(!store.is_favorite(&saved.id));
    }

    #[test]
    fn bom_unknown_fields_corrupt_backup_and_external_change_protection() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rule_presets.json");

        // BOM + unknown top-level key preservation.
        let bom_json = "\u{feff}{\"version\":1,\"future_flag\":{\"nested\":42},\"favorite_builtins\":[\"builtin.url_decode\",\"builtin.url_decode\"],\"presets\":[]}\n";
        fs::write(&path, bom_json.as_bytes()).unwrap();

        let mut loaded = try_load_from(&path).unwrap();
        assert!(!corrupt_backup_path(&path).exists());
        assert_eq!(loaded.favorite_builtins, vec!["builtin.url_decode"]);
        assert_eq!(loaded.legacy_values["future_flag"]["nested"], 42);

        loaded
            .save_user_preset(
                "Saved",
                "",
                vec![sample_rule(" ", "_")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap();
        let committed = commit_at(loaded, &path, false).unwrap();
        assert_eq!(committed.presets.len(), 1);
        let on_disk: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(on_disk["future_flag"]["nested"], 42);

        // External change rejection.
        let mut stale = try_load_from(&path).unwrap();
        let mut other = try_load_from(&path).unwrap();
        other
            .set_favorite("builtin.lowercase_ext", true, "zh-CN")
            .unwrap();
        commit_at(other, &path, false).unwrap();
        let before = fs::read(&path).unwrap();

        stale
            .set_favorite("builtin.seq_suffix", true, "zh-CN")
            .unwrap();
        assert!(matches!(
            commit_at(stale, &path, false),
            Err(PresetError::ExternalChange)
        ));
        assert_eq!(fs::read(&path).unwrap(), before);

        // Corrupt JSON is backed up to .bak and returns clean default store.
        fs::write(&path, "{not valid json").unwrap();
        let recovered = try_load_from(&path).unwrap();
        assert!(recovered.presets.is_empty());
        assert_eq!(recovered.loaded_state, LoadedState::Missing);
        assert!(corrupt_backup_path(&path).exists());
        assert!(!path.exists());

        // Semantically invalid preset store (e.g. empty rules) also triggers .bak recovery.
        let _ = fs::remove_file(corrupt_backup_path(&path));
        fs::write(
            &path,
            r#"{"version":1,"presets":[{"id":"user.bad","name":"Empty","rules":[]}]}"#,
        )
        .unwrap();
        let recovered_semantic = try_load_from(&path).unwrap();
        assert!(recovered_semantic.presets.is_empty());
        assert_eq!(recovered_semantic.loaded_state, LoadedState::Missing);
        assert!(corrupt_backup_path(&path).exists());
        assert!(!path.exists());

        // Missing file does not create a lock file or directory on read-only load.
        let fresh_dir = tempfile::tempdir().unwrap();
        let missing_path = fresh_dir.path().join("nested").join("rule_presets.json");
        let empty = try_load_from(&missing_path).unwrap();
        assert!(empty.presets.is_empty());
        assert!(!missing_path.exists());
        assert!(!missing_path.with_extension("json.lock").exists());
        assert!(!fresh_dir.path().join("nested").exists());
    }

    #[test]
    fn prev_backup_and_rollback_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("rule_presets.json");

        assert!(!has_previous_backup(&path));
        assert!(matches!(
            restore_previous_at(&path),
            Err(PresetError::NoPreviousBackup)
        ));

        // First commit with prev backup when file did not exist yet.
        let mut store = try_load_from(&path).unwrap();
        store
            .save_user_preset(
                "First",
                "v1",
                vec![sample_rule("a", "b")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap();
        let committed = commit_at(store, &path, true).unwrap();
        assert_eq!(committed.presets.len(), 1);
        assert!(has_previous_backup(&path));

        // Rollback restores empty store; previous state moves to .prev so rollback toggles back.
        let rolled_back = restore_previous_at(&path).unwrap();
        assert!(rolled_back.presets.is_empty());
        assert!(has_previous_backup(&path));

        let toggled_back = restore_previous_at(&path).unwrap();
        assert_eq!(toggled_back.presets.len(), 1);
        assert_eq!(toggled_back.presets[0].name, "First");

        // Destructive update with prev backup and rollback.
        let mut updated = toggled_back;
        updated.delete_user_preset("First", "zh-CN").unwrap();
        commit_at(updated, &path, true).unwrap();
        assert!(try_load_from(&path).unwrap().presets.is_empty());

        let restored = restore_previous_at(&path).unwrap();
        assert_eq!(restored.presets.len(), 1);
        assert_eq!(restored.presets[0].name, "First");

        // Corrupt .prev reports no previous backup.
        fs::write(previous_backup_path(&path), "{broken").unwrap();
        assert!(!has_previous_backup(&path));
        assert!(matches!(
            restore_previous_at(&path),
            Err(PresetError::NoPreviousBackup)
        ));
    }

    #[test]
    fn import_all_three_shapes_validation_limits_warnings_and_copies() {
        let dir = tempfile::tempdir().unwrap();
        let mut store = PresetStore::default();
        let existing = store
            .save_user_preset(
                "Shared Name",
                "orig",
                vec![sample_rule("a", "b")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap()
            .preset;

        // 1. Bundle with BOM, colliding ID, builtin ID, duplicate names, and regex warnings.
        let bundle = format!(
            "\u{feff}{{\"version\":1,\"presets\":[\
                {{\"id\":\"{}\",\"name\":\"Shared Name\",\"favorite\":true,\"rules\":[{{\"scope\":\"stem\",\"kind\":\"regex\",\"find\":\"(\",\"replace\":\"\"}}]}},\
                {{\"id\":\"builtin.url_decode\",\"name\":\"Shared Name\",\"rules\":[{{\"scope\":\"stem\",\"kind\":\"replace\",\"find\":\"x\",\"replace\":\"y\",\"condition\":\"[\"}}]}},\
                {{\"id\":\"\",\"name\":\"\",\"rules\":[{{\"scope\":\"ext\",\"kind\":\"convert\",\"convert\":\"lower\"}}]}}\
            ]}}",
            existing.id
        );
        let parsed = parse_import_bytes(bundle.as_bytes(), "bundle_fallback").unwrap();
        let report = store.import_as_copies(parsed).unwrap();
        assert_eq!(report.items.len(), 3);

        assert_eq!(report.items[0].original_name, "Shared Name");
        assert_eq!(report.items[0].saved_name, "Shared Name (2)");
        assert_ne!(report.items[0].id, existing.id);
        assert!(report.items[0].id.starts_with(USER_PREFIX));
        assert_eq!(report.items[0].rule_count, 1);
        assert_eq!(report.items[0].regex_warning_rules, vec![1]);

        assert_eq!(report.items[1].original_name, "Shared Name");
        assert_eq!(report.items[1].saved_name, "Shared Name (3)");
        assert!(report.items[1].id.starts_with(USER_PREFIX));
        assert_eq!(report.items[1].regex_warning_rules, vec![1]);

        assert_eq!(report.items[2].original_name, "bundle_fallback");
        assert_eq!(report.items[2].saved_name, "bundle_fallback");
        assert!(report.items[2].regex_warning_rules.is_empty());

        // Existing preset was not overwritten, and imported favorite flag was preserved.
        assert_eq!(store.presets[0], existing);
        assert!(store.presets[1].favorite);
        assert!(!store.presets[2].favorite);

        // 2. Single preset object shape from file (blank name uses file stem).
        let single_path = dir.path().join("camera_rules.json");
        fs::write(
            &single_path,
            r#"{"description":"from camera","rules":[{"scope":"stem","kind":"replace","find":"IMG_","replace":""}]}"#,
        )
        .unwrap();
        let single_report = import_from_file(&mut store, &single_path).unwrap();
        assert_eq!(single_report.items.len(), 1);
        assert_eq!(single_report.items[0].saved_name, "camera_rules");

        // 3. Bare auto_rules array shape from file.
        let bare_path = dir.path().join("legacy_auto_rules.json");
        fs::write(
            &bare_path,
            r#"[{"scope":"stem","kind":"convert","convert":"lower"}]"#,
        )
        .unwrap();
        let bare_report = import_from_file(&mut store, &bare_path).unwrap();
        assert_eq!(bare_report.items.len(), 1);
        assert_eq!(bare_report.items[0].saved_name, "legacy_auto_rules");

        // Invalid rules / shapes leave store untouched.
        let before = store.presets.clone();
        for bad in [
            "[]",
            r#"{"presets":[]}"#,
            r#"{"rules":[]}"#,
            r#"{"hello":"world"}"#,
            "42",
            r#"[{"kind":"unknown_kind"}]"#,
            r#"{"presets":[{"name":"Ok","rules":[{"kind":"replace"}]},{"name":"Bad","rules":[{"insert_at":"middle"}]}]}"#,
        ] {
            assert!(
                parse_import_bytes(bad.as_bytes(), "fallback").is_err(),
                "expected error for {bad}"
            );
        }
        assert_eq!(store.presets, before);

        // Atomicity when import_as_copies receives a batch with an invalid second item.
        let invalid_batch = vec![
            RulePreset {
                name: "Valid One".into(),
                rules: vec![sample_rule("a", "b")],
                ..RulePreset::default()
            },
            RulePreset {
                name: "Invalid Two".into(),
                rules: vec![Rule {
                    kind: "bogus".into(),
                    ..Rule::default()
                }],
                ..RulePreset::default()
            },
        ];
        assert!(store.import_as_copies(invalid_batch).is_err());
        assert_eq!(store.presets, before);

        // > 1 MiB rejection in both parse_import_bytes and import_from_file.
        let oversized = vec![b' '; MAX_IMPORT_BYTES + 1];
        assert!(matches!(
            parse_import_bytes(&oversized, "big"),
            Err(PresetError::ImportTooLarge { actual, max })
                if actual == MAX_IMPORT_BYTES + 1 && max == MAX_IMPORT_BYTES
        ));
        let big_path = dir.path().join("too_big.json");
        fs::write(&big_path, &oversized).unwrap();
        assert!(matches!(
            import_from_file(&mut store, &big_path),
            Err(PresetError::ImportTooLarge { actual, max })
                if actual == MAX_IMPORT_BYTES + 1 && max == MAX_IMPORT_BYTES
        ));
    }

    #[test]
    fn export_bundle_round_trip_and_apply_preset_rules() {
        let dir = tempfile::tempdir().unwrap();
        let export_path = dir.path().join("exported.json");

        let presets = vec![RulePreset {
            id: "user.export-1".into(),
            name: "Exported".into(),
            description: "round trip".into(),
            favorite: true,
            rules: vec![sample_rule(" ", "-")],
        }];

        let json = export_bundle_json(&presets).unwrap();
        assert!(json.ends_with('\n'));
        export_to_file(&export_path, &presets).unwrap();

        let mut target = PresetStore::default();
        let report = import_from_file(&mut target, &export_path).unwrap();
        assert_eq!(report.items.len(), 1);
        assert_eq!(target.presets[0].id, "user.export-1");
        assert_eq!(target.presets[0].name, "Exported");
        assert_eq!(target.presets[0].description, "round trip");
        assert!(target.presets[0].favorite);
        assert_eq!(target.presets[0].rules, presets[0].rules);

        let current = vec![sample_rule("old", "new")];
        let preset_rules = vec![sample_rule("a", "b"), sample_rule("c", "d")];
        assert_eq!(
            apply_preset_rules(&current, &preset_rules, true),
            preset_rules
        );
        let appended = apply_preset_rules(&current, &preset_rules, false);
        assert_eq!(appended.len(), 3);
        assert_eq!(appended[0], current[0]);
        assert_eq!(appended[1..], preset_rules[..]);
    }

    #[test]
    fn import_as_copies_handles_many_duplicate_names_in_linear_time() {
        let mut store = PresetStore::default();
        let incoming: Vec<RulePreset> = (0..2_000)
            .map(|_| RulePreset {
                name: "foo".into(),
                rules: vec![sample_rule("a", "b")],
                ..RulePreset::default()
            })
            .collect();

        let report = store.import_as_copies(incoming).unwrap();
        assert_eq!(report.items.len(), 2_000);
        assert_eq!(report.items[0].saved_name, "foo");
        assert_eq!(report.items[1].saved_name, "foo (2)");
        assert_eq!(report.items[2].saved_name, "foo (3)");
        assert_eq!(report.items[1_999].saved_name, "foo (2000)");
        assert_eq!(store.presets.len(), 2_000);

        let existing: Vec<String> = store.presets.iter().map(|p| p.name.clone()).collect();
        assert_eq!(next_copy_name(&existing, "FOO"), "FOO (2001)");
    }

    #[test]
    fn unicode_case_folding_is_consistent_across_id_operations_and_imports() {
        let mut store = PresetStore::default();
        let report = store
            .import_as_copies(vec![
                RulePreset {
                    id: "user.Ä".into(),
                    name: "Alpha".into(),
                    rules: vec![sample_rule("a", "b")],
                    ..RulePreset::default()
                },
                RulePreset {
                    id: "user.ä".into(),
                    name: "Beta".into(),
                    rules: vec![sample_rule("c", "d")],
                    ..RulePreset::default()
                },
            ])
            .unwrap();

        assert_eq!(report.items.len(), 2);
        assert_eq!(report.items[0].id, "user.Ä");
        assert_ne!(report.items[1].id, "user.ä");
        assert_ne!(report.items[1].id, "user.Ä");
        assert!(report.items[1].id.starts_with(USER_PREFIX));

        let resolved = store.resolve("user.ä", "en-US").unwrap();
        assert_eq!(resolved.preset.id, "user.Ä");
        assert_eq!(resolved.preset.name, "Alpha");

        let fav = store.set_favorite("user.ä", true, "en-US").unwrap();
        assert!(fav.preset.favorite);
        assert!(store.is_favorite("user.ä"));
        assert!(store.is_favorite("USER.Ä"));

        let renamed = store
            .rename_user_preset("user.ä", "Alpha Renamed", "updated")
            .unwrap();
        assert_eq!(renamed.id, "user.Ä");
        assert_eq!(renamed.name, "Alpha Renamed");

        let deleted = store.delete_user_preset("user.ä", "en-US").unwrap();
        assert_eq!(deleted.id, "user.Ä");
        assert_eq!(store.presets.len(), 1);
        assert_eq!(store.presets[0].name, "Beta");
    }

    #[test]
    fn import_sanitizes_ids_attempting_to_shadow_builtins_or_existing_names() {
        let mut store = PresetStore::default();
        let existing = store
            .save_user_preset(
                "user.ExistingName",
                "orig",
                vec![sample_rule("a", "b")],
                false,
                DuplicatePolicy::Reject,
            )
            .unwrap()
            .preset;

        let report = store
            .import_as_copies(vec![
                RulePreset {
                    id: "Lowercase extension".into(),
                    name: "Shadow EN".into(),
                    rules: vec![sample_rule("x", "y")],
                    ..RulePreset::default()
                },
                RulePreset {
                    id: "扩展名统一小写".into(),
                    name: "Shadow ZH Exact".into(),
                    rules: vec![sample_rule("x", "y")],
                    ..RulePreset::default()
                },
                RulePreset {
                    id: "扩展名小写".into(),
                    name: "Shadow ZH Short".into(),
                    rules: vec![sample_rule("x", "y")],
                    ..RulePreset::default()
                },
                RulePreset {
                    id: "url_decode".into(),
                    name: "Shadow Slug".into(),
                    rules: vec![sample_rule("x", "y")],
                    ..RulePreset::default()
                },
                RulePreset {
                    id: "user.".into(),
                    name: "Empty Suffix".into(),
                    rules: vec![sample_rule("x", "y")],
                    ..RulePreset::default()
                },
                RulePreset {
                    id: "user.existingname".into(),
                    name: "Shadow User Name".into(),
                    rules: vec![sample_rule("x", "y")],
                    ..RulePreset::default()
                },
            ])
            .unwrap();

        assert_eq!(report.items.len(), 6);
        for item in &report.items {
            assert!(item.id.starts_with(USER_PREFIX), "{}", item.id);
            assert!(item.id.len() > USER_PREFIX.len(), "{}", item.id);
        }
        assert_ne!(report.items[5].id.to_lowercase(), "user.existingname");

        assert_eq!(
            store
                .resolve("Lowercase extension", "en-US")
                .unwrap()
                .source,
            PresetSource::Builtin
        );
        assert_eq!(
            store.resolve("扩展名统一小写", "zh-CN").unwrap().source,
            PresetSource::Builtin
        );
        assert_eq!(
            store.resolve("url_decode", "en-US").unwrap().source,
            PresetSource::Builtin
        );
        assert_eq!(
            store
                .resolve("user.existingname", "en-US")
                .unwrap()
                .preset
                .id,
            existing.id
        );
    }
}
