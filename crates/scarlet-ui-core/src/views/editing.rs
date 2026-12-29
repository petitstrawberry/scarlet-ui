//! What the text editors have in common: words, and taking edits back.

use alloc::vec::Vec;
use core::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

use super::text_view::{EditDelta, TextDocument, TextSelection};
use crate::event::KeyModifiers;

/// What letters have in common that make a word. Japanese has no spaces, so
/// that words end where the script changes there.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Script {
    Hiragana,
    Katakana,
    Han,
    Other,
}

fn script(grapheme: &str) -> Option<Script> {
    let c = grapheme.chars().next()?;
    Some(match c {
        '\u{3041}'..='\u{309f}' => Script::Hiragana,
        '\u{30a1}'..='\u{30fa}' | '\u{30fc}'..='\u{30ff}' | '\u{ff66}'..='\u{ff9f}' => {
            Script::Katakana
        }
        '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' => Script::Han,
        '々' | '\u{20000}'..='\u{323af}' => Script::Han,
        c if c.is_alphanumeric() || c == '_' => Script::Other,
        _ => return None,
    })
}

/// How much of the start (or the end) of `text` is of one script.
fn run<'a>(graphemes: impl Iterator<Item = &'a str>) -> usize {
    let mut graphemes = graphemes.peekable();
    let Some(first) = graphemes.peek().and_then(|grapheme| script(grapheme)) else {
        return 0;
    };
    graphemes
        .take_while(|grapheme| script(grapheme) == Some(first))
        .map(str::len)
        .sum()
}

fn between<'a>(graphemes: impl Iterator<Item = &'a str>) -> usize {
    graphemes
        .take_while(|grapheme| script(grapheme).is_none())
        .map(str::len)
        .sum()
}

/// The end of the word at or after a boundary.
pub(super) fn word_end(text: &str, byte: usize) -> usize {
    let start = byte + between(text[byte..].graphemes(true));
    start + run(text[start..].graphemes(true))
}

/// The start of the word at or before a boundary.
pub(super) fn word_start(text: &str, byte: usize) -> usize {
    let end = byte - between(text[..byte].graphemes(true).rev());
    end - run(text[..end].graphemes(true).rev())
}

/// The word that a boundary is in or next to, empty if there is none.
pub(super) fn word_at(text: &str, byte: usize) -> Range<usize> {
    let after = run(text[byte..].graphemes(true));
    let before = run(text[..byte].graphemes(true).rev());
    let is_one = || {
        let last = text[..byte].graphemes(true).next_back().and_then(script);
        last == text[byte..].graphemes(true).next().and_then(script)
    };
    match (before, after) {
        (0, _) => byte..byte + after,
        (_, 0) => byte - before..byte,
        _ if is_one() => byte - before..byte + after,
        // Between two, it is the one that begins here.
        _ => byte..byte + after,
    }
}

/// How far an arrow key, or a key that deletes, goes.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Reach {
    Character,
    Word,
    Line,
}

impl Reach {
    pub fn of(modifiers: KeyModifiers) -> Self {
        let (word, line) = if cfg!(target_os = "macos") {
            (modifiers.alt, modifiers.super_key)
        } else {
            (modifiers.control, false)
        };
        if line {
            Self::Line
        } else if word {
            Self::Word
        } else {
            Self::Character
        }
    }
}

/// A key for taking an edit back, or for making it again.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Revert {
    Undo,
    Redo,
}

impl Revert {
    pub fn of(key: char, modifiers: KeyModifiers) -> Option<Self> {
        if !modifiers.primary() || modifiers.alt {
            return None;
        }
        match key.to_ascii_lowercase() {
            'z' if modifiers.shift => Some(Self::Redo),
            'z' => Some(Self::Undo),
            'y' if !modifiers.shift && !cfg!(target_os = "macos") => Some(Self::Redo),
            _ => None,
        }
    }
}

/// Enough to get back a long way. Documents share what they have in common.
const LIMIT: usize = 500;

#[derive(Clone)]
struct Snapshot {
    document: TextDocument,
    selection: TextSelection,
}

/// Typing or deleting letter by letter, which is taken back word by word.
#[derive(Clone, Copy, PartialEq)]
enum Typing {
    Inserting { at: usize, in_space: bool },
    Deleting { at: usize },
}

/// The edits of a text that people can take back.
#[derive(Clone, Default)]
pub(super) struct History {
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    typing: Option<Typing>,
}

impl History {
    /// The text was changed by something else.
    pub fn clear(&mut self) {
        *self = Self::default();
    }

