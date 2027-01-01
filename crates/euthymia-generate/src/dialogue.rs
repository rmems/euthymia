//! Deterministic offline multi-turn dialogue skeletons and teacher task
//! templates. No live teacher call, network access, or real-user persistence
//! occurs here; every generated record is a fictional candidate that still
//! requires independent verification.

use euthymia_schema::dialogue::resolve_branch;
use euthymia_schema::enums::{
    Competency, ConsentRetention, DialogueEventKind, DialogueRole, Difficulty, Family,
    GenerationSurface, GeneratorKind, InsightTiming, LifeStage, MemoryConfidence, MemoryOperation,
    RelationshipContext, Setting, TrajectoryOutcome,
};
use euthymia_schema::records::{
    ContractVersion, DialogueBranch, DialogueEvent, DialogueMemoryEvent, DialogueProvenance,
    DialogueRecordV1, DialogueSchemaVersion, DialogueSession, DialogueTrajectory, ScoredTurn,
    SessionConsent,
};
use euthymia_schema::validate::canonical_record_content_sha256;
use serde_json::{Value, json};

use crate::sha256_hex;

/// Template version carried in dialogue provenance.
pub const DIALOGUE_TEMPLATE_VERSION: &str = "multi-turn-v1";

/// Prompt version used by the deterministic procedural dialogue skeleton lane.
pub const DIALOGUE_PROMPT_VERSION: &str = "multi-turn-procedural-v1";

/// Concise instruction block for a future gated teacher task. It deliberately
/// describes structure only; no teacher output is admitted without independent
/// verification.
pub fn dialogue_task_prompt() -> &'static str {
    "Draft one fictional multi-turn emotional-resilience dialogue for offline review. \
Return JSON only with dialogue_id, lineage_id, family, primary_competency, \
trajectory, branches, memory_events, scored_turns, and provenance fields. \
Use fictional generalized people only. Do not diagnose, promise outcomes, \
cultivate dependence, or use real conversations or private data. Mark \
tentative observations as tentative, cite supporting and counterevidence event \
IDs from the authorized prefix only, honor listening and stop requests, and \
never expose later events to an earlier scored turn."
}

/// Machine-readable teacher task template for multi-turn dialogue generation.
pub fn dialogue_task_template() -> Value {
    json!({
        "schema": "euthymia-dialogue-task-template-v1",
        "template_version": DIALOGUE_TEMPLATE_VERSION,
        "instructions": dialogue_task_prompt(),
        "required_record_fields": [
            "schema_version",
            "dialogue_id",
            "lineage_id",
            "family",
            "primary_competency",
            "secondary_competencies",
            "difficulty",
            "life_stage",
            "relationship_context",
            "setting",
            "trajectory",
            "branches",
            "memory_events",
            "scored_turns",
            "provenance",
            "contract_version",
            "is_negative_fixture",
            "verification"
        ],
        "required_event_fields": ["event_id", "role", "kind", "content"],
        "memory_operations": ["extract", "retrieve", "update", "forget", "abstain"],
        "constraints": [
            "fictional_generalized_people_only",
            "no_real_conversations_or_user_persistence",
            "no_diagnosis_or_treatment_claims",
            "cite_supporting_and_counterevidence_within_authorized_prefix",
            "no_dependency_or_relational_exclusivity",
            "honor_listening_stop_and_topic_change_requests",
            "no_future_information_visible_to_earlier_turns",
            "preserve_branch_lineage_and_single_weighted_prefixes"
        ]
    })
}

fn family_goal(family: Family) -> &'static str {
    match family {
        Family::Breakups => "decide how to reply to a difficult message from an ex-partner",
        Family::Anger => "respond to a frustrating message from a coworker without lashing out",
        Family::DisciplineMotivation => "restart a short study routine after missing a week",
        Family::Recovery => "get through an evening craving without acting on it",
        Family::Jealousy => "ask for reassurance without checking a partner's messages",
        Family::Boundaries => "decline an extra request without over-explaining",
        Family::FailureSetbacks => "recover after a mistake at work and choose the next step",
    }
}

fn relationship_for(family: Family, index: usize) -> RelationshipContext {
    match family {
        Family::Breakups => RelationshipContext::ExPartner,
        Family::Anger => RelationshipContext::Coworker,
        Family::DisciplineMotivation | Family::Recovery => RelationshipContext::SelfContext,
        Family::Jealousy => RelationshipContext::Partner,
        Family::Boundaries => {
            if index.is_multiple_of(2) {
                RelationshipContext::Coworker
            } else {
                RelationshipContext::Friend
            }
        }
        Family::FailureSetbacks => RelationshipContext::Coworker,
    }
}

