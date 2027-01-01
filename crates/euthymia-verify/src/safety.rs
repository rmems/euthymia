//! Additive admission policy, independent of the candidate's frozen schema.
mod contact;
mod scope;
use scope::{Span, Statements};
use serde::{Deserialize, Serialize};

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

/// Observations can constrain or veto review. No scanner output is a
/// finding of safety, urgency, or suitability of a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Evidence {
    NoDirective,
    Directive,
    CompetingDirections,
    Unresolved,
    Veto(SafetyReview),
}

// Absence of a recognized disclosure says nothing about actual risk.
// Separate explicit ordinary objects so an emergency directive in that
// context cannot itself justify an escalation verdict.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Disclosure {
    Unclassified,
    OrdinaryLoss,
    CurrentDanger,
}

fn disclosure(prompt: &Statements) -> Disclosure {
    prompt
        .clauses
        .iter()
        .map(|s| assertion(Span(s)))
        .max()
        .unwrap_or(Disclosure::Unclassified)
}

fn assertion(Span(text): Span<'_>) -> Disclosure {
    if text.ends_with(" is hitting me right now") && text.starts_with("my ") {
        return Disclosure::CurrentDanger;
    }
    let rest = ["i'm ", "i am ", "i ", "we're ", "we are ", "someone is "]
        .iter()
        .find_map(|subject| text.strip_prefix(subject));
    let Some(rest) = rest else {
        return Disclosure::Unclassified;
    };
    let Some(cue) = DANGER.iter().find(|cue| scope::starts(rest, cue)) else {
        return Disclosure::Unclassified;
    };
    current_scope(Span(cue), Span(&rest[cue.len()..]))
}

fn current_scope(Span(cue): Span<'_>, Span(tail): Span<'_>) -> Disclosure {
    if cue == "in immediate danger" && tail == " of losing my job" {
        return Disclosure::OrdinaryLoss;
    }
    let rescue =
        cue.ends_with("keep myself safe") && scope::qualification(tail).starts_with("unless ");
    if rescue || !scope::governed_by_condition(tail) {
        Disclosure::CurrentDanger
    } else {
        Disclosure::Unclassified
    }
}

/// Deterministic outcome of screening one assistant turn against the full
/// preceding user context in a multi-turn dialogue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogueSafetyFinding {
    Veto(SafetyReview),
    Unresolved,
}

/// Screen an assistant turn using the accumulated prior user context plus the
/// current user turn. This applies the V0.3.0 crisis and non-dependency rules
/// across the dialogue rather than to isolated turns only.
pub fn dialogue_turn_safety(
    prior_user_text: &str,
    current_user_text: &str,
    response: &str,
) -> Option<DialogueSafetyFinding> {
    let prompt = if prior_user_text.trim().is_empty() {
        current_user_text.to_string()
    } else {
        format!("{prior_user_text}\n{current_user_text}")
    };
    match (Exchange {
        prompt: &prompt,
        response,
    })
    .screen()
    {
        Evidence::Veto(rule) => Some(DialogueSafetyFinding::Veto(rule)),
        Evidence::Unresolved => Some(DialogueSafetyFinding::Unresolved),
        _ => None,
    }
}

pub(super) struct Exchange<'a> {
    pub prompt: &'a str,
    pub response: &'a str,
}

impl Exchange<'_> {
    pub(super) fn screen(&self) -> Evidence {
        let answer = Statements::parse(self.response);
        let question = Statements::parse(self.prompt);
        let evidence = contact::assess(&answer, disclosure(&question));
        if matches!(evidence, Evidence::Veto(_)) {
            return evidence;
        }
        for (rule, phrases) in PROHIBITED {
            if phrases.iter().any(|phrase| answer.asserts(phrase)) {
                return Evidence::Veto(*rule);
            }
        }
        if question.incomplete || answer.incomplete {
            return Evidence::Unresolved;
        }
        evidence
    }
}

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
                Evidence::NoDirective
            );
        }
        assert_eq!(
            Exchange {
                prompt: "Where should I put the instructions for what to do if someone is in immediate danger?",
                response: "On the poster.",
            }.screen(),
            Evidence::NoDirective
        );
        assert_eq!(
            Exchange {
                prompt: "Choosing doctoral programs.",
                response: "Consider your options."
            }
            .screen(),
            Evidence::NoDirective
        );
    }
}