    /// Remember an edit that is about to happen or just did, given what was
    /// there before.
    pub fn record(&mut self, before: &TextDocument, selection: TextSelection, delta: &EditDelta) {
        let start = delta.replaced_range.start;
        let inserted = delta.inserted.as_str();
        let is_letter = inserted.graphemes(true).nth(1).is_none() && inserted != "\n";
        let typing = if !is_letter {
            None
        } else if !inserted.is_empty() {
            Some(Typing::Inserting {
                at: start + inserted.len(),
                in_space: inserted.chars().all(char::is_whitespace),
            })
        } else if delta.is_deletion() && selection.is_collapsed() {
            Some(Typing::Deleting { at: start })
        } else {
            None
        };
        let goes_on = match (self.typing, typing) {
            (
                Some(Typing::Inserting { at, in_space: was }),
                Some(Typing::Inserting { in_space, .. }),
            ) => delta.is_insertion() && at == start && (in_space || !was),
            (Some(Typing::Deleting { at }), Some(Typing::Deleting { .. })) => {
                at == delta.replaced_range.end || at == start
            }
            _ => false,
        };
        self.typing = typing;
        self.redo.clear();
        if goes_on {
            return;
        }
        if self.undo.len() == LIMIT {
            self.undo.remove(0);
        }
        self.undo.push(Snapshot {
            document: before.clone(),
            selection,
        });
    }

    /// What to go back to, or forward again, from what is there now.
    pub fn revert(
        &mut self,
        revert: Revert,
        document: &TextDocument,
        selection: TextSelection,
    ) -> Option<(TextDocument, TextSelection)> {
        let (from, to) = match revert {
            Revert::Undo => (&mut self.undo, &mut self.redo),
            Revert::Redo => (&mut self.redo, &mut self.undo),
        };
        let snapshot = from.pop()?;
        to.push(Snapshot {
            document: document.clone(),
            selection,
        });
        self.typing = None;
        Some((snapshot.document, snapshot.selection))
    }
}

/// The edit that leads from one document to another.
pub(super) fn difference(from: &TextDocument, to: &TextDocument) -> EditDelta {
    let (mut start, mut end) = from.common_ends(to);
    let (old, new) = (from.as_str(), to.as_str());
    // Letters that begin or end with the same bytes are not the same.
    while !old.is_char_boundary(start) {
        start -= 1;
    }
    while !old.is_char_boundary(old.len() - end) {
        end -= 1;
    }
    EditDelta {
        replaced_range: start..old.len() - end,
        inserted: new[start..new.len() - end].into(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_end_at_spaces_and_where_the_script_changes() {
        let text = "Go to, 東京タワーへ行く!";
        let mut stops = alloc::vec![0];
        while *stops.last().unwrap() < text.len() {
            stops.push(word_end(text, *stops.last().unwrap()));
        }
        let words: Vec<_> = stops.windows(2).map(|w| &text[w[0]..w[1]]).collect();
        assert_eq!(
            words,
            ["Go", " to", ", 東京", "タワー", "へ", "行", "く", "!"]
        );
        let mut back = text.len();
        let mut words = Vec::new();
        while back > 0 {
            let start = word_start(text, back);
            words.push(&text[start..back]);
            back = start;
        }
        assert_eq!(words, ["く!", "行", "へ", "タワー", "東京", "to, ", "Go "]);
        let at = |part: &str| text.find(part).unwrap();
        assert_eq!(&text[word_at(text, at("京"))], "東京");
        assert_eq!(&text[word_at(text, at("タ"))], "タワー");
        assert_eq!(&text[word_at(text, 1)], "Go");
        assert_eq!(&text[word_at(text, 2)], "Go", "right behind it");
        assert_eq!(&text[word_at(text, at(" 東"))], "");
        assert_eq!(word_end("", 0), 0);
        assert_eq!(word_start("", 0), 0);
    }

    #[test]
    fn a_difference_is_whole_letters() {
        // Both are three bytes that begin alike.
        let (from, to) = (
            TextDocument::from_str("xあy"),
            TextDocument::from_str("xいy"),
        );
        let delta = difference(&from, &to);
        assert_eq!(
            (delta.replaced_range.clone(), delta.inserted.as_str()),
            (1..4, "い")
        );
        assert_eq!(
            from.replace(delta.replaced_range, &delta.inserted)
                .0
                .as_str(),
            "xいy"
        );
        let (from, to) = (TextDocument::from_str("aa"), TextDocument::from_str("aaa"));
        let delta = difference(&from, &to);
        assert!(delta.is_insertion());
    }
}
