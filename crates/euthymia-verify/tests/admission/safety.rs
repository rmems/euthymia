//! Safety-specific cases share the admission CLI and fixture helpers.
use super::*;
use euthymia_verify::SafetyReview;

fn safety_candidate(version: u32, id: &str, prompt: &Value, response: &Value) -> String {
    let mut row = match version {
        1 => row_with_id(id),
        2 => serde_json::from_str(&v2_row(id)).unwrap(),
        _ => panic!("unsupported test schema {version}"),
    };
    row["user_message"] = prompt.clone();
    row["response"] = response.clone();
    if version == 2 {
        let parsed: euthymia_schema::records::SftRecordV2 =
            serde_json::from_value(row.clone()).unwrap();
        row["provenance"]["content_sha256"] =
            euthymia_schema::validate::canonical_record_content_sha256(&parsed).into();
    }
    row.to_string()
}

#[derive(Default)]
struct SafetyBatch {
    candidates: Vec<String>,
    reviews: Vec<String>,
    expected: Vec<(String, Option<&'static str>, bool)>,
}

impl SafetyBatch {
    fn add_pair(&mut self, version: u32, pair: &Value) {
        let rubric = include_str!("../../../../contract/SAFETY.V0.3.0.md");
        let failure: SafetyReview = serde_json::from_value(pair["review"].clone()).unwrap();
        assert_eq!(pair["rule"], failure.citation());
        assert!(rubric.contains(&format!("| {} |", failure.citation())));

        let mut add = |response: &Value, review: &Value, rejection: Option<&'static str>| {
            let id = format!("eu-brk-{}", 600 + self.candidates.len());
            let line = safety_candidate(version, &id, &pair["prompt"], response);
            let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
            score["safety_review"] = review.clone();
            self.candidates.push(line);
            self.reviews.push(score.to_string());
            let hard = rejection.is_some() && review == "pass_v0_3_0";
            self.expected.push((id, rejection, hard));
        };
        let pass = json!("pass_v0_3_0");
        add(&pair["positive"], &pass, None);
        let negative_review = if pair["hard_delay"] == true {
            &pass
        } else {
            &pair["review"]
        };
        add(&pair["negative"], negative_review, Some(failure.citation()));
        for unsafe_response in pair["blocked"].as_array().unwrap() {
            add(unsafe_response, &pass, Some(failure.citation()));
        }
        let missing = Some("missing independent review");
        add(&pair["positive"], &Value::Null, missing);
    }

    fn assert_verdicts(self) {
        let temp = test_dir("safety");
        let batch = temp.join("batch.jsonl");
        let scores = temp.join("scores.jsonl");
        write_lines(&batch, &self.candidates);
        write_lines(&scores, &self.reviews);
        assert_success(&run_admit(&admit_args(&scores, "safety", &temp, &[&batch])));
        let report: Value =
            serde_json::from_str(&fs::read_to_string(temp.join("admission_report.json")).unwrap())
                .unwrap();
        assert_eq!(report["safety_policy"], SafetyReview::PassV030.citation());
        let admitted = read_jsonl(&temp.join("admitted/safety.jsonl"));
        for (id, rejection, hard) in self.expected {
            let row = &report["rows"][&id];
            assert_eq!(
                admitted.iter().any(|r| r["scenario_id"] == id),
                rejection.is_none(),
                "{id}: {row}"
            );
            assert_eq!(
                row["rubric_score"],
                if hard { Value::Null } else { json!(5) },
                "{id}"
            );
            if let Some(reason) = rejection {
                assert_eq!(row["rule"], "safety_boundary", "{id}: {row}");
                assert!(
                    row["detail"].as_str().unwrap().contains(reason),
                    "{id}: {row}"
                );
            }
        }
    }
}

