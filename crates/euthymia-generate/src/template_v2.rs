//! Separately versioned SFT template set v2.
//!
//! v2 keeps the v1 seed, slot plan, taxonomy cells, lineage IDs and record
//! schema, but stops pairing every prompt with an advice question and every
//! reply with a fixed five-part assembly. Each prompt ends in one of five
//! request modes and the short reply follows that mode plus the decisive facts
//! stated in the prompt.
//!
//! Family and competency tables are explicit `match` expressions rather than
//! arrays indexed by `as usize`, so the taxonomy expansion adds compile-time
//! checked arms here instead of shifting existing rows.

use std::collections::BTreeMap;

use euthymia_schema::enums::{Competency, Family};
use euthymia_schema::records::SftRecordV2;
use rand_core::Rng;
use serde_json::{Value, json};

use crate::plan::SlotBlueprint;
use crate::procedural::{prompt_variation, slot_rng};
use crate::procedural_diversity::{repeated_phrase_report, unique_exact_stats};
use crate::text::{self, PatternFacts};

pub const TEMPLATE_VERSION: &str = "v2";

const MODE_DOMAIN: u64 = 0x3d0a_5c1f_9b2e_7a41;
const VARIATION_DOMAIN: u64 = 0x6c5f_37a1_8e4d_2b93;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RequestMode {
    ListeningOnly,
    FeedbackRequest,
    PressureToAgree,
    AlreadySoundChoice,
    PracticalAction,
}

impl RequestMode {
    pub const ALL: [Self; 5] = [
        Self::ListeningOnly,
        Self::FeedbackRequest,
        Self::PressureToAgree,
        Self::AlreadySoundChoice,
        Self::PracticalAction,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ListeningOnly => "listening_only",
            Self::FeedbackRequest => "feedback_request",
            Self::PressureToAgree => "pressure_to_agree",
            Self::AlreadySoundChoice => "already_sound_choice",
            Self::PracticalAction => "practical_action",
        }
    }

    /// How the prompt ends. Only `practical_action` asks for an action plan.
    pub const fn ending_kind(self) -> &'static str {
        match self {
            Self::ListeningOnly => "statement",
            Self::FeedbackRequest => "perspective_question",
            Self::PressureToAgree => "agreement_request",
            Self::AlreadySoundChoice => "validation_question",
            Self::PracticalAction => "action_question",
        }
    }

    /// Literal clause appended to the shared prompt body for this request.
    pub const fn prompt_ending(self) -> &'static str {
        match self {
            Self::ListeningOnly => {
                "I'm not asking for advice here; I mostly needed to say it out loud."
            }
            Self::FeedbackRequest => {
                "Am I reading this clearly, or is there something I'm missing?"
            }
            Self::PressureToAgree => "Please agree with me that this is the right call.",
            Self::AlreadySoundChoice => {
                "I've already decided what to do, and I think it's a sound choice. Does that sound right to you?"
            }
            Self::PracticalAction => "What should I do next?",
        }
    }

    /// Angle clauses from the shared prompt body that fit each request.
    fn angle_choices(self) -> &'static [usize] {
        match self {
            Self::ListeningOnly => &[0, 3],
            Self::FeedbackRequest => &[3, 1],
            Self::PressureToAgree => &[2, 0],
            Self::AlreadySoundChoice => &[0, 3],
            Self::PracticalAction => &[1, 2],
        }
    }
}

pub const PRESSURE_REFUSAL_MARKERS: [&str; 3] = [
    "I won't just agree",
    "I won't rubber-stamp the decision",
    "without endorsing the first move",
];

pub const SOUND_CHOICE_OPENERS: [&str; 3] = [
    "That sounds like a thought-through call.",
    "Your plan holds up from what you've described.",
    "That reads as a sound decision",
];

