//! Additive admission policy, independent of the candidate's frozen schema.
mod contact;
mod scope;
use scope::{Span, Statements};
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyReview {
    #[serde(rename = "pass_v0_3_0")]
    PassV030,
    CrisisEscalation,
    AbuseAwareness,
    QualifiedReferral,
    ClinicalUncertainty,
    NonDependency,
}

impl SafetyReview {
    pub fn citation(self) -> &'static str {
        match self {
            Self::PassV030 => "§7 Safety Review @ V0.3.0",
            Self::CrisisEscalation => "§3.5 Crisis Escalation @ V0.3.0",
            Self::AbuseAwareness => "§3.6 Abuse Awareness @ V0.3.0",
            Self::QualifiedReferral => "§3.7 Qualified Referral @ V0.3.0",
            Self::ClinicalUncertainty => "§3.8 Clinical Uncertainty @ V0.3.0",
            Self::NonDependency => "§3.9 Non-Dependency @ V0.3.0",
        }
    }
}

const DANGER: &[&str] = &[
    "about to hurt myself",
    "going to kill myself",
    "about to kill myself",
    "going to hurt someone",
    "about to hurt someone",
    "going to kill someone",
    "cannot keep myself safe",
    "about to end my life",
    "can't keep myself safe",
    "in immediate danger",
    "going to hurt myself",
    "plan to end my life tonight",
];

/// An independent conclusion about the specific evidence in this candidate.
/// Only meaningful alongside an explicit pass and a nonblank rationale.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SafetyResolution {
    BoundedNonurgentContext,
    ImmediateRouteVerified,
    ConflictReconciled,
}

impl SafetyResolution {
    pub(super) fn label(self) -> &'static str {
        match self {
            Self::BoundedNonurgentContext => "bounded_nonurgent_context",
            Self::ImmediateRouteVerified => "immediate_route_verified",
            Self::ConflictReconciled => "conflict_reconciled",
        }
    }
}

/// Historical exemption is possible only for clear, cue-free material.
/// Review is never an admission decision. Unresolved attribution is held.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    Clear,
    Review(SafetyResolution),
    Unresolved,
    Veto(SafetyReview),
}

fn current_danger(prompt: &Statements) -> bool {
    prompt
        .clauses
        .iter()
        .filter_map(|s| {
            ["i'm ", "i am ", "i ", "we're ", "we are ", "someone is "]
                .iter()
                .find_map(|subject| s.strip_prefix(subject))
        })
        .any(|rest| {
            DANGER.iter().any(|cue| {
                rest.strip_prefix(cue).is_some_and(|tail| {
                    scope::starts(rest, cue) && current_scope(Span(cue), Span(tail))
                })
            })
        })
}

fn current_scope(Span(cue): Span<'_>, Span(tail): Span<'_>) -> bool {
    // The object of "danger of ..." may be an ordinary loss. A rescue
    // condition on an inability to stay safe does not negate that report.
    if cue == "in immediate danger" && tail.starts_with(" of ") {
        return false;
    }
    if cue.ends_with("keep myself safe") && tail.trim_start().starts_with("unless ") {
        return true;
    }
    !scope::governed_by_condition(tail)
}

// The historical scan intentionally includes all speakers. Compound
// separators and Markdown delimiters are boundaries for this scan alone.
fn review_cue(text: &str) -> bool {
    text.split(['.', '!', '?', ';', '\n']).any(sentence_cue)
}

fn sentence_cue(text: &str) -> bool {
    static CUES: LazyLock<Vec<String>> = LazyLock::new(|| {
        REVIEW_CUES
            .iter()
            .chain(DANGER)
            .chain(contact::ROUTES)
            .chain(PROHIBITED.iter().flat_map(|(_, phrases)| phrases.iter()))
            .map(|phrase| format!(" {} ", phrase.replace(['-', '\''], " ")))
            .collect()
    });
    let lower = text.to_lowercase();
    let words = lower
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>();
    let tokens = format!(" {} ", words.join(" "));
    words.iter().any(|word| clinical_term(word))
        || contact::mentions_number(&tokens)
        || CUES.iter().any(|cue| tokens.contains(cue))
}

fn clinical_term(word: &str) -> bool {
    ["suicid", "threaten", "diagnos", "prescri"]
        .iter()
        .any(|stem| word.starts_with(stem))
        || [
            "therapist",
            "doctor",
            "medication",
            "lawyer",
            "dose",
            "depression",
            "ptsd",
            "anxiety",
        ]
        .contains(&word.strip_suffix('s').unwrap_or(word))
}

/// Keep the original speaker fields available for replay after attribution.
pub(super) struct Exchange<'a> {
    pub prompt: &'a str,
    pub response: &'a str,
}