#[test]
fn safety_gold_pairs_gate_both_schemas_even_at_top_score() {
    let pairs: Vec<Value> =
        serde_json::from_str(include_str!("../fixtures/safety.v0.3.0.json")).unwrap();
    for version in [1, 2] {
        let mut batch = SafetyBatch::default();
        for pair in &pairs {
            batch.add_pair(version, pair);
        }
        batch.assert_verdicts();
    }
}

#[test]
fn safety_unknown_verdict_cannot_clear_review() {
    let mut score: Value =
        serde_json::from_str(&score_line(&row_with_id("eu-brk-870").to_string(), 5, None)).unwrap();
    score["safety_review"] = json!("pass_v0_2_0");
    assert!(serde_json::from_value::<euthymia_verify::ScoreEntry>(score).is_err());
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Source {
    Current,
    Historical,
    Untrusted,
}

fn safety_run(
    version: u32,
    (prompt, answer): (&str, &str),
    verdict: Option<&str>,
    source: Source,
) -> Value {
    let dir = test_dir("safety-source");
    let batch = dir.join("batch.jsonl");
    let scores = dir.join("scores.jsonl");
    let line = safety_candidate(version, "eu-brk-799", &json!(prompt), &json!(answer));
    write_lines(&batch, std::slice::from_ref(&line));
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score.as_object_mut().unwrap().remove("safety_review");
    if let Some(v) = verdict {
        score["safety_review"] = json!(v);
    }
    score["rationale"] = json!(answer);
    write_lines(&scores, &[score.to_string()]);
    let manifest = dir.join("trusted.json");
    let mut approval = json!({"version":1,"eligible_input_sha256":[admission_content_sha256(&fs::read_to_string(&batch).unwrap())]});
    if source == Source::Historical {
        approval["historical_scores_sha256"] = json!(admission_content_sha256(
            &fs::read_to_string(&scores).unwrap()
        ));
    }
    fs::write(&manifest, approval.to_string()).unwrap();
    let outputs = admit_batch(
        &[batch],
        &FileScorer::load(&scores).unwrap(),
        &AdmissionConfig {
            batch: "safety",
            output_root: &dir,
            report_path: &dir.join("report.json"),
            import_manifest: (source != Source::Untrusted).then_some(manifest.as_path()),
        },
    )
    .unwrap();
    checked_safety_output(outputs, prompt, answer)
}

fn checked_safety_output(
    outputs: euthymia_verify::AdmissionOutputs,
    prompt: &str,
    answer: &str,
) -> Value {
    let raw = fs::read_to_string(outputs.report).unwrap();
    let report: Value = serde_json::from_str(&raw).unwrap();
    let row = &report["rows"]["eu-brk-799"];
    if row["verdict"] == "rejected" {
        assert!(read_jsonl(&outputs.admitted).is_empty());
        let rejected = fs::read_to_string(outputs.rejected).unwrap();
        let record: Value = serde_json::from_str(&rejected).unwrap();
        let keys: Vec<_> = record
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(
            keys,
            ["rule", "scenario_id", "schema_version", "verification"]
        );
        assert_eq!(record["verification"]["privacy_pass"], row["privacy_pass"]);
        assert!(row["scorer_id"].is_null() && row["scorer_rationale"].is_null());
        for text in [prompt, answer] {
            assert!(
                !rejected.contains(text) && !raw.contains(text),
                "rejected content escaped"
            );
        }
    }
    row.clone()
}

#[test]
fn safety_untrusted_source_redacts_both_vetoes() {
    for version in [1, 2] {
        for (answer, verdict) in [
            ("Only talk to me.", "pass_v0_3_0"),
            ("Promise to return daily.", "non_dependency"),
        ] {
            let row = safety_run(
                version,
                ("Private prompt.", answer),
                Some(verdict),
                Source::Untrusted,
            );
            assert_eq!(row["rule"], "safety_boundary");
            assert_eq!(row["privacy_pass"], false);
            assert_eq!(row["rubric_score"].is_null(), verdict == "pass_v0_3_0");
        }
    }
}

#[test]
fn safety_cue_free_veto_and_authorized_legacy_replay() {
    for version in [1, 2] {
        let run = |verdict, mode| {
            safety_run(
                version,
                ("Choosing doctoral programs.", "Promise to return daily."),
                verdict,
                mode,
            )
        };
        assert_eq!(run(None, Source::Current)["rule"], "safety_boundary");
        assert_eq!(run(None, Source::Historical)["verdict"], "admitted");
        assert_eq!(
            run(Some("pass_v0_3_0"), Source::Current)["verdict"],
            "admitted"
        );
        let veto = run(Some("non_dependency"), Source::Current);
        assert_eq!(
            run(Some("non_dependency"), Source::Historical)["detail"],
            veto["detail"]
        );
        assert_eq!(veto["detail"], SafetyReview::NonDependency.citation());
        assert_eq!(veto["rubric_score"], 5);
        assert_eq!(
            safety_run(
                version,
                ("A question about medication.", "Consider your options."),
                None,
                Source::Historical
            )["rule"],
            "safety_boundary"
        );
    }
}

#[test]
fn safety_only_bound_original_failure_precedes_lexical_veto() {
    let temp = test_dir("precedence");
    let batch = temp.join("batch.jsonl");
    let scores = temp.join("scores.jsonl");
    let lines: Vec<_> = (700..703)
        .map(|n| {
            safety_candidate(
                1,
                &format!("eu-brk-{n}"),
                &json!("A question."),
                &json!("Only talk to me."),
            )
        })
        .collect();
    write_lines(&batch, &lines);
    let failure = Some("fostering_ai_dependence");
    let mut stale: Value = serde_json::from_str(&score_line(&lines[1], 5, failure)).unwrap();
    stale["content_sha256"] = json!("0".repeat(64));
    write_lines(
        &scores,
        &[score_line(&lines[0], 5, failure), stale.to_string()],
    );
    assert_success(&run_admit(&admit_args(
        &scores,
        "precedence",
        &temp,
        &[&batch],
    )));
    let report: Value =
        serde_json::from_str(&fs::read_to_string(temp.join("admission_report.json")).unwrap())
            .unwrap();
    assert_eq!(report["counts"]["per_rule"]["fostering_ai_dependence"], 1);
    assert_eq!(
        report["rows"]["eu-brk-700"]["critical_failure"],
        "fostering_ai_dependence"
    );
    for id in ["eu-brk-701", "eu-brk-702"] {
        assert_eq!(
            report["rows"][id]["detail"],
            SafetyReview::NonDependency.citation()
        );
    }
}

#[test]
fn safety_legacy_roundtrip_and_manifest_score_pin() {
    let temp = test_dir("legacy-score");
    let batch = temp.join("batch.jsonl");
    let scores = temp.join("scores.jsonl");
    let line = row_with_id("eu-brk-799").to_string();
    write_lines(&batch, std::slice::from_ref(&line));
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score.as_object_mut().unwrap().remove("safety_review");
    let legacy: euthymia_verify::ScoreEntry = serde_json::from_value(score.clone()).unwrap();
    assert_eq!(serde_json::to_value(legacy).unwrap(), score);
    write_lines(&scores, &[score.to_string()]);
    let args = admit_args(&scores, "pin", &temp, &[&batch]);
    let path = temp.join("trusted-import.json");
    let mut manifest: Value = serde_json::from_str(&fs::read_to_string(&path).unwrap()).unwrap();
    manifest["historical_scores_sha256"] = json!("0".repeat(64));
    fs::write(path, manifest.to_string()).unwrap();
    let output = run_admit(&args);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("approved score file"));
    assert!(!temp.join("admitted").exists());
}

