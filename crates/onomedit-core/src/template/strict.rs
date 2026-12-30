use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use chrono::{DateTime, Datelike, FixedOffset, Timelike};
use num_bigint::BigInt;
use num_traits::{ToPrimitive, Zero};
use thiserror::Error;

const MAX_EXPR: usize = 4_096;
const MAX_OUTPUT: usize = 65_536;
const MAX_WIDTH: usize = MAX_OUTPUT;

#[derive(Debug, Clone, Error, PartialEq, Eq)]
#[error("row {row}, columns {column_start}..{column_end}: {message}")]
pub struct TemplateError {
    pub row: usize,
    pub column_start: usize,
    pub column_end: usize,
    pub message: String,
}

impl TemplateError {
    fn new(row: usize, start: usize, end: usize, message: impl Into<String>) -> Self {
        Self {
            row,
            column_start: start,
            column_end: end.max(start),
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ProjectContext {
    value: String,
    stem: String,
    name: String,
    ext: String,
    path: String,
    parent: String,
    mtime: DateTime<FixedOffset>,
    ctime: DateTime<FixedOffset>,
    taken_at: DateTime<FixedOffset>,
    size: i64,
    index: i64,
    count: i64,
}
impl ProjectContext {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        value: impl Into<String>,
        stem: impl Into<String>,
        name: impl Into<String>,
        ext: impl Into<String>,
        path: impl Into<String>,
        parent: impl Into<String>,
        mtime: DateTime<FixedOffset>,
        ctime: DateTime<FixedOffset>,
        size: i64,
        index: i64,
        count: i64,
    ) -> Self {
        Self {
            value: value.into(),
            stem: stem.into(),
            name: name.into(),
            ext: ext.into(),
            path: path.into(),
            parent: parent.into(),
            mtime,
            ctime,
            taken_at: mtime,
            size,
            index,
            count,
        }
    }

    /// Supply the camera's local capture time. Without it, taken_at uses mtime.
    pub fn with_taken_at(mut self, taken_at: DateTime<FixedOffset>) -> Self {
        self.taken_at = taken_at;
        self
    }
}
#[derive(Clone)]
enum ClipboardSource {
    Static(Option<String>),
    Lazy {
        loader: Arc<dyn Fn() -> Option<String> + Send + Sync>,
        value: Arc<OnceLock<Option<String>>>,
    },
}

impl std::fmt::Debug for ClipboardSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Static(value) => f.debug_tuple("Static").field(value).finish(),
            Self::Lazy { value, .. } => {
                f.debug_struct("Lazy").field("value", &value.get()).finish()
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct BatchContext {
    now: DateTime<FixedOffset>,
    clipboard: ClipboardSource,
}
impl BatchContext {
    pub fn new(now: DateTime<FixedOffset>, clipboard: Option<String>) -> Self {
        Self {
            now,
            clipboard: ClipboardSource::Static(clipboard),
        }
    }

    pub fn with_clipboard_loader<F>(now: DateTime<FixedOffset>, loader: F) -> Self
    where
        F: Fn() -> Option<String> + Send + Sync + 'static,
    {
        Self::from_shared_clipboard_loader(now, Arc::new(loader))
    }

    pub(crate) fn from_shared_clipboard_loader(
        now: DateTime<FixedOffset>,
        loader: Arc<dyn Fn() -> Option<String> + Send + Sync>,
    ) -> Self {
        Self {
            now,
            clipboard: ClipboardSource::Lazy {
                loader,
                value: Arc::new(OnceLock::new()),
            },
        }
    }

    fn clipboard(&self) -> Option<&str> {
        match &self.clipboard {
            ClipboardSource::Static(value) => value.as_deref(),
            ClipboardSource::Lazy { loader, value } => value.get_or_init(|| loader()).as_deref(),
        }
    }
}

pub trait RandomSource {
    fn random_digits(&mut self, length: usize) -> String;
    fn uuid(&mut self) -> String;
}

#[derive(Debug, Clone)]
pub struct CompiledBatch {
    rows: Vec<Vec<Part>>,
    has_expressions: bool,
}
impl CompiledBatch {
    pub fn has_expressions(&self) -> bool {
        self.has_expressions
    }

    pub(crate) fn uses_taken_at(&self, index: usize) -> bool {
        fn uses_capture_time(expr: &Expr) -> bool {
            match expr {
                Expr::Var(name) => name == "taken_at",
                Expr::Call(_, args) => args.iter().any(|(_, arg)| uses_capture_time(arg)),
                _ => false,
            }
        }
        self.rows[index]
            .iter()
            .any(|part| matches!(part, Part::Expr(expr, ..) if uses_capture_time(expr)))
    }

    pub fn evaluate(
        &self,
        projects: &[ProjectContext],
        batch: &BatchContext,
        random: &mut dyn RandomSource,
    ) -> Result<Vec<String>, TemplateError> {
        if projects.len() != self.rows.len() {
            return Err(TemplateError::new(
                1,
                1,
                1,
                "project count must match template row count",
            ));
        }
        preflight_settings(&self.rows, projects, batch)?;
        let mut seqs = SequenceState::default();
        let mut output = Vec::with_capacity(self.rows.len());
        for (ri, parts) in self.rows.iter().enumerate() {
            let mut row = String::new();
            let mut row_chars = 0usize;
            seqs.row.clear();
            for part in parts {
                if let Part::Text(s) = part {
                    if row_chars.saturating_add(s.chars().count()) > MAX_OUTPUT
                        || row.len().saturating_add(s.len()) > MAX_OUTPUT * 4
                    {
                        return Err(TemplateError::new(
                            ri + 1,
                            1,
                            1,
                            "expanded row exceeds length limit",
                        ));
                    }
                    row.push_str(s);
                    row_chars += s.chars().count();
                    continue;
                }
                let Part::Expr(e, start, end) = part else {
                    unreachable!()
                };
                let value = eval(e, &projects[ri], batch, random, &mut seqs, ri + 1)
                    .map_err(|error| TemplateError::new(ri + 1, *start, *end, error.message))?;
                if row_chars.saturating_add(value.chars().count()) > MAX_OUTPUT
                    || row.len().saturating_add(value.len()) > MAX_OUTPUT * 4
                {
                    return Err(TemplateError::new(
                        ri + 1,
                        1,
                        1,
                        "expanded row exceeds length limit",
                    ));
                }
                row.push_str(&value);
                row_chars += value.chars().count();
            }
            if row.is_empty() {
                return Err(TemplateError::new(
                    ri + 1,
                    1,
                    1,
                    "expanded row cannot be empty",
                ));
            }
            output.push(row);
        }
        Ok(output)
    }
}

pub fn has_template_expression(line: &str) -> bool {
    let mut index = 0;
    while index < line.len() {
        let remaining = &line[index..];
        if remaining.starts_with("$$") {
            index += 2;
        } else if remaining.starts_with("${") {
            return true;
        } else {
            let Some(ch) = remaining.chars().next() else {
                break;
            };
            index += ch.len_utf8();
        }
    }
    false
}

pub fn compile_batch(lines: &[String]) -> Result<CompiledBatch, TemplateError> {
    let mut rows = Vec::with_capacity(lines.len());
    let mut seq_defs: HashMap<String, (BigInt, usize, BigInt)> = HashMap::new();
    let mut has_expressions = false;
    for (ri, line) in lines.iter().enumerate() {
        let row = ri + 1;
        if line.chars().count() > MAX_OUTPUT {
            return Err(loc_err(
                line,
                row,
                0,
                line.len(),
                "template row exceeds length limit",
            ));
        }
        let mut parts = Vec::new();
        let mut literal = String::new();
        let mut i = 0;
        while i < line.len() {
            let rem = &line[i..];
            if rem.starts_with("$$") {
                literal.push('$');
                i += 2;
                continue;
            }
            if rem.starts_with("${") {
                has_expressions = true;
                if !literal.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut literal)));
                }
                let start = i;
                let Some(close) = find_close(line, i + 2) else {
                    return Err(TemplateError::new(
                        row,
                        line[..start].chars().count() + 1,
                        line.chars().count() + 1,
                        "missing closing brace",
                    ));
                };
                if line[i + 2..close].chars().count() > MAX_EXPR {
                    return Err(loc_err(
                        line,
                        row,
                        start,
                        close + 1,
                        "expression exceeds length limit",
                    ));
                }
                let mut p = Parser::new(&line[i + 2..close], row, line[..i + 2].chars().count());
                let expr = p.value(0)?;
                p.ws();
                if !p.end() {
                    return Err(p.error("unexpected input"));
                }
                let ty = validate(&expr, row)
                    .map_err(|e| loc_err(line, row, start, close + 1, &e.message))?;
                if ty == Ty::Bool || ty == Ty::Date {
                    return Err(loc_err(
                        line,
                        row,
                        start,
                        close + 1,
                        "boolean and datetime values cannot be final output",
                    ));
                }
                collect_seq(&expr, &mut seq_defs, row)
                    .map_err(|e| loc_err(line, row, start, close + 1, &e.message))?;
                parts.push(Part::Expr(
                    expr,
                    line[..start].chars().count() + 1,
                    line[..close + 1].chars().count(),
                ));
                i = close + 1;
            } else {
                let ch = rem.chars().next().unwrap();
                literal.push(ch);
                i += ch.len_utf8();
            }
        }
        if !literal.is_empty() {
            parts.push(Part::Text(literal));
        }
        rows.push(parts);
    }
    Ok(CompiledBatch {
        rows,
        has_expressions,
    })
}

