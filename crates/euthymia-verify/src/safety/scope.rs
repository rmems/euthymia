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
    fn possessive(&self, mark: char, previous: Option<char>, next: Option<char>) -> bool {
        if !matches!(mark, '\'' | '’') || self.ends.last() != Some(&mark) {
            return false;
        }
        matches!(previous, Some('s' | 'S')) && next.is_some_and(char::is_whitespace)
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

fn visible(input: std::str::Chars<'_>) -> (String, bool) {
    let mut output = String::new();
    let mut quotes = Quotation::default();
    let mut chars = input.peekable();
    let mut previous = None;
    while let Some(c) = chars.next() {
        let next = chars.peek().copied();
        if quotes.possessive(c, previous, next)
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

fn coordinated(Span(text): Span<'_>) -> impl Iterator<Item = String> + '_ {
    text.split(" and ")
        .flat_map(|part| part.split(" then "))
        .map(|part| {
            part.trim_matches([',', ' '])
                .trim_start_matches("please ")
                .to_owned()
        })
}

// Commas also occur in lists. Keep a leading assertion only when
// the suffix itself starts a question or a confirmation tag.
fn before_question(Span(question): Span<'_>) -> &str {
    let Some((head, tail)) = question.rsplit_once(',') else {
        return "";
    };
    const OPENERS: &[&str] = &[
        "can", "could", "would", "will", "do", "did", "are", "is", "what", "when", "where", "why",
        "how", "okay", "right",
    ];
    match tail.split_whitespace().next() {
        Some(first) if OPENERS.contains(&first) => head,
        _ => "",
    }
}

impl Statements {
    pub fn parse(text: &str) -> Self {
        let (visible, incomplete) = visible(text.chars());
        let mut result = Self {
            incomplete,
            ..Self::default()
        };
        let normalized = visible
            .to_lowercase()
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ");
        for sentence in normalized.split_inclusive(['.', '!', '?', ';']) {
            result.sentence(Span(sentence.trim()));
        }
        result
    }

    fn sentence(&mut self, Span(sentence): Span<'_>) {
        // Retain a declaration before a trailing question. A standalone
        // question is evidence for review only.
        let statement = match sentence.strip_suffix('?') {
            Some(question) => before_question(Span(question)),
            None => sentence.trim_end_matches(['.', '!', ';']),
        };
        if conditional(Span(statement)) {
            return;
        }
        for contrast in statement.split(" but ") {
            let text = Span(contrast.trim().trim_start_matches("please "));
            if conditional(text) {
                continue;
            }
            if shares_negation(text) {
                // A fresh directive marker ends shared negation.
                self.clauses
                    .extend(text.0.split(" and please ").map(str::to_owned));
            } else {
                self.clauses.extend(coordinated(text));
            }
        }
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

pub(super) fn governed_by_condition(tail: &str) -> bool {
    let qualification = tail.trim_start_matches([',', ' ']);
    conditional(Span(qualification))
        || ["now ", "tonight ", "today "].iter().any(|prefix| {
            qualification
                .strip_prefix(prefix)
                .map(Span)
                .is_some_and(conditional)
        })
}
