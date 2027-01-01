//! Deterministic text normalization, tokenization, and digest helpers.
//!
//! The offline tokenizer is intentionally small and revision-pinned. It is not
//! a production model tokenizer; it makes offline token accounting and replay
//! exact without network access or an embedding/API dependency. Any production
//! corpus must register a real tokenizer revision before claiming real training
//! token counts.

use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

/// Name of the one built-in deterministic offline tokenizer.
pub const OFFLINE_TOKENIZER_NAME: &str = "euthymia-whitespace";
/// Revision of the one built-in deterministic offline tokenizer.
pub const OFFLINE_TOKENIZER_REVISION: &str = "v1";

/// Normalize document content deterministically:
/// 1. CRLF and CR become LF.
/// 2. Each line is trimmed and internal runs of Unicode whitespace become one ASCII space.
/// 3. Consecutive blank lines collapse to one, and leading/trailing blank lines are removed.
pub fn normalize_content(raw: &str) -> String {
    let unified = raw.replace("\r\n", "\n").replace('\r', "\n");
    let mut lines: Vec<String> = Vec::new();
    for line in unified.split('\n') {
        let mut normalized = String::new();
        let mut pending_space = false;
        for ch in line.chars() {
            if ch.is_whitespace() {
                pending_space = !normalized.is_empty();
            } else {
                if pending_space {
                    normalized.push(' ');
                    pending_space = false;
                }
                normalized.push(ch);
            }
        }
        if normalized.is_empty() {
            if !lines.is_empty() && lines.last().is_some_and(|last| !last.is_empty()) {
                lines.push(String::new());
            }
        } else {
            lines.push(normalized);
        }
    }
    while lines.last().is_some_and(String::is_empty) {
        lines.pop();
    }
    while lines.first().is_some_and(String::is_empty) {
        lines.remove(0);
    }
    lines.join("\n")
}

/// Lowercase ASCII SHA-256 hex digest of exact bytes.
pub fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// True when a string is exactly 64 lowercase hexadecimal characters.
pub fn is_lowercase_sha256(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

/// Number of whitespace-delimited tokens in normalized content.
pub fn token_count(normalized: &str) -> u64 {
    normalized.split_whitespace().count() as u64
}

/// Semantic tokens used for deterministic overlap checks: lowercase
/// alphanumeric runs. Punctuation and whitespace separate tokens.
pub fn semantic_tokens(normalized: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    for ch in normalized.chars() {
        if ch.is_alphanumeric() {
            current.extend(ch.to_lowercase());
        } else if !current.is_empty() {
            tokens.push(std::mem::take(&mut current));
        }
    }
    if !current.is_empty() {
        tokens.push(current);
    }
    tokens
}

/// Deterministic word shingle set for overlap scoring. Boundary markers keep
/// short documents comparable without inventing content.
pub fn semantic_shingles(normalized: &str, shingle_size: usize) -> BTreeSet<String> {
    let tokens = semantic_tokens(normalized);
    let mut marked = Vec::with_capacity(tokens.len() + 2);
    marked.push("<s>".to_string());
    marked.extend(tokens);
    marked.push("</s>".to_string());
    let mut shingles = BTreeSet::new();
    if marked.len() < shingle_size {
        shingles.insert(marked.join(" "));
    } else {
        for window in marked.windows(shingle_size) {
            shingles.insert(window.join(" "));
        }
    }
    shingles
}

/// Jaccard similarity in basis points (0..=10000).
pub fn jaccard_bps(left: &BTreeSet<String>, right: &BTreeSet<String>) -> u32 {
    if left.is_empty() || right.is_empty() {
        return 0;
    }
    let intersection = left.intersection(right).count() as u64;
    let union = left.union(right).count() as u64;
    (intersection * 10_000).checked_div(union).unwrap_or(0) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_line_endings_and_whitespace() {
        let raw = "  First   line\r\n\r\n\r\nSecond\t line  \r\n\r\n";
        assert_eq!(normalize_content(raw), "First line\n\nSecond line");
    }

    #[test]
    fn counts_tokens_deterministically() {
        assert_eq!(token_count("one two\nthree"), 3);
        assert_eq!(token_count("   "), 0);
    }

    #[test]
    fn shingles_are_case_and_punctuation_insensitive() {
        let left = semantic_shingles("Notice the feeling, then choose.", 3);
        let right = semantic_shingles("notice the feeling then choose", 3);
        assert_eq!(jaccard_bps(&left, &right), 10_000);
    }
}
