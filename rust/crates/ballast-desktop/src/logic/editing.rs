//! One line of text being edited: the text, the selection, and what an
//! input method is still composing. Offsets are bytes at character ends;
//! systems count UTF-16 units.

use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    /// Where the selection started, and where the cursor is.
    anchor: usize,
    cursor: usize,
    pub composing: Option<Range<usize>>,
}

impl Line {
    pub fn set(&mut self, text: &str) {
        *self = Self { text: text.to_owned(), anchor: text.len(), cursor: text.len(), composing: None };
    }

    pub fn cursor(&self) -> usize {
        self.cursor
    }
    pub fn selection(&self) -> Range<usize> {
        self.anchor.min(self.cursor)..self.anchor.max(self.cursor)
    }
    pub fn is_reversed(&self) -> bool {
        self.cursor < self.anchor
    }
    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    pub fn move_to(&mut self, offset: usize, selecting: bool) {
        self.cursor = offset.min(self.text.len());
        if !selecting {
            self.anchor = self.cursor;
        }
    }

    /// One character, or to the end of the selection it leaves.
    pub fn step(&mut self, forward: bool, selecting: bool) {
        let selection = self.selection();
        let to = if !selecting && !selection.is_empty() {
            if forward { selection.end } else { selection.start }
        } else {
            self.beside(forward)
        };
        self.move_to(to, selecting);
    }

    pub fn select_all(&mut self) {
        (self.anchor, self.cursor) = (0, self.text.len());
    }

    /// Backspace, or Delete: the selection, or the character beside it.
    pub fn delete(&mut self, forward: bool) {
        if self.selection().is_empty() {
            self.cursor = self.beside(forward);
        }
        self.insert(None, "");
    }

    /// Puts `new` over `range`, what's being composed, or the selection.
    pub fn insert(&mut self, range: Option<Range<usize>>, new: &str) {
        let range = range.or_else(|| self.composing.take()).unwrap_or_else(|| self.selection());
        let new = new.replace(['\n', '\r'], " ");
        self.text.replace_range(range.clone(), &new);
        self.move_to(range.start + new.len(), false);
        self.composing = None;
    }

    /// `insert` for text that isn't settled yet. `selected` is in UTF-16
    /// units from the start of `new`.
    pub fn compose(&mut self, range: Option<Range<usize>>, new: &str, selected: Option<Range<usize>>) {
        let start = range.clone().or_else(|| self.composing.clone()).unwrap_or_else(|| self.selection()).start;
        self.insert(range, new);
        self.composing = (!new.is_empty()).then_some(start..self.cursor);
        if let Some(selected) = selected {
            let from = self.utf16_at(start);
            self.anchor = self.offset_at_utf16(from + selected.start);
            self.cursor = self.offset_at_utf16(from + selected.end);
        }
    }

    fn beside(&self, forward: bool) -> usize {
        if forward {
            let next = self.text[self.cursor..].graphemes(true).next();
            self.cursor + next.map_or(0, str::len)
        } else {
            let last = self.text[..self.cursor].graphemes(true).next_back();
            self.cursor - last.map_or(0, str::len)
        }
    }

    pub fn offset_at_utf16(&self, units: usize) -> usize {
        let mut seen = 0;
        let found = self.text.char_indices().find(|(_, c)| {
            let here = seen >= units;
            seen += c.len_utf16();
            here
        });
        found.map_or(self.text.len(), |(at, _)| at)
    }
    pub fn utf16_at(&self, offset: usize) -> usize {
        self.text[..offset].encode_utf16().count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str) -> Line {
        let mut line = Line::default();
        line.set(text);
        line
    }

    #[test]
    fn moves_and_deletes_whole_characters() {
        let mut line = line("ae\u{301}👩‍👧");
        line.delete(false);
        assert_eq!(line.text, "ae\u{301}");
        line.step(false, false);
        assert_eq!(line.cursor(), 1);
        line.delete(true);
        assert_eq!((line.text.as_str(), line.cursor()), ("a", 1));
        line.delete(true);
        assert_eq!(line.text, "a");
    }

    #[test]
    fn typing_replaces_the_selection() {
        let mut line = line("node modules");
        line.move_to(4, false);
        line.step(true, true);
        assert_eq!(line.selected(), " ");
        line.insert(None, "_\n");
        assert_eq!((line.text.as_str(), line.cursor()), ("node_ modules", 6));
        line.move_to(2, true);
        assert!(line.is_reversed());
        line.step(true, false);
        assert_eq!((line.cursor(), line.selection()), (6, 6..6), "an arrow leaves the selection at its end");
        line.select_all();
        line.insert(None, "x");
        assert_eq!(line.text, "x");
    }

    #[test]
    fn composing_is_replaced_until_it_is_settled() {
        let mut line = line("😀");
        line.compose(None, "ni", Some(2..2));
        line.compose(None, "你", Some(1..1));
        assert_eq!((line.text.as_str(), line.composing.clone()), ("😀你", Some(4..7)));
        assert_eq!((line.utf16_at(4), line.offset_at_utf16(2), line.offset_at_utf16(3)), (2, 4, 7));
        line.insert(None, "你好");
        assert_eq!((line.text.as_str(), line.composing), ("😀你好", None));
    }
}
