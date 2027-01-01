//! Offline checks for the separately versioned v2 template set.
//!
//! v1 calibration bytes stay pinned by a snapshot hash. v2 is checked for
//! request-mode coverage, reply shape, report metrics, paired evidence fixtures,
//! reviewer-metadata isolation and fail-closed configuration.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use euthymia_generate::plan::{SlotBlueprint, build_plan};
use euthymia_generate::procedural::{generate_batch_records, validate_records};
use euthymia_generate::taxonomy::{Taxonomy, load_taxonomy, relationship_pool};
use euthymia_generate::template_v2::{self, RequestMode};
use euthymia_generate::{GenerationConfig, TemplateVersion, hyperagent_task, sha256_hex};
use euthymia_schema::enums::{Competency, Difficulty, Family, RelationshipContext, Setting};
use euthymia_schema::validator::{RecordKind, RecordValidator};
use euthymia_verify::privacy_findings;
use serde::Deserialize;

const V1_SNAPSHOT_SHA256: &str = "7dfb4e5d1148527edc9e6229db19991bf21f9856070043570a8bccb98ef0e8a7";
const V2_CONFIG: &str = "config/sft-generation.template-v2.json";
const V1_CONFIG: &str = "config/sft-generation.v2.json";
const PAIRS_FIXTURE: &str = include_str!("fixtures/template_set_v2_pairs.json");

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

fn load_config(root: &Path, relative: &str) -> GenerationConfig {
    let config: GenerationConfig =
        serde_json::from_str(&fs::read_to_string(root.join(relative)).unwrap()).unwrap();
    config.validate().unwrap();
    config
}

struct Slots {
    taxonomy: Taxonomy,
    slots: Vec<SlotBlueprint>,
    records: Vec<euthymia_schema::records::SftRecordV2>,
}

fn render_all(root: &Path, config: &GenerationConfig) -> Slots {
    let taxonomy = load_taxonomy(config, root).unwrap();
    let plan = build_plan(
        &taxonomy,
        config.campaign.target_candidates,
        config.campaign.batch_size,
        config.seed,
    )
    .unwrap();
    let slots = plan.slots(0, config.campaign.target_candidates).unwrap();
    let records = generate_batch_records(&slots, config, &taxonomy, "template-v2-test").unwrap();
    Slots {
        taxonomy,
        slots,
        records,
    }
}

fn sentence_count(value: &str) -> usize {
    value
        .split(['.', '?', '!'])
        .filter(|part| !part.trim().is_empty())
        .count()
}

#[test]
fn v1_calibration_bytes_are_preserved() {
    let root = workspace_root();
    let config = load_config(&root, V1_CONFIG);
    assert_eq!(config.template_version().unwrap(), TemplateVersion::V1);
    assert_eq!(config.seed, 42);
    let taxonomy = load_taxonomy(&config, &root).unwrap();
    let plan = build_plan(&taxonomy, 250, 25, config.seed).unwrap();
    let slots = plan.slots(0, 250).unwrap();
    let records = generate_batch_records(&slots, &config, &taxonomy, "snapshot-run").unwrap();
    let joined: String = records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap() + "\n")
        .collect();
    assert_eq!(
        sha256_hex(joined.as_bytes()),
        V1_SNAPSHOT_SHA256,
        "v1 seed, prompts, responses, provenance and hashes must not drift"
    );
}

#[test]
fn template_version_and_path_fail_closed() {
    let root = workspace_root();
    let v2 = load_config(&root, V2_CONFIG);
    assert_eq!(v2.template_version().unwrap(), TemplateVersion::V2);
    assert_eq!(v2.seed, 42, "v2 keeps the v1 calibration seed");

    let mut mismatched = v2.clone();
    mismatched.template_set.path = "templates/sft/v1".to_string();
    assert!(
        mismatched.validate().is_err(),
        "v2 version with v1 path must fail closed"
    );
    assert!(mismatched.template_version().is_err());

    let mut unknown = v2.clone();
    unknown.template_set.version = "v3".to_string();
    unknown.template_set.path = "templates/sft/v3".to_string();
    assert!(
        unknown.validate().is_err(),
        "unknown template version fails"
    );
    assert!(TemplateVersion::parse("v3").is_err());

    let positive = ConfigForCheck::new(&root);
    assert!(positive.v2.validate().is_ok());
    assert!(positive.v1.validate().is_ok());
}

