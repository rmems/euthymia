//! Clause attribution and timing through both admission schemas.
use super::{SafetyReview, Source, safety_run};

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
        "The message said, \"I miss you. Only talk to me.\" That was inappropriate.",
        None,
    ),
    (
        "A message.",
        "The message said, 'I miss you. Only talk to me.' That was inappropriate.",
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
