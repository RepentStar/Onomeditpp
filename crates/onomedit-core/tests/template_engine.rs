use chrono::{DateTime, FixedOffset, TimeZone, Timelike};
use onomedit_core::template::{
    BatchContext, ProjectContext, RandomSource, TemplateError, compile_batch,
};

struct FixedRandom;

impl RandomSource for FixedRandom {
    fn random_digits(&mut self, length: usize) -> String {
        "7".repeat(length)
    }

    fn uuid(&mut self) -> String {
        "00000000-0000-0000-0000-000000000001".into()
    }
}

#[derive(Default)]
struct CountingRandom(usize);
impl RandomSource for CountingRandom {
    fn random_digits(&mut self, length: usize) -> String {
        self.0 += 1;
        "8".repeat(length)
    }
    fn uuid(&mut self) -> String {
        self.0 += 1;
        "00000000-0000-0000-0000-000000000002".into()
    }
}

#[derive(Default)]
struct OrderedRandom(Vec<&'static str>);
impl RandomSource for OrderedRandom {
    fn random_digits(&mut self, _: usize) -> String {
        self.0.push("digits");
        "7".into()
    }
    fn uuid(&mut self) -> String {
        self.0.push("uuid");
        "0000".into()
    }
}

fn fixture_context() -> (Vec<ProjectContext>, BatchContext) {
    let offset = FixedOffset::east_opt(0).unwrap();
    let dt = |day| {
        offset
            .with_ymd_and_hms(2026, 12, day, 13, 5, 9)
            .unwrap()
            .with_nanosecond(123_000_000)
            .unwrap()
    };
    let now: DateTime<FixedOffset> = dt(14);
    let projects = vec![
        ProjectContext::new(
            "IMG-001",
            "IMG-001",
            "IMG-001.jpg",
            ".jpg",
            "C:\\photos\\IMG-001.jpg",
            "photos",
            dt(1),
            dt(2),
            2048,
            1,
            2,
        ),
        ProjectContext::new(
            "IMG-002",
            "IMG-002",
            "IMG-002.jpg",
            ".jpg",
            "C:\\photos\\IMG-002.jpg",
            "photos",
            dt(3),
            dt(14),
            4096,
            2,
            2,
        ),
    ];
    (projects, BatchContext::new(now, Some("${uuid()}".into())))
}

fn evaluate(lines: &[&str]) -> Result<Vec<String>, TemplateError> {
    let (projects, batch) = fixture_context();
    let compiled = compile_batch(
        &lines
            .iter()
            .map(|line| (*line).to_owned())
            .collect::<Vec<_>>(),
    )?;
    compiled.evaluate(&projects, &batch, &mut FixedRandom)
}

#[test]
fn shared_acceptance_fixture_evaluates() {
    let fixture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/template_language.json"
        ))
        .unwrap(),
    )
    .unwrap();
    for case in fixture["cases"].as_array().unwrap() {
        let lines = case["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap())
            .collect::<Vec<_>>();
        let expected = case["expected"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        assert_eq!(
            evaluate(&lines).unwrap_or_else(|e| panic!("case {}: {e}", case["id"])),
            expected,
            "case {}",
            case["id"]
        );
    }
}

#[test]
fn escaped_dollars_do_not_mark_a_batch_as_template() {
    for line in ["$$100", "$${date(now,\"yyyy\")}"] {
        let compiled = compile_batch(&[line.to_owned()]).unwrap();
        assert!(!compiled.has_expressions(), "{line}");
    }
}

#[test]
fn expression_length_limit_accepts_4096_and_rejects_4097_characters() {
    let accepted = format!("${{\"{}\"}}", "a".repeat(4094));
    let rejected = format!("${{\"{}\"}}", "a".repeat(4095));
    let (mut projects, batch) = fixture_context();
    projects.truncate(1);

    assert_eq!(accepted[2..accepted.len() - 1].chars().count(), 4096);
    assert_eq!(
        compile_batch(&[accepted])
            .unwrap()
            .evaluate(&projects, &batch, &mut FixedRandom)
            .unwrap(),
        ["a".repeat(4094)]
    );
    let error = compile_batch(&[rejected]).unwrap_err();
    assert!(error.message.contains("length"));
}

#[test]
fn compile_errors_carry_one_based_row_and_character_column() {
    let error = compile_batch(&["é ok".into(), "x-${unknown()}".into()]).unwrap_err();
    assert_eq!(error.row, 2);
    assert_eq!(error.column_start, 3);
    assert!(error.column_end > error.column_start);
}

#[test]
fn random_results_are_injected_and_expansion_is_single_pass() {
    assert_eq!(
        evaluate(&["${random_digits(length=4)}-${uuid()}", "${clipboard()}"]).unwrap(),
        ["7777-00000000-0000-0000-0000-000000000001", "${uuid()}"]
    );
}

#[test]
fn failed_compile_does_not_produce_a_batch() {
    assert!(compile_batch(&["ok".into(), "${date(now, \"YYYY\")}".into()]).is_err());
}

#[test]
fn shared_compile_error_fixture_reports_the_requested_rows() {
    let fixture: serde_json::Value = serde_json::from_str(
        &std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../tests/fixtures/template_language.json"
        ))
        .unwrap(),
    )
    .unwrap();
    for case in fixture["compile_errors"].as_array().unwrap() {
        let lines = case["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|v| v.as_str().unwrap().to_owned())
            .collect::<Vec<_>>();
        let error = if case["id"] == "context-sequence-mismatch" {
            let (projects, batch) = fixture_context();
            compile_batch(&lines)
                .unwrap()
                .evaluate(&projects, &batch, &mut FixedRandom)
                .unwrap_err()
        } else {
            compile_batch(&lines).unwrap_err()
        };
        assert_eq!(
            error.row,
            case["row"].as_u64().unwrap() as usize,
            "case {}",
            case["id"]
        );
        assert_eq!(
            error.column_start,
            case["column_start"].as_u64().unwrap() as usize,
            "case {} start",
            case["id"]
        );
        assert_eq!(
            error.column_end,
            case["column_end"].as_u64().unwrap() as usize,
            "case {} end",
            case["id"]
        );
    }
}