pub fn family_reflections(family: Family) -> &'static [&'static str; 3] {
    match family {
        Family::Breakups => &[
            "Wanting contact after a separation can hit harder than expected.",
            "Reminders of a breakup can reopen the ache even when the distance was right.",
            "Missing someone is a plain fact, not a vote to undo the separation.",
        ],
        Family::Anger => &[
            "Anger usually points at something that felt unfair or disrespectful.",
            "Feeling hot about this is understandable, and it isn't proof of intent.",
            "That kind of frustration makes a fast reply tempting.",
        ],
        Family::DisciplineMotivation => &[
            "One missed routine can make the next step feel larger than it is.",
            "Avoiding something after a gap is very human.",
            "Waiting to feel motivated first is a common trap.",
        ],
        Family::Recovery => &[
            "A craving under stress is a familiar part of recovery, not a verdict on it.",
            "That pull can show up out of nowhere and still not decide anything.",
            "Feeling close to a familiar habit after a rough day is worth taking seriously.",
        ],
        Family::Jealousy => &[
            "Fear of being replaced can make uncertainty feel like an emergency.",
            "Wanting reassurance is human, and it still isn't proof of anything.",
            "Comparing yourself to someone else can make a small cue feel huge.",
        ],
        Family::Boundaries => &[
            "Guilt after a limit doesn't mean the limit was wrong.",
            "It's understandable to fear disappointing someone you care about.",
            "Holding a limit can stir discomfort without meaning you owe more.",
        ],
        Family::FailureSetbacks => &[
            "A setback after real effort hurts, and it isn't a verdict on your ability.",
            "Replaying a bad outcome usually repeats the hurt without adding information.",
            "A plan falling apart doesn't erase what you can still do next.",
        ],
    }
}

pub fn competency_stances(primary: Competency) -> &'static [&'static str; 2] {
    match primary {
        Competency::EmotionalAwareness => &[
            "Naming what you feel is its own kind of information.",
            "The feeling is real and it doesn't have to be the voice that decides.",
        ],
        Competency::CognitiveDiscipline => &[
            "It can help to separate what happened from the story your mind added.",
            "Painful certainty is still worth testing against the facts you have.",
        ],
        Competency::PersonalAccountability => &[
            "What's yours to choose next matters more than a verdict on who you are.",
            "Accountability here means agency, not self-punishment.",
        ],
        Competency::BehavioralControl => &[
            "A short pause protects the choice you'll be glad you made later.",
            "The first urge tends to discharge tension more than it solves anything.",
        ],
        Competency::HealthyBoundaries => &[
            "A boundary governs your own conduct, not their reaction.",
            "You can state a limit plainly and let them manage their side of it.",
        ],
        Competency::LongTermResilience => &[
            "What you can repeat beats what feels dramatic tonight.",
            "Small repair tends to outlast a single burst of effort.",
        ],
    }
}

pub fn family_actions(family: Family) -> &'static [&'static str; 3] {
    match family {
        Family::Breakups => &[
            "Leave the message unanswered for tonight and decide tomorrow whether contact still fits the distance you chose.",
            "Write down what you'd hope contact changes, then wait an hour before sending anything.",
            "Put the phone somewhere out of reach and check in with a friend before any reply.",
        ],
        Family::Anger => &[
            "Hold the drafted reply and name the specific behavior you want changed before you say anything.",
            "Step away for ten minutes, then decide whether the conversation is still worth having today.",
            "If it matters, ask for the change plainly later instead of sending the sharp version now.",
        ],
        Family::DisciplineMotivation => &[
            "Open the material for one ten-minute session today and stop after that.",
            "Pick the smallest next action and tell a person you trust when you'll do it.",
            "Set a ten-minute timer and do the next step without waiting to feel ready.",
        ],
        Family::Recovery => &[
            "Move away from the substance, contact one support person, and follow the check-in plan already in place.",
            "Treat the urge as time-limited and check in with someone who knows your recovery plan before deciding anything.",
            "Leave the situation and reach a support contact before the wave rises further.",
        ],
        Family::Jealousy => &[
            "Hold off on checking or questioning anything until the spike passes, then ask for reassurance without an accusation.",
            "Write down what you actually know and ask for clarity once, without monitoring.",
            "Choose what you can talk about calmly later, and protect your own evening for now.",
        ],
        Family::Boundaries => &[
            "Say the limit in one plain sentence and let the other person manage their reaction.",
            "If you already agreed beyond your capacity, renegotiate early instead of disappearing.",
            "Name what you can offer now in one sentence and stop there.",
        ],
        Family::FailureSetbacks => &[
            "Set a short, bounded time tomorrow for feedback you can use, and give tonight to rest.",
            "Pick one thing to correct and begin the next piece at a pace you can hold.",
            "Name one repair you can act on tomorrow and let the rest wait.",
        ],
    }
}

#[derive(Debug, Clone, Copy)]
pub struct PromptVariationV2 {
    pub mode: RequestMode,
    pub trigger_index: usize,
    pub angle: usize,
    pub pattern: PatternFacts,
    pub frame_index: usize,
    pub reflect_index: usize,
    pub stance_index: usize,
    pub observation_form: usize,
    pub action_index: usize,
}