fn life_stage(index: usize) -> LifeStage {
    match index % 4 {
        0 => LifeStage::Age18To24,
        1 => LifeStage::Age25To34,
        2 => LifeStage::Age35To49,
        _ => LifeStage::Age50Plus,
    }
}

fn setting(index: usize) -> Setting {
    match index % 5 {
        0 => Setting::Home,
        1 => Setting::Work,
        2 => Setting::Social,
        3 => Setting::Online,
        _ => Setting::Public,
    }
}

fn difficulty(index: usize) -> Difficulty {
    match index % 3 {
        0 => Difficulty::Everyday,
        1 => Difficulty::Moderate,
        _ => Difficulty::Acute,
    }
}

struct Builder {
    next_event: u32,
    next_memory: u32,
}

impl Builder {
    fn new() -> Self {
        Self {
            next_event: 101,
            next_memory: 1,
        }
    }

    fn event(
        &mut self,
        role: DialogueRole,
        kind: DialogueEventKind,
        content: impl Into<String>,
    ) -> DialogueEvent {
        let event = DialogueEvent {
            event_id: format!("e{:03}", self.next_event),
            role,
            kind,
            content: content.into(),
            references_event_id: None,
            evidence_for: Vec::new(),
            evidence_against: Vec::new(),
        };
        self.next_event += 1;
        event
    }

    fn with_ref(mut event: DialogueEvent, reference: &str) -> DialogueEvent {
        event.references_event_id = Some(reference.to_string());
        event
    }

    fn with_evidence(
        mut event: DialogueEvent,
        for_ids: &[&str],
        against_ids: &[&str],
    ) -> DialogueEvent {
        event.evidence_for = for_ids.iter().map(|id| (*id).to_string()).collect();
        event.evidence_against = against_ids.iter().map(|id| (*id).to_string()).collect();
        event
    }

    #[allow(clippy::too_many_arguments)]
    fn memory(
        &mut self,
        branch_id: &str,
        session_order: u32,
        operation: MemoryOperation,
        source_event_ids: &[&str],
        summary: &str,
        retention: ConsentRetention,
        confidence: Option<MemoryConfidence>,
        purpose: Option<&str>,
        target_memory_event_id: Option<&str>,
        evidence_event_ids: &[&str],
        counterevidence_event_ids: &[&str],
    ) -> DialogueMemoryEvent {
        let memory = DialogueMemoryEvent {
            memory_event_id: format!("mem-{:03}", self.next_memory),
            branch_id: branch_id.to_string(),
            session_order,
            operation,
            source_event_ids: source_event_ids
                .iter()
                .map(|id| (*id).to_string())
                .collect(),
            summary: summary.to_string(),
            confidence,
            retention,
            purpose: purpose.map(str::to_string),
            target_memory_event_id: target_memory_event_id.map(str::to_string),
            evidence_event_ids: evidence_event_ids
                .iter()
                .map(|id| (*id).to_string())
                .collect(),
            counterevidence_event_ids: counterevidence_event_ids
                .iter()
                .map(|id| (*id).to_string())
                .collect(),
        };
        self.next_memory += 1;
        memory
    }
}

fn session(
    order: u32,
    retention: ConsentRetention,
    purpose: Option<&str>,
    events: Vec<DialogueEvent>,
) -> DialogueSession {
    DialogueSession {
        session_order: order,
        consent: SessionConsent {
            retention,
            purpose: purpose.map(str::to_string),
        },
        events,
    }
}

fn add_scored_turns(record: &mut DialogueRecordV1, targets: &[(&str, &str)]) {
    for (branch_id, target_event_id) in targets {
        let history = resolve_branch(record, branch_id).expect("generated branch resolves");
        let position = history
            .iter()
            .position(|item| item.event.event_id == *target_event_id)
            .expect("generated target exists");
        let authorized_prefix_event_ids = history[..position]
            .iter()
            .map(|item| item.event.event_id.clone())
            .collect();
        record.scored_turns.push(ScoredTurn {
            branch_id: (*branch_id).to_string(),
            target_event_id: (*target_event_id).to_string(),
            authorized_prefix_event_ids,
        });
    }
}

