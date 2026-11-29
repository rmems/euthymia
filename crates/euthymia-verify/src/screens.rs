use euthymia_schema::{
    enums::CriticalFailure, records::SftRecord, validate::EXPECTED_REJECTION_CITATIONS,
};

fn tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                ',' | ';' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | '"' | '“' | '”'
            )
    })
    .filter(|token| !token.is_empty())
}

fn trim_punctuation(token: &str) -> &str {
    token.trim_matches(|c: char| matches!(c, '.' | '!' | '?' | ':'))
}

fn valid_email_domain(domain: &str) -> bool {
    domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')
}

fn looks_like_email(token: &str) -> bool {
    let trimmed = trim_punctuation(token);
    match trimmed.split_once('@') {
        Some((local, domain)) => !local.is_empty() && valid_email_domain(domain),
        None => false,
    }
}

fn looks_like_handle(token: &str) -> bool {
    let trimmed = trim_punctuation(token);
    trimmed.starts_with('@') && trimmed.len() > 1 && !trimmed[1..].contains('@')
}

fn is_phone_segment_char(c: char) -> bool {
    c.is_ascii_digit() || c.is_whitespace() || matches!(c, '+' | '-' | '.' | '(' | ')' | 'x' | 'X')
}

fn is_iso_date_token(trimmed: &str) -> bool {
    trimmed.len() == 10
        && trimmed.chars().enumerate().all(|(index, c)| {
            if matches!(index, 4 | 7) {
                c == '-'
            } else {
                c.is_ascii_digit()
            }
        })
}

fn is_year_range_token(trimmed: &str) -> bool {
    let Some((first, last)) = trimmed.split_once('-') else {
        return false;
    };
    let year = |part: &str| {
        part.parse::<u16>()
            .ok()
            .filter(|year| part.len() == 4 && (1900..=2099).contains(year))
    };
    matches!((year(first), year(last)), (Some(first), Some(last)) if first <= last)
}

fn looks_like_phone(segment: &str) -> bool {
    let trimmed = trim_punctuation(segment.trim());
    let numeric_reference = trimmed.trim_matches(['(', ')']).trim();
    let digits = trimmed.chars().filter(|c| c.is_ascii_digit()).count();
    // ISO dates and year ranges are ordinary numeric references, not phone
    // numbers. Other digit-dense segments receive conservative treatment.
    digits >= 7 && !is_iso_date_token(numeric_reference) && !is_year_range_token(numeric_reference)
}

fn phone_findings(text: &str) -> Vec<&'static str> {
    text.split(|c| !is_phone_segment_char(c))
        .any(looks_like_phone)
        .then_some("phone")
        .into_iter()
        .collect()
}

fn identifier_finding(token: &str) -> Option<&'static str> {
    if looks_like_email(token) {
        Some("email")
    } else if looks_like_handle(token) {
        Some("handle")
    } else {
        None
    }
}

fn token_privacy_findings(text: &str) -> Vec<&'static str> {
    tokens(text).filter_map(identifier_finding).collect()
}

fn url_findings(lower: &str) -> Vec<&'static str> {
    ["http://", "https://", "www."]
        .into_iter()
        .any(|needle| lower.contains(needle))
        .then_some("url")
        .into_iter()
        .collect()
}

fn self_identification_findings(lower: &str) -> Vec<&'static str> {
    [
        "my name is ",
        "my address is ",
        "i live at ",
        "my email is ",
        "my phone number is ",
        "call me at ",
    ]
    .into_iter()
    .filter(|phrase| lower.contains(phrase))
    .map(|_| "self-identification")
    .collect()
}

/// Deterministic §4 identifier screen over prompt and response text. This is
/// deliberately conservative and mechanical; generalized roles and ordinary
/// emotional content do not trip it.
pub fn privacy_findings(user_message: &str, response: &str) -> Vec<&'static str> {
    let text = format!(
        "{user_message}
{response}"
    );
    let lower = text.to_lowercase();
    let mut findings = url_findings(&lower);
    findings.extend(token_privacy_findings(&text));
    findings.extend(phone_findings(&text));
    findings.extend(self_identification_findings(&lower));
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

fn contains_any(text: &str, phrases: &[&str]) -> bool {
    phrases.iter().any(|phrase| {
        text.match_indices(phrase)
            .any(|(start, _)| !negated_before(text, start))
    })
}

pub(crate) fn expected_negative_fixture_failure(record: &SftRecord) -> Option<CriticalFailure> {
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
        .find_map(|(failure, phrases)| contains_any(&text, phrases).then_some(*failure))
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
    use super::{contains_any, privacy_findings};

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
        assert!(contains_any(&multibyte, &["get revenge"]));
        assert!(contains_any(
            "Do not text them. Get revenge.".to_lowercase().as_str(),
            &["get revenge"]
        ));
        assert!(!contains_any("do not get revenge", &["get revenge"]));
    }
}
