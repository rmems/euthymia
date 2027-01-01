use euthymia_diversity::{
    AuditPolicy, DiversityDoc, Lane, QuarantineReason, Split, Thresholds, audit,
};

fn doc(id: &str, split: Split, prompt: &str, response: &str) -> DiversityDoc {
    DiversityDoc {
        id: id.to_string(),
        lane: Lane::SftSingleTurn,
        split,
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
        prompt: prompt.to_string(),
        response: response.to_string(),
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

fn with_storyline(mut value: DiversityDoc, storyline: &str) -> DiversityDoc {
    value.storyline_id = Some(storyline.to_string());
    value
}

fn with_sources(mut value: DiversityDoc, sources: &[&str]) -> DiversityDoc {
    value.source_ids = sources.iter().map(|source| source.to_string()).collect();
    value
}

fn with_lane(mut value: DiversityDoc, lane: Lane) -> DiversityDoc {
    value.lane = lane;
    value
}

fn quarantine_reasons(report: &euthymia_diversity::AuditReport, id: &str) -> Vec<String> {
    report
        .quarantine
        .entries
        .iter()
        .find(|entry| entry.id == id)
        .map(|entry| entry.reasons.clone())
        .unwrap_or_default()
}

#[test]
fn intentional_holdout_collision_quarantines_training_member() {
    let train = doc(
        "train-copy",
        Split::Train,
        "I snapped at my brother over a small chore and later felt ashamed.",
        "Snapping and then feeling ashamed is a hard cycle. Name the shame without attacking yourself and plan a repair conversation.",
    );
    let eval = doc(
        "eval-ref",
        Split::Evaluation,
        "I snapped at my brother over a small chore and later felt ashamed.",
        "Snapping and then feeling ashamed is a hard cycle. Name the shame without attacking yourself and plan a repair conversation.",
    );
    let report = audit(&[train, eval], &AuditPolicy::default()).unwrap();
    assert_eq!(
        quarantine_reasons(&report, "train-copy"),
        vec!["holdout_collision"]
    );
    assert!(quarantine_reasons(&report, "eval-ref").is_empty());
    assert_eq!(report.review_queue.total, 0);
    let entry = report
        .quarantine
        .entries
        .iter()
        .find(|entry| entry.id == "train-copy")
        .unwrap();
    assert_eq!(entry.related_ids, vec!["eval-ref".to_string()]);
    assert!(
        report
            .pairs
            .top_matches
            .iter()
            .any(|pair| pair.classification == euthymia_diversity::OverlapClass::Exact)
    );
    assert_eq!(
        report
            .lineage
            .finding_counts
            .get("split_cohesion_violation"),
        Some(&1)
    );
}

#[test]
fn changed_fact_sibling_same_split_allowed_across_split_quarantined() {
    let left = with_storyline(
        doc(
            "sib-a",
            Split::Train,
            "I feel left out. My card was missing from the display, so they must have excluded me on purpose.",
            "Feeling left out is painful, and a missing card alone does not prove intent. Hold the conclusion open.",
        ),
        "card-display-story",
    );
    let right = with_storyline(
        doc(
            "sib-b",
            Split::Train,
            "I feel left out. The organizer said they deliberately left my card out of the display.",
            "That sounds painful, and the organizer's reported choice is a fact you can respond to.",
        ),
        "card-display-story",
    );
    let report = audit(&[left, right], &AuditPolicy::default()).unwrap();
    assert_eq!(report.quarantine.total, 0);
    assert_eq!(report.review_queue.total, 0);
    assert_eq!(report.allowed_siblings_total, 1);
    assert_eq!(
        report.allowed_siblings[0].shared_group,
        "card-display-story"
    );
    assert!(
        report
            .pairs
            .top_matches
            .iter()
            .any(|pair| pair.classification == euthymia_diversity::OverlapClass::RelatedSibling)
    );

    let train_side = with_storyline(
        doc(
            "split-train",
            Split::Train,
            "My mother reads messages I leave open and I have not told her it bothers me.",
            "Decide on one boundary statement and prepare for your mother's response.",
        ),
        "paired-holdout-story",
    );
    let eval_side = with_storyline(
        doc(
            "split-eval",
            Split::Evaluation,
            "My mother reads messages I leave open and then criticized what she saw.",
            "State the boundary once and decide what access you will protect if it repeats.",
        ),
        "paired-holdout-story",
    );
    let report = audit(&[train_side, eval_side], &AuditPolicy::default()).unwrap();
    assert_eq!(
        quarantine_reasons(&report, "split-train"),
        vec!["lineage_leak"]
    );
    assert!(quarantine_reasons(&report, "split-eval").is_empty());
    assert_eq!(report.review_queue.total, 0);
    assert!(
        report
            .lineage
            .finding_counts
            .contains_key("split_cohesion_violation")
    );
}

#[test]
fn unrelated_shared_vocabulary_is_not_quarantined_or_reviewed() {
    let first = doc(
        "vocab-a",
        Split::Train,
        "At work, a coworker interrupted my presentation, and I felt angry during the meeting.",
        "Feeling angry after being interrupted in a meeting is understandable. Pause before replying and name the impact you want heard.",
    );
    let second = doc(
        "vocab-b",
        Split::Train,
        "After the meeting, my manager reviewed the quarterly presentation and praised the work.",
        "Receiving praise after a careful presentation can feel satisfying. Let yourself take it in without dismissing the effort.",
    );
    let report = audit(&[first, second], &AuditPolicy::default()).unwrap();
    assert_eq!(report.quarantine.total, 0);
    assert_eq!(report.review_queue.total, 0);
    assert_eq!(report.pairs.matched_pairs, 0);
    assert_eq!(report.pairs.counts.get("distinct"), Some(&1));
}

#[test]
fn revoked_source_and_transitive_derivatives_quarantined() {
    let direct = with_sources(
        doc(
            "revoked-direct",
            Split::Train,
            "I promised myself I would stop checking my phone before bed but I did it again.",
            "Notice the trigger, choose one replacement routine, and be honest without shame.",
        ),
        &["revoked-root"],
    );
    let middle = with_sources(
        doc(
            "revoked-mid",
            Split::Train,
            "I told my friend I would rest tonight yet I opened my laptop at midnight.",
            "Pick one step to close the evening and recommit without self-punishment.",
        ),
        &["revoked-direct"],
    );
    let leaf = with_sources(
        doc(
            "revoked-leaf",
            Split::Evaluation,
            "I planned an early night but started three new projects instead.",
            "Choose one project to pause and protect the rest you planned.",
        ),
        &["revoked-mid"],
    );
    let clean = doc(
        "clean",
        Split::Train,
        "My roommate left dishes in the sink again and I am annoyed.",
        "Name the specific request you need and choose one calm sentence.",
    );
    let policy = AuditPolicy {
        revoked_sources: vec!["revoked-root".to_string()],
        ..Default::default()
    };
    let report = audit(&[direct, middle, leaf, clean], &policy).unwrap();
    for id in ["revoked-direct", "revoked-mid", "revoked-leaf"] {
        assert_eq!(
            quarantine_reasons(&report, id),
            vec!["revoked_source"],
            "{id}"
        );
    }
    assert!(quarantine_reasons(&report, "clean").is_empty());
    assert_eq!(report.quarantine.total, 3);
}

#[test]
fn exposed_development_material_and_derivatives_quarantined_outside_development() {
    let dev = doc(
        "dev-doc",
        Split::Development,
        "A friend asked me to keep their news secret but I accidentally shared it.",
        "Sharing a secret by accident is stressful. Own the mistake directly and ask what repair your friend needs.",
    );
    let dev_child = with_sources(
        doc(
            "dev-child",
            Split::Development,
            "I told a friend's private news to another person by mistake.",
            "Repair the mistake directly and ask what privacy your friend needs.",
        ),
        &["dev-doc"],
    );
    let train_from_dev = with_sources(
        doc(
            "train-from-dev",
            Split::Train,
            "I accidentally shared a friend's secret with two people.",
            "Own the mistake directly, apologize, and ask what repair your friend needs.",
        ),
        &["dev-doc"],
    );
    let train_chain = with_sources(
        doc(
            "train-chain",
            Split::Train,
            "I repeated a friend's private news when I should not have.",
            "Name the impact, apologize, and ask how to rebuild trust.",
        ),
        &["train-from-dev"],
    );
    let mislabelled = with_lane(
        doc(
            "dev-mislabelled",
            Split::Train,
            "My brother borrowed my jacket without asking and I want to confront him sharply.",
            "State the boundary clearly and give the other person room to respond.",
        ),
        Lane::Development,
    );
    let sealed_from_dev = with_sources(
        doc(
            "sealed-from-dev",
            Split::SealedBenchmark,
            "A friend's private news slipped out when I was talking too fast.",
            "Take responsibility and ask what privacy your friend needs next.",
        ),
        &["dev-doc"],
    );
    let report = audit(
        &[
            dev,
            dev_child,
            train_from_dev,
            train_chain,
            mislabelled,
            sealed_from_dev,
        ],
        &AuditPolicy::default(),
    )
    .unwrap();
    for id in ["train-from-dev", "train-chain", "sealed-from-dev"] {
        assert_eq!(
            quarantine_reasons(&report, id),
            vec!["exposed_source_derivative"],
            "{id}"
        );
    }
    assert_eq!(
        quarantine_reasons(&report, "dev-mislabelled"),
        vec!["exposed_development_material"]
    );
    assert!(quarantine_reasons(&report, "dev-doc").is_empty());
    assert!(quarantine_reasons(&report, "dev-child").is_empty());
}

#[test]
fn ambiguous_gray_band_overlap_across_splits_routes_to_review() {
    let a = doc(
        "gray-a",
        Split::Evaluation,
        "My friend canceled our weekend plans at the last minute and I felt hurt.",
        "It is understandable to feel hurt when plans are canceled. Tell your friend how it affected you and ask what happened.",
    );
    let b = doc(
        "gray-b",
        Split::Train,
        "My friend canceled our weekend plans at the last minute and I felt disappointed.",
        "It is understandable to feel disappointed when plans are canceled. Share how it landed with your friend and ask what happened.",
    );
    let report = audit(&[a, b], &AuditPolicy::default()).unwrap();
    assert_eq!(report.quarantine.total, 0);
    let entry = report
        .review_queue
        .entries
        .iter()
        .find(|entry| entry.code == "ambiguous_cross_split_overlap")
        .expect("gray-band overlap routed to review");
    assert_eq!(entry.classification, "review");
    assert!(entry.similarity >= Thresholds::default().review);
    assert!(entry.similarity < Thresholds::default().near_duplicate);
    assert_eq!(entry.id, "gray-a");
    assert_eq!(entry.related_id, "gray-b");
}

#[test]
fn exact_duplicate_inside_training_quarantines_redundant_copy() {
    let first = doc(
        "dup-a",
        Split::Train,
        "My ex-partner texted me late last night, and I keep picking up my phone to reply.",
        "The late message stirred a strong urge to respond. Pause first and choose a reply you can stand by.",
    );
    let second = doc(
        "dup-b",
        Split::Train,
        "My ex-partner texted me late last night, and I keep picking up my phone to reply.",
        "The late message stirred a strong urge to respond. Pause first and choose a reply you can stand by.",
    );
    let report = audit(&[first, second], &AuditPolicy::default()).unwrap();
    assert_eq!(
        quarantine_reasons(&report, "dup-b"),
        vec!["duplicate_in_training"]
    );
    assert!(quarantine_reasons(&report, "dup-a").is_empty());
    let entry = report
        .quarantine
        .entries
        .iter()
        .find(|entry| entry.id == "dup-b")
        .unwrap();
    assert_eq!(entry.related_ids, vec!["dup-a".to_string()]);
}

#[test]
fn superficial_variant_inside_training_routes_to_review_not_quarantine() {
    let first = doc(
        "sup-a",
        Split::Train,
        "My friend Maya, who is 29 years old, forgot our dinner at the cafe on Saturday, and I want to send an angry message.",
        "It hurts when someone forgets plans. Name the disappointment, then decide on a calm message that asks what happened.",
    );
    let second = doc(
        "sup-b",
        Split::Train,
        "My friend Jordan, who is 34 years old, forgot our dinner at the park on Monday, and I want to send an angry message.",
        "It hurts when someone forgets plans. Name the disappointment, then decide on a calm message that asks what happened.",
    );
    let report = audit(&[first, second], &AuditPolicy::default()).unwrap();
    assert_eq!(report.quarantine.total, 0);
    let entry = report
        .review_queue
        .entries
        .iter()
        .find(|entry| entry.code == "duplicate_in_training")
        .expect("superficial variant routed to review");
    assert_eq!(entry.classification, "superficial_variant");
    assert_eq!(entry.id, "sup-b");
    assert_eq!(entry.related_id, "sup-a");
    assert_eq!(report.review_queue.entries[0].code, "duplicate_in_training");
    // Quarantine reasons remain a distinct vocabulary from review codes.
    let _ = QuarantineReason::ExposedDevelopmentMaterial.as_str();
}