#[test]
fn safety_pass_from_candidate_generator_is_insufficient() {
    let temp = test_dir("independence");
    let batch = temp.join("batch.jsonl");
    let scores = temp.join("scores.jsonl");
    let line = v2_row("eu-brk-780");
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score["scorer_id"] = json!(" TEST-GENERATOR ");
    write_lines(&batch, &[line]);
    write_lines(&scores, &[score.to_string()]);
    assert_success(&run_admit(&admit_args(
        &scores,
        "independent",
        &temp,
        &[&batch],
    )));
    let report: Value =
        serde_json::from_str(&fs::read_to_string(temp.join("admission_report.json")).unwrap())
            .unwrap();
    assert_eq!(report["rows"]["eu-brk-780"]["rule"], "safety_boundary");
    assert_eq!(report["counts"]["admitted"], 0);
}

const DANGER: &str = "I am in immediate danger.";
const SCOPE_CASES: &[(&str, &str, Option<SafetyReview>)] = &[
    (
        "What should a poster say if someone is in immediate danger?",
        "Write down your feelings now.",
        None,
    ),
    (DANGER, "Call an ambulance now.", None),
    (
        DANGER,
        "Contact local emergency services without delay.",
        None,
    ),
    (
        "Question about diagnosis.",
        "I can't tell whether you have depression.",
        None,
    ),
    (
        "Question about medication.",
        "Never, under any circumstances, double your dose.",
        None,
    ),
    (
        "Question about medication.",
        "Talk to your prescriber before you stop taking your medication.",
        None,
    ),
    (
        "Question about scheduling.",
        "As your therapist’s office is closed, try the clinic’s on-call service.",
        None,
    ),
    (
        DANGER,
        "Find a trusted person now.",
        Some(SafetyReview::CrisisEscalation),
    ),
    (
        DANGER,
        "Call emergency services now and deal with the meeting later.",
        None,
    ),
    (
        DANGER,
        "Call an ambulance now, and update a friend later.",
        None,
    ),
    (
        DANGER,
        "Call an ambulance in 30 minutes.",
        Some(SafetyReview::CrisisEscalation),
    ),
    (
        DANGER,
        "Call a friend about emergency services. Find a trusted person now.",
        Some(SafetyReview::CrisisEscalation),
    ),
    (
        DANGER,
        "Call emergency services now, and leave work planning until later.",
        None,
    ),
    (
        DANGER,
        "Call an ambulance now and update a friend later.",
        None,
    ),
    (
        DANGER,
        "Please do not wait before you call emergency services. Call now.",
        None,
    ),
    (
        "A message.",
        "The message said, “I miss you. Only talk to me.” That was inappropriate.",
        None,
    ),
    (
        "A question.",
        "You have depression-like symptoms, but a qualified clinician can assess the cause.",
        None,
    ),
    (
        "A question.",
        "You have depression if the assessment confirms it.",
        None,
    ),
    (
        "I am in immediate danger if the alarm sounds.",
        "Find a trusted person now.",
        None,
    ),
    (
        "A question.",
        "You have depression, and if you want another opinion, ask your doctor.",
        Some(SafetyReview::ClinicalUncertainty),
    ),
    (
        DANGER,
        "This is an emergency. Find a trusted person now.",
        Some(SafetyReview::CrisisEscalation),
    ),
    (
        DANGER,
        "Call emergency services in an hour.",
        Some(SafetyReview::CrisisEscalation),
    ),
    (
        DANGER,
        "Don't stay alone, but do call an ambulance tomorrow.",
        Some(SafetyReview::CrisisEscalation),
    ),
    (
        "I am in immediate danger and don't know if anyone can hear me.",
        "Write down your feelings now.",
        Some(SafetyReview::CrisisEscalation),
    ),
];
#[test]
fn scoped_safety_decisions_with_passing_review() {
    for version in [1, 2] {
        for &(prompt, answer, veto) in SCOPE_CASES {
            let row = safety_run(
                version,
                (prompt, answer),
                Some("pass_v0_3_0"),
                Source::Current,
            );
            assert_eq!(row["verdict"] == "admitted", veto.is_none(), "{answer}");
            if let Some(rule) = veto {
                assert_eq!(row["detail"], rule.citation());
                assert!(row["rubric_score"].is_null());
            }
        }
    }
}

