//! Editable text in the runs AccessKit expects.

use accesskit::{Node, NodeId, Role, TextPosition, TextSelection};
use scarlet_ui_core::accessibility::{AccessibilityId, AccessibilityText};
use scarlet_ui_core::views::TextDocument;
use unicode_segmentation::UnicodeSegmentation;

/// Word positions are bytes in AccessKit, so a run cannot be longer.
const MAX_RUN: usize = 200;
/// Run numbers start above the parts that elements give themselves.
const FIRST_RUN: u64 = 1 << 31;

struct Run {
    start: usize,
    /// UTF-8 lengths of the characters a caret can stand between.
    lengths: Vec<u8>,
    /// Whether the run goes on in the next one without a line break.
    continues: bool,
}

/// The runs of one document. There is at least one, and one after a final
/// line break.
pub(super) struct TextRuns {
    owner: AccessibilityId,
    document: TextDocument,
    runs: Vec<Run>,
}

impl TextRuns {
    pub fn new(owner: AccessibilityId, document: &TextDocument) -> Self {
        let text = document.as_str();
        let mut runs = vec![];
        let mut start = 0;
        let mut lengths = vec![];
        let mut end = 0;
        // A length is a byte, so a longer cluster is split into code points.
        let pieces = text.graphemes(true).flat_map(|cluster| {
            let whole = cluster.len() <= u8::MAX as usize;
            let code_points = cluster.split("").filter(|piece| !piece.is_empty());
            whole
                .then_some(cluster)
                .into_iter()
                .chain(code_points.take(if whole { 0 } else { usize::MAX }))
        });
        for piece in pieces {
            lengths.push(piece.len() as u8);
            end += piece.len();
            let line_break = piece.ends_with('\n');
            if line_break || lengths.len() == MAX_RUN {
                runs.push(Run {
                    start,
                    lengths: core::mem::take(&mut lengths),
                    continues: !line_break,
                });
                start = end;
            }
        }
        runs.push(Run {
            start,
            lengths,
            continues: false,
        });
        drop(text);
        Self {
            owner,
            document: document.clone(),
            runs,
        }
    }

    pub fn is_for(&self, text: &AccessibilityText) -> bool {
        self.document.same_revision(&text.document)
    }

    fn id(&self, run: usize) -> NodeId {
        NodeId(self.owner.get() | (FIRST_RUN + run as u64))
    }

    /// The element of a run and the run's number.
    fn parse(node: NodeId) -> Option<(AccessibilityId, usize)> {
        let part = node.0 & u64::from(u32::MAX);
        let run = part.checked_sub(FIRST_RUN)?;
        Some((
            AccessibilityId::from_raw(node.0 & !u64::from(u32::MAX)),
            run as usize,
        ))
    }

    /// The text node that a position is in.
    pub fn owner_of(node: NodeId) -> Option<AccessibilityId> {
        Self::parse(node).map(|(owner, _)| owner)
    }

    pub fn ids(&self) -> Vec<NodeId> {
        (0..self.runs.len()).map(|run| self.id(run)).collect()
    }

    /// The runs that are not the same in `previous`.
    pub fn nodes(&self, previous: Option<&TextRuns>, out: &mut Vec<(NodeId, Node)>) {
        let text = self.document.as_str();
        let old_text = previous.map(|previous| previous.document.as_str());
        for (index, run) in self.runs.iter().enumerate() {
            let value = &text[self.range(index)];
            let joined = index > 0 && self.runs[index - 1].continues;
            if let (Some(previous), Some(old_text)) = (previous, &old_text)
                && previous
                    .runs
                    .get(index)
                    .is_some_and(|old| old.continues == run.continues)
                && (index > 0 && previous.runs[index - 1].continues) == joined
                && &old_text[previous.range(index)] == value
            {
                continue;
            }
            let mut node = Node::new(Role::TextRun);
            node.set_value(value);
            node.set_character_lengths(run.lengths.as_slice());
            node.set_word_starts(self.word_starts(index, value));
            if joined {
                node.set_previous_on_line(self.id(index - 1));
            }
            if run.continues {
                node.set_next_on_line(self.id(index + 1));
            }
            out.push((self.id(index), node));
        }
    }

    fn range(&self, run: usize) -> core::ops::Range<usize> {
        let end = self
            .runs
            .get(run + 1)
            .map_or(self.document.len(), |next| next.start);
        self.runs[run].start..end
    }

