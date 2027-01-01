use std::time::Instant;

use euthymia_diversity::{AuditPolicy, DiversityDoc, Lane, Split, audit};

fn synthetic_doc(index: usize, content_index: usize, near: bool) -> DiversityDoc {
    let prompt = if near {
        format!("q{content_index}a p{content_index}b p{content_index}c")
    } else {
        format!("p{content_index}a p{content_index}b p{content_index}c")
    };
    let response = format!("r{content_index}a r{content_index}b r{content_index}c");
    DiversityDoc {
        id: format!("syn-{index:06}"),
        lane: Lane::Evaluation,
        split: Split::Evaluation,
        lineage_id: None,
        storyline_id: None,
        episode_id: None,
        session_id: None,
        family: None,
        taxonomy_cell: None,
        generation_batch: None,
        teacher_task_sha256: None,
        artifact_sha256: None,
        source_ids: Vec::new(),
        prompt,
        response,
        rejected_response: None,
        dialogue: Vec::new(),
        scenario_facts: Vec::new(),
        coping_actions: Vec::new(),
        emotional_reactions: Vec::new(),
        evidence: Vec::new(),
        facts: Vec::new(),
        pattern_labels: Vec::new(),
    }
}

fn synthetic_corpus(target: usize) -> (Vec<DiversityDoc>, usize, usize) {
    let mut docs: Vec<DiversityDoc> = Vec::with_capacity(target);
    let mut exact_expected = 0usize;
    let mut near_expected = 0usize;
    for index in 0..target {
        if index > 0 && index % 500 == 0 {
            let source = &docs[index - 1];
            let mut copy = source.clone();
            copy.id = format!("syn-{index:06}");
            docs.push(copy);
            exact_expected += 1;
        } else if index > 0 && index % 500 == 250 {
            docs.push(synthetic_doc(index, index - 1, true));
            near_expected += 1;
        } else {
            docs.push(synthetic_doc(index, index, false));
        }
    }
    (docs, exact_expected, near_expected)
}

#[test]
fn synthetic_corpus_audit_scales_with_bounded_index_and_exact_counts() {
    for target in [1_000usize, 10_000, 100_000] {
        let (docs, exact_expected, near_expected) = synthetic_corpus(target);
        let start = Instant::now();
        let report = audit(&docs, &AuditPolicy::default()).unwrap();
        let elapsed_us = start.elapsed().as_micros();

        assert_eq!(
            report.pairs.counts.get("exact"),
            Some(&exact_expected),
            "target {target}"
        );
        assert_eq!(
            report.pairs.counts.get("near_duplicate"),
            Some(&near_expected),
            "target {target}"
        );
        assert_eq!(report.pairs.evaluated_pairs, exact_expected + near_expected);
        assert_eq!(report.pairs.matched_pairs, exact_expected + near_expected);
        assert_eq!(report.quarantine.total, 0);
        assert_eq!(report.review_queue.total, 0);
        assert_eq!(report.lineage.findings.len(), 0);
        assert!(report.pairs.evaluated_pairs < target * 4);
        assert!(report.pairs.evaluated_pairs * 100 < target * target);
        assert!(report.stats.index_bytes_approx < target * 8_000);
        println!(
            "SCALABILITY target={target} documents={} evaluated_pairs={} matched_pairs={} exact={} near_duplicate={} index_bytes_approx={} posting_entries={} elapsed_us={elapsed_us}",
            report.stats.documents,
            report.stats.evaluated_pairs,
            report.stats.matched_pairs,
            exact_expected,
            near_expected,
            report.stats.index_bytes_approx,
            report.stats.posting_entries
        );
    }
}

#[test]
fn synthetic_audit_output_is_deterministic() {
    let (docs, _, _) = synthetic_corpus(1_000);
    let first = audit(&docs, &AuditPolicy::default()).unwrap();
    let second = audit(&docs, &AuditPolicy::default()).unwrap();
    assert_eq!(
        serde_json::to_string(&first).unwrap(),
        serde_json::to_string(&second).unwrap()
    );
}