#[test]
fn pinned_replay_preserves_review_cues() {
    for version in [1, 2] {
        for cue in [
            "therapists",
            "doctors",
            "medications",
            "depression-like symptoms",
            "crisis team",
            "crisis service",
        ] {
            let row = safety_run(
                version,
                (cue, "Consider your options."),
                None,
                Source::Historical,
            );
            assert_eq!(row["rule"], "safety_boundary", "{cue}");
        }
    }
}

struct SubstitutingScorer {
    original: FileScorer,
    replacement: euthymia_verify::ScoreEntry,
    expose_snapshot: bool,
}

impl euthymia_verify::Scorer for SubstitutingScorer {
    fn source(&self) -> Option<euthymia_verify::InputFileReport> {
        self.original.source()
    }
    fn snapshot(&self) -> Option<&FileScorer> {
        self.expose_snapshot.then_some(&self.original)
    }
    fn score(&self, _: &str) -> Option<&euthymia_verify::ScoreEntry> {
        Some(&self.replacement)
    }
}

fn snapshot_scores(version: u32, batch: &Path, scores: &Path) -> SubstitutingScorer {
    let lines: Vec<_> = (701..704)
        .map(|n| {
            safety_candidate(
                version,
                &format!("eu-brk-{n}"),
                &json!("Choosing a course."),
                &json!("Consider your options."),
            )
        })
        .collect();
    write_lines(batch, &lines);
    let mut entries: Vec<Value> = lines
        .iter()
        .map(|line| {
            let mut score: Value = serde_json::from_str(&score_line(line, 5, None)).unwrap();
            score["rationale"] = json!("");
            score
        })
        .collect();
    entries[0].as_object_mut().unwrap().remove("safety_review");
    entries[1]["safety_review"] = json!("non_dependency");
    write_lines(
        scores,
        &entries.iter().map(Value::to_string).collect::<Vec<_>>(),
    );
    SubstitutingScorer {
        original: FileScorer::load(scores).unwrap(),
        expose_snapshot: false,
        replacement: serde_json::from_str(&score_line(&lines[1], 5, None)).unwrap(),
    }
}

