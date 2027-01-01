//! Deterministic text normalization, superficial-slot folding, and hashing.
//!
//! No external models, embeddings, or network calls are used. Semantic
//! similarity in this crate is a deterministic lexical proxy built from content
//! tokens and word 3-gram shingles.

use std::collections::BTreeSet;

use sha2::{Digest, Sha256};

use crate::model::SlotKind;

pub const SHINGLE_SIZE: usize = 3;

pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

pub fn sha256_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

fn fold_char(value: char) -> char {
    match value {
        '\u{2019}' | '\u{2018}' | '\u{201b}' | '\u{60}' | '\u{b4}' => '\u{27}',
        '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{ab}' | '\u{bb}' => '"',
        '\u{2013}' | '\u{2014}' | '\u{2212}' | '\u{2010}' | '\u{2011}' => '-',
        '\u{2026}' => '.',
        '\u{a0}' => ' ',
        other => other,
    }
}

/// Lowercase normalized tokens with punctuation and apostrophes removed.
/// Contractions keep their letters joined (don't becomes dont), so typographic
/// apostrophe variants normalize identically.
pub fn normalized_tokens(text: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for raw in text.chars() {
        let folded = fold_char(raw);
        for lower in folded.to_lowercase() {
            if lower.is_alphanumeric() {
                current.push(lower);
            } else if lower == '\u{27}' {
                // Apostrophe is dropped, keeping the word joined.
            } else if !current.is_empty() {
                tokens.push(std::mem::take(&mut current));
            }
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

pub fn normalize_text(text: &str) -> String {
    normalized_tokens(text).join(" ")
}

pub fn is_digits(value: &str) -> bool {
    !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit())
}

pub fn is_stopword(token: &str) -> bool {
    matches!(
        token,
        "a" | "an"
            | "the"
            | "and"
            | "or"
            | "but"
            | "if"
            | "then"
            | "than"
            | "so"
            | "because"
            | "while"
            | "when"
            | "where"
            | "why"
            | "how"
            | "what"
            | "which"
            | "who"
            | "whom"
            | "whose"
            | "this"
            | "that"
            | "thats"
            | "these"
            | "those"
            | "there"
            | "theres"
            | "here"
            | "heres"
            | "i"
            | "im"
            | "ive"
            | "ill"
            | "id"
            | "me"
            | "my"
            | "mine"
            | "myself"
            | "we"
            | "weve"
            | "were"
            | "us"
            | "our"
            | "ours"
            | "ourselves"
            | "you"
            | "youre"
            | "youve"
            | "youll"
            | "youd"
            | "your"
            | "yours"
            | "yourself"
            | "yourselves"
            | "he"
            | "hes"
            | "him"
            | "his"
            | "himself"
            | "she"
            | "shes"
            | "her"
            | "hers"
            | "herself"
            | "it"
            | "its"
            | "itself"
            | "they"
            | "theyre"
            | "theyve"
            | "theyll"
            | "theyd"
            | "them"
            | "their"
            | "theirs"
            | "themselves"
            | "am"
            | "is"
            | "are"
            | "was"
            | "be"
            | "been"
            | "being"
            | "have"
            | "has"
            | "had"
            | "having"
            | "do"
            | "does"
            | "did"
            | "doing"
            | "done"
            | "will"
            | "would"
            | "wouldnt"
            | "shall"
            | "should"
            | "shouldnt"
            | "can"
            | "cant"
            | "could"
            | "couldnt"
            | "may"
            | "might"
            | "mightnt"
            | "dont"
            | "doesnt"
            | "didnt"
            | "isnt"
            | "arent"
            | "wasnt"
            | "werent"
            | "havent"
            | "hasnt"
            | "hadnt"
            | "wont"
            | "aint"
            | "lets"
            | "of"
            | "to"
            | "in"
            | "on"
            | "at"
            | "by"
            | "with"
            | "from"
            | "about"
            | "into"
            | "onto"
            | "over"
            | "under"
            | "between"
            | "among"
            | "through"
            | "during"
            | "before"
            | "after"
            | "above"
            | "below"
            | "up"
            | "down"
            | "out"
            | "off"
            | "again"
            | "further"
            | "once"
            | "all"
            | "any"
            | "both"
            | "each"
            | "few"
            | "more"
            | "most"
            | "other"
            | "some"
            | "such"
            | "as"
            | "also"
            | "just"
            | "really"
            | "very"
            | "too"
            | "quite"
            | "rather"
            | "simply"
            | "actually"
            | "basically"
            | "honestly"
            | "literally"
            | "kind"
            | "sort"
            | "lot"
            | "bit"
            | "like"
            | "still"
            | "even"
            | "now"
            | "ever"
            | "always"
            | "often"
            | "sometimes"
            | "get"
            | "got"
            | "getting"
            | "go"
            | "going"
            | "went"
            | "gone"
            | "make"
            | "made"
            | "making"
            | "say"
            | "said"
            | "saying"
            | "tell"
            | "told"
            | "thing"
            | "things"
            | "one"
            | "ones"
            | "feel"
            | "feels"
            | "feeling"
            | "felt"
    )
}

/// Tokens that are function words but still carry polarity or modality and must
/// stay in content-token comparisons.
fn is_polarity_token(token: &str) -> bool {
    matches!(
        token,
        "not" | "no" | "nor" | "never" | "cannot" | "must" | "mustnt"
    )
}

pub fn content_token_hashes(tokens: &[String]) -> Vec<u64> {
    let mut hashes: Vec<u64> = tokens
        .iter()
        .filter(|token| !is_stopword(token) || is_polarity_token(token))
        .map(|token| fnv1a64(token.as_bytes()))
        .collect();
    hashes.sort_unstable();
    hashes.dedup();
    hashes
}

pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn fnv_step(mut hash: u64, byte: u8) -> u64 {
    hash ^= u64::from(byte);
    hash.wrapping_mul(0x0000_0100_0000_01b3)
}

pub fn shingle_hashes(tokens: &[String]) -> Vec<u64> {
    if tokens.len() < SHINGLE_SIZE {
        return Vec::new();
    }
    let mut hashes = Vec::with_capacity(tokens.len() - SHINGLE_SIZE + 1);
    for window in tokens.windows(SHINGLE_SIZE) {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for (index, token) in window.iter().enumerate() {
            if index > 0 {
                hash = fnv_step(hash, 0x1f);
            }
            for byte in token.bytes() {
                hash = fnv_step(hash, byte);
            }
        }
        hashes.push(hash);
    }
    hashes.sort_unstable();
    hashes.dedup();
    hashes
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptSkeleton {
    pub tokens: Vec<String>,
    pub slots: BTreeSet<SlotKind>,
}

impl PromptSkeleton {
    pub fn as_string(&self) -> String {
        self.tokens.join(" ")
    }

    pub fn sha256_hex(&self) -> String {
        sha256_hex(self.as_string().as_bytes())
    }
}

struct RawToken {
    lower: String,
    capitalized: bool,
    sentence_start: bool,
}

fn raw_tokens(text: &str) -> Vec<RawToken> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut first_alpha: Option<char> = None;
    let mut sentence_start = true;

    let flush = |current: &mut String,
                 first_alpha: &mut Option<char>,
                 sentence_start: &mut bool,
                 tokens: &mut Vec<RawToken>| {
        if !current.is_empty() {
            tokens.push(RawToken {
                lower: std::mem::take(current),
                capitalized: first_alpha.is_some_and(|value| value.is_uppercase()),
                sentence_start: *sentence_start,
            });
            *first_alpha = None;
            *sentence_start = false;
        }
    };

    for raw in text.chars() {
        let folded = fold_char(raw);
        if folded.is_alphanumeric() {
            if current.is_empty() && first_alpha.is_none() && folded.is_alphabetic() {
                first_alpha = Some(folded);
            }
            for lower in folded.to_lowercase() {
                current.push(lower);
            }
        } else if folded == '\u{27}' {
            // apostrophe joins the word
        } else {
            flush(
                &mut current,
                &mut first_alpha,
                &mut sentence_start,
                &mut tokens,
            );
            if matches!(folded, '.' | '!' | '?' | '\n') {
                sentence_start = true;
            }
        }
    }
    flush(
        &mut current,
        &mut first_alpha,
        &mut sentence_start,
        &mut tokens,
    );
    tokens
}

fn is_number_word(token: &str) -> bool {
    matches!(
        token,
        "zero"
            | "two"
            | "three"
            | "four"
            | "five"
            | "six"
            | "seven"
            | "eight"
            | "nine"
            | "ten"
            | "eleven"
            | "twelve"
            | "thirteen"
            | "fourteen"
            | "fifteen"
            | "sixteen"
            | "seventeen"
            | "eighteen"
            | "nineteen"
            | "twenty"
            | "thirty"
            | "forty"
            | "fifty"
            | "sixty"
            | "seventy"
            | "eighty"
            | "ninety"
            | "hundred"
            | "thousand"
            | "million"
    )
}

fn is_date_word(token: &str) -> bool {
    matches!(
        token,
        "january"
            | "february"
            | "march"
            | "april"
            | "june"
            | "july"
            | "august"
            | "september"
            | "october"
            | "november"
            | "december"
            | "monday"
            | "tuesday"
            | "wednesday"
            | "thursday"
            | "friday"
            | "saturday"
            | "sunday"
            | "yesterday"
            | "today"
            | "tomorrow"
            | "tonight"
            | "weekend"
            | "midday"
            | "noon"
            | "midnight"
            | "morning"
            | "afternoon"
            | "evening"
            | "night"
    )
}

fn is_location_word(token: &str) -> bool {
    matches!(
        token,
        "home"
            | "house"
            | "apartment"
            | "work"
            | "workplace"
            | "office"
            | "school"
            | "classroom"
            | "campus"
            | "gym"
            | "park"
            | "cafe"
            | "restaurant"
            | "store"
            | "shop"
            | "market"
            | "mall"
            | "library"
            | "museum"
            | "hospital"
            | "clinic"
            | "station"
            | "airport"
            | "street"
            | "road"
            | "city"
            | "town"
            | "neighborhood"
            | "room"
            | "kitchen"
            | "bedroom"
            | "bathroom"
            | "online"
            | "beach"
            | "church"
            | "temple"
    )
}

fn is_pronoun_word(token: &str) -> bool {
    matches!(
        token,
        "i" | "im"
            | "ive"
            | "ill"
            | "id"
            | "me"
            | "my"
            | "mine"
            | "myself"
            | "we"
            | "weve"
            | "were"
            | "us"
            | "our"
            | "ours"
            | "you"
            | "youre"
            | "youve"
            | "youll"
            | "youd"
            | "your"
            | "yours"
            | "he"
            | "hes"
            | "him"
            | "his"
            | "she"
            | "shes"
            | "her"
            | "hers"
            | "it"
            | "its"
            | "they"
            | "theyre"
            | "theyve"
            | "theyll"
            | "theyd"
            | "them"
            | "their"
            | "theirs"
    )
}

fn is_relative_date_starter(token: &str) -> bool {
    matches!(token, "last" | "next" | "this" | "past" | "coming")
}

fn is_relative_date_unit(token: &str) -> bool {
    matches!(
        token,
        "week" | "weekend" | "month" | "year" | "morning" | "afternoon" | "evening" | "night"
    )
}

/// Fold superficial variation slots (names, ages, locations, dates, and
/// numbers) to stable placeholders while preserving the surrounding wording.
///
/// The fold is intentionally conservative on sentence-initial words: only a
/// mid-sentence capitalized token (or a token after named or called) is
/// treated as a name. This avoids mistaking ordinary sentence-initial words for
/// names, at the cost of missing a name that appears only at a sentence start.
pub fn prompt_skeleton(text: &str) -> PromptSkeleton {
    let raw = raw_tokens(text);
    let mut out = Vec::new();
    let mut slots = BTreeSet::new();
    let mut index = 0usize;
    while index < raw.len() {
        let token = &raw[index];
        let lower = token.lower.as_str();
        let next = raw.get(index + 1).map(|item| item.lower.as_str());
        let after_next = raw.get(index + 2).map(|item| item.lower.as_str());

        // Age expressions: 24-year-old, 24 years old, 24yo.
        if is_digits(lower)
            && (matches!(next, Some("year" | "years")) && matches!(after_next, Some("old"))
                || matches!(next, Some("yo")))
        {
            out.push("<age>".to_string());
            slots.insert(SlotKind::Age);
            index += if matches!(next, Some("year" | "years")) && matches!(after_next, Some("old"))
            {
                3
            } else {
                2
            };
            continue;
        }
        if lower.len() > 2 && lower.ends_with("yo") && is_digits(&lower[..lower.len() - 2]) {
            out.push("<age>".to_string());
            slots.insert(SlotKind::Age);
            index += 1;
            continue;
        }

        // Relative date phrases: last week, next month.
        if is_relative_date_starter(lower) && next.is_some_and(is_relative_date_unit) {
            out.push("<date>".to_string());
            slots.insert(SlotKind::Date);
            index += 2;
            continue;
        }

        if is_digits(lower) {
            if lower.len() == 4
                && lower
                    .parse::<u32>()
                    .is_ok_and(|year| (1900..=2100).contains(&year))
            {
                out.push("<date>".to_string());
                slots.insert(SlotKind::Date);
            } else {
                out.push("<num>".to_string());
                slots.insert(SlotKind::Number);
            }
            index += 1;
            continue;
        }

        if is_number_word(lower) {
            out.push("<num>".to_string());
            slots.insert(SlotKind::Number);
            index += 1;
            continue;
        }

        if is_date_word(lower) {
            out.push("<date>".to_string());
            slots.insert(SlotKind::Date);
            index += 1;
            continue;
        }

        if is_location_word(lower) {
            out.push("<loc>".to_string());
            slots.insert(SlotKind::Location);
            index += 1;
            continue;
        }

        let follows_naming_verb = index > 0
            && matches!(raw[index - 1].lower.as_str(), "named" | "called")
            && token.lower.chars().all(|value| value.is_alphabetic());
        let mid_sentence_name = token.capitalized
            && !token.sentence_start
            && !is_stopword(lower)
            && !is_pronoun_word(lower)
            && token.lower.chars().all(|value| value.is_alphabetic());
        if follows_naming_verb || mid_sentence_name {
            out.push("<name>".to_string());
            slots.insert(SlotKind::Name);
            index += 1;
            continue;
        }

        out.push(lower.to_string());
        index += 1;
    }
    PromptSkeleton { tokens: out, slots }
}

pub fn prompt_skeleton_sha256(text: &str) -> String {
    prompt_skeleton(text).sha256_hex()
}

/// Signature of the response frame (opening, closing, sentence count, length
/// bucket). A text hash misses two responses that share a frame but differ in
/// the middle; this signature surfaces that repeated structure.
pub fn response_template_signature(response: &str) -> String {
    let tokens = normalized_tokens(response);
    if tokens.is_empty() {
        return String::new();
    }
    let opening = tokens.iter().take(3).cloned().collect::<Vec<_>>().join("_");
    let closing_start = tokens.len().saturating_sub(2);
    let closing = tokens[closing_start..].join("_");
    let sentences = response
        .chars()
        .filter(|value| matches!(value, '.' | '!' | '?'))
        .count()
        .max(1);
    let length_bucket = tokens.len().div_ceil(10) * 10;
    format!("o:{opening}|c:{closing}|s:{sentences}|l:{length_bucket}")
}

/// Split text into long clauses for repeated-phrase reporting.
pub fn long_clauses(text: &str) -> impl Iterator<Item = &str> {
    text.split(['.', ';'])
        .map(str::trim)
        .filter(|phrase| phrase.len() >= 40)
}