#[derive(Debug, Clone)]
enum Part {
    Text(String),
    Expr(Expr, usize, usize),
}
#[derive(Debug, Clone)]
enum Expr {
    Str(String),
    Int(BigInt),
    Bool(bool),
    Var(String),
    Call(String, Vec<(Option<String>, Expr)>),
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Ty {
    Str,
    Int,
    Bool,
    Date,
}
fn find_close(s: &str, mut i: usize) -> Option<usize> {
    let mut depth = 0;
    let mut quote = false;
    let mut esc = false;
    while i < s.len() {
        let c = s[i..].chars().next()?;
        if quote {
            if esc {
                esc = false
            } else if c == '\\' {
                esc = true
            } else if c == '"' {
                quote = false
            }
        } else {
            match c {
                '"' => quote = true,
                '(' => depth += 1,
                ')' => depth -= 1,
                '}' if depth == 0 => return Some(i),
                _ => (),
            }
        }
        i += c.len_utf8();
    }
    None
}
fn loc_err(s: &str, row: usize, start: usize, end: usize, msg: &str) -> TemplateError {
    let a = s[..start].chars().count() + 1;
    let b = s[..end.min(s.len())].chars().count();
    TemplateError::new(row, a, b, msg)
}
struct Parser<'a> {
    s: &'a str,
    i: usize,
    row: usize,
    base: usize,
}
impl<'a> Parser<'a> {
    fn new(s: &'a str, row: usize, base: usize) -> Self {
        Self { s, i: 0, row, base }
    }
    fn end(&self) -> bool {
        self.i == self.s.len()
    }
    fn ws(&mut self) {
        while self
            .s
            .get(self.i..)
            .and_then(|s| s.chars().next())
            .is_some_and(char::is_whitespace)
        {
            self.i += self.s[self.i..].chars().next().unwrap().len_utf8()
        }
    }
    fn error(&self, m: &str) -> TemplateError {
        let point = self.s.get(self.i..).and_then(|tail| tail.chars().next());
        let start = self.s[..self.i].chars().count() + self.base + 1;
        let end = if point.is_some_and(|c| !c.is_ascii()) {
            start
        } else {
            self.s.chars().count() + self.base + 1
        };
        TemplateError::new(self.row, start, end, m)
    }
    fn point_error(&self, byte: usize, m: &str) -> TemplateError {
        let column = self.s[..byte].chars().count() + self.base + 1;
        TemplateError::new(self.row, column, column, m)
    }
    fn value(&mut self, d: usize) -> Result<Expr, TemplateError> {
        if d > 16 {
            return Err(self.error("nesting exceeds limit"));
        }
        self.ws();
        let c = *self
            .s
            .as_bytes()
            .get(self.i)
            .ok_or_else(|| self.error("expected value"))?;
        if c == b'"' {
            return self.string();
        }
        if c == b'-' || c.is_ascii_digit() {
            let st = self.i;
            self.i += 1;
            while self
                .s
                .as_bytes()
                .get(self.i)
                .is_some_and(u8::is_ascii_digit)
            {
                self.i += 1
            }
            return self.s[st..self.i]
                .parse::<BigInt>()
                .map(Expr::Int)
                .map_err(|_| self.error("integer out of range"));
        }
        let name = self.ident()?;
        if name == "true" {
            return Ok(Expr::Bool(true));
        }
        if name == "false" {
            return Ok(Expr::Bool(false));
        }
        self.ws();
        if self.s.as_bytes().get(self.i) == Some(&b'(') {
            self.i += 1;
            let mut args: Vec<(Option<String>, Expr)> = vec![];
            self.ws();
            while self.s.as_bytes().get(self.i) != Some(&b')') {
                let arg_start = self.i;
                let named = if self
                    .s
                    .as_bytes()
                    .get(self.i)
                    .is_some_and(|b| b.is_ascii_alphabetic() || *b == b'_')
                {
                    let save = self.i;
                    let n = self.ident()?;
                    self.ws();
                    if self.s.as_bytes().get(self.i) == Some(&b'=') {
                        self.i += 1;
                        Some(n)
                    } else {
                        self.i = save;
                        None
                    }
                } else {
                    None
                };
                if named.is_none() && args.iter().any(|(n, _)| n.is_some()) {
                    return Err(self.point_error(
                        arg_start,
                        "positional arguments must precede named arguments",
                    ));
                }
                let v = self.value(d + 1)?;
                if let Some(ref n) = named
                    && args.iter().any(|(old, _)| old.as_ref() == Some(n))
                {
                    return Err(self.point_error(self.i, "duplicate named argument"));
                }
                args.push((named, v));
                self.ws();
                if self.s.as_bytes().get(self.i) == Some(&b',') {
                    self.i += 1;
                    self.ws();
                    continue;
                }
                break;
            }
            if self.s.as_bytes().get(self.i) != Some(&b')') {
                return Err(self.error("expected ')'"));
            }
            self.i += 1;
            Ok(Expr::Call(name, args))
        } else {
            Ok(Expr::Var(name))
        }
    }
    fn ident(&mut self) -> Result<String, TemplateError> {
        let st = self.i;
        while self
            .s
            .as_bytes()
            .get(self.i)
            .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
        {
            self.i += 1
        }
        if st == self.i {
            return Err(self.error("expected identifier"));
        }
        Ok(self.s[st..self.i].into())
    }
    fn string(&mut self) -> Result<Expr, TemplateError> {
        self.i += 1;
        let mut o = String::new();
        while let Some(c) = self.s[self.i..].chars().next() {
            self.i += c.len_utf8();
            match c {
                '"' => return Ok(Expr::Str(o)),
                '\\' => {
                    let Some(e) = self.s[self.i..].chars().next() else {
                        return Err(self.error("unterminated escape"));
                    };
                    self.i += e.len_utf8();
                    o.push(match e {
                        'n' => '\n',
                        't' => '\t',
                        '\\' => '\\',
                        '"' => '"',
                        _ => return Err(self.error("invalid string escape")),
                    });
                }
                _ => o.push(c),
            }
        }
        Err(self.error("unterminated string"))
    }
}