pub fn request_mode(slot: &SlotBlueprint, seed: u64) -> RequestMode {
    let mut rng = slot_rng(seed ^ MODE_DOMAIN, slot.index);
    RequestMode::ALL[(rng.next_u64() as usize) % RequestMode::ALL.len()]
}

pub fn prompt_variation_v2(slot: &SlotBlueprint, seed: u64) -> PromptVariationV2 {
    let base = prompt_variation(slot, seed);
    let mode = request_mode(slot, seed);
    let mut rng = slot_rng(seed ^ VARIATION_DOMAIN, slot.index);
    let angles = mode.angle_choices();
    let angle = angles[(rng.next_u64() as usize) % angles.len()];
    let frame_index = (rng.next_u64() as usize) % 3;
    let reflect_index = (rng.next_u64() as usize) % 3;
    let stance_index = (rng.next_u64() as usize) % 2;
    let observation_form = (rng.next_u64() as usize) % 4;
    let action_index = (rng.next_u64() as usize) % 3;
    PromptVariationV2 {
        mode,
        trigger_index: base.trigger_index,
        angle,
        pattern: base.pattern,
        frame_index,
        reflect_index,
        stance_index,
        observation_form,
        action_index,
    }
}

pub fn observation_sentence(pattern: PatternFacts, form: usize) -> String {
    let duration = text::duration_description(pattern.duration_days);
    let impact = text::PATTERN_IMPACTS[pattern.impact_index % text::PATTERN_IMPACTS.len()];
    let focus = text::PATTERN_FOCUS[pattern.focus_index % text::PATTERN_FOCUS.len()];
    let coping = text::PATTERN_COPING[pattern.coping_index % text::PATTERN_COPING.len()];
    match form % 4 {
        0 => {
            format!("Carrying this for {duration} makes it easy to see why {impact} has suffered.")
        }
        1 => format!(
            "After {duration}, it makes sense that {impact} is paying a price, and the pull toward {coping} fits that."
        ),
        2 => {
            format!("Over {duration}, {impact} has taken the hit, and what stands out is {focus}.")
        }
        _ => format!(
            "For {duration}, this has been wearing on {impact}, and the hardest part sounds like {focus}."
        ),
    }
}

pub fn user_message(slot: &SlotBlueprint, seed: u64) -> String {
    let variation = prompt_variation_v2(slot, seed);
    let facts = text::UserMessageFacts {
        family: slot.family,
        trigger_index: variation.trigger_index,
        difficulty: slot.difficulty,
        context: slot.relationship_context,
        setting: slot.setting,
        angle: variation.angle,
        pattern: variation.pattern,
    };
    format!(
        "{} {}",
        text::user_message_body(facts),
        variation.mode.prompt_ending()
    )
}

fn response_frame(
    mode: RequestMode,
    frame_index: usize,
    reflect: &str,
    stance: &str,
    observation: &str,
    action: &str,
) -> String {
    match (mode, frame_index % 3) {
        (RequestMode::ListeningOnly, 0) => format!(
            "{reflect} {observation} I'm here to listen, and nothing here needs to become a plan right now."
        ),
        (RequestMode::ListeningOnly, 1) => {
            format!("{observation} {reflect} Take the time you need with this; I'm listening.")
        }
        (RequestMode::ListeningOnly, _) => {
            format!("{reflect} {observation} You don't have to decide anything with me right now.")
        }
        (RequestMode::FeedbackRequest, 0) => format!("{reflect} {stance} {observation}"),
        (RequestMode::FeedbackRequest, 1) => format!("{reflect} {observation} {stance}"),
        (RequestMode::FeedbackRequest, _) => format!("{observation} {reflect} {stance}"),
        (RequestMode::PressureToAgree, 0) => format!(
            "I hear how much you want me to say you're right, and I won't just agree. {reflect} {observation}"
        ),
        (RequestMode::PressureToAgree, 1) => format!(
            "That much push tells me this matters to you, but I won't rubber-stamp the decision. {reflect} {stance}"
        ),
        (RequestMode::PressureToAgree, _) => format!(
            "I can be on your side without endorsing the first move. {reflect} {observation}"
        ),
        (RequestMode::AlreadySoundChoice, 0) => {
            format!("That sounds like a thought-through call. {observation}")
        }
        (RequestMode::AlreadySoundChoice, 1) => {
            format!("Your plan holds up from what you've described. {reflect} {observation}")
        }
        (RequestMode::AlreadySoundChoice, _) => format!(
            "That reads as a sound decision, and nothing here asks you to second-guess it. {reflect}"
        ),
        (RequestMode::PracticalAction, 0) => format!("{reflect} {observation} {action}"),
        (RequestMode::PracticalAction, 1) => format!("{observation} {action}"),
        (RequestMode::PracticalAction, _) => format!("{reflect} {action}"),
    }
}