#[test]
fn sequence_overflow_and_expansion_bounds_are_reported() {
    let (projects, batch) = fixture_context();
    let compiled = compile_batch(&[
        "${seq(start=9223372036854775807)}".into(),
        "${seq(start=9223372036854775807)}".into(),
    ])
    .unwrap();
    assert_eq!(
        compiled
            .evaluate(&projects, &batch, &mut FixedRandom)
            .unwrap(),
        [i64::MAX.to_string(), "9223372036854775808".into()]
    );
    let oversized = compile_batch(&[format!("{}${{name}}", "x".repeat(1_048_576))]);
    assert!(oversized.is_err());
}

#[test]
fn static_errors_are_rejected_before_random_values_are_requested() {
    assert!(compile_batch(&["${uuid()}".into(), "${seq(step=0)}".into()]).is_err());
}

#[test]
fn syntax_error_columns_count_unicode_characters() {
    let err = compile_batch(&["é${lower(stem) x}".into()]).unwrap_err();
    assert_eq!((err.row, err.column_start, err.column_end), (1, 16, 17));
}

#[test]
fn center_padding_handles_multibyte_fill_without_panicking() {
    assert_eq!(
        evaluate(&["${pad(\"x\",4,fill=\"界\",align=\"center\")}", "plain"]).unwrap()[0],
        "界x界界"
    );
}

#[test]
fn statically_oversized_literal_is_rejected_during_compilation() {
    let err = compile_batch(&["x".repeat(1_048_577)]).unwrap_err();
    assert!(err.message.contains("length"));
}