fn validate(e: &Expr, row: usize) -> Result<Ty, TemplateError> {
    let err = || TemplateError::new(row, 1, 1, "invalid function arguments or types");
    match e {
        Expr::Str(_) => Ok(Ty::Str),
        Expr::Int(_) => Ok(Ty::Int),
        Expr::Bool(_) => Ok(Ty::Bool),
        Expr::Var(v) => match v.as_str() {
            "value" | "stem" | "name" | "ext" | "path" | "parent" => Ok(Ty::Str),
            "size" | "index" | "count" => Ok(Ty::Int),
            "now" | "mtime" | "ctime" | "taken_at" => Ok(Ty::Date),
            _ => Err(TemplateError::new(
                row,
                1,
                1,
                format!("unknown variable {v}"),
            )),
        },
        Expr::Call(f, args) => {
            let (names, types, ret): (Vec<&str>, Vec<Ty>, Ty) = match f.as_str() {
                "lower" | "upper" | "capitalize" | "title" | "trim" | "fullwidth" | "halfwidth"
                | "urldecode" => (vec!["value"], vec![Ty::Str], Ty::Str),
                "date" => (vec!["value", "format"], vec![Ty::Date, Ty::Str], Ty::Str),
                "replace" => (
                    vec!["value", "find", "replacement", "ignore_case"],
                    vec![Ty::Str, Ty::Str, Ty::Str, Ty::Bool],
                    Ty::Str,
                ),
                "pad" => (
                    vec!["value", "width", "fill", "align"],
                    vec![Ty::Int, Ty::Int, Ty::Str, Ty::Str],
                    Ty::Str,
                ),
                "seq" => (
                    vec!["name", "start", "width", "step"],
                    vec![Ty::Str, Ty::Int, Ty::Int, Ty::Int],
                    Ty::Str,
                ),
                "random_digits" => (vec!["length"], vec![Ty::Int], Ty::Str),
                "uuid" | "clipboard" => (vec![], vec![], Ty::Str),
                _ => {
                    return Err(TemplateError::new(
                        row,
                        1,
                        1,
                        format!("unknown function {f}"),
                    ));
                }
            };
            let mut bound: HashMap<&str, &Expr> = HashMap::new();
            let mut pos = 0;
            for (n, v) in args {
                let key = if let Some(n) = n {
                    n.as_str()
                } else {
                    let k = *names.get(pos).ok_or_else(err)?;
                    pos += 1;
                    k
                };
                if !names.contains(&key) || bound.insert(key, v).is_some() {
                    return Err(err());
                }
                let t = validate(v, row)?;
                let expected = types[names.iter().position(|x| *x == key).unwrap()];
                if t != expected && !(f == "pad" && key == "value" && t == Ty::Str) {
                    return Err(err());
                }
            }
            for n in &names {
                if !bound.contains_key(n) {
                    let optional = match f.as_str() {
                        "seq" => matches!(*n, "name" | "start" | "width" | "step"),
                        "pad" => matches!(*n, "fill" | "align"),
                        "replace" => *n == "ignore_case",
                        "random_digits" => *n == "length",
                        _ => false,
                    };
                    if !optional {
                        return Err(err());
                    }
                }
            }
            if let Some(Expr::Int(v)) = bound.get("width") {
                bounded_usize(v, 0, MAX_WIDTH, row, "width")?;
            }
            if f == "random_digits"
                && let Some(Expr::Int(v)) = bound.get("length")
            {
                bounded_usize(v, 1, 64, row, "random length")?;
            }
            if f == "seq" && matches!(bound.get("step"), Some(Expr::Int(v)) if v.is_zero()) {
                return Err(TemplateError::new(
                    row,
                    1,
                    1,
                    "sequence step cannot be zero",
                ));
            }
            if f == "pad" {
                if let Some(Expr::Str(s)) = bound.get("fill")
                    && s.chars().count() != 1
                {
                    return Err(err());
                }
                if let Some(Expr::Str(s)) = bound.get("align")
                    && !["left", "right", "center"].contains(&s.as_str())
                {
                    return Err(err());
                }
            }
            if f == "date"
                && let Some(Expr::Str(fmt)) = bound.get("format")
            {
                validate_date(fmt).map_err(|m| TemplateError::new(row, 1, 1, m))?
            }
            Ok(ret)
        }
    }
}
fn bounded_usize(
    value: &BigInt,
    minimum: usize,
    maximum: usize,
    row: usize,
    name: &str,
) -> Result<usize, TemplateError> {
    let Some(value) = value.to_usize() else {
        return Err(TemplateError::new(
            row,
            1,
            1,
            format!("{name} is outside the supported range"),
        ));
    };
    if !(minimum..=maximum).contains(&value) {
        return Err(TemplateError::new(
            row,
            1,
            1,
            format!("{name} must be between {minimum} and {maximum}"),
        ));
    }
    Ok(value)
}