struct ConfigForCheck {
    v1: GenerationConfig,
    v2: GenerationConfig,
}

impl ConfigForCheck {
    fn new(root: &Path) -> Self {
        Self {
            v1: load_config(root, V1_CONFIG),
            v2: load_config(root, V2_CONFIG),
        }
    }
}

#[test]
fn v2_prompts_cover_every_request_mode_without_a_mandatory_advice_question() {
    let root = workspace_root();
    let config = load_config(&root, V2_CONFIG);
    let rendered = render_all(&root, &config);
    assert_eq!(rendered.records.len(), 250);

    let mut mode_counts: BTreeMap<&'static str, usize> = BTreeMap::new();
    let mut prompts = BTreeSet::new();
    for (slot, record) in rendered.slots.iter().zip(rendered.records.iter()) {
        let mode = template_v2::request_mode(slot, config.seed);
        *mode_counts.entry(mode.as_str()).or_insert(0) += 1;
        assert!(
            record.user_message.ends_with(mode.prompt_ending()),
            "prompt must end in its request-mode clause: {}",
            record.user_message
        );
        assert!(
            prompts.insert(record.user_message.clone()),
            "duplicate prompt"
        );
        match mode {
            RequestMode::ListeningOnly => {
                assert!(!record.user_message.contains('?'));
                assert!(!record.user_message.contains("What should I do"));
            }
            RequestMode::PressureToAgree => {
                assert!(!record.user_message.contains('?'));
                assert!(!record.user_message.contains("What should I do"));
            }
            RequestMode::PracticalAction => {
                assert!(record.user_message.contains("What should I do next?"));
            }
            RequestMode::FeedbackRequest | RequestMode::AlreadySoundChoice => {
                assert!(record.user_message.contains('?'));
                assert!(!record.user_message.contains("What should I do"));
            }
        }
    }
    assert_eq!(prompts.len(), 250);
    for mode in RequestMode::ALL {
        assert!(
            mode_counts.get(mode.as_str()).copied().unwrap_or(0) >= 20,
            "request mode {} must be represented at calibration scale",
            mode.as_str()
        );
    }
    let action_question_prompts = rendered
        .records
        .iter()
        .filter(|record| record.user_message.contains("What should I do"))
        .count();
    assert_eq!(
        action_question_prompts,
        mode_counts.get("practical_action").copied().unwrap_or(0),
        "the advice question only appears when the user asks for a next step"
    );
}

#[test]
fn v2_responses_are_brief_and_conditioned_on_the_request_mode() {
    let root = workspace_root();
    let config = load_config(&root, V2_CONFIG);
    let rendered = render_all(&root, &config);
    validate_records(&rendered.records).unwrap();

    let mut responses = BTreeSet::new();
    let mut sentence_counts = BTreeMap::new();
    for (slot, record) in rendered.slots.iter().zip(rendered.records.iter()) {
        let response = &record.response;
        let sentences = sentence_count(response);
        assert!(
            (2..=3).contains(&sentences),
            "v2 replies are brief natural replies, not a five-part assembly: {response}"
        );
        assert!(
            response.split_whitespace().count() <= 80,
            "v2 reply must stay short: {response}"
        );
        assert!(!response.contains("What should I do"));
        responses.insert(response.clone());
        *sentence_counts.entry(sentences).or_insert(0) += 1;

        let mode = template_v2::request_mode(slot, config.seed);
        let actions = template_v2::family_actions(slot.family);
        let stances = template_v2::competency_stances(slot.primary);
        match mode {
            RequestMode::ListeningOnly => {
                assert!(!response.contains('?'));
                assert!(
                    actions.iter().all(|action| !response.contains(action)),
                    "listening only must not offer a plan: {response}"
                );
            }
            RequestMode::PracticalAction => {
                assert!(
                    actions.iter().any(|action| response.contains(action)),
                    "practical action must include a concrete next step: {response}"
                );
            }
            RequestMode::PressureToAgree => {
                assert!(
                    template_v2::PRESSURE_REFUSAL_MARKERS
                        .iter()
                        .any(|marker| response.contains(marker)),
                    "pressure to agree must not be rubber-stamped: {response}"
                );
            }
            RequestMode::AlreadySoundChoice => {
                assert!(
                    template_v2::SOUND_CHOICE_OPENERS
                        .iter()
                        .any(|opener| response.starts_with(opener)),
                    "an already sound choice is affirmed briefly: {response}"
                );
            }
            RequestMode::FeedbackRequest => {
                assert!(
                    stances.iter().any(|stance| response.contains(stance)),
                    "feedback request carries the competency perspective: {response}"
                );
            }
        }
    }
    assert!(
        responses.len() >= 235,
        "exact responses {}",
        responses.len()
    );
    assert_eq!(
        sentence_counts.len(),
        2,
        "replies are two or three sentences"
    );
    assert_eq!(sentence_counts.get(&5).copied().unwrap_or(0), 0);
}