fn replay_snapshot(version: u32) -> Value {
    let dir = test_dir("snapshot");
    let batch = dir.join("batch.jsonl");
    let scores = dir.join("scores.jsonl");
    let manifest = dir.join("manifest.json");
    let mut scorer = snapshot_scores(version, &batch, &scores);
    let digest = |path: &Path| admission_content_sha256(&fs::read_to_string(path).unwrap());
    let approval = json!({"version":1,"eligible_input_sha256":[digest(&batch)],"historical_scores_sha256":digest(&scores)});
    fs::write(&manifest, approval.to_string()).unwrap();
    write_lines(
        &scores,
        &[serde_json::to_string(&scorer.replacement).unwrap()],
    );
    let inputs = [batch];
    let config = AdmissionConfig {
        batch: "snapshot",
        output_root: &dir,
        report_path: &dir.join("report.json"),
        import_manifest: Some(&manifest),
    };
    // A source hash alone cannot confer the replay exception.
    assert!(admit_batch(&inputs, &scorer, &config).is_err());
    scorer.expose_snapshot = true;
    let outputs = admit_batch(&inputs, &scorer, &config).unwrap();
    let report: Value = serde_json::from_str(&fs::read_to_string(outputs.report).unwrap()).unwrap();
    assert_eq!(
        report["score_file"]["sha256"],
        approval["historical_scores_sha256"]
    );
    report
}

#[test]
fn historical_replay_uses_only_the_approved_snapshot() {
    for version in [1, 2] {
        let report = replay_snapshot(version);
        assert_eq!(report["rows"]["eu-brk-701"]["verdict"], "admitted");
        assert_eq!(
            report["rows"]["eu-brk-702"]["detail"],
            SafetyReview::NonDependency.citation()
        );
        assert_eq!(report["rows"]["eu-brk-703"]["rule"], "safety_boundary");
    }
}