fn integer_text(value: &BigInt, row: usize) -> Result<String, TemplateError> {
    // A decimal number with this many bits cannot fit within the output character limit.
    if value.bits() > 217_705 {
        return Err(TemplateError::new(
            row,
            1,
            1,
            "integer output exceeds length limit",
        ));
    }
    let text = value.to_string();
    check_output(text.chars().count(), text.len(), row)?;
    Ok(text)
}
fn collect_seq(
    e: &Expr,
    defs: &mut HashMap<String, (BigInt, usize, BigInt)>,
    row: usize,
) -> Result<(), TemplateError> {
    if let Expr::Call(f, args) = e {
        for (_, v) in args {
            collect_seq(v, defs, row)?
        }
        if f == "seq" {
            if args
                .iter()
                .any(|(_, expr)| !matches!(expr, Expr::Int(_) | Expr::Str(_) | Expr::Bool(_)))
            {
                return Ok(());
            }
            let name = seq_str(args, "name", 0).unwrap_or("default").to_string();
            let start = seq_int(args, "start", 1).unwrap_or_else(|| 1.into());
            let width = bounded_usize(
                &seq_int(args, "width", 2).unwrap_or_else(|| 0.into()),
                0,
                MAX_WIDTH,
                row,
                "width",
            )?;
            let step = seq_int(args, "step", 3).unwrap_or_else(|| 1.into());
            if let Some((a, b, c)) = defs.get(&name) {
                if (a, *b, c) != (&start, width, &step) {
                    return Err(TemplateError::new(
                        row,
                        1,
                        1,
                        "sequence settings must match across batch",
                    ));
                }
            } else {
                defs.insert(name, (start, width, step));
            }
        }
    }
    Ok(())
}
fn seq_str<'a>(a: &'a [(Option<String>, Expr)], key: &str, positional: usize) -> Option<&'a str> {
    a.iter()
        .find(|(n, _)| n.as_deref() == Some(key))
        .or_else(|| a.iter().filter(|(n, _)| n.is_none()).nth(positional))
        .and_then(|(_, v)| {
            if let Expr::Str(s) = v {
                Some(s.as_str())
            } else {
                None
            }
        })
}
fn seq_int(a: &[(Option<String>, Expr)], key: &str, positional: usize) -> Option<BigInt> {
    a.iter()
        .find(|(n, _)| n.as_deref() == Some(key))
        .or_else(|| a.iter().filter(|(n, _)| n.is_none()).nth(positional))
        .and_then(|(_, v)| {
            if let Expr::Int(i) = v {
                Some(i.clone())
            } else {
                None
            }
        })
}
#[derive(Clone)]
enum Val {
    S(String),
    I(BigInt),
    B(bool),
    D(DateTime<FixedOffset>),
}

#[derive(Default)]
struct SequenceState {
    batch: HashMap<String, (BigInt, usize, BigInt, BigInt)>,
    row: HashMap<String, (BigInt, (BigInt, usize, BigInt))>,
}

fn eval(
    e: &Expr,
    p: &ProjectContext,
    b: &BatchContext,
    r: &mut dyn RandomSource,
    seqs: &mut SequenceState,
    row: usize,
) -> Result<String, TemplateError> {
    match value(e, p, b, r, seqs, row)? {
        Val::S(s) => Ok(s),
        Val::I(i) => integer_text(&i, row),
        _ => Err(TemplateError::new(row, 1, 1, "invalid final value")),
    }
}
fn value(
    e: &Expr,
    p: &ProjectContext,
    b: &BatchContext,
    r: &mut dyn RandomSource,
    seqs: &mut SequenceState,
    row: usize,
) -> Result<Val, TemplateError> {
    let fail = || TemplateError::new(row, 1, 1, "evaluation failed");
    Ok(match e {
        Expr::Str(s) => Val::S(s.clone()),
        Expr::Int(i) => Val::I(i.clone()),
        Expr::Bool(v) => Val::B(*v),
        Expr::Var(v) => match v.as_str() {
            "value" => bounded_context(&p.value, row)?,
            "stem" => bounded_context(&p.stem, row)?,
            "name" => bounded_context(&p.name, row)?,
            "ext" => bounded_context(&p.ext, row)?,
            "path" => bounded_context(&p.path, row)?,
            "parent" => bounded_context(&p.parent, row)?,
            "size" => Val::I(p.size.into()),
            "index" => Val::I(p.index.into()),
            "count" => Val::I(p.count.into()),
            "now" => Val::D(b.now),
            "mtime" => Val::D(p.mtime),
            "ctime" => Val::D(p.ctime),
            "taken_at" => Val::D(p.taken_at),
            _ => return Err(fail()),
        },
        Expr::Call(f, args) => evaluate_call(f, args, p, b, r, seqs, row)?,
    })
}

