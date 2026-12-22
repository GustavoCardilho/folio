//! The words of a document, to tell a hyphen that belongs to a word from one
//! that only breaks it at the end of a line.

use std::collections::HashSet;

use crate::model::TextRun;

/// Short words that other words are also made of (`with-out`, `sobre-tudo`):
/// finding both halves in the text says nothing.
const PARTS: &[&str] = &[
    "after", "all", "any", "back", "down", "ever", "every", "fore", "for", "how", "into", "out", "over", "some",
    "there", "thing", "through", "under", "what", "when", "where", "with", "contra", "entre", "para", "por",
    "sobre", "tudo", "toda", "todo",
];

#[derive(Debug, Default)]
pub struct Vocabulary {
    words: HashSet<String>,
}

impl Vocabulary {
    /// Collect the whole words of `runs`, in content order. The two pieces of a
    /// word broken at the end of a line are left out.
    pub fn new<'r>(runs: impl Iterator<Item = &'r TextRun>) -> Self {
        let mut words = HashSet::new();
        let mut broken = false;
        for run in runs {
            let mut tokens: Vec<&str> = run.text.split_whitespace().collect();
            if broken && !tokens.is_empty() {
                tokens.remove(0);
            }
            broken = run.text.trim_end().ends_with(['-', '\u{2010}', '\u{ad}']);
            if broken {
                tokens.pop();
            }
            words.extend(tokens.into_iter().map(clean).filter(|w| !w.is_empty()));
        }
        Self { words }
    }

    /// Whether the hyphen between `first` (without it) and `second` is part of
    /// the word. `None` if the document has no evidence.
    pub fn keeps_hyphen(&self, first: &str, second: &str) -> Option<bool> {
        let (first, second) = (clean(first), clean(second));
        if first.is_empty() || second.is_empty() {
            return None;
        }
        if self.words.contains(&format!("{first}-{second}")) {
            return Some(true);
        }
        if self.words.contains(&format!("{first}{second}")) {
            return Some(false);
        }
        let whole = |w: &String| {
            w.chars().count() >= 3
                && w.chars().all(char::is_alphabetic)
                && !PARTS.contains(&w.as_str())
                && self.words.contains(w)
        };
        (whole(&first) && whole(&second)).then_some(true)
    }
}

/// `token` in lower case, without the punctuation around it.
fn clean(token: &str) -> String {
    token.trim_matches(|c: char| !c.is_alphanumeric()).to_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Rect;

    fn vocabulary(lines: &[&str]) -> Vocabulary {
        let run = |text: &&str| TextRun {
            text: text.to_string(),
            font: String::new(),
            size: 10.0,
            bold: false,
            italic: false,
            monospace: false,
            color: 0,
            bbox: Rect::default(),
            baseline: 0.0,
            breaks: Vec::new(),
        };
        let runs: Vec<TextRun> = lines.iter().map(run).collect();
        Vocabulary::new(runs.iter())
    }

    #[test]
    fn the_document_decides() {
        let v = vocabulary(&["O cenário-base e a informação", "um novo cenário (de base) aqui"]);
        assert_eq!(v.keeps_hyphen("Cenário", "base:"), Some(true));
        assert_eq!(v.keeps_hyphen("infor", "mação"), Some(false));
        assert_eq!(v.keeps_hyphen("desen", "volvimento"), None);
    }

    #[test]
    fn two_whole_words_keep_it() {
        let v = vocabulary(&["the self and attention with out"]);
        assert_eq!(v.keeps_hyphen("self", "attention"), Some(true));
        assert_eq!(v.keeps_hyphen("with", "out"), None);
    }

    #[test]
    fn pieces_of_broken_words_are_not_words() {
        let v = vocabulary(&["we infer that infer-", "tility is common"]);
        assert_eq!(v.keeps_hyphen("infer", "tility"), None);
    }
}