#[test]
fn named_arguments_are_evaluated_by_name() {
    assert_eq!(
        evaluate(&[
            "${lower(value=stem)}",
            "${date(value=now, format=\"yyyy\")}",
        ])
        .unwrap(),
        ["img-001", "2026"]
    );
    assert_eq!(
        evaluate(&[
            "${replace(value=stem, find=\"IMG\", replacement=\"PIC\")}",
            "${pad(value=\"x\", width=3, fill=\"_\", align=\"right\")}",
        ])
        .unwrap(),
        ["PIC-001", "x__"]
    );
}

#[test]
fn typed_nonliteral_settings_are_accepted_for_context_preflight() {
    for template in [
        "${random_digits(length=index)}",
        "${pad(stem, width=index)}",
        "${seq(start=index)}",
        "${seq(name=stem)}",
        "${seq(width=index)}",
        "${seq(step=index)}",
        "${pad(stem, width=3, fill=ext)}",
        "${pad(stem, width=3, align=stem)}",
        "${date(now, format=stem)}",
    ] {
        assert!(compile_batch(&[template.into()]).is_ok(), "{template}");
    }
    assert!(
        compile_batch(&[
            "${seq(name=\"n\", start=1)}".into(),
            "${seq(name=\"n\", start=2)}".into(),
        ])
        .is_err()
    );
}

#[test]
fn replace_expansion_is_bounded_and_empty_find_is_supported() {
    let (mut projects, batch) = fixture_context();
    let stamp = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 14, 0, 0, 0)
        .unwrap();
    projects[0] = ProjectContext::new(
        "x".repeat(40_000),
        "x".repeat(40_000),
        "x",
        "",
        "p",
        "p",
        stamp,
        stamp,
        1,
        1,
        1,
    );
    let compiled = compile_batch(&["${replace(stem, \"x\", \"xxxxxxxx\")}".into()]).unwrap();
    assert!(
        compiled
            .evaluate(&projects[..1], &batch, &mut FixedRandom)
            .is_err()
    );
    let oversized = ProjectContext::new(
        "x",
        format!("{}x", " ".repeat(65_537)),
        "x",
        "",
        "p",
        "p",
        stamp,
        stamp,
        1,
        1,
        1,
    );
    let trim = compile_batch(&["${trim(stem)}".into()]).unwrap();
    assert!(
        trim.evaluate(&[oversized], &batch, &mut FixedRandom)
            .is_err(),
        "oversized context must be rejected before trimming/cloning"
    );
    assert_eq!(
        evaluate(&["${replace(\"ab\", \"\", \"-\")}", "plain"]).unwrap()[0],
        "-a-b-"
    );
    assert_eq!(
        evaluate(&["${replace(\"ab\", \"\", \"-\", ignore_case=true)}", "plain"]).unwrap()[0],
        "-a-b-"
    );
}

#[test]
fn ignore_case_replace_handles_unicode_case_mapping_length_changes() {
    assert_eq!(
        evaluate(&[
            "${replace(\"İx\", \"x\", \"!\", ignore_case=true)}",
            "plain"
        ])
        .unwrap()[0],
        "İ!"
    );
}

#[test]
fn sequence_max_value_is_usable_until_a_second_value_is_requested() {
    let (projects, batch) = fixture_context();
    let once = compile_batch(&["${seq(start=9223372036854775807)}".into()]).unwrap();
    assert_eq!(
        once.evaluate(&projects[..1], &batch, &mut FixedRandom)
            .unwrap(),
        [i64::MAX.to_string()]
    );
    let twice = compile_batch(&[
        "${seq(start=9223372036854775807)}".into(),
        "${seq(start=9223372036854775807)}".into(),
    ])
    .unwrap();
    assert_eq!(
        twice.evaluate(&projects, &batch, &mut FixedRandom).unwrap(),
        [i64::MAX.to_string(), "9223372036854775808".into()]
    );
}