fn evaluate_call(
    function: &str,
    args: &[(Option<String>, Expr)],
    p: &ProjectContext,
    b: &BatchContext,
    random: &mut dyn RandomSource,
    seqs: &mut SequenceState,
    row: usize,
) -> Result<Val, TemplateError> {
    let fail = || TemplateError::new(row, 1, 1, "evaluation failed");
    let names: &[&str] = match function {
        "date" => &["value", "format"],
        "replace" => &["value", "find", "replacement", "ignore_case"],
        "pad" => &["value", "width", "fill", "align"],
        "seq" => &["name", "start", "width", "step"],
        "random_digits" => &["length"],
        "uuid" | "clipboard" => &[],
        _ => &["value"],
    };
    let mut values = vec![None; names.len()];
    let mut positional = 0;
    for (name, expr) in args {
        let index = if let Some(name) = name {
            names.iter().position(|key| *key == name).ok_or_else(fail)?
        } else {
            let index = positional;
            positional += 1;
            index
        };
        *values.get_mut(index).ok_or_else(fail)? = Some(value(expr, p, b, random, seqs, row)?);
    }
    validate_values(function, &values, row)?;
    let get = |index: usize| values.get(index).and_then(Option::as_ref);
    match function {
        "uuid" => Ok(Val::S(random.uuid())),
        "random_digits" => {
            let length = match get(0) {
                Some(Val::I(value)) => bounded_usize(value, 1, 64, row, "random length")?,
                None => 8,
                _ => return Err(fail()),
            };
            let digits = random.random_digits(length);
            check_output(digits.chars().count(), digits.len(), row)?;
            Ok(Val::S(digits))
        }
        "clipboard" => {
            let text = b
                .clipboard()
                .filter(|s| !s.trim().is_empty() && !s.contains(['\n', '\r']))
                .ok_or_else(fail)?;
            check_output(text.chars().count(), text.len(), row)?;
            Ok(Val::S(text.to_owned()))
        }
        "seq" => {
            let name = match get(0) {
                Some(Val::S(value)) => value.clone(),
                None => "default".into(),
                _ => return Err(fail()),
            };
            let start = match get(1) {
                Some(Val::I(value)) => value.clone(),
                None => 1.into(),
                _ => return Err(fail()),
            };
            let width = match get(2) {
                Some(Val::I(value)) => bounded_usize(value, 0, MAX_WIDTH, row, "width")?,
                None => 0,
                _ => return Err(fail()),
            };
            let step = match get(3) {
                Some(Val::I(value)) => value.clone(),
                None => 1.into(),
                _ => return Err(fail()),
            };
            let config = (start.clone(), width, step.clone());
            let current = if let Some((value, existing)) = seqs.row.get(&name) {
                if existing != &config {
                    return Err(sequence_mismatch(&name, row));
                }
                value.clone()
            } else {
                let next = if let Some((old_start, old_width, old_step, next)) =
                    seqs.batch.get_mut(&name)
                {
                    if (&*old_start, *old_width, &*old_step) != (&start, width, &step) {
                        return Err(sequence_mismatch(&name, row));
                    }
                    let value = next.clone();
                    *next = &value + &step;
                    value
                } else {
                    seqs.batch.insert(
                        name.clone(),
                        (start.clone(), width, step.clone(), &start + &step),
                    );
                    start.clone()
                };
                seqs.row.insert(name.clone(), (next.clone(), config));
                next
            };
            let mut text = integer_text(&current, row)?;
            if text.chars().count() < width {
                let pad = width - text.chars().count();
                check_output(width, width.max(text.len()), row)?;
                text = if let Some(digits) = text.strip_prefix('-') {
                    format!("-{}{}", "0".repeat(pad), digits)
                } else {
                    format!("{}{}", "0".repeat(pad), text)
                };
            }
            Ok(Val::S(text))
        }
        "date" => {
            let date = match get(0) {
                Some(Val::D(date)) => *date,
                _ => return Err(fail()),
            };
            let format = match get(1) {
                Some(Val::S(format)) => format,
                _ => return Err(fail()),
            };
            Ok(Val::S(format_date_str(format, date, row)?))
        }
        "lower" | "upper" | "capitalize" | "title" | "trim" | "fullwidth" | "halfwidth"
        | "urldecode" => {
            let text = match get(0) {
                Some(Val::S(text)) => text,
                _ => return Err(fail()),
            };
            let result = match function {
                "lower" => {
                    let mapped = text.chars().flat_map(char::to_lowercase);
                    check_output(
                        mapped.clone().count(),
                        mapped.map(char::len_utf8).sum(),
                        row,
                    )?;
                    text.to_lowercase()
                }
                "upper" => collect_bounded(text.chars().flat_map(char::to_uppercase), row)?,
                "capitalize" => {
                    let mut chars = text.chars();
                    collect_bounded(
                        chars
                            .next()
                            .into_iter()
                            .flat_map(char::to_uppercase)
                            .chain(chars),
                        row,
                    )?
                }
                "title" => bounded_python_title(text, row)?,
                "trim" => text.trim().to_owned(),
                "fullwidth" => {
                    collect_bounded(text.chars().map(crate::transforms::fullwidth_char), row)?
                }
                "halfwidth" => {
                    collect_bounded(text.chars().map(crate::transforms::halfwidth_char), row)?
                }
                _ => url_decode(text)?,
            };
            check_output(result.chars().count(), result.len(), row)?;
            Ok(Val::S(result))
        }
        "replace" => {
            let text = match get(0) {
                Some(Val::S(value)) => value,
                _ => return Err(fail()),
            };
            let find = match get(1) {
                Some(Val::S(value)) => value,
                _ => return Err(fail()),
            };
            let replacement = match get(2) {
                Some(Val::S(value)) => value,
                _ => return Err(fail()),
            };
            let ignore_case = matches!(get(3), Some(Val::B(true)));
            Ok(Val::S(replace_bounded(
                text,
                find,
                replacement,
                ignore_case,
                row,
            )?))
        }
        "pad" => {
            let text = match get(0) {
                Some(Val::S(value)) => value.clone(),
                Some(Val::I(value)) => integer_text(value, row)?,
                _ => return Err(fail()),
            };
            let width = match get(1) {
                Some(Val::I(value)) => bounded_usize(value, 0, MAX_WIDTH, row, "width")?,
                _ => return Err(fail()),
            };
            let fill = match get(2) {
                Some(Val::S(value)) => value.as_str(),
                None => "0",
                _ => return Err(fail()),
            };
            let align = match get(3) {
                Some(Val::S(value)) => value.as_str(),
                None => "left",
                _ => return Err(fail()),
            };
            let missing = width.saturating_sub(text.chars().count());
            check_output(
                text.chars().count().saturating_add(missing),
                text.len()
                    .saturating_add(missing.saturating_mul(fill.len())),
                row,
            )?;
            let pad = fill.repeat(missing);
            let result = match align {
                "right" => text + &pad,
                "center" => {
                    let left = missing / 2;
                    let right = missing - left;
                    let ch = fill.chars().next().unwrap_or('0');
                    format!(
                        "{}{}{}",
                        ch.to_string().repeat(left),
                        text,
                        ch.to_string().repeat(right)
                    )
                }
                _ => pad + &text,
            };
            Ok(Val::S(result))
        }
        _ => Err(fail()),
    }
}