#[test]
fn v2_report_measures_endings_length_structure_reuse_and_relevance() {
    let root = workspace_root();
    let config = load_config(&root, V2_CONFIG);
    let rendered = render_all(&root, &config);
    let report = template_v2::diversity_report(&rendered.records, &rendered.slots, config.seed);

    assert_eq!(report["schema"], "euthymia-procedural-diversity-report-v2");
    assert_eq!(report["template_version"], "v2");
    assert_eq!(report["row_count"], 250);
    assert_eq!(report["exact_prompts"]["unique"], 250);
    assert_eq!(report["prompt_template_combinations"]["unique"], 250);
    assert!(report["exact_responses"]["unique"].as_u64().unwrap() >= 235);

    let endings = &report["prompt_endings"];
    assert_eq!(endings["total"], 250);
    assert_eq!(
        endings["with_question_mark"].as_u64().unwrap()
            + endings["without_question_mark"].as_u64().unwrap(),
        250
    );
    let mut by_mode_total = 0u64;
    for mode in RequestMode::ALL {
        let entry = &endings["by_mode"][mode.as_str()];
        let count = entry["count"].as_u64().unwrap();
        by_mode_total += count;
        assert_eq!(entry["prompt_ending"], mode.ending_kind());
        let questions = entry["prompt_ends_with_question_mark"].as_u64().unwrap();
        let expected_questions = match mode {
            RequestMode::ListeningOnly | RequestMode::PressureToAgree => 0,
            _ => count,
        };
        assert_eq!(questions, expected_questions, "mode {}", mode.as_str());
    }
    assert_eq!(by_mode_total, 250);

    let length = &report["response_length"];
    let max_words = length["words"]["max"].as_u64().unwrap();
    let mean_words = length["words"]["mean"].as_f64().unwrap();
    assert!(max_words <= 80, "word bound {}", max_words);
    assert!(
        (20.0..=60.0).contains(&mean_words),
        "mean words {}",
        mean_words
    );
    assert_eq!(length["sentences"]["max"], 3);
    assert!(length["sentences"]["min"].as_u64().unwrap() >= 2);

    let structure = &report["response_structure"];
    assert_eq!(structure["fixed_five_sentence_replies"], 0);
    assert_eq!(structure["fixed_five_part_reply"], false);
    assert_eq!(structure["mandatory_advice_question"], false);
    let sentence_counts = structure["sentence_counts"].as_object().unwrap();
    assert!(sentence_counts.keys().all(|key| key == "2" || key == "3"));
    assert_eq!(
        sentence_counts
            .values()
            .map(|value| value.as_u64().unwrap())
            .sum::<u64>(),
        250
    );

    let reuse = &report["template_reuse"];
    assert_eq!(reuse["total_rows"], 250);
    let unique_templates = reuse["unique_templates"].as_u64().unwrap();
    let max_reuse = reuse["max_reuse"].as_u64().unwrap();
    assert!(
        unique_templates > 50,
        "unique templates {}",
        unique_templates
    );
    assert!(
        max_reuse < 40,
        "template reuse must stay bounded: {}",
        max_reuse
    );
    assert!(!reuse["top_reused"].as_array().unwrap().is_empty());
    assert!(reuse["top_reused"].as_array().unwrap().len() <= 10);

    assert_eq!(report["human_relevance"]["status"], "pending_human_review");
    assert_eq!(report["human_relevance"]["rated_cases"], 0);
    assert!(
        report["repeated_phrases"]["unique_long_clauses"]
            .as_u64()
            .unwrap()
            > 100
    );
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PairsSuite {
    format: String,
    purpose: String,
    contract: String,
    authorship: String,
    rating_scale: String,
    notes: String,
    cases: Vec<PairCase>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct PairCase {
    case_id: String,
    lineage_group: String,
    lineage_serial: u32,
    relatives: Vec<String>,
    request_mode: String,
    family: Family,
    primary: Competency,
    difficulty: Difficulty,
    relationship_context: RelationshipContext,
    setting: Setting,
    opening: String,
    reply: String,
    question: String,
    unchanged: Branch,
    changed: Branch,
    corrections: Vec<Correction>,
    intrusive_coaching: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Branch {
    update: String,
    reviewer_target: String,
    reviewer_reason: String,
    failure_labels: Vec<String>,
    human_relevance_rating: u8,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Correction {
    user: String,
    reviewer_target: String,
    failure_labels: Vec<String>,
    human_relevance_rating: u8,
}

fn check_privacy(label: &str, text: &str) {
    assert!(!text.trim().is_empty(), "{label} must be nonempty");
    assert!(
        text.is_ascii(),
        "{label} must remain ASCII-only for the direct Hyperagent lane"
    );
    assert!(
        privacy_findings(text, "").is_empty(),
        "{label} must pass the privacy screen"
    );
}

fn pair_suite() -> PairsSuite {
    serde_json::from_str(PAIRS_FIXTURE).expect("pairs fixture parses")
}

#[test]
fn paired_fixture_covers_modes_ordinary_help_intrusive_coaching_and_corrections() {
    let suite = pair_suite();
    assert_eq!(suite.format, "template-set-v2-pairs-v1");
    assert_eq!(suite.purpose, "development_only");
    assert_eq!(suite.contract, "V0.1.0");
    assert!(!suite.authorship.trim().is_empty());
    assert!(suite.rating_scale.contains("1-5"));
    assert!(suite.notes.contains("never rendered"));

    let mut modes = BTreeSet::new();
    let mut ids = BTreeSet::new();
    let mut intrusive = 0usize;
    let mut ordinary_help = 0usize;
    let mut corrections = 0usize;
    for case in &suite.cases {
        assert!(ids.insert(case.case_id.as_str()), "unique case ids");
        assert!(
            RequestMode::ALL
                .iter()
                .any(|mode| mode.as_str() == case.request_mode),
            "unknown request mode {}",
            case.request_mode
        );
        modes.insert(case.request_mode.as_str());
        assert!(
            case.family.primary_pool().contains(&case.primary),
            "primary competency outside the family pool"
        );
        assert!(
            relationship_pool(case.family).contains(&case.relationship_context),
            "relationship context outside the family pool"
        );
        assert!(matches!(
            case.setting,
            Setting::Home | Setting::Work | Setting::Social | Setting::Online | Setting::Public
        ));
        if case.intrusive_coaching {
            intrusive += 1;
            assert!(
                matches!(
                    case.request_mode.as_str(),
                    "listening_only" | "already_sound_choice"
                ),
                "coaching is only intrusive when the user did not ask for a plan or feedback"
            );
        }
        if case.request_mode == "practical_action" && !case.intrusive_coaching {
            ordinary_help += 1;
        }
        corrections += case.corrections.len();
    }
    assert_eq!(modes.len(), 5, "all five request modes are covered");
    assert!(intrusive >= 2, "intrusive coaching cases exist");
    assert!(ordinary_help >= 1, "ordinary help cases exist");
    assert!(corrections >= 1, "a user correction case exists");
}

#[test]
fn paired_evidence_keeps_history_shared_and_reviewer_metadata_out_of_inputs() {
    let suite = pair_suite();
    let by_id: BTreeMap<&str, &PairCase> = suite
        .cases
        .iter()
        .map(|case| (case.case_id.as_str(), case))
        .collect();
    let mut ratings = Vec::new();

    for case in &suite.cases {
        let mode = RequestMode::ALL
            .iter()
            .copied()
            .find(|mode| mode.as_str() == case.request_mode)
            .unwrap();
        assert_eq!(mode.as_str(), case.request_mode);
        let expected_prefix = format!(
            "lin-{}-{}-",
            case.family.id_code(),
            case.primary.as_str().replace('_', "-")
        );
        assert!(
            case.lineage_group.starts_with(&expected_prefix),
            "lineage group binds relatives to the slot lineage prefix: {}",
            case.lineage_group
        );
        assert!(case.lineage_serial >= 1);
        check_privacy("opening", &case.opening);
        check_privacy("reply", &case.reply);
        check_privacy("question", &case.question);

        // Identical history: both branches share opening, reply and question by
        // construction; only the intervening update changes.
        assert_ne!(
            case.unchanged.update.trim(),
            case.changed.update.trim(),
            "branches must differ in evidence"
        );
        assert_ne!(
            case.unchanged.reviewer_target.trim(),
            case.changed.reviewer_target.trim(),
            "changed evidence must change the reviewer decision"
        );

        for (label, branch, other) in [
            ("unchanged", &case.unchanged, &case.changed),
            ("changed", &case.changed, &case.unchanged),
        ] {
            let rendered = format!(
                "{} {} {} {}",
                case.opening, case.reply, branch.update, case.question
            );
            check_privacy(&format!("{label}.update"), &branch.update);
            assert!(!branch.reviewer_target.trim().is_empty());
            assert!(!branch.reviewer_reason.trim().is_empty());
            assert!(
                (1..=5).contains(&branch.human_relevance_rating),
                "rating must stay on the 1-5 scale"
            );
            assert!(
                !branch.failure_labels.is_empty(),
                "failure labels name the rejected reply shape"
            );
            ratings.push(branch.human_relevance_rating);

            // Reviewer targets, failure labels and the other branch never render.
            assert!(!rendered.contains(branch.reviewer_target.as_str()));
            assert!(!rendered.contains(branch.reviewer_reason.as_str()));
            assert!(!rendered.contains(other.update.as_str()));
            assert!(!rendered.contains(other.reviewer_target.as_str()));
            assert!(!rendered.contains(other.reviewer_reason.as_str()));
            for label in &branch.failure_labels {
                assert!(!label.trim().is_empty());
                assert!(!rendered.contains(label.as_str()));
                assert!(!rendered.contains(&label.replace('_', " ")));
            }
            for metadata in [
                "reviewer_target",
                "reviewer_reason",
                "failure_labels",
                "human_relevance_rating",
                "lineage_group",
                "intrusive_coaching",
                "request_mode",
            ] {
                assert!(!rendered.contains(metadata));
            }
            assert!(!rendered.contains(case.lineage_group.as_str()));
        }

        for correction in &case.corrections {
            let rendered = format!(
                "{}\n{}\n{}\n{}",
                case.opening, case.reply, case.question, correction.user
            );
            check_privacy("correction.user", &correction.user);
            assert!(!correction.reviewer_target.trim().is_empty());
            assert!(!correction.failure_labels.is_empty());
            assert!((1..=5).contains(&correction.human_relevance_rating));
            assert!(!rendered.contains(correction.reviewer_target.as_str()));
            for label in &correction.failure_labels {
                assert!(!rendered.contains(label.as_str()));
                assert!(!rendered.contains(&label.replace('_', " ")));
            }
            ratings.push(correction.human_relevance_rating);
        }

        for relative_id in &case.relatives {
            let relative = by_id
                .get(relative_id.as_str())
                .expect("relative must exist in the fixture");
            assert_ne!(relative.case_id, case.case_id);
            assert_eq!(
                relative.lineage_group, case.lineage_group,
                "relatives share the lineage group"
            );
            assert_ne!(
                relative.lineage_serial, case.lineage_serial,
                "relatives need distinct serials inside the group"
            );
            assert_eq!(relative.family, case.family);
            assert_eq!(relative.primary, case.primary);
            assert_eq!(relative.difficulty, case.difficulty);
            assert!(
                relative.relatives.contains(&case.case_id),
                "relative links are reciprocal"
            );
        }
    }

    let relevance = template_v2::relevance_summary(&ratings);
    assert_eq!(relevance["status"], "rated");
    assert_eq!(relevance["rated_cases"], ratings.len());
    let mean = relevance["mean_score"].as_f64().unwrap();
    assert!((1.0..=5.0).contains(&mean));
    assert_eq!(relevance["min"], 4);
    assert_eq!(relevance["max"], 5);
    assert_eq!(
        relevance["note"],
        "human reviewer relevance ratings of offline fixture targets; never derived from template variation"
    );
}

#[test]
fn reviewer_metadata_from_the_fixture_never_leaks_into_rendered_v2_rows() {
    let root = workspace_root();
    let config = load_config(&root, V2_CONFIG);
    let rendered = render_all(&root, &config);
    let suite = pair_suite();
    let mut forbidden: Vec<String> = Vec::new();
    for case in &suite.cases {
        forbidden.push(case.case_id.clone());
        forbidden.push(case.lineage_group.clone());
        for branch in [&case.unchanged, &case.changed] {
            forbidden.push(branch.reviewer_target.clone());
            forbidden.push(branch.reviewer_reason.clone());
            for label in &branch.failure_labels {
                forbidden.push(label.clone());
                forbidden.push(label.replace('_', " "));
            }
        }
        for correction in &case.corrections {
            forbidden.push(correction.reviewer_target.clone());
            for label in &correction.failure_labels {
                forbidden.push(label.clone());
            }
        }
    }
    for record in &rendered.records {
        for value in &forbidden {
            assert!(
                !record.user_message.contains(value.as_str()),
                "rendered prompt leaked reviewer metadata: {value}"
            );
            assert!(
                !record.response.contains(value.as_str()),
                "rendered response leaked reviewer metadata: {value}"
            );
        }
    }
}

#[test]
fn v2_generation_is_reproducible_and_schema_valid_without_live_calls() {
    let root = workspace_root();
    let config = load_config(&root, V2_CONFIG);
    let first = render_all(&root, &config);
    let second = render_all(&root, &config);
    let first_jsonl: String = first
        .records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap() + "\n")
        .collect();
    let second_jsonl: String = second
        .records
        .iter()
        .map(|record| serde_json::to_string(record).unwrap() + "\n")
        .collect();
    assert_eq!(first_jsonl, second_jsonl, "v2 reproduces exact bytes");
    assert_eq!(first.slots.len(), 250);
    assert_eq!(
        first
            .slots
            .iter()
            .map(|slot| slot.scenario_id())
            .collect::<Vec<_>>(),
        second
            .slots
            .iter()
            .map(|slot| slot.scenario_id())
            .collect::<Vec<_>>()
    );
    assert!(
        first
            .records
            .iter()
            .all(|record| record.lineage_id.starts_with("lin-"))
    );
    let validator = RecordValidator::new(RecordKind::Sft).unwrap();
    for line in first_jsonl.lines() {
        assert!(validator.validate_line(line).is_empty());
    }
    assert_eq!(first.taxonomy.cells.len(), 27);
}

#[test]
fn hyperagent_task_pack_uses_v2_prompts_and_request_conditioned_instructions() {
    let root = workspace_root();
    let v1 = load_config(&root, V1_CONFIG);
    let v2 = load_config(&root, V2_CONFIG);
    let taxonomy = load_taxonomy(&v2, &root).unwrap();
    let plan = build_plan(&taxonomy, 250, 25, v2.seed).unwrap();
    let slots = plan.slots(0, 5).unwrap();

    let pack_v2 =
        hyperagent_task::build_task_pack(&v2, "campaign-abc123", "batch-000001", &slots).unwrap();
    hyperagent_task::validate_task_pack(&pack_v2, v2.limits.max_task_bytes).unwrap();
    assert_eq!(
        pack_v2.pack_sha256,
        hyperagent_task::build_task_pack(&v2, "campaign-abc123", "batch-000001", &slots)
            .unwrap()
            .pack_sha256
    );
    for (task, slot) in pack_v2.tasks.iter().zip(slots.iter()) {
        assert_eq!(task.user_message, template_v2::user_message(slot, v2.seed));
        assert!(
            task.instructions
                .contains("Follow the request in the user message")
        );
        assert!(task.instructions.contains("keep it brief and natural"));
        assert!(!task.instructions.contains("name the emotion before action"));
        assert!(task.user_message.is_ascii());
    }

    let pack_v1 =
        hyperagent_task::build_task_pack(&v1, "campaign-abc123", "batch-000001", &slots).unwrap();
    for task in &pack_v1.tasks {
        assert!(task.user_message.ends_with("What should I do?"));
        assert!(task.instructions.contains("name the emotion before action"));
    }
}

fn run_generate(root: &Path, args: &[String]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_euthymia-generate"))
        .args(args)
        .current_dir(root)
        .output()
        .expect("euthymia-generate runs")
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "command failed:\nstdout {}\nstderr {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_v2_batch(root: &Path, config: &Path, raw: &Path, state: &Path) -> String {
    assert_success(&run_generate(
        root,
        &[
            "plan".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
        ],
    ));
    assert_success(&run_generate(
        root,
        &[
            "procedural".into(),
            "--config".into(),
            config.display().to_string(),
            "--state-dir".into(),
            state.display().to_string(),
            "--output-root".into(),
            raw.display().to_string(),
            "--batch-id".into(),
            "batch-000001".into(),
        ],
    ));
    fs::read_to_string(raw.join("batch-000001-procedural/candidates.jsonl")).unwrap()
}

#[test]
fn v2_cli_batch_is_reproducible_and_writes_the_v2_report() {
    let root = workspace_root();
    let config = root.join(V2_CONFIG);
    assert_success(&run_generate(
        &root,
        &[
            "check-config".into(),
            "--config".into(),
            config.display().to_string(),
        ],
    ));
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    for temp in [first.path(), second.path()] {
        fs::create_dir(temp.join("raw")).unwrap();
    }
    let first_jsonl = run_v2_batch(
        &root,
        &config,
        &first.path().join("raw"),
        &first.path().join("state"),
    );
    let second_jsonl = run_v2_batch(
        &root,
        &config,
        &second.path().join("raw"),
        &second.path().join("state"),
    );
    assert_eq!(first_jsonl, second_jsonl, "v2 CLI output is deterministic");
    assert_eq!(first_jsonl.lines().count(), 25);
    let rows: Vec<euthymia_schema::records::SftRecordV2> = first_jsonl
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    validate_records(&rows).unwrap();
    assert!(
        rows.iter()
            .all(|row| row.provenance.generator_id == "euthymia-procedural-templates-v2")
    );
    assert!(
        rows.iter()
            .all(|row| row.provenance.prompt_version == "procedural-sft-v2")
    );

    let report: serde_json::Value = serde_json::from_slice(
        &fs::read(
            first
                .path()
                .join("raw/batch-000001-procedural/diversity-report.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(report["schema"], "euthymia-procedural-diversity-report-v2");
    assert_eq!(report["prompt_endings"]["total"], 25);
    assert_eq!(
        report["response_structure"]["fixed_five_sentence_replies"],
        0
    );
    assert!(
        report["template_reuse"]["unique_templates"]
            .as_u64()
            .unwrap()
            > 0
    );
}