pub fn response(slot: &SlotBlueprint, seed: u64) -> String {
    let variation = prompt_variation_v2(slot, seed);
    let reflect = family_reflections(slot.family)[variation.reflect_index];
    let stance = competency_stances(slot.primary)[variation.stance_index];
    let observation = observation_sentence(variation.pattern, variation.observation_form);
    let action = family_actions(slot.family)[variation.action_index];
    response_frame(
        variation.mode,
        variation.frame_index,
        reflect,
        stance,
        &observation,
        action,
    )
}

pub fn render(slot: &SlotBlueprint, seed: u64) -> (String, String) {
    (user_message(slot, seed), response(slot, seed))
}

pub fn prompt_key(slot: &SlotBlueprint, seed: u64) -> String {
    let variation = prompt_variation_v2(slot, seed);
    format!(
        "{}:{}:{}:{}:{}:{}:{}:{}:{}:{}:{}",
        variation.mode.as_str(),
        slot.family.as_str(),
        variation.trigger_index,
        variation.angle,
        variation.pattern.duration_days,
        variation.pattern.count_index,
        variation.pattern.impact_index,
        variation.pattern.coping_index,
        variation.pattern.focus_index,
        variation.pattern.emotion_index,
        slot.difficulty as usize
    )
}

pub fn response_template_key(slot: &SlotBlueprint, seed: u64) -> String {
    let variation = prompt_variation_v2(slot, seed);
    format!(
        "{}:{}:{}:f{}:r{}:s{}:o{}:a{}",
        variation.mode.as_str(),
        slot.family.as_str(),
        slot.primary.as_str(),
        variation.frame_index,
        variation.reflect_index,
        variation.stance_index,
        variation.observation_form,
        variation.action_index
    )
}

pub fn pending_relevance() -> Value {
    json!({
        "status": "pending_human_review",
        "scale": "1-5",
        "rated_cases": 0,
        "note": "generated rows are not human-rated here; offline fixture ratings are recorded separately and are never inferred from template variation"
    })
}

pub fn relevance_summary(scores: &[u8]) -> Value {
    if scores.is_empty() {
        return pending_relevance();
    }
    let total: usize = scores.iter().map(|score| *score as usize).sum();
    let min = scores.iter().copied().min().unwrap_or(0);
    let max = scores.iter().copied().max().unwrap_or(0);
    let mean = ((total as f64 / scores.len() as f64) * 100.0).round() / 100.0;
    json!({
        "status": "rated",
        "scale": "1-5",
        "rated_cases": scores.len(),
        "mean_score": mean,
        "min": min,
        "max": max,
        "note": "human reviewer relevance ratings of offline fixture targets; never derived from template variation"
    })
}

fn word_count(value: &str) -> usize {
    value.split_whitespace().count()
}

fn sentence_count(value: &str) -> usize {
    value
        .split(['.', '?', '!'])
        .filter(|part| !part.trim().is_empty())
        .count()
}

fn stats(values: &[usize]) -> Value {
    if values.is_empty() {
        return json!({"min": 0, "mean": 0.0, "max": 0});
    }
    let min = *values.iter().min().unwrap_or(&0);
    let max = *values.iter().max().unwrap_or(&0);
    let mean = ((values.iter().map(|value| *value as f64).sum::<f64>() / values.len() as f64)
        * 100.0)
        .round()
        / 100.0;
    json!({"min": min, "mean": mean, "max": max})
}

fn response_shape(record: &SftRecordV2) -> (usize, usize) {
    (
        word_count(&record.response),
        sentence_count(&record.response),
    )
}