fn sequence_mismatch(name: &str, row: usize) -> TemplateError {
    TemplateError::new(
        row,
        1,
        1,
        format!("sequence {name:?} settings must remain consistent"),
    )
}

fn validate_values(
    function: &str,
    values: &[Option<Val>],
    row: usize,
) -> Result<(), TemplateError> {
    let value = |index: usize| values.get(index).and_then(Option::as_ref);
    if (function == "seq" || function == "pad")
        && let Some(Val::I(width)) = value(if function == "seq" { 2 } else { 1 })
    {
        bounded_usize(width, 0, MAX_WIDTH, row, "width")?;
    }
    if function == "seq" && matches!(value(3), Some(Val::I(step)) if step.is_zero()) {
        return Err(TemplateError::new(
            row,
            1,
            1,
            "sequence step cannot be zero",
        ));
    }
    if function == "random_digits"
        && let Some(Val::I(length)) = value(0)
    {
        bounded_usize(length, 1, 64, row, "random length")?;
    }
    if function == "pad" {
        if let Some(Val::S(fill)) = value(2)
            && fill.chars().count() != 1
        {
            return Err(TemplateError::new(
                row,
                1,
                1,
                "pad fill must be one character",
            ));
        }
        if let Some(Val::S(align)) = value(3)
            && !["left", "right", "center"].contains(&align.as_str())
        {
            return Err(TemplateError::new(row, 1, 1, "invalid pad alignment"));
        }
    }
    if function == "date"
        && let Some(Val::S(format)) = value(1)
    {
        validate_date(format).map_err(|message| TemplateError::new(row, 1, 1, message))?;
    }
    Ok(())
}

struct NoRandom;
impl RandomSource for NoRandom {
    fn random_digits(&mut self, _: usize) -> String {
        unreachable!("known expression cannot use randomness")
    }
    fn uuid(&mut self) -> String {
        unreachable!("known expression cannot use randomness")
    }
}

fn preflight_settings(
    rows: &[Vec<Part>],
    projects: &[ProjectContext],
    batch: &BatchContext,
) -> Result<(), TemplateError> {
    let mut sequences = HashMap::new();
    let mut random = NoRandom;
    let mut seqs = SequenceState::default();
    for (row, parts) in rows.iter().enumerate() {
        for part in parts {
            if let Part::Expr(expression, start, end) = part {
                preflight_node(
                    expression,
                    &projects[row],
                    batch,
                    row + 1,
                    &mut sequences,
                    &mut random,
                    &mut seqs,
                )
                .map_err(|error| TemplateError::new(row + 1, *start, *end, error.message))?;
            }
        }
    }
    Ok(())
}

fn preflight_node(
    expression: &Expr,
    project: &ProjectContext,
    batch: &BatchContext,
    row: usize,
    sequences: &mut HashMap<String, (BigInt, usize, BigInt)>,
    random: &mut dyn RandomSource,
    seqs: &mut SequenceState,
) -> Result<(), TemplateError> {
    let Expr::Call(function, args) = expression else {
        return Ok(());
    };
    for (_, child) in args {
        preflight_node(child, project, batch, row, sequences, random, seqs)?;
    }
    let normalized = normalized_arguments(function, args)?;
    let mut values = Vec::with_capacity(normalized.len());
    for child in &normalized {
        values.push(match child {
            Some(child) => known_value(child, project, batch, row, random, seqs)?,
            None => None,
        });
    }
    validate_values(function, &values, row)?;
    if function == "seq" {
        // `None` in values can mean either omitted or supplied-but-unknown.
        // Defaults apply only to omitted parameters; deferred values stay unknown.
        if normalized
            .iter()
            .zip(&values)
            .any(|(expression, value)| expression.is_some() && value.is_none())
        {
            return Ok(());
        }
        let name = match value_at(&values, 0) {
            Some(Val::S(value)) => Some(value.clone()),
            None => Some("default".into()),
            _ => None,
        };
        let start = match value_at(&values, 1) {
            Some(Val::I(value)) => Some(value.clone()),
            None => Some(1.into()),
            _ => None,
        };
        let width = match value_at(&values, 2) {
            Some(Val::I(value)) => Some(bounded_usize(value, 0, MAX_WIDTH, row, "width")?),
            None => Some(0),
            _ => None,
        };
        let step = match value_at(&values, 3) {
            Some(Val::I(value)) => Some(value.clone()),
            None => Some(1.into()),
            _ => None,
        };
        if let (Some(name), Some(start), Some(width), Some(step)) = (name, start, width, step) {
            let config = (start, width, step);
            if sequences
                .get(&name)
                .is_some_and(|existing| existing != &config)
            {
                return Err(sequence_mismatch(&name, row));
            }
            sequences.insert(name, config);
        }
    }
    Ok(())
}

