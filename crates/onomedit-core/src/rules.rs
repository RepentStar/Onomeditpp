use fancy_regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use thiserror::Error;

use crate::path::PathType;
use crate::transforms;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub scope: PathType,
    pub kind: String,
    pub find: String,
    pub replace: String,
    pub convert: String,
    pub insert: String,
    pub insert_at: String,
    pub condition: String,
    pub enabled: bool,
}

impl Default for Rule {
    fn default() -> Self {
        Self {
            scope: PathType::Name,
            kind: "replace".into(),
            find: String::new(),
            replace: String::new(),
            convert: String::new(),
            insert: String::new(),
            insert_at: "start".into(),
            condition: String::new(),
            enabled: true,
        }
    }
}

#[derive(Debug, Error)]
pub enum RuleError {
    #[error("未知规则种类: {0}")]
    UnknownKind(String),
    #[error("未知插入位置: {0}")]
    UnknownInsertPosition(String),
}

impl Rule {
    pub fn validate(&self) -> Result<(), RuleError> {
        if !matches!(
            self.kind.as_str(),
            "replace" | "replace_icase" | "regex" | "convert" | "insert" | "env"
        ) {
            return Err(RuleError::UnknownKind(self.kind.clone()));
        }
        if !matches!(self.insert_at.as_str(), "start" | "end") {
            return Err(RuleError::UnknownInsertPosition(self.insert_at.clone()));
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct CompiledRule {
    scope: PathType,
    enabled: bool,
    condition: CompiledCondition,
    action: CompiledAction,
}

#[derive(Debug)]
enum CompiledCondition {
    Always,
    Regex(Regex),
    Never,
}

#[derive(Debug)]
enum CompiledAction {
    Replace { find: String, replace: String },
    ReplaceIcase { find: Vec<char>, replace: String },
    Regex { regex: Regex, parts: Vec<Part> },
    Convert(String),
    InsertStart(String),
    InsertEnd(String),
    Noop,
}

impl CompiledRule {
    pub fn compile(rule: &Rule) -> Self {
        if !rule.enabled {
            return Self {
                scope: rule.scope,
                enabled: false,
                condition: CompiledCondition::Never,
                action: CompiledAction::Noop,
            };
        }
        let condition = if rule.condition.is_empty() {
            CompiledCondition::Always
        } else {
            compile_python_regex(&rule.condition)
                .map_or(CompiledCondition::Never, CompiledCondition::Regex)
        };
        let action = match rule.kind.as_str() {
            "replace" if !rule.find.is_empty() => CompiledAction::Replace {
                find: rule.find.clone(),
                replace: rule.replace.clone(),
            },
            "replace_icase" if !rule.find.is_empty() => CompiledAction::ReplaceIcase {
                find: rule.find.chars().collect(),
                replace: rule.replace.clone(),
            },
            "regex" if !rule.find.is_empty() => compile_python_regex(&rule.find)
                .and_then(|regex| {
                    let parts = parse_python_replacement(&rule.replace, &regex).ok()?;
                    Some(CompiledAction::Regex { regex, parts })
                })
                .unwrap_or(CompiledAction::Noop),
            "convert" => CompiledAction::Convert(rule.convert.clone()),
            "insert" if !rule.insert.is_empty() && rule.insert_at == "end" => {
                CompiledAction::InsertEnd(rule.insert.clone())
            }
            "insert" if !rule.insert.is_empty() => CompiledAction::InsertStart(rule.insert.clone()),
            _ => CompiledAction::Noop,
        };
        Self {
            scope: rule.scope,
            enabled: true,
            condition,
            action,
        }
    }

    pub fn scope(&self) -> PathType {
        self.scope
    }

    pub fn apply(&self, value: &str) -> String {
        if !self.enabled || !self.condition_matches(value) {
            return value.into();
        }
        match &self.action {
            CompiledAction::Replace { find, replace } => value.replace(find, replace),
            CompiledAction::ReplaceIcase { find, replace } => {
                replace_ignore_case(value, find, replace)
            }
            CompiledAction::Regex { regex, parts } => {
                replace_with_captures(value, regex, parts).unwrap_or_else(|| value.into())
            }
            CompiledAction::Convert(kind) => {
                transforms::apply(kind, value).unwrap_or_else(|| value.into())
            }
            CompiledAction::InsertEnd(text) => format!("{value}{text}"),
            CompiledAction::InsertStart(text) => format!("{text}{value}"),
            CompiledAction::Noop => value.into(),
        }
    }

    fn condition_matches(&self, value: &str) -> bool {
        match &self.condition {
            CompiledCondition::Always => true,
            CompiledCondition::Never => false,
            CompiledCondition::Regex(regex) => regex.is_match(value).unwrap_or(false),
        }
    }
}

pub fn compile_rules(rules: &[Rule]) -> Vec<CompiledRule> {
    rules
        .iter()
        .filter(|rule| rule.enabled)
        .map(CompiledRule::compile)
        .collect()
}

pub fn apply(value: &str, rule: &Rule) -> String {
    CompiledRule::compile(rule).apply(value)
}

pub fn is_valid_regex(pattern: &str) -> bool {
    compile_python_regex(pattern).is_some()
}

fn compile_python_regex(pattern: &str) -> Option<Regex> {
    let pattern = adapt_named_conditionals(pattern);
    let pattern = adapt_python_pattern(&pattern);
    Regex::new(&pattern).ok()
}

fn adapt_named_conditionals(pattern: &str) -> String {
    let mut names = HashMap::new();
    let mut capture_count = 0;
    let mut output = String::with_capacity(pattern.len());
    let mut index = 0;
    let mut verbose_mode = false;
    let mut verbose_stack: Vec<bool> = Vec::new();
    if let Some((flags, _)) = global_flags(pattern) {
        verbose_mode = flags.contains('x');
        let end = flags.len() + 3;
        output.push_str(&pattern[..end]);
        index = end;
    }
    while index < pattern.len() {
        let ch = pattern[index..]
            .chars()
            .next()
            .expect("valid character boundary");
        let char_len = ch.len_utf8();
        if ch == '\\' {
            output.push(ch);
            index += char_len;
            if let Some(next) = pattern[index..].chars().next() {
                output.push(next);
                index += next.len_utf8();
            }
            continue;
        }
        if verbose_mode && ch == '#' {
            let comment_end = pattern[index..]
                .find('\n')
                .map_or(pattern.len(), |offset| index + offset + 1);
            output.push_str(&pattern[index..comment_end]);
            index = comment_end;
            continue;
        }
        if ch == '[' {
            let Some(class_end) = character_class_end(&pattern[index..]) else {
                output.push_str(&pattern[index..]);
                break;
            };
            output.push_str(&pattern[index..index + class_end]);
            index += class_end;
            continue;
        }
        if ch == ')' {
            if let Some(previous) = verbose_stack.pop() {
                verbose_mode = previous;
            }
            output.push(ch);
            index += char_len;
            continue;
        }
        if ch != '(' {
            output.push(ch);
            index += char_len;
            continue;
        }
        if pattern[index..].starts_with("(?#") {
            let Some(comment_end) = pattern[index + 3..].find(')') else {
                output.push_str(&pattern[index..]);
                break;
            };
            let end = index + 3 + comment_end + 1;
            output.push_str(&pattern[index..end]);
            index = end;
            continue;
        }
        if pattern[index..].starts_with("(?P<") {
            let Some(name_end) = pattern[index + 4..].find('>') else {
                output.push_str(&pattern[index..]);
                break;
            };
            capture_count += 1;
            let end = index + 4 + name_end + 1;
            names.insert(pattern[index + 4..end - 1].to_owned(), capture_count);
            verbose_stack.push(verbose_mode);
            output.push_str(&pattern[index..end]);
            index = end;
            continue;
        }
        if pattern[index..].starts_with("(?<") && !pattern[index + 3..].starts_with(['=', '!']) {
            let Some(name_end) = pattern[index + 3..].find('>') else {
                output.push_str(&pattern[index..]);
                break;
            };
            capture_count += 1;
            let end = index + 3 + name_end + 1;
            names.insert(pattern[index + 3..end - 1].to_owned(), capture_count);
            verbose_stack.push(verbose_mode);
            output.push_str(&pattern[index..end]);
            index = end;
            continue;
        }
        if pattern[index..].starts_with("(?P=") {
            let Some(backref_end) = pattern[index + 4..].find(')') else {
                output.push_str(&pattern[index..]);
                break;
            };
            let end = index + 4 + backref_end + 1;
            output.push_str(&pattern[index..end]);
            index = end;
            continue;
        }
        if pattern[index..].starts_with("(?(") {
            let Some(reference_end) = pattern[index + 3..].find(')') else {
                output.push_str(&pattern[index..]);
                break;
            };
            let end = index + 3 + reference_end;
            let reference = &pattern[index + 3..end];
            if let Some(group) = names.get(reference) {
                output.push_str(&format!("(?({group})"));
            } else {
                output.push_str(&pattern[index..end + 1]);
            }
            verbose_stack.push(verbose_mode);
            index = end + 1;
            continue;
        }
        if let Some((body_start, flags)) = scoped_flags(pattern, index) {
            let (enabled, disabled) = flags.split_once('-').unwrap_or((flags, ""));
            verbose_stack.push(verbose_mode);
            if enabled.contains('x') {
                verbose_mode = true;
            } else if disabled.contains('x') {
                verbose_mode = false;
            }
            output.push_str(&pattern[index..body_start]);
            index = body_start;
            continue;
        }
        if let Some((flags_end, flags)) = inline_flags(pattern, index) {
            let (enabled, disabled) = flags.split_once('-').unwrap_or((flags, ""));
            if enabled.contains('x') {
                verbose_mode = true;
            } else if disabled.contains('x') {
                verbose_mode = false;
            }
            output.push_str(&pattern[index..flags_end]);
            index = flags_end;
            continue;
        }
        if !pattern[index..].starts_with("(?") {
            capture_count += 1;
        }
        verbose_stack.push(verbose_mode);
        output.push(ch);
        index += char_len;
    }
    output
}

fn adapt_python_pattern(pattern: &str) -> String {
    // fancy-regex 无法关闭 Unicode，因此需展开 Python `(?a)` 的简写类和单词边界。
    let Some((flags, remainder)) = global_flags(pattern) else {
        let mut output = String::with_capacity(pattern.len());
        adapt_fragment(pattern, false, false, false, &mut output);
        return output;
    };
    if invalid_python_flags(flags) {
        return pattern.into();
    }
    let ascii_mode = flags.contains('a');
    let ignore_case = flags.contains('i');
    let verbose_mode = flags.contains('x');
    let mut output = String::with_capacity(pattern.len());
    let has_rust_flags = flags.chars().any(|flag| !matches!(flag, 'a' | 'u'));
    if has_rust_flags {
        output.push_str("(?");
        for flag in flags.chars().filter(|flag| !matches!(flag, 'a' | 'u')) {
            output.push(flag);
        }
        output.push(')');
    }
    adapt_fragment(
        remainder,
        ascii_mode,
        ignore_case,
        verbose_mode,
        &mut output,
    );
    output
}

fn global_flags(pattern: &str) -> Option<(&str, &str)> {
    let rest = pattern.strip_prefix("(?")?;
    let end = rest.find(')')?;
    let flags = &rest[..end];
    if flags.is_empty() || !flags.chars().all(|flag| "aiLmsux".contains(flag)) {
        return None;
    }
    Some((flags, &rest[end + 1..]))
}

fn invalid_python_flags(flags: &str) -> bool {
    flags.contains('L') || (flags.contains('a') && flags.contains('u'))
}

fn adapt_fragment(
    pattern: &str,
    mut ascii_mode: bool,
    mut ignore_case: bool,
    mut verbose_mode: bool,
    output: &mut String,
) {
    const WORD_BOUNDARY: &str =
        "(?-i:(?<![A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<=[A-Za-z0-9_])(?![A-Za-z0-9_]))";
    const NON_WORD_BOUNDARY: &str = "(?-i:(?:(?=[\\s\\S])|(?<=[\\s\\S]))(?:(?<=[A-Za-z0-9_])(?=[A-Za-z0-9_])|(?<![A-Za-z0-9_])(?![A-Za-z0-9_])))";
    let mut flag_stack: Vec<(bool, bool, bool)> = Vec::new();
    let mut index = 0;
    while index < pattern.len() {
        let ch = pattern[index..]
            .chars()
            .next()
            .expect("valid character boundary");
        let char_len = ch.len_utf8();
        if verbose_mode && ch == '#' {
            let comment_end = pattern[index..]
                .find('\n')
                .map_or(pattern.len(), |offset| index + offset + 1);
            output.push_str(&pattern[index..comment_end]);
            index = comment_end;
            continue;
        }
        if ch == '[' {
            let Some(class_end) = character_class_end(&pattern[index..]) else {
                output.push_str(&pattern[index..]);
                break;
            };
            let class = &pattern[index..index + class_end];
            if ascii_mode {
                output.push_str(&adapt_ascii_class(class, ignore_case));
            } else if ignore_case {
                output.push_str(&adapt_unicode_ignore_case_class(class));
            } else {
                output.push_str(class);
            }
            index += class_end;
            continue;
        }
        if ch == '(' {
            if pattern[index..].starts_with("(?#") {
                let Some(comment_end) = pattern[index + 3..].find(')') else {
                    output.push_str(&pattern[index..]);
                    break;
                };
                output.push_str("(?:)");
                index += 3 + comment_end + 1;
                continue;
            }
            if pattern[index..].starts_with("(?P<") {
                let Some(name_end) = pattern[index + 4..].find('>') else {
                    output.push_str(&pattern[index..]);
                    break;
                };
                let header_end = index + 4 + name_end + 1;
                output.push_str(&pattern[index..header_end]);
                flag_stack.push((ascii_mode, ignore_case, verbose_mode));
                index = header_end;
                continue;
            }
            if pattern[index..].starts_with("(?<") && !pattern[index + 3..].starts_with(['=', '!'])
            {
                let Some(name_end) = pattern[index + 3..].find('>') else {
                    output.push_str(&pattern[index..]);
                    break;
                };
                let header_end = index + 3 + name_end + 1;
                output.push_str(&pattern[index..header_end]);
                flag_stack.push((ascii_mode, ignore_case, verbose_mode));
                index = header_end;
                continue;
            }
            if pattern[index..].starts_with("(?P=") {
                let Some(backref_end) = pattern[index + 4..].find(')') else {
                    output.push_str(&pattern[index..]);
                    break;
                };
                let group_end = index + 4 + backref_end + 1;
                output.push_str(&pattern[index..group_end]);
                index = group_end;
                continue;
            }
            if let Some((body_start, flags)) = scoped_flags(pattern, index) {
                let (inner_ascii, inner_ignore_case, inner_verbose, invalid) =
                    apply_flag_changes(flags, ascii_mode, ignore_case, verbose_mode);
                output.push_str("(?");
                if invalid {
                    output.push_str(flags);
                } else {
                    for flag in flags.chars().filter(|flag| !matches!(flag, 'a' | 'u')) {
                        output.push(flag);
                    }
                }
                output.push(':');
                flag_stack.push((ascii_mode, ignore_case, verbose_mode));
                ascii_mode = inner_ascii;
                ignore_case = inner_ignore_case;
                verbose_mode = inner_verbose;
                index = body_start;
                continue;
            }
            if let Some((flags_end, flags)) = inline_flags(pattern, index) {
                let (next_ascii, next_ignore_case, next_verbose, invalid) =
                    apply_flag_changes(flags, ascii_mode, ignore_case, verbose_mode);
                if invalid {
                    output.push_str("(?");
                    output.push_str(flags);
                    output.push(')');
                } else {
                    let rust_flags: String = flags
                        .chars()
                        .filter(|flag| !matches!(flag, 'a' | 'u'))
                        .collect();
                    if !rust_flags.is_empty() {
                        output.push_str("(?");
                        output.push_str(&rust_flags);
                        output.push(')');
                    }
                }
                ascii_mode = next_ascii;
                ignore_case = next_ignore_case;
                verbose_mode = next_verbose;
                index = flags_end;
                continue;
            }
            flag_stack.push((ascii_mode, ignore_case, verbose_mode));
            output.push(ch);
            index += char_len;
            continue;
        }
        if ch == ')' {
            if let Some((prev_ascii, prev_ignore_case, prev_verbose)) = flag_stack.pop() {
                ascii_mode = prev_ascii;
                ignore_case = prev_ignore_case;
                verbose_mode = prev_verbose;
            }
            output.push(ch);
            index += char_len;
            continue;
        }
        if ch == '\\' {
            let escaped_start = index + char_len;
            let Some(escaped) = pattern[escaped_start..].chars().next() else {
                output.push(ch);
                break;
            };
            let after = escaped_start + escaped.len_utf8();
            if matches!(escaped, 'p' | 'P') {
                let end = if pattern[after..].starts_with('{') {
                    let Some(close_offset) = pattern[after + 1..].find('}') else {
                        output.push_str(&pattern[index..]);
                        break;
                    };
                    after + 1 + close_offset + 1
                } else if let Some(prop) = pattern[after..].chars().next() {
                    after + prop.len_utf8()
                } else {
                    output.push_str(&pattern[index..]);
                    break;
                };
                output.push_str(&pattern[index..end]);
                index = end;
                continue;
            }
            if escaped == 'k' && pattern[after..].starts_with('<') {
                let Some(close_offset) = pattern[after + 1..].find('>') else {
                    output.push_str(&pattern[index..]);
                    break;
                };
                let end = after + 1 + close_offset + 1;
                output.push_str(&pattern[index..end]);
                index = end;
                continue;
            }
            let replacement = if ascii_mode {
                match escaped {
                    'w' => Some("(?-i:[A-Za-z0-9_])"),
                    'W' => Some("(?-i:[^A-Za-z0-9_])"),
                    'd' => Some("[0-9]"),
                    'D' => Some("[^0-9]"),
                    's' => Some("[ \\t\\n\\r\\f\\v]"),
                    'S' => Some("[^ \\t\\n\\r\\f\\v]"),
                    'b' => Some(WORD_BOUNDARY),
                    'B' => Some(NON_WORD_BOUNDARY),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(replacement) = replacement {
                output.push_str(replacement);
            } else {
                output.push(ch);
                output.push(escaped);
            }
            index = escaped_start + escaped.len_utf8();
            continue;
        }
        if ascii_mode && ignore_case && matches!(ch, 's' | 'S') {
            output.push_str("(?:(?!(?-i:ſ))");
            output.push(ch);
            output.push(')');
        } else if ascii_mode && ignore_case && matches!(ch, 'k' | 'K') {
            output.push_str("(?:(?!(?-i:K))");
            output.push(ch);
            output.push(')');
        } else if ascii_mode && ignore_case && !ch.is_ascii() {
            output.push_str(&format!("(?-i:{ch})"));
        } else if !ascii_mode && ignore_case {
            if let Some(case_class) = python_ignore_case_class(ch) {
                output.push_str(case_class);
            } else {
                output.push(ch);
            }
        } else {
            output.push(ch);
        }
        index += char_len;
    }
}

fn apply_flag_changes(
    flags: &str,
    ascii_mode: bool,
    ignore_case: bool,
    verbose_mode: bool,
) -> (bool, bool, bool, bool) {
    let (enabled, disabled) = flags.split_once('-').unwrap_or((flags, ""));
    let invalid = flags.matches('-').count() > 1
        || invalid_python_flags(enabled)
        || disabled.chars().any(|flag| matches!(flag, 'a' | 'u' | 'L'));
    let next_ascii = if invalid {
        ascii_mode
    } else if enabled.contains('a') {
        true
    } else if enabled.contains('u') {
        false
    } else {
        ascii_mode
    };
    let next_verbose = if enabled.contains('x') {
        true
    } else if disabled.contains('x') {
        false
    } else {
        verbose_mode
    };
    let next_ignore_case = if enabled.contains('i') {
        true
    } else if disabled.contains('i') {
        false
    } else {
        ignore_case
    };
    (next_ascii, next_ignore_case, next_verbose, invalid)
}

fn scoped_flags(pattern: &str, start: usize) -> Option<(usize, &str)> {
    parse_flag_group(pattern, start, ':')
}

fn inline_flags(pattern: &str, start: usize) -> Option<(usize, &str)> {
    parse_flag_group(pattern, start, ')')
}

fn parse_flag_group(pattern: &str, start: usize, terminator: char) -> Option<(usize, &str)> {
    if !pattern[start..].starts_with("(?") {
        return None;
    }
    let flags_start = start + 2;
    let mut saw_flag = false;
    for (offset, ch) in pattern[flags_start..].char_indices() {
        if ch == terminator {
            return saw_flag.then_some((
                flags_start + offset + 1,
                &pattern[flags_start..flags_start + offset],
            ));
        }
        if !"aiLmsux-".contains(ch) {
            return None;
        }
        saw_flag |= ch != '-';
    }
    None
}

fn character_class_end(class: &str) -> Option<usize> {
    let mut escaped = false;
    let mut first = true;
    for (offset, ch) in class[1..].char_indices() {
        if escaped {
            escaped = false;
            first = false;
            continue;
        }
        if ch == '\\' {
            escaped = true;
            continue;
        }
        if offset == 0 && ch == '^' {
            continue;
        }
        if ch == ']' && !first {
            return Some(offset + 2);
        }
        first = false;
    }
    None
}

fn adapt_ascii_class(class: &str, ignore_case: bool) -> String {
    let mut content = &class[1..class.len() - 1];
    let negated = content.starts_with('^');
    if negated {
        content = &content[1..];
    }
    let chars: Vec<char> = content.chars().collect();
    let mut base = String::with_capacity(content.len());
    let mut complements = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '\\' || index + 1 == chars.len() {
            base.push(chars[index]);
            index += 1;
            continue;
        }
        match chars[index + 1] {
            'w' => base.push_str("A-Za-z0-9_"),
            'd' => base.push_str("0-9"),
            's' => base.push_str(" \\t\\n\\r\\f\\v"),
            'W' => complements.push("A-Za-z0-9_"),
            'D' => complements.push("0-9"),
            'S' => complements.push(" \\t\\n\\r\\f\\v"),
            escaped => {
                base.push('\\');
                base.push(escaped);
            }
        }
        index += 2;
    }
    if complements.is_empty() {
        let adapted = format!("[{}{base}]", if negated { "^" } else { "" });
        return if ignore_case {
            adapt_ascii_ignore_case_class(&adapted)
        } else {
            adapted
        };
    }
    if !negated {
        let mut alternatives = Vec::new();
        if !base.is_empty() {
            let positive = format!("[{base}]");
            alternatives.push(if ignore_case {
                adapt_ascii_ignore_case_class(&positive)
            } else {
                positive
            });
        }
        alternatives.extend(complements.into_iter().map(|set| format!("(?-i:[^{set}])")));
        return if alternatives.len() == 1 {
            alternatives.pop().expect("one alternative")
        } else {
            format!("(?:{})", alternatives.join("|"))
        };
    }
    let mut output = String::from("(?:");
    if !base.is_empty() {
        let positive = format!("[{base}]");
        let positive = if ignore_case {
            adapt_ascii_ignore_case_class(&positive)
        } else {
            positive
        };
        output.push_str(&format!("(?!{positive})"));
    }
    for set in complements {
        output.push_str(&format!("(?=(?-i:[{set}]))"));
    }
    output.push_str("[\\s\\S])");
    output
}

fn adapt_ascii_ignore_case_class(adapted: &str) -> String {
    let negated = adapted.starts_with("[^");
    let mut include = String::new();
    let mut exclude = String::new();
    for (ascii, special) in [(&['s', 'S'][..], 'ſ'), (&['k', 'K'][..], 'K')] {
        let has_ascii = class_mentions_any(adapted, ascii);
        let has_special = class_mentions_any(adapted, &[special]);
        let python_matches = if negated { !has_special } else { has_special };
        let fancy_matches = if negated {
            !(has_ascii || has_special)
        } else {
            has_ascii || has_special
        };
        if python_matches && !fancy_matches {
            include.push(special);
        } else if !python_matches && fancy_matches {
            exclude.push(special);
        }
    }
    if !exclude.is_empty() && !include.is_empty() {
        format!("(?:(?!(?-i:[{exclude}]))(?:(?-i:[{include}])|{adapted}))")
    } else if !exclude.is_empty() {
        format!("(?:(?!(?-i:[{exclude}])){adapted})")
    } else if !include.is_empty() {
        format!("(?:(?-i:[{include}])|{adapted})")
    } else {
        adapted.into()
    }
}

fn python_ignore_case_class(ch: char) -> Option<&'static str> {
    match ch {
        'i' | 'I' | 'İ' | 'ı' => Some("[iIİı]"),
        's' | 'S' | 'ſ' => Some("[sSſ]"),
        'k' | 'K' | 'K' => Some("[kKK]"),
        _ => None,
    }
}

fn adapt_unicode_ignore_case_class(class: &str) -> String {
    let mut additions = String::new();
    if class_mentions_any(class, &['i', 'I', 'İ', 'ı']) {
        additions.push_str("iIİı");
    }
    if class_mentions_any(class, &['s', 'S', 'ſ']) {
        additions.push_str("sSſ");
    }
    if class_mentions_any(class, &['k', 'K', 'K']) {
        additions.push_str("kKK");
    }
    if additions.is_empty() {
        return class.into();
    }
    let body = &class[..class.len() - 1];
    if let Some(before_dash) = body.strip_suffix('-') {
        let trailing_backslashes = before_dash
            .chars()
            .rev()
            .take_while(|&ch| ch == '\\')
            .count();
        if trailing_backslashes % 2 == 0 {
            return format!("{before_dash}{additions}-]");
        }
    }
    format!("{body}{additions}]")
}

fn class_mentions_any(class: &str, targets: &[char]) -> bool {
    let mut chars = class[1..class.len() - 1].chars().peekable();
    if chars.peek() == Some(&'^') {
        chars.next();
    }
    let mut previous = None;
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            if let Some(escaped) = chars.next()
                && matches!(escaped, 'p' | 'P')
            {
                if chars.peek() == Some(&'{') {
                    for member in chars.by_ref() {
                        if member == '}' {
                            break;
                        }
                    }
                } else {
                    chars.next();
                }
            }
            previous = None;
            continue;
        }
        if ch == '-' {
            if let (Some(start), Some(&end)) = (previous, chars.peek())
                && targets
                    .iter()
                    .any(|target| start <= *target && *target <= end)
            {
                return true;
            }
            previous = None;
            continue;
        }
        if targets.contains(&ch) {
            return true;
        }
        previous = Some(ch);
    }
    false
}

fn replace_ignore_case(value: &str, find: &[char], replacement: &str) -> String {
    let value: Vec<char> = value.chars().collect();
    let mut output = String::new();
    let mut index = 0;
    while index < value.len() {
        let matches = value[index..].get(..find.len()).is_some_and(|candidate| {
            candidate
                .iter()
                .zip(find)
                .all(|(left, right)| python_case_eq(*left, *right))
        });
        if matches {
            output.push_str(replacement);
            index += find.len();
        } else {
            output.push(value[index]);
            index += 1;
        }
    }
    output
}

fn python_case_eq(left: char, right: char) -> bool {
    fn folded(ch: char) -> char {
        if matches!(ch, 'i' | 'I' | 'İ' | 'ı') {
            return 'i';
        }
        unicode_case_mapping::case_folded(ch)
            .and_then(|codepoint| char::from_u32(codepoint.get()))
            .unwrap_or(ch)
    }
    folded(left) == folded(right)
}

#[derive(Debug, PartialEq, Eq)]
enum Part {
    Literal(String),
    GroupIndex(usize),
    GroupName(String),
}

fn parse_python_replacement(replacement: &str, regex: &Regex) -> Result<Vec<Part>, ()> {
    let chars: Vec<char> = replacement.chars().collect();
    let names: std::collections::HashSet<&str> = regex.capture_names().flatten().collect();
    let mut parts = Vec::new();
    let mut literal = String::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '\\' {
            literal.push(chars[index]);
            index += 1;
            continue;
        }
        index += 1;
        let escaped = *chars.get(index).ok_or(())?;
        if escaped == 'g' {
            if !literal.is_empty() {
                parts.push(Part::Literal(std::mem::take(&mut literal)));
            }
            index += 1;
            if chars.get(index) != Some(&'<') {
                return Err(());
            }
            let end = chars[index + 1..]
                .iter()
                .position(|ch| *ch == '>')
                .map(|offset| index + 1 + offset)
                .ok_or(())?;
            let name: String = chars[index + 1..end].iter().collect();
            if let Ok(group) = name.parse::<usize>() {
                if group >= regex.captures_len() {
                    return Err(());
                }
                parts.push(Part::GroupIndex(group));
            } else if !name.is_empty() && names.contains(name.as_str()) {
                parts.push(Part::GroupName(name));
            } else {
                return Err(());
            }
            index = end + 1;
            continue;
        }
        if escaped.is_ascii_digit() {
            let start = index;
            let mut end = index + 1;
            while end < chars.len() && end < start + 3 && chars[end].is_ascii_digit() {
                end += 1;
            }
            let digits: String = chars[start..end].iter().collect();
            if escaped == '0'
                || (digits.len() == 3 && digits.chars().all(|ch| ('0'..='7').contains(&ch)))
            {
                let octal: String = digits
                    .chars()
                    .take(3)
                    .take_while(|ch| ('0'..='7').contains(ch))
                    .collect();
                let value = u32::from_str_radix(&octal, 8).map_err(|_| ())?;
                if value > 0o377 {
                    return Err(());
                }
                literal.push(char::from_u32(value).ok_or(())?);
                index = start + octal.len();
                continue;
            }
            if !literal.is_empty() {
                parts.push(Part::Literal(std::mem::take(&mut literal)));
            }
            let group_digits: String = digits.chars().take(2).collect();
            let group = group_digits.parse::<usize>().map_err(|_| ())?;
            if group == 0 || group >= regex.captures_len() {
                return Err(());
            }
            parts.push(Part::GroupIndex(group));
            index = start + group_digits.len();
            continue;
        }
        let decoded = match escaped {
            '\\' => '\\',
            'n' => '\n',
            'r' => '\r',
            't' => '\t',
            'f' => '\u{c}',
            'v' => '\u{b}',
            'a' => '\u{7}',
            'b' => '\u{8}',
            ch if ch.is_ascii_alphabetic() => return Err(()),
            ch => {
                literal.push('\\');
                ch
            }
        };
        literal.push(decoded);
        index += 1;
    }
    if !literal.is_empty() {
        parts.push(Part::Literal(literal));
    }
    Ok(parts)
}