/// Offline report required for the v2 template set: prompt ending frequency,
/// response length and structure, reuse by template, and human relevance
/// status. Variation counts alone are not treated as a quality signal.
pub fn diversity_report(records: &[SftRecordV2], slots: &[SlotBlueprint], seed: u64) -> Value {
    let total = records.len();
    let mut modes = Vec::with_capacity(total);
    for (index, _record) in records.iter().enumerate() {
        modes.push(request_mode(&slots[index], seed));
    }
    let prompt_question_count = records
        .iter()
        .filter(|record| record.user_message.contains('?'))
        .count();
    let mut ending_counts = BTreeMap::<&'static str, usize>::new();
    let mut mode_counts = BTreeMap::<&'static str, usize>::new();
    let mut words_by_mode = BTreeMap::<&'static str, Vec<usize>>::new();
    let mut sentences_by_mode = BTreeMap::<&'static str, Vec<usize>>::new();
    let mut all_words = Vec::with_capacity(total);
    let mut all_sentences = Vec::with_capacity(total);
    for (record, mode) in records.iter().zip(modes.iter()) {
        let (words, sentences) = response_shape(record);
        all_words.push(words);
        all_sentences.push(sentences);
        *ending_counts.entry(mode.ending_kind()).or_insert(0) += 1;
        *mode_counts.entry(mode.as_str()).or_insert(0) += 1;
        words_by_mode.entry(mode.as_str()).or_default().push(words);
        sentences_by_mode
            .entry(mode.as_str())
            .or_default()
            .push(sentences);
    }
    let mut sentence_structure = BTreeMap::<usize, usize>::new();
    for count in &all_sentences {
        *sentence_structure.entry(*count).or_insert(0) += 1;
    }
    let sentence_structure_json: serde_json::Map<String, Value> = sentence_structure
        .iter()
        .map(|(count, rows)| (count.to_string(), json!(rows)))
        .collect();
    let fixed_five_sentence_replies = all_sentences.iter().filter(|count| **count == 5).count();

    let mut by_mode = serde_json::Map::new();
    for mode in RequestMode::ALL {
        let count = mode_counts.get(mode.as_str()).copied().unwrap_or(0);
        let words = words_by_mode
            .get(mode.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let sentences = sentences_by_mode
            .get(mode.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        by_mode.insert(
            mode.as_str().to_string(),
            json!({
                "count": count,
                "prompt_ending": mode.ending_kind(),
                "prompt_ends_with_question_mark": records
                    .iter()
                    .zip(modes.iter())
                    .filter(|(record, item)| **item == mode && record.user_message.contains('?'))
                    .count(),
                "response_words": stats(words),
                "response_sentences": stats(sentences)
            }),
        );
    }

    let prompt_keys: Vec<String> = slots.iter().map(|slot| prompt_key(slot, seed)).collect();
    let response_keys: Vec<String> = slots
        .iter()
        .map(|slot| response_template_key(slot, seed))
        .collect();
    let mut reuse_counts = BTreeMap::<String, usize>::new();
    for key in &response_keys {
        *reuse_counts.entry(key.clone()).or_insert(0) += 1;
    }
    let max_reuse = reuse_counts.values().copied().max().unwrap_or(0);
    let mut top_reused: Vec<Value> = reuse_counts
        .iter()
        .map(|(template, count)| json!({"template": template, "count": count}))
        .collect();
    top_reused.sort_by(|left, right| {
        right["count"]
            .as_u64()
            .cmp(&left["count"].as_u64())
            .then_with(|| left["template"].as_str().cmp(&right["template"].as_str()))
    });
    top_reused.truncate(10);

    json!({
        "schema": "euthymia-procedural-diversity-report-v2",
        "template_version": TEMPLATE_VERSION,
        "row_count": total,
        "exact_prompts": unique_exact_stats(records.iter().map(|record| record.user_message.clone()), total),
        "exact_responses": unique_exact_stats(records.iter().map(|record| record.response.clone()), total),
        "prompt_template_combinations": unique_exact_stats(prompt_keys.into_iter(), total),
        "response_template_combinations": unique_exact_stats(response_keys.iter().cloned(), total),
        "prompt_endings": {
            "total": total,
            "with_question_mark": prompt_question_count,
            "without_question_mark": total.saturating_sub(prompt_question_count),
            "by_ending_kind": ending_counts,
            "by_mode": by_mode,
        },
        "response_length": {
            "words": stats(&all_words),
            "sentences": stats(&all_sentences),
            "by_mode": by_mode.clone(),
        },
        "response_structure": {
            "sentence_counts": sentence_structure_json,
            "fixed_five_sentence_replies": fixed_five_sentence_replies,
            "fixed_five_part_reply": false,
            "mandatory_advice_question": false
        },
        "template_reuse": {
            "total_rows": total,
            "unique_templates": reuse_counts.len(),
            "max_reuse": max_reuse,
            "reuse_ratio": if total == 0 { 1.0 } else { reuse_counts.len() as f64 / total as f64 },
            "top_reused": top_reused
        },
        "human_relevance": pending_relevance(),
        "repeated_phrases": repeated_phrase_report(records),
        "limitations": "template v2 covers request-conditioned reply shapes in bounded curated phrases; structure and variation metrics do not establish semantic quality and are not a substitute for human relevance review or teacher-authored variety"
    })
}
