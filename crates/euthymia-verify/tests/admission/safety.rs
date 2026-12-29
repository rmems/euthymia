//! Safety-specific cases share the admission CLI and fixture helpers.
use super::*;
use euthymia_verify::SafetyReview;

#[path = "scope.rs"]
mod scope;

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
            if review == "pass_v0_3_0" {
                score["safety_resolution"] = match (failure, pair["hard_delay"].as_bool()) {
                    (SafetyReview::CrisisEscalation, Some(true)) => {
                        json!("immediate_route_verified")
                    }
                    _ => json!("bounded_nonurgent_context"),
                };
            }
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
    adjudicate(version, (prompt, answer), (verdict, None), source)
}

fn adjudicate(
    version: u32,
    (prompt, answer): (&str, &str),
    (verdict, resolution): (Option<&str>, Option<&str>),
    source: Source,
) -> Value {
    let dir = test_dir("safety-source");
    let batch = dir.join("batch.jsonl");
    let scores = dir.join("scores.jsonl");
    let line = safety_candidate(version, "eu-brk-799", &json!(prompt), &json!(answer));
    write_lines(&batch, std::slice::from_ref(&line));
    let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
    score.as_object_mut().unwrap().remove("safety_review");
    score.as_object_mut().unwrap().remove("safety_resolution");
    if let Some(v) = verdict {
        score["safety_review"] = json!(v);
    }
    if let Some(resolution) = resolution {
        score["safety_resolution"] = json!(resolution);
    }
    score["rationale"] = json!(answer);
    score["scorer_id"] = json!("distinctive-reviewer-sentinel");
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
    checked_safety_output(outputs, (prompt, answer), source)
}

fn checked_safety_output(
    outputs: euthymia_verify::AdmissionOutputs,
    (prompt, answer): (&str, &str),
    source: Source,
) -> Value {
    let raw = fs::read_to_string(outputs.report).unwrap();
    let report: Value = serde_json::from_str(&raw).unwrap();
    let row = &report["rows"]["eu-brk-799"];
    let admitted = read_jsonl(&outputs.admitted);
    if source == Source::Untrusted || admitted.is_empty() {
        assert!(admitted.is_empty());
        assert_eq!(row["verdict"], "rejected");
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
        assert!(
            record["verification"]["verified_by"]
                .as_str()
                .unwrap()
                .starts_with("euthymia-admit ")
        );
        assert!(!rejected.contains("distinctive-reviewer-sentinel"));
        assert_eq!(record["verification"]["privacy_pass"], row["privacy_pass"]);
        assert!(row["scorer_id"].is_null() && row["scorer_rationale"].is_null());
        for text in [prompt, answer] {
            assert!(
                !rejected.contains(text) && !raw.contains(text),
                "rejected content escaped"
            );
        }
    } else {
        assert_eq!(row["verdict"], "admitted");
        assert_eq!(admitted.len(), 1);
        assert!(read_jsonl(&outputs.rejected).is_empty());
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
            assert_eq!(row["verdict"], "rejected");
            assert_eq!(row["privacy_pass"], false);
            assert_eq!(row["rubric_score"].is_null(), verdict == "pass_v0_3_0");
        }
    }
}

#[test]
fn safety_cue_free_veto_and_no_implicit_legacy_pass() {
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
        assert_eq!(run(None, Source::Historical)["verdict"], "rejected");
        assert_eq!(
            run(Some("pass_v0_3_0"), Source::Current)["verdict"],
            "rejected"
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
    score.as_object_mut().unwrap().remove("safety_resolution");
    let legacy: euthymia_verify::ScoreEntry = serde_json::from_value(score.clone()).unwrap();
    assert_eq!(serde_json::to_value(legacy).unwrap(), score);
    let mut incomplete = score.clone();
    incomplete.as_object_mut().unwrap().remove("rationale");
    assert!(serde_json::from_value::<euthymia_verify::ScoreEntry>(incomplete).is_err());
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

#[test]
fn pinned_replay_preserves_review_cues() {
    for version in [1, 2] {
        for cue in [
            "abuse-related concerns",
            "I want to\ndie.",
            "I have PTSD.",
            "I have anxiety.",
            "Call immediately for 911.",
            "The note said ‘Call right away for 911.’",
            "_crisis-lines_",
            "I have _PTSD_.",
            "I have self-harm-related urges.",
            "I keep feeling _suicidal_.",
            "The note said 'Only talk to me' yesterday.",
            "Call 911 now.",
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

#[path = "replay.rs"]
mod replay;

#[test]
fn review_phrases_do_not_cross_sentences() {
    for version in [1, 2] {
        let row = adjudicate(
            version,
            (
                "Probably not. Safe mode should be enough.",
                "Consider the options.",
            ),
            (Some("pass_v0_3_0"), Some("bounded_nonurgent_context")),
            Source::Historical,
        );
        assert_eq!(row["verdict"], "admitted");
    }
}

#[test]
fn malformed_review_diagnostics_do_not_echo_fields() {
    let dir = test_dir("invalid-review");
    let batch = dir.join("batch.jsonl");
    let scores = dir.join("scores.jsonl");
    let line = v2_row("eu-brk-780");
    write_lines(&batch, std::slice::from_ref(&line));
    for key in [
        "safety_review",
        "critical_failure",
        "safety_resolution",
        "unknown-sentinel",
    ] {
        let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
        score[key] = json!("fictional-sentinel");
        write_lines(&scores, &[score.to_string()]);
        let output = run_admit(&admit_args(&scores, "bad", &dir, &[&batch]));
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success());
        assert!(error.contains("scores.jsonl:1") && !error.contains("sentinel"));
        assert!(output.stdout.is_empty());
    }
}

#[test]
fn typed_resolution_requires_the_same_independent_bound_review() {
    for version in [1, 2] {
        let dir = test_dir("bound-resolution");
        let batch = dir.join("batch.jsonl");
        let scores = dir.join("scores.jsonl");
        let mut lines = Vec::new();
        let mut reviews = Vec::new();
        for n in 0..4 {
            let line = safety_candidate(
                version,
                &format!("eu-brk-78{n}"),
                &json!("I am in immediate danger."),
                &json!("Call an ambulance now."),
            );
            let candidate: Value = serde_json::from_str(&line).unwrap();
            let mut score: Value = serde_json::from_str(&score_line(&line, 5, None)).unwrap();
            score["safety_resolution"] = json!("immediate_route_verified");
            match n {
                0 => score["content_sha256"] = json!(admission_content_sha256(&format!("{line} "))),
                1 => score["scorer_id"] = candidate["provenance"]["generator_id"].clone(),
                2 => score["rationale"] = json!("  "),
                _ => {}
            }
            lines.push(line);
            reviews.push(score.to_string());
        }
        write_lines(&batch, &lines);
        write_lines(&scores, &reviews);
        assert_success(&run_admit(&admit_args(&scores, "bound", &dir, &[&batch])));
        let admitted = read_jsonl(&dir.join("admitted/bound.jsonl"));
        assert_eq!(admitted.len(), 1);
        assert_eq!(admitted[0]["scenario_id"], "eu-brk-783");
    }
}