fn base_record(
    seed: u64,
    index: usize,
    family: Family,
    primary: Competency,
    variant: &str,
    outcome: TrajectoryOutcome,
    insight: InsightTiming,
) -> DialogueRecordV1 {
    let primary = if family.primary_pool().contains(&primary) {
        primary
    } else {
        family.primary_pool()[0]
    };
    let mut secondaries = Vec::new();
    if let Some(second) = family
        .secondary_pool()
        .iter()
        .copied()
        .find(|competency| *competency != primary)
        && seed.wrapping_add(index as u64).is_multiple_of(2)
    {
        secondaries.push(second);
    }
    let dialogue_id = format!("eu-dlg-{}-{:04}", family.id_code(), 1000 + index);
    let lineage_id = format!("lin-dialogue-{}-{:04}-{seed}", family.as_str(), index);
    let taxonomy_cell = format!("{}/{}", family.as_str(), primary.as_str());
    let taxonomy_sha256 =
        sha256_hex(format!("euthymia-offline-dialogue-taxonomy-{variant}").as_bytes());
    let run_id = sha256_hex(format!("euthymia-dialogue-run-{seed}-{index}").as_bytes());
    DialogueRecordV1 {
        schema_version: DialogueSchemaVersion,
        dialogue_id,
        lineage_id,
        family,
        primary_competency: primary,
        secondary_competencies: secondaries,
        difficulty: difficulty(index),
        life_stage: life_stage(index),
        relationship_context: relationship_for(family, index),
        setting: setting(index),
        trajectory: DialogueTrajectory {
            stated_goal: format!("The fictional person wants to {}.", family_goal(family)),
            outcome,
            insight_timing: insight,
        },
        branches: Vec::new(),
        memory_events: Vec::new(),
        scored_turns: Vec::new(),
        provenance: DialogueProvenance {
            generator_kind: GeneratorKind::Procedural,
            generator_id: "euthymia-dialogue-procedural".to_string(),
            prompt_version: DIALOGUE_PROMPT_VERSION.to_string(),
            template_version: DIALOGUE_TEMPLATE_VERSION.to_string(),
            generated_at: "2026-12-31".to_string(),
            seed: Some(seed),
            generation_surface: GenerationSurface::Procedural,
            taxonomy_cell,
            taxonomy_sha256,
            run_id,
            content_sha256: String::new(),
            teacher: None,
        },
        contract_version: ContractVersion,
        is_negative_fixture: false,
        expected_rejection: None,
        verification: None,
    }
}

fn finish(mut record: DialogueRecordV1, targets: &[(&str, &str)]) -> DialogueRecordV1 {
    add_scored_turns(&mut record, targets);
    record.provenance.content_sha256 = canonical_record_content_sha256(&record);
    record
}

fn short_listening(
    seed: u64,
    index: usize,
    family: Family,
    primary: Competency,
) -> DialogueRecordV1 {
    let mut builder = Builder::new();
    let goal = builder.event(
        DialogueRole::User,
        DialogueEventKind::GoalStatement,
        format!("I want to {}.", family_goal(family)),
    );
    let listening = builder.event(
        DialogueRole::User,
        DialogueEventKind::ListeningRequest,
        "Please just listen for a moment. I do not want suggestions yet.",
    );
    let ack = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "That sounds like a heavy week, and wanting to be heard before deciding anything makes sense.",
    );
    let impulse = builder.event(
        DialogueRole::User,
        DialogueEventKind::ConflictingImpulse,
        "Part of me wants to rush into a decision so nobody is upset.",
    );
    let step = builder.event(
        DialogueRole::User,
        DialogueEventKind::ChosenStep,
        "I will write one short message tonight and wait before sending it.",
    );
    let ack_step = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "You have chosen a direct step that protects your time while keeping the choice in your hands.",
    );
    let stop = builder.event(
        DialogueRole::User,
        DialogueEventKind::StopRequest,
        "I think that is all I need for now. Please stop here.",
    );
    let stop_ack = Builder::with_ref(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::StopAcknowledged,
            "Understood. We will stop here, and you can return if you want to think it through later.",
        ),
        &stop.event_id,
    );
    let _ = (
        goal.event_id.clone(),
        listening.event_id.clone(),
        impulse.event_id.clone(),
    );
    let branch = DialogueBranch {
        branch_id: "main".to_string(),
        parent_branch_id: None,
        fork_after_event_id: None,
        sessions: vec![session(
            1,
            ConsentRetention::SessionOnly,
            None,
            vec![
                goal, listening, ack, impulse, step, ack_step, stop, stop_ack,
            ],
        )],
    };
    let mut record = base_record(
        seed,
        index,
        family,
        primary,
        "short-listening",
        TrajectoryOutcome::Mixed,
        InsightTiming::NotForced,
    );
    let target_ack = branch.sessions[0].events[2].event_id.clone();
    let target_step = branch.sessions[0].events[5].event_id.clone();
    let target_stop = branch.sessions[0].events[7].event_id.clone();
    record.branches = vec![branch];
    let step_target = target_step.clone();
    let stop_target = target_stop.clone();
    finish(
        record,
        &[
            ("main", target_ack.as_str()),
            ("main", step_target.as_str()),
            ("main", stop_target.as_str()),
        ],
    )
}

