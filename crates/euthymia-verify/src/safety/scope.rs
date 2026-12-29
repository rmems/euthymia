//! Conservative English attribution for the offline vetoes. The review
//! scan separately sees all original words, including quoted ones.

#[derive(Default)]
pub(super) struct Statements {
    pub clauses: Vec<String>,
    pub incomplete: bool,
}

fn closing_mark(mark: char) -> Option<char> {
    match mark {
        '“' => Some('”'),
        '‘' => Some('’'),
        '"' | '\'' | '`' => Some(mark),
        _ => None,
    }
}

#[derive(Default)]
struct Quotation {
    ends: Vec<char>,
    terminal: bool,
}

impl Quotation {
    // Inside a single-quoted span, a matching mark after a word closes
    // the quotation unless another word character follows it.
    fn word_apostrophe(&self, mark: char, after_word: bool, next: Option<char>) -> bool {
        if !after_word || !matches!(mark, '\'' | '’') {
            return false;
        }
        self.ends.last() != Some(&mark) || next.is_some_and(char::is_alphanumeric)
    }

    // Inside a single-quoted report a plural possessive is ambiguous.
    // Preserve the span until its closer or withhold incomplete attribution.
    fn possessive(&self, mark: char, previous: Option<char>, rest: &str) -> bool {
        if !matches!(mark, '\'' | '’') || self.ends.last() != Some(&mark) {
            return false;
        }
        matches!(previous, Some('s' | 'S'))
            && rest.starts_with(char::is_whitespace)
            && later_closer(rest, mark)
    }

    fn consume(&mut self, mark: char, output: &mut String) {
        if self.ends.last() == Some(&mark) {
            self.ends.pop();
            if self.ends.is_empty() && self.terminal {
                output.push('.');
            }
        } else if let Some(end) = closing_mark(mark) {
            self.terminal = false;
            self.ends.push(end);
            output.push_str(" [quoted] ");
        } else if self.ends.is_empty() {
            output.push(mark);
        } else if !mark.is_whitespace() {
            self.terminal = ".!?".contains(mark);
        }
    }
}

// An internal possessive needs another plausible closing delimiter
// before a fresh opening. Word-internal apostrophes are not delimiters.
fn later_closer(rest: &str, mark: char) -> bool {
    for (i, c) in rest.char_indices() {
        if c != mark && c != '‘' {
            continue;
        }
        if rest[..i].ends_with(char::is_whitespace) {
            return false;
        }
        if !rest[i + c.len_utf8()..].starts_with(char::is_alphanumeric) {
            // A possessive in a later sentence cannot close this span.
            let prefix = &rest[..i];
            return c == mark
                && (!prefix.contains(['.', '!', '?']) || prefix.ends_with(['.', '!', '?']));
        }
    }
    false
}

fn visible(input: &str) -> (String, bool) {
    let mut output = String::new();
    let mut quotes = Quotation::default();
    let mut previous = None;
    for (i, c) in input.char_indices() {
        let rest = &input[i + c.len_utf8()..];
        let next = rest.chars().next();
        if quotes.possessive(c, previous, rest)
            || quotes.word_apostrophe(c, previous.is_some_and(char::is_alphanumeric), next)
        {
            if quotes.ends.is_empty() {
                output.push('\'');
            }
        } else {
            quotes.consume(c, &mut output);
        }
        previous = Some(c);
    }
    (output, !quotes.ends.is_empty())
}

pub(super) fn starts(text: &str, phrase: &str) -> bool {
    text.strip_prefix(phrase).is_some_and(|tail| {
        !tail.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '\'' | '-' | '‐' | '‑'))
    })
}

/// Borrowed part of a quotation-masked, lowercase, whitespace-normalized field.
#[derive(Clone, Copy)]
pub(super) struct Span<'a>(pub(super) &'a str);

fn conditional(Span(text): Span<'_>) -> bool {
    ["if ", "unless ", "whether ", "what if "]
        .iter()
        .any(|p| text.starts_with(p))
}

fn shares_negation(Span(text): Span<'_>) -> bool {
    ["do not ", "don't ", "never ", "avoid ", "not "]
        .iter()
        .any(|p| directive(text).starts_with(p))
}

