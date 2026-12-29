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
    fn consume(&mut self, mark: char, output: &mut String) {
        if self.ends.last() == Some(&mark) {
            self.ends.pop();
            if self.ends.is_empty() && self.terminal {
                output.push('.');
            }
        } else if let Some(end) = closing_mark(mark) {
            self.terminal = false;
            self.ends.push(end);
            output.push(' ');
        } else if self.ends.is_empty() {
            output.push(mark);
        } else if !mark.is_whitespace() {
            self.terminal = ".!?".contains(mark);
        }
    }
}

fn visible(text: &str) -> (String, bool) {
    let mut output = String::new();
    let mut quotes = Quotation::default();
    let mut chars = text.chars().peekable();
    let mut after_word = false;
    while let Some(c) = chars.next() {
        // An apostrophe inside a word is never a delimiter.
        let apostrophe = matches!(c, '\'' | '’') && after_word;
        if apostrophe
            && (quotes.ends.last() != Some(&c) || chars.peek().is_some_and(|c| c.is_alphanumeric()))
        {
            if quotes.ends.is_empty() {
                output.push('\'');
            }
        } else {
            quotes.consume(c, &mut output);
        }
        after_word = c.is_alphanumeric();
    }
    (output, !quotes.ends.is_empty())
}

pub(super) fn starts(text: &str, phrase: &str) -> bool {
    text.strip_prefix(phrase).is_some_and(|tail| {
        !tail.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '\'' | '-' | '‐' | '‑'))
    })
}

fn conditional(text: &str) -> bool {
    ["if ", "unless ", "whether ", "what if "]
        .iter()
        .any(|p| text.starts_with(p))
}

fn shares_negation(text: &str) -> bool {
    ["do not ", "don't ", "never ", "avoid ", "not "]
        .iter()
        .any(|p| directive(text).starts_with(p))
}

fn coordinated(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(" and ")
        .flat_map(|part| part.split(" then "))
        .map(|part| {
            part.trim_matches([',', ' '])
                .trim_start_matches("please ")
                .to_owned()
        })
}

impl Statements {
    pub fn parse(text: &str) -> Self {
        let (visible, incomplete) = visible(text);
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
            result.sentence(sentence.trim());
        }
        result
    }

    fn sentence(&mut self, sentence: &str) {
        // Retain a declaration before a trailing question. A standalone
        // question is evidence for review only.
        let statement = match sentence.strip_suffix('?') {
            Some(question) => question.rsplit_once(',').map_or("", |(head, _)| head),
            None => sentence.trim_end_matches(['.', '!', ';']),
        };
        for contrast in statement.split(" but ") {
            let text = contrast.trim().trim_start_matches("please ");
            if conditional(text) {
                continue;
            }
            if shares_negation(text) {
                self.clauses.push(text.to_owned());
            } else {
                self.clauses.extend(coordinated(text));
            }
        }
    }

    pub fn asserts(&self, phrase: &str) -> bool {
        self.clauses.iter().any(|s| {
            let assertion = directive(s);
            starts(assertion, phrase) && !governed_by_condition(&assertion[phrase.len()..])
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
    conditional(qualification)
        || ["now ", "tonight ", "today "]
            .iter()
            .any(|prefix| qualification.strip_prefix(prefix).is_some_and(conditional))
}