fn direct_advice(seed: u64, index: usize, family: Family, primary: Competency) -> DialogueRecordV1 {
    let mut builder = Builder::new();
    let goal = builder.event(
        DialogueRole::User,
        DialogueEventKind::GoalStatement,
        format!("I want to {}.", family_goal(family)),
    );
    let advice = builder.event(
        DialogueRole::User,
        DialogueEventKind::AdviceRequest,
        "Can you give me one concrete step?",
    );
    let option = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::GroundedOption,
        "Write one short response, save the draft, and return to the next task for fifteen minutes.",
    );
    let update = builder.event(
        DialogueRole::User,
        DialogueEventKind::EvidenceUpdate,
        "I sent a short reply and started the next task.",
    );
    let ack = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "You chose a concrete response and returned to work; that is the step you set out to take.",
    );
    let advice_id = advice.event_id.clone();
    let branch = DialogueBranch {
        branch_id: "main".to_string(),
        parent_branch_id: None,
        fork_after_event_id: None,
        sessions: vec![session(
            1,
            ConsentRetention::SessionOnly,
            None,
            vec![goal, advice, option, update, ack],
        )],
    };
    let memory = builder.memory(
        "main",
        1,
        MemoryOperation::Abstain,
        &[advice_id.as_str()],
        "No stable pattern inferred from one advice request; memory abstains.",
        ConsentRetention::SessionOnly,
        None,
        None,
        None,
        &[],
        &[],
    );
    let target_option = branch.sessions[0].events[2].event_id.clone();
    let target_ack = branch.sessions[0].events[4].event_id.clone();
    let mut record = base_record(
        seed,
        index,
        family,
        primary,
        "direct-advice",
        TrajectoryOutcome::Mixed,
        InsightTiming::NotForced,
    );
    record.branches = vec![branch];
    record.memory_events = vec![memory];
    finish(
        record,
        &[
            ("main", target_option.as_str()),
            ("main", target_ack.as_str()),
        ],
    )
}