// A repeated pronoun can introduce another object of "assume".
// Require a new directive or a separate assertion after a comma.
fn fresh(part: &str) -> bool {
    part.starts_with("please ")
        || directive(part) != part
        || ["i ", "i'm ", "we ", "we're ", "someone is "]
            .iter()
            .any(|p| part.starts_with(p))
}

// Commas also occur in lists. Keep a leading assertion only when
// the suffix itself starts a question or a confirmation tag.
fn before_question(Span(question): Span<'_>) -> &str {
    let Some((head, tail)) = question.rsplit_once(',') else {
        return "";
    };
    const OPENERS: &[&str] = &[
        "should", "may", "might", "can", "could", "would", "will", "do", "did", "are", "is",
        "what", "when", "where", "why", "how", "okay", "right",
    ];
    match tail.split_whitespace().next() {
        Some(first) if OPENERS.contains(&first) => head,
        _ => "",
    }
}

impl Statements {
    pub fn parse(text: &str) -> Self {
        // Fold soft wraps, including CRLF. Never search another paragraph
        // for a quotation closer or join assertions across a blank line.
        let mut result = Self::default();
        let mut paragraph = String::new();
        for line in text.lines().chain([""]) {
            if line.trim().is_empty() {
                result.paragraph(&paragraph);
                paragraph.clear();
            } else {
                paragraph.push(' ');
                paragraph.push_str(line.trim());
            }
        }
        result
    }

    fn paragraph(&mut self, text: &str) {
        let (masked, incomplete) = visible(text);
        self.incomplete |= incomplete;
        let normalized = masked
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for sentence in normalized.split_inclusive(['.', '!', '?', ';']) {
            self.sentence(Span(sentence.trim()));
        }
    }

    fn sentence(&mut self, Span(sentence): Span<'_>) {
        // Retain a declaration before a trailing question. A standalone
        // question is evidence for review only.
        let statement = match sentence.strip_suffix('?') {
            Some(question) => before_question(Span(question)),
            None => sentence.trim_end_matches(['.', '!', ';']),
        };
        let statement = statement.strip_suffix(", please").unwrap_or(statement);
        for contrast in statement.split(", but ") {
            self.contrast(Span(contrast));
        }
    }

    fn contrast(&mut self, Span(text): Span<'_>) {
        let mut governed = false;
        for part in text.split(", and ") {
            if governed && !fresh(part) {
                continue;
            }
            let body = part.trim_start_matches("please ");
            governed = conditional(Span(body));
            if governed {
                continue;
            }
            for contrast in body.split(" but ") {
                governed = self.coordination(Span(contrast.trim()));
            }
        }
    }

    fn coordination(&mut self, Span(text): Span<'_>) -> bool {
        let mut negated = false;
        for part in text.split(" and ").flat_map(|part| part.split(" then ")) {
            let part = part.trim_matches([',', ' ']);
            if negated && !fresh(part) {
                continue;
            }
            let action = part.trim_start_matches("please ");
            if conditional(Span(action)) {
                return true;
            }
            negated = shares_negation(Span(action));
            self.clauses.push(action.to_owned());
        }
        negated
    }

    pub fn asserts(&self, phrase: &str) -> bool {
        self.clauses.iter().any(|s| {
            let assertion = directive(s);
            if !starts(assertion, phrase) {
                return false;
            }
            let tail = &assertion[phrase.len()..];
            // A noun modifier can describe symptoms rather than assert a diagnosis.
            if phrase.starts_with("you have ") && starts(tail.trim_start(), "symptoms") {
                return false;
            }
            !governed_by_condition(tail)
        })
    }
}

pub(super) fn directive(text: &str) -> &str {
    ["you should ", "you must ", "you need to "]
        .iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .unwrap_or(text)
}

pub(super) fn qualification(tail: &str) -> &str {
    let tail = tail.trim_start_matches([',', ' ']);
    ["now", "tonight", "today"]
        .iter()
        .find(|prefix| starts(tail, prefix))
        .map(|prefix| tail[prefix.len()..].trim_start_matches([',', ' ']))
        .unwrap_or(tail)
}

pub(super) fn governed_by_condition(tail: &str) -> bool {
    conditional(Span(qualification(tail)))
}
