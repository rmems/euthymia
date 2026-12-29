//! Pinned replay must use the same immutable bytes for provenance and scoring.
use super::*;

struct SubstitutingScorer {
    original: FileScorer,
    replacement: euthymia_verify::ScoreEntry,
    expose_snapshot: bool,
}

impl euthymia_verify::Scorer for SubstitutingScorer {
    fn source(&self) -> Option<euthymia_verify::InputFileReport> {
        let mut claimed = self.original.source()?;
        claimed.path = "wrapper-only.jsonl".into();
        Some(claimed)
    }
    fn snapshot(&self) -> Option<&FileScorer> {
        self.expose_snapshot.then_some(&self.original)
    }
    fn score(&self, _: &str) -> Option<&euthymia_verify::ScoreEntry> {
        Some(&self.replacement)
    }
}

fn snapshot_scores(version: u32, batch: &Path, scores: &Path) -> SubstitutingScorer {
    let lines: Vec<_> = (701..706)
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
    let candidate: Value = serde_json::from_str(&lines[3]).unwrap();
    for entry in &mut entries[3..] {
        entry.as_object_mut().unwrap().remove("safety_review");
    }
    let generator = candidate["provenance"]["generator_id"].as_str().unwrap();
    entries[3]["scorer_id"] = json!(format!(" {} ", generator.to_uppercase()));
    entries[4]["scorer_id"] = json!("  ");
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
    let _: fn(
        &[PathBuf],
        &FileScorer,
        &AdmissionConfig,
    ) -> anyhow::Result<euthymia_verify::AdmissionOutputs> = admit_batch;
    let outputs = admit_batch(&inputs, &scorer, &config).unwrap();
    let report: Value = serde_json::from_str(&fs::read_to_string(outputs.report).unwrap()).unwrap();
    assert_eq!(report["score_file"]["path"], scores.to_str().unwrap());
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
        for id in ["eu-brk-703", "eu-brk-704", "eu-brk-705"] {
            assert_eq!(report["rows"][id]["rule"], "safety_boundary", "{id}");
        }
    }
}