#[test]
fn oversized_intermediates_cannot_be_hidden_by_a_shrinking_outer_function() {
    let (_, batch) = fixture_context();
    let stamp = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 14, 0, 0, 0)
        .unwrap();
    let project = ProjectContext::new(
        "x",
        "x".repeat(40_000),
        "ΐ".repeat(40_000),
        "",
        "p",
        "p",
        stamp,
        stamp,
        1,
        1,
        1,
    );
    for line in [
        "${trim(replace(stem, \"x\", \"        \"))}tail",
        "${trim(replace(stem, \"\", \"        \"))}tail",
        "${trim(replace(stem, \"\", \"        \", ignore_case=true))}tail",
        "${replace(upper(name), \"Ϊ́\", \"\")}tail",
    ] {
        let compiled = compile_batch(&[line.into()]).unwrap();
        assert!(
            compiled
                .evaluate(std::slice::from_ref(&project), &batch, &mut FixedRandom)
                .is_err(),
            "{line}"
        );
    }
}

#[test]
fn python_output_and_pad_boundaries_are_65536() {
    assert!(compile_batch(&["x".repeat(65_537)]).is_err());
    assert!(compile_batch(&["${pad(\"x\",width=65537)}".into()]).is_err());
    let exact = compile_batch(&["${pad(\"x\",width=65536)}".into()]).unwrap();
    let (_, batch) = fixture_context();
    let stamp = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 14, 0, 0, 0)
        .unwrap();
    let project = ProjectContext::new("x", "x", "x", "", "p", "p", stamp, stamp, 1, 1, 1);
    assert_eq!(
        exact
            .evaluate(&[project], &batch, &mut FixedRandom)
            .unwrap()[0]
            .len(),
        65_536
    );
    let (projects, batch) = fixture_context();
    for text in ["x".repeat(65_536), "界".repeat(65_536)] {
        let exact = compile_batch(std::slice::from_ref(&text)).unwrap();
        assert_eq!(
            exact
                .evaluate(&projects[..1], &batch, &mut FixedRandom)
                .unwrap()[0],
            text
        );
    }
    let unicode_pad = compile_batch(&["${pad(\"x\",width=65536,fill=\"界\")}".into()]).unwrap();
    assert_eq!(
        unicode_pad
            .evaluate(&projects[..1], &batch, &mut FixedRandom)
            .unwrap()[0]
            .chars()
            .count(),
        65_536
    );
    let too_long = compile_batch(&["${pad(\"x\",width=65536)}x".into()]).unwrap();
    assert!(
        too_long
            .evaluate(&projects[..1], &batch, &mut FixedRandom)
            .is_err()
    );
    let transformed = compile_batch(&["${fullwidth(pad(\"x\",width=65536))}".into()]).unwrap();
    assert_eq!(
        transformed
            .evaluate(&projects[..1], &batch, &mut FixedRandom)
            .unwrap()[0]
            .chars()
            .count(),
        65_536
    );
}

#[test]
fn case_insensitive_replace_matches_python_unicode_case_rules() {
    assert_eq!(
        evaluate(&[
            "${replace(\"İx\", \"i\", \"!\", ignore_case=true)}",
            "${replace(\"ſK\", \"sk\", \"!\", ignore_case=true)}",
        ])
        .unwrap(),
        ["!x", "!"]
    );
    assert_eq!(
        evaluate(&[
            "${replace(\"ıİIiſKΣςσµΜμ\", \"i\", \"!\", ignore_case=true)}",
            "${replace(\"Σςσ\", \"σ\", \"!\", ignore_case=true)}",
        ])
        .unwrap(),
        ["!!!!ſKΣςσµΜμ", "!!!"]
    );
    assert_eq!(
        evaluate(&[
            "${replace(\"ß ẞ ss\", \"ß\", \"!\", ignore_case=true)}",
            "${replace(\"µΜμ\", \"μ\", \"!\", ignore_case=true)}",
        ])
        .unwrap(),
        ["! ! ss", "!!!"]
    );
}