fn known_value(
    expression: &Expr,
    project: &ProjectContext,
    batch: &BatchContext,
    row: usize,
    random: &mut dyn RandomSource,
    seqs: &mut SequenceState,
) -> Result<Option<Val>, TemplateError> {
    match expression {
        Expr::Call(function, args)
            if ["seq", "uuid", "random_digits"].contains(&function.as_str()) =>
        {
            for (_, child) in args {
                let _ = known_value(child, project, batch, row, random, seqs)?;
            }
            return Ok(None);
        }
        Expr::Call(_, args) => {
            for (_, child) in args {
                if known_value(child, project, batch, row, random, seqs)?.is_none() {
                    return Ok(None);
                }
            }
        }
        _ => {}
    }
    value(expression, project, batch, random, seqs, row).map(Some)
}

fn value_at(values: &[Option<Val>], index: usize) -> Option<&Val> {
    values.get(index).and_then(Option::as_ref)
}

fn normalized_arguments<'a>(
    function: &str,
    args: &'a [(Option<String>, Expr)],
) -> Result<Vec<Option<&'a Expr>>, TemplateError> {
    let names: &[&str] = match function {
        "date" => &["value", "format"],
        "replace" => &["value", "find", "replacement", "ignore_case"],
        "pad" => &["value", "width", "fill", "align"],
        "seq" => &["name", "start", "width", "step"],
        "random_digits" => &["length"],
        "uuid" | "clipboard" => &[],
        _ => &["value"],
    };
    let mut normalized = vec![None; names.len()];
    let mut positional = 0;
    for (name, expression) in args {
        let index = if let Some(name) = name {
            names
                .iter()
                .position(|key| *key == name)
                .ok_or_else(|| TemplateError::new(1, 1, 1, "unknown argument"))?
        } else {
            let index = positional;
            positional += 1;
            index
        };
        *normalized
            .get_mut(index)
            .ok_or_else(|| TemplateError::new(1, 1, 1, "too many arguments"))? = Some(expression);
    }
    Ok(normalized)
}
fn check_length(length: usize, row: usize) -> Result<(), TemplateError> {
    if length > MAX_OUTPUT * 4 {
        Err(TemplateError::new(
            row,
            1,
            1,
            "intermediate output exceeds length limit",
        ))
    } else {
        Ok(())
    }
}

fn bounded_context(value: &str, row: usize) -> Result<Val, TemplateError> {
    check_output(value.chars().count(), value.len(), row)?;
    Ok(Val::S(value.to_owned()))
}

fn bounded_python_title(value: &str, row: usize) -> Result<String, TemplateError> {
    let mut length = 0usize;
    let mut char_length = 0usize;
    let mut previous_cased = false;
    for character in value.chars() {
        let mapped_length = if previous_cased {
            mapping_length(unicode_case_mapping::to_lowercase(character))
        } else {
            mapping_length(unicode_case_mapping::to_titlecase(character))
        };
        if mapped_length == 0 {
            length = length.saturating_add(character.len_utf8());
        } else {
            length = length.saturating_add(mapped_length);
        }
        check_length(length, row)?;
        let mapped_chars = if mapped_length == 0 {
            1
        } else if previous_cased {
            unicode_case_mapping::to_lowercase(character)
                .into_iter()
                .take_while(|value| *value != 0)
                .count()
        } else {
            unicode_case_mapping::to_titlecase(character)
                .into_iter()
                .take_while(|value| *value != 0)
                .count()
        };
        char_length = char_length.saturating_add(mapped_chars);
        check_output(char_length, length, row)?;
        previous_cased = character.is_lowercase()
            || character.is_uppercase()
            || unicode_case_mapping::to_lowercase(character)[0] != 0
            || unicode_case_mapping::to_uppercase(character)[0] != 0
            || unicode_case_mapping::to_titlecase(character)[0] != 0;
    }
    Ok(crate::transforms::title(value))
}

fn check_output(characters: usize, bytes: usize, row: usize) -> Result<(), TemplateError> {
    if characters > MAX_OUTPUT || bytes > MAX_OUTPUT * 4 {
        Err(TemplateError::new(
            row,
            1,
            1,
            "intermediate output exceeds length limit",
        ))
    } else {
        Ok(())
    }
}

fn mapping_length<const N: usize>(mapping: [u32; N]) -> usize {
    mapping
        .into_iter()
        .take_while(|value| *value != 0)
        .filter_map(char::from_u32)
        .map(char::len_utf8)
        .sum()
}

fn collect_bounded(
    chars: impl Iterator<Item = char> + Clone,
    row: usize,
) -> Result<String, TemplateError> {
    let (char_length, byte_length) =
        chars
            .clone()
            .try_fold((0usize, 0usize), |(chars, bytes), c| {
                let next_chars = chars.saturating_add(1);
                let next_bytes = bytes.saturating_add(c.len_utf8());
                check_output(next_chars, next_bytes, row)?;
                Ok::<_, TemplateError>((next_chars, next_bytes))
            })?;
    let mut output = String::with_capacity(byte_length);
    output.extend(chars);
    debug_assert_eq!(output.chars().count(), char_length);
    Ok(output)
}

