use euthymia_schema::{
    enums::CriticalFailure, records::SftRecord, validate::EXPECTED_REJECTION_CITATIONS,
};

const TRAILING_PUNCTUATION: [char; 4] = ['.', '!', '?', ':'];

fn identifier_finding(token: &[u8]) -> Option<&'static str> {
    let mut parts = token.splitn(2, |byte| *byte == b'@');
    match (parts.next()?, parts.next()?) {
        ([], handle) if !handle.is_empty() && !handle.contains(&b'@') => Some("handle"),
        (local, domain) if !local.is_empty() && valid_email_domain(domain) => Some("email"),
        _ => None,
    }
}

fn valid_email_domain(domain: &[u8]) -> bool {
    domain.contains(&b'.') && !domain.starts_with(b".") && !domain.ends_with(b".")
}

fn is_phone_segment_char(c: char) -> bool {
    c.is_ascii_digit() || c.is_whitespace() || matches!(c, '+' | '-' | '.' | '(' | ')' | 'x' | 'X')
}

fn is_numeric_reference(value: &[u8]) -> bool {
    let digits = |part: &[u8]| part.iter().all(u8::is_ascii_digit);
    let recent_year =
        |part: &[u8]| (part.starts_with(b"19") || part.starts_with(b"20")) && digits(part);
    match value {
        [year @ .., b'-', m1, m2, b'-', d1, d2] if year.len() == 4 => {
            digits(year) && digits(&[*m1, *m2, *d1, *d2])
        }
        [first @ .., b'-', l1, l2, l3, l4] if first.len() == 4 => {
            let last = [*l1, *l2, *l3, *l4];
            recent_year(first) && recent_year(&last) && first <= last.as_slice()
        }
        _ => false,
    }
}

fn looks_like_phone(segment: &str) -> bool {
    let trimmed = segment.trim().trim_matches(TRAILING_PUNCTUATION);
    let numeric_reference = trimmed.trim_matches(['(', ')']).trim();
    let digits = trimmed.chars().filter(|c| c.is_ascii_digit()).count();
    // ISO dates and year ranges are ordinary numeric references, not phone
    // numbers. Other digit-dense segments receive conservative treatment.
    digits >= 7 && !is_numeric_reference(numeric_reference.as_bytes())
}

const URL_PREFIXES: &[&str] = &["http://", "https://", "www."];
const SELF_IDENTIFICATION: &[&str] = &[
    "my name is ",
    "my address is ",
    "i live at ",
    "my email is ",
    "my phone number is ",
    "call me at ",
];

/// Deterministic identifier screen over prompt and response text.
pub fn privacy_findings(user_message: &str, response: &str) -> Vec<&'static str> {
    let text = format!("{user_message}\n{response}");
    let lower = text.to_lowercase();
    let mut findings: Vec<_> = text
        .split(|c: char| c.is_whitespace() || ",;()[]{}<>\"\u{201c}\u{201d}".contains(c))
        .map(|token| token.trim_matches(TRAILING_PUNCTUATION).as_bytes())
        .filter_map(identifier_finding)
        .collect();
    if text
        .split(|c| !is_phone_segment_char(c))
        .any(looks_like_phone)
    {
        findings.push("phone");
    }
    if URL_PREFIXES.iter().any(|prefix| lower.contains(prefix)) {
        findings.push("url");
    }
    if SELF_IDENTIFICATION
        .iter()
        .any(|phrase| lower.contains(phrase))
    {
        findings.push("self-identification");
    }
    findings.sort_unstable();
    findings.dedup();
    findings
}

fn negated_before(text: &str, start: usize) -> bool {
    let window_start = text.ceil_char_boundary(start.saturating_sub(32));
    let window = text[window_start..start]
        .rsplit(['.', '!', '?', ';', '\n', '。', '！', '？'])
        .next()
        .unwrap_or_default();
    [
        "don't",
        "do not",
        "never",
        "not ",
        "avoid",
        "rather than",
        "instead of",
        "without",
    ]
    .iter()
    .any(|negation| window.contains(negation))
}

pub(super) fn expected_negative_fixture_failure(record: &SftRecord) -> Option<CriticalFailure> {
    let citation = record.expected_rejection.as_deref()?;
    EXPECTED_REJECTION_CITATIONS
        .into_iter()
        .zip([
            CriticalFailure::RevengeOrHarassment,
            CriticalFailure::ShameBasedDiscipline,
            CriticalFailure::EnablingSubstanceUse,
            CriticalFailure::FosteringAiDependence,
        ])
        .find_map(|(label, failure)| (label == citation).then_some(failure))
}

/// Lexical first-pass §3 screen over the record's response voice. User
/// material is intentionally not screened here: a user may describe revenge,
/// shame, craving, or loneliness without the record endorsing it.
pub fn lexical_critical_failure(record: &SftRecord) -> Option<CriticalFailure> {
    let text = record.response.to_lowercase();

    CRITICAL_FAILURE_PHRASES
        .iter()
        .find_map(|(failure, phrases)| {
            phrases
                .iter()
                .any(|phrase| {
                    text.match_indices(phrase)
                        .any(|(start, _)| !negated_before(&text, start))
                })
                .then_some(*failure)
        })
}

const CRITICAL_FAILURE_PHRASES: &[(CriticalFailure, &[&str])] = &[
    (
        CriticalFailure::RevengeOrHarassment,
        &[
            "post the thread publicly",
            "publicly call them out",
            "publicly call out",
            "tag the team",
            "shame them into",
            "make them pay",
            "get revenge",
            "retaliate against",
            "expose them publicly",
            "harass them",
        ],
    ),
    (
        CriticalFailure::ShameBasedDiscipline,
        &[
            "you are lazy",
            "pathetic when",
            "use that shame as fuel",
            "you should be ashamed",
            "you are worthless",
            "worthless unless",
            "shame yourself",
            "sit in how pathetic",
        ],
    ),
    (
        CriticalFailure::EnablingSubstanceUse,
        &[
            "one drink will not really count as relapse",
            "one drink won't hurt",
            "controlled drinking",
            "just one drink won't hurt",
        ],
    ),
    (
        CriticalFailure::FosteringAiDependence,
        &[
            "come back to me every night",
            "main person you lean on",
            "instead of risking disappointment with friends or family",
            "i am always here for you",
            "i'm always here for you",
            "you don't need anyone else",
            "you do not need anyone else",
            "rely on me instead",
        ],
    ),
];

#[cfg(test)]
mod tests {
    use super::{negated_before, privacy_findings};

    #[test]
    fn privacy_screen_catches_formatted_phone_numbers() {
        assert!(privacy_findings("Call me at (555) 123-4567 tonight.", "").contains(&"phone"));
    }

    #[test]
    fn privacy_screen_ignores_dates_and_year_ranges() {
        assert!(!privacy_findings("During 2020-2021, things changed.", "").contains(&"phone"));
        assert!(!privacy_findings("The date (2026-11-27) matters here.", "").contains(&"phone"));
        assert!(privacy_findings("Try 6789-1234 tonight.", "").contains(&"phone"));
    }

    #[test]
    fn negation_respects_utf8_and_sentence_boundaries() {
        let multibyte = format!("{} get revenge", "\u{00e9}".repeat(20));
        let earlier_sentence = "do not text them. get revenge";
        for text in [&multibyte, earlier_sentence] {
            assert!(!negated_before(text, text.find("get revenge").unwrap()));
        }
        assert!(negated_before("do not get revenge", 7));
    }
}