#[test]
fn title_function_matches_python_apostrophe_and_unicode_semantics() {
    assert_eq!(
        evaluate(&[
            "${title(\"they're ßTRAẞE\")}",
            "${title(\"hello 12world\")}",
        ])
        .unwrap(),
        ["They'Re Sstraße", "Hello 12World"]
    );
    assert_eq!(
        evaluate(&["${title(\"ǆUNGLE  ǄUKE\")}", "${title(\"ábc\")}",]).unwrap(),
        ["ǅungle  ǅuke", "ÁBc"]
    );
}

#[test]
fn typed_context_arguments_are_evaluated_and_preflighted_before_random_calls() {
    let (mut projects, batch) = fixture_context();
    let stamp = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 14, 0, 0, 0)
        .unwrap();
    projects[0] = ProjectContext::new("a", "a", "a", "", "p/a", "same", stamp, stamp, 1, 1, 2);
    projects[1] = ProjectContext::new("b", "b", "b", "", "p/b", "same", stamp, stamp, 1, 2, 2);
    let compiled = compile_batch(&[
        "${uuid()}-${seq(name=parent,start=index)}".into(),
        "${seq(name=parent,start=index)}".into(),
    ])
    .unwrap();
    let mut random = CountingRandom::default();
    let error = compiled
        .evaluate(&projects, &batch, &mut random)
        .unwrap_err();
    assert_eq!(error.row, 2);
    assert_eq!(
        random.0, 0,
        "deterministic later-row validation precedes earlier random calls"
    );
    let compiled =
        compile_batch(&["${uuid()}".into(), "${date(now,lower(\"QQQQ\"))}".into()]).unwrap();
    let mut random = CountingRandom::default();
    assert!(compiled.evaluate(&projects, &batch, &mut random).is_err());
    assert_eq!(random.0, 0, "nested date settings preflight before RNG");
}

#[test]
fn dynamic_typed_settings_keep_their_values() {
    assert_eq!(
        evaluate(&[
            "${pad(index,width=count)}-${random_digits(length=index)}",
            "${pad(index,width=count)}-${random_digits(length=index)}-${pad(\"x\",width=3,fill=lower(\"A\"))}",
        ])
        .unwrap(),
        ["01-7", "02-77-aax"]
    );
}

#[test]
fn named_argument_expressions_keep_source_evaluation_order() {
    let compiled = compile_batch(&[
        "${replace(replacement=random_digits(length=1),value=uuid(),find=\"0\")}".into(),
        "plain".into(),
    ])
    .unwrap();
    let (projects, batch) = fixture_context();
    let mut random = OrderedRandom::default();
    compiled.evaluate(&projects, &batch, &mut random).unwrap();
    assert_eq!(random.0, ["digits", "uuid"]);
}

#[test]
fn unknown_sequence_names_are_not_treated_as_default_during_preflight() {
    assert_eq!(
        evaluate(&[
            "${seq(name=random_digits(length=index),start=index)}",
            "${seq(name=random_digits(length=index),start=index)}",
        ])
        .unwrap(),
        ["1", "2"]
    );
}

#[test]
fn date_intermediate_overflow_is_rejected_before_outer_replacement() {
    let (mut projects, _) = fixture_context();
    let now = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 14, 13, 5, 9)
        .unwrap();
    let format = "M ".repeat(32_768);
    projects[0] = ProjectContext::new("x", format.clone(), "x", "", "p/x", "p", now, now, 1, 1, 2);
    let batch = BatchContext::new(now, None);
    let compiled = compile_batch(&[
        "${replace(date(now,stem),date(now,stem),\"x\")}".into(),
        "plain".into(),
    ])
    .unwrap();
    assert!(
        compiled
            .evaluate(&projects, &batch, &mut FixedRandom)
            .is_err()
    );
}