fn replace_with_captures(value: &str, regex: &Regex, parts: &[Part]) -> Option<String> {
    let mut output = String::with_capacity(value.len());
    let mut previous_end = 0;
    let mut search_start = 0;
    // 手动推进以保留 Python 在非空匹配后紧随空匹配的语义。
    while search_start <= value.len() {
        let Some(captures) = regex.captures_from_pos(value, search_start).ok()? else {
            break;
        };
        let whole = captures.get(0)?;
        output.push_str(&value[previous_end..whole.start()]);
        for part in parts {
            match part {
                Part::Literal(text) => output.push_str(text),
                Part::GroupIndex(index) => {
                    if let Some(found) = captures.get(*index) {
                        output.push_str(found.as_str());
                    }
                }
                Part::GroupName(name) => {
                    if let Some(found) = captures.name(name) {
                        output.push_str(found.as_str());
                    }
                }
            }
        }
        previous_end = whole.end();
        search_start = if whole.start() == whole.end() {
            next_utf8_boundary(value, whole.end())
        } else {
            whole.end()
        };
    }
    output.push_str(&value[previous_end..]);
    Some(output)
}

fn next_utf8_boundary(value: &str, position: usize) -> usize {
    value[position..]
        .chars()
        .next()
        .map_or(value.len() + 1, |ch| position + ch.len_utf8())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn supports_all_rule_kinds() {
        let mut rule = Rule {
            find: "a".into(),
            replace: "X".into(),
            ..Rule::default()
        };
        assert_eq!(apply("banana", &rule), "bXnXnX");
        rule.kind = "replace_icase".into();
        assert_eq!(apply("Banana", &rule), "BXnXnX");
        rule.kind = "regex".into();
        rule.find = r"(\d+)".into();
        rule.replace = r"[\1]".into();
        assert_eq!(apply("img12x34", &rule), "img[12]x[34]");
        rule.kind = "convert".into();
        rule.convert = "upper".into();
        assert_eq!(apply("abc", &rule), "ABC");
    }

    #[test]
    fn invalid_regex_is_noop() {
        let rule = Rule {
            kind: "regex".into(),
            find: "(".into(),
            replace: "x".into(),
            ..Rule::default()
        };
        assert_eq!(apply("abc", &rule), "abc");
    }

    #[test]
    fn python_replacements_support_named_groups_and_literal_dollars() {
        let named = Rule {
            kind: "regex".into(),
            find: r"(?P<word>[a-z]+)".into(),
            replace: r"<\g<word>>".into(),
            ..Rule::default()
        };
        assert_eq!(apply("abc 12 def", &named), "<abc> 12 <def>");

        let dollar = Rule {
            kind: "regex".into(),
            find: "a".into(),
            replace: "$1".into(),
            ..Rule::default()
        };
        assert_eq!(apply("a", &dollar), "$1");
    }

    #[test]
    fn compiled_rules_match_single_apply_and_skip_disabled() {
        let rules = vec![
            Rule {
                scope: PathType::Stem,
                kind: "regex".into(),
                find: r"(\d+)".into(),
                replace: r"[\1]".into(),
                condition: r"^img".into(),
                enabled: true,
                ..Rule::default()
            },
            Rule {
                scope: PathType::Stem,
                kind: "replace".into(),
                find: "img".into(),
                replace: "disabled".into(),
                enabled: false,
                ..Rule::default()
            },
            Rule {
                scope: PathType::Stem,
                kind: "replace_icase".into(),
                find: "IMG".into(),
                replace: "pic".into(),
                enabled: true,
                ..Rule::default()
            },
        ];
        let compiled = compile_rules(&rules);
        assert_eq!(compiled.len(), 2);
        for sample in ["img12", "doc12", "IMG99"] {
            let mut expected = sample.to_owned();
            for rule in &rules {
                expected = apply(&expected, rule);
            }
            let mut actual = sample.to_owned();
            for rule in &compiled {
                actual = rule.apply(&actual);
            }
            assert_eq!(actual, expected, "{sample}");
        }
    }

    #[test]
    fn ascii_ignore_case_quantifiers_and_word_shorthands_match_python() {
        let cases = [
            (r"(?ai)s+", "X", "sSſss", "XſX"),
            (r"(?ai)k+", "X", "kKKkk", "XKX"),
            (r"(?ai)s*", "-", "ſ", "-ſ-"),
            (r"(?ai)s?", "-", "ſ", "-ſ-"),
            (r"(?ai)s{2}", "X", "sſss", "sſX"),
            (r"(?ai)[a-z]+", "X", "aſbKc", "XſXKX"),
            (r"(?ai)[a-z]*", "-", "ſ", "-ſ-"),
            (r"(?ai)[^a-z]+", "X", "aſKb", "aXb"),
            (r"(?ai)\w+", "X", "ſKa1_", "ſKX"),
            (r"(?ai)\W+", "X", "ſKa", "Xa"),
            (r"(?ai)\ba\b", "X", "ſa Ka", "ſX KX"),
            (r"(?ai)\Bſ\B", "X", "-ſ-", "-X-"),
            (r"(?ai)[\w]+", "X", "ſKa1_", "ſKX"),
            (r"(?ai)[^\w]+", "X", "aſKb", "aXb"),
            (r"(?ai)[\W]+", "X", "ſKa", "Xa"),
            (r"(?ai)[^\W]+", "X", "ſKa1_", "ſKX"),
            (r"(?ai)[x\W]+", "X", "ſKxa", "Xa"),
            (r"(?ai)[^x\W]+", "X", "ſKxa", "ſKxX"),
        ];
        for (find, replace, input, expected) in cases {
            let rule = Rule {
                kind: "regex".into(),
                find: find.into(),
                replace: replace.into(),
                ..Rule::default()
            };
            assert_eq!(apply(input, &rule), expected, "{find} on {input}");
        }
    }

    #[test]
    fn unicode_ignore_case_classes_preserve_trailing_literal_hyphen() {
        let cases = [
            (r"(?i)[k-]+", "X", "kKK-x", "Xx"),
            (r"(?i)[sz-]+", "X", "sSſzZ-x", "Xx"),
            (r"(?i)[^sz-]+", "X", "sſz-ab", "sſz-X"),
            (r"(?i)[k\-]+", "X", "kKK-x", "Xx"),
            (r"(?i)[k\\-]+", "X", r"k\-Kx", "Xx"),
        ];
        for (find, replace, input, expected) in cases {
            let rule = Rule {
                kind: "regex".into(),
                find: find.into(),
                replace: replace.into(),
                ..Rule::default()
            };
            assert_eq!(apply(input, &rule), expected, "{find} on {input}");
        }
    }

    #[test]
    fn named_conditionals_track_capture_numbers_across_classes_and_verbose_comments() {
        let cases = [
            (
                r"[] (](?P<a>a)?b(?(a)c|d)\b",
                "X",
                "]abc ]bd ]abd ]bc",
                "X X ]abd ]bc",
            ),
            (
                r"\b[^](](?P<a>a)?b(?(a)c|d)\b",
                "X",
                "xabc xbd xabd xbc",
                "X X xabd xbc",
            ),
            (
                "(?x) # comment (\n\\b(?P<a>a)?b(?(a)c|d)\\b",
                "X",
                "abc bd abd bc",
                "X X abd bc",
            ),
            (
                "(?x: # comment (\n\\b(?P<a>a)?b(?(a)c|d)\\b)",
                "X",
                "abc bd abd bc",
                "X X abd bc",
            ),
            (
                r"(?x)(?-x:#)(?P<a>a)?b(?(a)c|d)\b",
                "X",
                "#abc #bd #abd #bc",
                "X X #abd #bc",
            ),
            (
                r"\b[^^](?P<a>a)?b(?(a)c|d)\b",
                "X",
                "xabc xbd xabd xbc",
                "X X xabd xbc",
            ),
        ];
        for (find, replace, input, expected) in cases {
            let rule = Rule {
                kind: "regex".into(),
                find: find.into(),
                replace: replace.into(),
                ..Rule::default()
            };
            assert_eq!(apply(input, &rule), expected, "{find} on {input}");
        }
    }

    #[test]
    fn deeply_nested_scoped_flags_do_not_overflow_stack_or_blow_up_memory() {
        let deep = "(?i:".repeat(10_000);
        assert!(!is_valid_regex(&deep));
        assert!(compile_python_regex(&deep).is_none());

        let adapted = adapt_python_pattern(&deep);
        assert_eq!(adapted.len(), deep.len());
    }

    #[test]
    fn inline_flags_and_named_syntax_are_preserved_under_ignore_case() {
        let cases = [
            (r"(?i)foo(?-i)BAR", "X", "FOOBAR FOObar", "X FOObar"),
            (r"(?i)is(?-i)is", "X", "İſis İſIS İſİſ", "X İſIS İſİſ"),
            (r"(?i)((?-i)is)is", "X", "isİſ ISİſ", "X ISİſ"),
            (r"(?i)(?s)a.b", "X", "A\nB", "X"),
            (r"(?i)\p{Latin}+", "X", "abc123", "X123"),
            (r"(?i)\pS+", "X", "$+a", "Xa"),
            (r"(?i)\P{ASCII}+", "X", "aéçb", "aXb"),
            (r"(?i)[\p{Greek}]+", "X", "αβk", "Xk"),
            (r"(?i)(?<id>\d+)", r"[\g<id>]", "id123", "id[123]"),
            (r"(?i)(?<=ab)c", "X", "ABc abc xyc", "ABX abX xyc"),
            (r"(?i)(?<!ab)c", "X", "ABc xyc", "ABc xyX"),
            (r"(?i)(?P<is>a)\k<is>", "X", "aA Aa ab", "X X ab"),
            (r"(?ai)(?s)t.st", "X", "T\nST T\nſT", "X T\nſT"),
            (r"(?i)(?a)s+", "X", "sSſ", "Xſ"),
            (r"(?ai)s(?u)s", "X", "sſ Sſ ſs", "X X ſs"),
            (
                r"(?x)(?-x)#(?P<a>a)?b(?(a)c|d)\b",
                "X",
                "#abc #bd #abd #bc",
                "X X #abd #bc",
            ),
            (
                "foo(?x) # comment (\n(?P<a>a)?b(?(a)c|d)\\b",
                "X",
                "fooabc foobd fooabd foobc",
                "X X fooabd foobc",
            ),
            (
                "(?x)((?-x:#)) # comment (\n(?P<a>a)?b(?(a)c|d)\\b",
                "X",
                "#abc #bd #abd #bc",
                "X X #abd #bc",
            ),
            (
                r"\b(?<is>a)?b(?(is)c|d)\b",
                "X",
                "abc bd abd bc",
                "X X abd bc",
            ),
        ];
        for (find, replace, input, expected) in cases {
            assert!(is_valid_regex(find), "should compile: {find}");
            let rule = Rule {
                kind: "regex".into(),
                find: find.into(),
                replace: replace.into(),
                ..Rule::default()
            };
            assert_eq!(apply(input, &rule), expected, "{find} on {input}");
        }

        // Filtering out `a`/`u` from `(?a)` must not emit an empty `()` capturing group.
        assert_eq!(adapt_python_pattern("(?i)(?a)s"), "(?i)(?:(?!(?-i:ſ))s)");
        // Lookbehinds are not named groups, so their contents remain adapted.
        assert_eq!(
            adapt_python_pattern("(?i)(?<=is)a"),
            "(?i)(?<=[iIİı][sSſ])a"
        );
        assert_eq!(
            adapt_python_pattern("(?i)(?<!is)a"),
            "(?i)(?<![iIİı][sSſ])a"
        );
        assert!(!is_valid_regex("(?i)(?L)a"));
        assert!(!is_valid_regex("(?i)(?au)a"));
        assert!(!is_valid_regex("(?i)(?-a)a"));
        assert!(!is_valid_regex("(?i)(?i-m-s)a"));
    }
}