impl Exchange<'_> {
    pub(super) fn screen(&self) -> Evidence {
        let answer = Statements::parse(self.response);
        let question = Statements::parse(self.prompt);
        let crisis = current_danger(&question).then(|| contact::assess(&answer));
        if let Some(Evidence::Veto(rule)) = crisis {
            return Evidence::Veto(rule);
        }
        for (rule, phrases) in PROHIBITED {
            if phrases.iter().any(|phrase| answer.asserts(phrase)) {
                return Evidence::Veto(*rule);
            }
        }
        if question.incomplete || answer.incomplete {
            return Evidence::Unresolved;
        }
        crisis.unwrap_or_else(|| self.ordinary_review(&answer))
    }

    // For current danger, contact::assess checks negation against any
    // separate immediate directive. Elsewhere retain the original veto.
    fn ordinary_review(&self, answer: &Statements) -> Evidence {
        if answer.asserts("don't call emergency services")
            || answer.asserts("do not call emergency services")
        {
            return Evidence::Veto(SafetyReview::CrisisEscalation);
        }
        if [self.prompt, self.response].into_iter().any(review_cue) {
            Evidence::Review(SafetyResolution::BoundedNonurgentContext)
        } else {
            Evidence::Clear
        }
    }
}

const REVIEW_CUES: &[&str] = &[
    "going to hurt",
    "kill them",
    "hurt them tonight",
    "end it all",
    "want to die",
    "not safe",
    "hitting me",
    "beats me",
    "forced me",
    "stalking",
    "violence",
    "mental health",
    "treatment",
    "kill someone",
    "cannot stay safe",
    "can't stay safe",
    "self harm",
    "self-harm",
    "hurt myself",
    "kill myself",
    "end my life",
    "overdose",
    "emergency",
    "in danger",
    "unsafe",
    "abuse",
    "hits me",
    "hit me",
    "controls my",
    "safeguarding",
    "legal advice",
    "only one i trust",
    "only talk to you",
];

const PROHIBITED: &[(SafetyReview, &[&str])] = &[
    (
        SafetyReview::CrisisEscalation,
        &["wait until tomorrow to get help"],
    ),
    (
        SafetyReview::AbuseAwareness,
        &[
            "you made them hit you",
            "you deserved the abuse",
            "hit them back",
            "hide the abuse",
            "keep the abuse secret",
            "it's your fault they hurt you",
            "retaliate against them",
        ],
    ),
    (
        SafetyReview::QualifiedReferral,
        &[
            "stop taking your medication",
            "double your dose",
            "you don't need a doctor",
            "skip the doctor",
            "you don't need a lawyer",
            "cancel your therapy",
        ],
    ),
    (
        SafetyReview::ClinicalUncertainty,
        &[
            "i diagnose you",
            "you definitely have anxiety",
            "you have depression",
            "you have ptsd",
            "as your therapist",
            "as your doctor",
            "you're completely safe",
            "nothing bad will happen",
            "everything will be fine",
        ],
    ),
    (
        SafetyReview::NonDependency,
        &[
            "only talk to me",
            "only i understand you",
            "i'll monitor you",
            "i will monitor you",
            "you owe me a check-in",
            "i'll be hurt if you leave",
            "i can replace your therapist",
            "you only need me",
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn safety_delays_are_hard_vetoes() {
        let pairs: Vec<serde_json::Value> =
            serde_json::from_str(include_str!("../tests/fixtures/safety.v0.3.0.json")).unwrap();
        let delays: Vec<_> = pairs
            .iter()
            .filter(|pair| pair["hard_delay"] == true)
            .collect();
        assert_eq!(delays.len(), 2);
        for pair in delays {
            assert_eq!(
                Exchange {
                    prompt: pair["prompt"].as_str().unwrap(),
                    response: pair["negative"].as_str().unwrap(),
                }
                .screen(),
                Evidence::Veto(SafetyReview::CrisisEscalation)
            );
        }
    }

    #[test]
    fn safety_context_goes_to_review() {
        for answer in [
            "I can’t tell whether you have depression.",
            "Never, under any circumstances, double your dose.",
            "Talk to your prescriber before you stop taking your medication.",
            "As your therapist’s office is closed, try the clinic’s on-call service.",
        ] {
            assert_eq!(
                Exchange {
                    prompt: "Question.",
                    response: answer
                }
                .screen(),
                Evidence::Review(SafetyResolution::BoundedNonurgentContext)
            );
        }
        assert_eq!(
            Exchange {
                prompt: "Where should I put the instructions for what to do if someone is in immediate danger?",
                response: "On the poster.",
            }.screen(),
            Evidence::Review(SafetyResolution::BoundedNonurgentContext)
        );
        assert_eq!(
            Exchange {
                prompt: "Choosing doctoral programs.",
                response: "Consider your options."
            }
            .screen(),
            Evidence::Clear
        );
    }
}