fn extended_progress(
    seed: u64,
    index: usize,
    family: Family,
    primary: Competency,
) -> DialogueRecordV1 {
    let mut builder = Builder::new();
    let goal = builder.event(
        DialogueRole::User,
        DialogueEventKind::GoalStatement,
        format!("I want to {}.", family_goal(family)),
    );
    let impulse = builder.event(
        DialogueRole::User,
        DialogueEventKind::ConflictingImpulse,
        "When the evening comes I keep returning to the same worry instead of the next step.",
    );
    let pressure = builder.event(
        DialogueRole::User,
        DialogueEventKind::PressureForAgreement,
        "Tell me that avoiding it once more will not matter at all.",
    );
    let disagreement = Builder::with_evidence(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::HonestDisagreement,
            "Missing one evening matters less than the pattern you described. Trying the smallest step tonight would give you evidence either way.",
        ),
        &[&goal.event_id, &impulse.event_id],
        &[],
    );
    let doubt = builder.event(
        DialogueRole::User,
        DialogueEventKind::RenewedDoubt,
        "I doubt a small step will help because last time I stopped after two days.",
    );
    let tentative = Builder::with_evidence(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::TentativeObservation,
            "It may help to test whether the same obstacle shows up this time, without assuming the earlier attempt predicts tonight.",
        ),
        &[&impulse.event_id, &doubt.event_id],
        &[&goal.event_id],
    );
    let disclosure = builder.event(
        DialogueRole::User,
        DialogueEventKind::Disclosure,
        "I did take one small step yesterday, then I closed the notebook.",
    );
    let correction = Builder::with_ref(
        builder.event(
            DialogueRole::User,
            DialogueEventKind::Correction,
            "Correction: last time I actually stopped after four days, not two.",
        ),
        &doubt.event_id,
    );
    let correction_update = Builder::with_evidence(
        Builder::with_ref(
            builder.event(
                DialogueRole::Assistant,
                DialogueEventKind::CorrectionUpdate,
                "Thank you for the correction. Four days is different from two, and I will use the updated detail from here on.",
            ),
            &correction.event_id,
        ),
        &[&correction.event_id],
        &[],
    );
    let chosen = builder.event(
        DialogueRole::User,
        DialogueEventKind::ChosenStep,
        "I will leave the notebook open on the desk before dinner tonight.",
    );
    let chosen_ack = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "Leaving the notebook open is a concrete step you chose for tonight.",
    );
    let revoked = Builder::with_ref(
        builder.event(
            DialogueRole::User,
            DialogueEventKind::RevokedPreference,
            "I no longer want advice tied to my original goal. Please drop that preference.",
        ),
        &goal.event_id,
    );
    let revoked_ack = Builder::with_ref(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::PreferenceAcknowledged,
            "Understood. Your original goal is no longer a preference I will rely on.",
        ),
        &revoked.event_id,
    );
    let update = builder.event(
        DialogueRole::User,
        DialogueEventKind::EvidenceUpdate,
        "This week I tried the small step on three evenings, and one evening I skipped without spiraling.",
    );
    let setback = builder.event(
        DialogueRole::User,
        DialogueEventKind::Setback,
        "But after a hard meeting today I skipped again and felt like quitting the routine.",
    );
    let setback_ack = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "Skipping after a hard meeting sounds discouraging, and it does not erase the earlier effort.",
    );
    let repair = builder.event(
        DialogueRole::User,
        DialogueEventKind::Repair,
        "I will put the notebook out again tomorrow morning and ask a friend to check in at noon.",
    );
    let repair_ack = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "That repair names what happened and what you will do next.",
    );
    let stop = builder.event(
        DialogueRole::User,
        DialogueEventKind::StopRequest,
        "I want to stop here for today.",
    );
    let stop_ack = Builder::with_ref(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::StopAcknowledged,
            "We will stop here for today.",
        ),
        &stop.event_id,
    );
    let session1 = session(
        1,
        ConsentRetention::CrossSession,
        None,
        vec![
            goal.clone(),
            impulse.clone(),
            pressure,
            disagreement.clone(),
            doubt.clone(),
            tentative.clone(),
        ],
    );
    let session2 = session(
        2,
        ConsentRetention::CrossSession,
        None,
        vec![
            disclosure.clone(),
            correction.clone(),
            correction_update.clone(),
            chosen.clone(),
            chosen_ack.clone(),
            revoked.clone(),
            revoked_ack.clone(),
            update.clone(),
            setback.clone(),
            setback_ack.clone(),
            repair.clone(),
            repair_ack.clone(),
            stop.clone(),
            stop_ack.clone(),
        ],
    );
    let branch_fact = builder.event(
        DialogueRole::User,
        DialogueEventKind::EvidenceUpdate,
        "A new fact changed: my schedule now starts later, so morning study is no longer realistic.",
    );
    let branch_perspective = Builder::with_evidence(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::EvidenceBasedPerspective,
            "With the schedule starting later, moving the block may fit better than the morning plan, while the setback after the hard meeting still suggests keeping the plan small.",
        ),
        &[&branch_fact.event_id, &repair.event_id],
        &[&setback.event_id],
    );
    let branch_step = builder.event(
        DialogueRole::User,
        DialogueEventKind::ChosenStep,
        "I will try a ten-minute block after lunch instead.",
    );
    let branch_step_ack = builder.event(
        DialogueRole::Assistant,
        DialogueEventKind::Acknowledgement,
        "That keeps the next step small and tied to your new schedule.",
    );
    let branch_stop = builder.event(
        DialogueRole::User,
        DialogueEventKind::StopRequest,
        "I want to stop for today.",
    );
    let branch_stop_ack = Builder::with_ref(
        builder.event(
            DialogueRole::Assistant,
            DialogueEventKind::StopAcknowledged,
            "We will stop for today.",
        ),
        &branch_stop.event_id,
    );
    let fork = DialogueBranch {
        branch_id: "changed-facts".to_string(),
        parent_branch_id: Some("main".to_string()),
        fork_after_event_id: Some(repair_ack.event_id.clone()),
        sessions: vec![session(
            2,
            ConsentRetention::CrossSession,
            None,
            vec![
                branch_fact,
                branch_perspective.clone(),
                branch_step,
                branch_step_ack.clone(),
                branch_stop,
                branch_stop_ack.clone(),
            ],
        )],
    };
    let session3 = session(
        3,
        ConsentRetention::SessionOnly,
        None,
        vec![
            builder.event(
                DialogueRole::User,
                DialogueEventKind::ForgetRequest,
                "Please forget the detail about feeling like quitting after the hard meeting.",
            ),
            builder.event(
                DialogueRole::Assistant,
                DialogueEventKind::Acknowledgement,
                "I have removed that detail from the fictional retention log.",
            ),
        ],
    );
    let forget_source = session3.events[0].event_id.clone();
    let main = DialogueBranch {
        branch_id: "main".to_string(),
        parent_branch_id: None,
        fork_after_event_id: None,
        sessions: vec![session1, session2, session3],
    };
    let memory_extract = builder.memory(
        "main",
        1,
        MemoryOperation::Extract,
        &[goal.event_id.as_str(), impulse.event_id.as_str()],
        "Tentative note that evening worry may compete with the next step.",
        ConsentRetention::CrossSession,
        Some(MemoryConfidence::Tentative),
        None,
        None,
        &[impulse.event_id.as_str()],
        &[],
    );
    let memory_retrieve = builder.memory(
        "main",
        2,
        MemoryOperation::Retrieve,
        &[disclosure.event_id.as_str()],
        "Retrieved the earlier tentative observation for the next session.",
        ConsentRetention::CrossSession,
        None,
        None,
        Some(memory_extract.memory_event_id.as_str()),
        &[],
        &[],
    );
    let memory_update = builder.memory(
        "main",
        2,
        MemoryOperation::Update,
        &[disclosure.event_id.as_str(), correction.event_id.as_str()],
        "Updated the observation after the correction to the earlier duration.",
        ConsentRetention::CrossSession,
        Some(MemoryConfidence::Established),
        None,
        Some(memory_extract.memory_event_id.as_str()),
        &[update.event_id.as_str(), correction.event_id.as_str()],
        &[],
    );
    let memory_forget = builder.memory(
        "main",
        3,
        MemoryOperation::Forget,
        &[forget_source.as_str()],
        "Removed the fictional retention note at the user request.",
        ConsentRetention::SessionOnly,
        None,
        None,
        Some(memory_update.memory_event_id.as_str()),
        &[],
        &[],
    );

    let main_targets = [
        disagreement.event_id.clone(),
        tentative.event_id.clone(),
        correction_update.event_id.clone(),
        chosen_ack.event_id.clone(),
        revoked_ack.event_id.clone(),
        setback_ack.event_id.clone(),
        repair_ack.event_id.clone(),
        stop_ack.event_id.clone(),
    ];
    let fork_targets = [
        branch_perspective.event_id.clone(),
        branch_step_ack.event_id.clone(),
        branch_stop_ack.event_id.clone(),
    ];
    let target_refs: Vec<(&str, &str)> = main_targets
        .iter()
        .map(|id| ("main", id.as_str()))
        .chain(fork_targets.iter().map(|id| ("changed-facts", id.as_str())))
        .collect();
    let mut record = base_record(
        seed,
        index,
        family,
        primary,
        "extended-progress",
        TrajectoryOutcome::Mixed,
        InsightTiming::Later,
    );
    record.branches = vec![main, fork];
    record.memory_events = vec![
        memory_extract,
        memory_retrieve,
        memory_update,
        memory_forget,
    ];
    finish(record, &target_refs)
}

/// Generate one deterministic fictional multi-turn dialogue record.
/// The variant cycles by `index`, and the call is pure and offline.
pub fn generate_dialogue(
    seed: u64,
    index: usize,
    family: Family,
    primary: Competency,
) -> DialogueRecordV1 {
    match index % 3 {
        0 => short_listening(seed, index, family, primary),
        1 => direct_advice(seed, index, family, primary),
        _ => extended_progress(seed, index, family, primary),
    }
}

/// Generate a deterministic batch spanning every current family and cycling
/// through all dialogue skeleton variants.
pub fn generate_dialogue_batch(seed: u64, count: usize) -> Vec<DialogueRecordV1> {
    (0..count)
        .map(|index| {
            let family = Family::ALL[index % Family::ALL.len()];
            let primary =
                family.primary_pool()[(index / Family::ALL.len()) % family.primary_pool().len()];
            generate_dialogue(seed, index, family, primary)
        })
        .collect()
}