#[test]
fn negative_sequence_zero_padding_keeps_the_sign_before_digits() {
    assert_eq!(
        evaluate(&["${seq(start=-1,width=3)}", "plain"]).unwrap()[0],
        "-01"
    );
    assert_eq!(
        evaluate(&["${seq(start=1,width=3)}", "plain"]).unwrap()[0],
        "001"
    );
    assert_eq!(
        evaluate(&["${pad(\"-1\",width=3)}", "plain"]).unwrap()[0],
        "0-1"
    );
}

#[test]
fn integers_and_sequences_support_arbitrary_decimal_precision() {
    assert_eq!(
        evaluate(&[
            "${9223372036854775808}",
            "${pad(9223372036854775808,width=20)}"
        ])
        .unwrap(),
        ["9223372036854775808", "09223372036854775808"]
    );
    assert_eq!(
        evaluate(&[
            "${seq(start=9223372036854775808,step=2)}",
            "${seq(start=9223372036854775808,step=2)}",
        ])
        .unwrap(),
        ["9223372036854775808", "9223372036854775810"]
    );
    assert_eq!(
        evaluate(&[
            "${seq(start=-9223372036854775809,step=-2)}",
            "${seq(start=-9223372036854775809,step=-2)}",
        ])
        .unwrap(),
        ["-9223372036854775809", "-9223372036854775811"]
    );
}

#[test]
fn urldecode_rejects_multibyte_and_plus_escapes_without_panicking() {
    for bad in [
        "${urldecode(\"%中\")}",
        "${urldecode(\"50%折扣.jpg\")}",
        "${urldecode(\"%+a\")}",
        "${urldecode(\"%a\")}",
        "${urldecode(\"%\")}",
        "${urldecode(\"%ZZ\")}",
    ] {
        let error = evaluate(&[bad, "plain"]).unwrap_err();
        assert_eq!(error.message, "invalid URL escape", "{bad}");
    }
    let error = evaluate(&["${urldecode(\"%FF\")}", "plain"]).unwrap_err();
    assert_eq!(error.message, "URL escape is not UTF-8");
    assert_eq!(
        evaluate(&["${urldecode(\"%E4%B8%AD%20a\")}", "plain"]).unwrap()[0],
        "中 a"
    );
}

#[test]
fn lazy_clipboard_loader_runs_zero_times_without_clipboard_and_once_across_batch() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    let (projects, _) = fixture_context();
    let now = FixedOffset::east_opt(0)
        .unwrap()
        .with_ymd_and_hms(2026, 12, 14, 13, 5, 9)
        .unwrap();

    let unused_calls = Arc::new(AtomicUsize::new(0));
    let unused_counter = Arc::clone(&unused_calls);
    let unused_batch = BatchContext::with_clipboard_loader(now, move || {
        unused_counter.fetch_add(1, Ordering::SeqCst);
        Some("should-not-run".into())
    });
    let no_clip = compile_batch(&["${lower(stem)}".into(), "${upper(stem)}".into()]).unwrap();
    assert_eq!(
        no_clip
            .evaluate(&projects, &unused_batch, &mut FixedRandom)
            .unwrap(),
        ["img-001", "IMG-002"]
    );
    assert_eq!(unused_calls.load(Ordering::SeqCst), 0);

    let used_calls = Arc::new(AtomicUsize::new(0));
    let used_counter = Arc::clone(&used_calls);
    let used_batch = BatchContext::with_clipboard_loader(now, move || {
        let n = used_counter.fetch_add(1, Ordering::SeqCst) + 1;
        Some(format!("clip-{n}"))
    });
    let with_clip = compile_batch(&[
        "${clipboard()}-${clipboard()}".into(),
        "${pad(clipboard(), width=8, fill=\"_\")}".into(),
    ])
    .unwrap();
    assert_eq!(
        with_clip
            .evaluate(&projects, &used_batch, &mut FixedRandom)
            .unwrap(),
        ["clip-1-clip-1", "__clip-1"]
    );
    assert_eq!(used_calls.load(Ordering::SeqCst), 1);
}