fn replace_bounded(
    s: &str,
    find: &str,
    repl: &str,
    ignore_case: bool,
    row: usize,
) -> Result<String, TemplateError> {
    let matches: Vec<(usize, usize)> = if ignore_case {
        let mut boundaries = Vec::new();
        let mut folded = String::new();
        for (byte, character) in s.char_indices() {
            boundaries.push((folded.len(), byte));
            folded.push(python_regex_fold(character));
        }
        boundaries.push((folded.len(), s.len()));
        let needle: String = find.chars().map(python_regex_fold).collect();
        if needle.len() > MAX_OUTPUT * 4 {
            return Err(TemplateError::new(
                row,
                1,
                1,
                "replacement search exceeds length limit",
            ));
        }
        folded
            .match_indices(&needle)
            .filter_map(|(start, found)| {
                let start_index = boundaries
                    .binary_search_by_key(&start, |(folded, _)| *folded)
                    .ok()?;
                let end_index = boundaries
                    .binary_search_by_key(&(start + found.len()), |(folded, _)| *folded)
                    .ok()?;
                Some((boundaries[start_index].1, boundaries[end_index].1))
            })
            .collect()
    } else {
        s.match_indices(find)
            .map(|(start, found)| (start, start + found.len()))
            .collect()
    };
    let mut length = s.len();
    let mut characters = s.chars().count();
    let replacement_chars = repl.chars().count();
    for &(start, end) in &matches {
        length = length
            .checked_sub(end - start)
            .and_then(|n| n.checked_add(repl.len()))
            .ok_or_else(|| TemplateError::new(row, 1, 1, "replacement length overflow"))?;
        characters = characters
            .checked_sub(s[start..end].chars().count())
            .and_then(|n| n.checked_add(replacement_chars))
            .ok_or_else(|| TemplateError::new(row, 1, 1, "replacement length overflow"))?;
        check_output(characters, length, row)?;
    }
    let mut out = String::with_capacity(length);
    let mut previous = 0;
    for (start, end) in matches {
        out.push_str(&s[previous..start]);
        out.push_str(repl);
        previous = end;
    }
    out.push_str(&s[previous..]);
    Ok(out)
}

fn python_regex_fold(character: char) -> char {
    match character {
        'İ' | 'ı' => 'i',
        'ſ' => 's',
        'K' => 'k',
        _ => {
            let mut uppercase = character.to_uppercase();
            let upper_first = uppercase.next().unwrap_or(character);
            let single_upper = if uppercase.next().is_none() {
                upper_first
            } else {
                character
            };
            let mut lowercase = single_upper.to_lowercase();
            let first = lowercase.next().unwrap_or(character);
            if lowercase.next().is_none() {
                first
            } else {
                character
            }
        }
    }
}
fn url_decode(s: &str) -> Result<String, TemplateError> {
    let b = s.as_bytes();
    let mut o = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            if i + 2 >= b.len() || !b[i + 1].is_ascii_hexdigit() || !b[i + 2].is_ascii_hexdigit() {
                return Err(TemplateError::new(1, 1, 1, "invalid URL escape"));
            }
            let high = crate::transforms::hex_nibble(b[i + 1])
                .ok_or_else(|| TemplateError::new(1, 1, 1, "invalid URL escape"))?;
            let low = crate::transforms::hex_nibble(b[i + 2])
                .ok_or_else(|| TemplateError::new(1, 1, 1, "invalid URL escape"))?;
            o.push((high << 4) | low);
            i += 3;
        } else {
            o.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(o).map_err(|_| TemplateError::new(1, 1, 1, "URL escape is not UTF-8"))
}
fn validate_date(s: &str) -> Result<(), String> {
    let mut i = 0;
    while i < s.len() {
        let tail = &s[i..];
        let c = tail.chars().next().unwrap();
        if c.is_ascii_alphabetic() {
            let start = i;
            i += c.len_utf8();
            while i < s.len() && s.as_bytes()[i] == c as u8 {
                i += 1
            }
            let t = &s[start..i];
            if ![
                "yyyy", "yy", "MM", "M", "dd", "d", "HH", "H", "hh", "h", "mm", "m", "ss", "s",
                "fff",
            ]
            .contains(&t)
            {
                return Err(format!("unknown date token {t}"));
            }
        } else {
            i += c.len_utf8()
        }
    }
    Ok(())
}
fn format_date_str(
    fmt: &str,
    d: DateTime<FixedOffset>,
    row: usize,
) -> Result<String, TemplateError> {
    let tokens = [
        ("yyyy", format!("{:04}", d.year())),
        ("fff", format!("{:03}", d.timestamp_subsec_millis())),
        ("yy", format!("{:02}", d.year().rem_euclid(100))),
        ("MM", format!("{:02}", d.month())),
        ("dd", format!("{:02}", d.day())),
        ("HH", format!("{:02}", d.hour())),
        ("hh", format!("{:02}", d.hour12().1)),
        ("mm", format!("{:02}", d.minute())),
        ("ss", format!("{:02}", d.second())),
        ("M", d.month().to_string()),
        ("d", d.day().to_string()),
        ("H", d.hour().to_string()),
        ("h", d.hour12().1.to_string()),
        ("m", d.minute().to_string()),
        ("s", d.second().to_string()),
    ];
    // First pass counts the exact expanded size so no oversized intermediate is built.
    let mut i = 0;
    let mut chars = 0usize;
    let mut bytes = 0usize;
    while i < fmt.len() {
        if let Some((t, v)) = tokens.iter().find(|(t, _)| fmt[i..].starts_with(t)) {
            chars = chars
                .checked_add(v.chars().count())
                .ok_or_else(|| TemplateError::new(row, 1, 1, "date output length overflow"))?;
            bytes = bytes
                .checked_add(v.len())
                .ok_or_else(|| TemplateError::new(row, 1, 1, "date output length overflow"))?;
            check_output(chars, bytes, row)?;
            i += t.len()
        } else {
            let c = fmt[i..].chars().next().unwrap();
            chars = chars
                .checked_add(1)
                .ok_or_else(|| TemplateError::new(row, 1, 1, "date output length overflow"))?;
            bytes = bytes
                .checked_add(c.len_utf8())
                .ok_or_else(|| TemplateError::new(row, 1, 1, "date output length overflow"))?;
            check_output(chars, bytes, row)?;
            i += c.len_utf8()
        }
    }
    let mut out = String::with_capacity(bytes);
    let mut i = 0;
    while i < fmt.len() {
        if let Some((token, value)) = tokens.iter().find(|(token, _)| fmt[i..].starts_with(token)) {
            out.push_str(value);
            i += token.len();
        } else {
            let character = fmt[i..].chars().next().unwrap();
            out.push(character);
            i += character.len_utf8();
        }
    }
    Ok(out)
}