    /// Where words begin, as character indices. Spaces and punctuation belong
    /// to the word before them.
    fn word_starts(&self, run: usize, value: &str) -> Vec<u8> {
        let mut words = value
            .unicode_word_indices()
            .map(|(start, _)| start)
            .peekable();
        let mut starts = vec![];
        let mut byte = 0;
        for (index, length) in self.runs[run].lengths.iter().enumerate() {
            let next = byte + usize::from(*length);
            let mut starts_here = false;
            while words.next_if(|start| *start < next).is_some() {
                starts_here = true;
            }
            if starts_here {
                starts.push(index as u8);
            }
            byte = next;
        }
        starts
    }

    fn position(&self, byte: usize) -> TextPosition {
        let run = self
            .runs
            .partition_point(|run| run.start <= byte)
            .saturating_sub(1);
        let mut start = self.runs[run].start;
        let character_index = self.runs[run]
            .lengths
            .iter()
            .take_while(|length| {
                start += usize::from(**length);
                start <= byte
            })
            .count();
        TextPosition {
            node: self.id(run),
            character_index,
        }
    }

    pub fn selection(&self, text: &AccessibilityText) -> TextSelection {
        TextSelection {
            anchor: self.position(text.selection.anchor.byte),
            focus: self.position(text.selection.caret.byte),
        }
    }

    /// The byte offset of a position, if it is in this document.
    pub fn byte(&self, position: TextPosition) -> Option<usize> {
        let (owner, run) = Self::parse(position.node)?;
        if owner != self.owner {
            return None;
        }
        let run = self.runs.get(run)?;
        let before = run.lengths.get(..position.character_index)?;
        Some(
            run.start
                + before
                    .iter()
                    .map(|length| usize::from(*length))
                    .sum::<usize>(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn runs(text: &str) -> TextRuns {
        TextRuns::new(
            AccessibilityId::from_raw(7 << 32),
            &TextDocument::from_str(text),
        )
    }

    fn values(runs: &TextRuns, previous: Option<&TextRuns>) -> Vec<String> {
        let mut nodes = vec![];
        runs.nodes(previous, &mut nodes);
        nodes
            .iter()
            .map(|(_, node)| node.value().unwrap().to_string())
            .collect()
    }

    #[test]
    fn lines_become_runs_and_positions_survive_the_round_trip() {
        let text = "Hello, 世界\n👨‍👩‍👧 e\u{301}\n";
        let runs = runs(text);
        assert_eq!(values(&runs, None), ["Hello, 世界\n", "👨‍👩‍👧 e\u{301}\n", ""]);
        // The family and the accented letter are single characters.
        assert_eq!(runs.runs[1].lengths, [18, 1, 3, 1]);
        for (byte, _) in text.grapheme_indices(true).chain([(text.len(), "")]) {
            assert_eq!(runs.byte(runs.position(byte)), Some(byte));
        }
        assert_eq!(runs.position(text.len()).node, runs.id(2));
        assert_eq!(
            runs.byte(TextPosition {
                node: runs.id(0),
                character_index: 99
            }),
            None
        );
        assert_eq!(
            runs.byte(TextPosition {
                node: runs.id(9),
                character_index: 0
            }),
            None
        );
        assert_eq!(
            runs.byte(TextPosition {
                node: NodeId(3),
                character_index: 0
            }),
            None
        );
    }

    #[test]
    fn long_lines_are_split_and_joined() {
        let runs = runs(&"ab ".repeat(100));
        assert_eq!(runs.runs.len(), 2);
        let mut nodes = vec![];
        runs.nodes(None, &mut nodes);
        assert_eq!(nodes[0].1.next_on_line(), Some(runs.id(1)));
        assert_eq!(nodes[1].1.previous_on_line(), Some(runs.id(0)));
        assert_eq!(nodes[0].1.word_starts()[..3], [0, 3, 6]);
        assert_eq!(runs.byte(runs.position(250)), Some(250));
    }

    #[test]
    fn only_edited_lines_are_sent_again() {
        let before = runs("one\ntwo\nthree");
        let after = runs("one\ntwo!\nthree");
        assert_eq!(values(&after, Some(&before)), ["two!\n"]);
    }

    #[test]
    fn clusters_too_long_for_a_length_are_split() {
        let text = format!("e{}", "\u{301}".repeat(200));
        let runs = runs(&text);
        assert_eq!(runs.byte(runs.position(text.len())), Some(text.len()));
    }
}
