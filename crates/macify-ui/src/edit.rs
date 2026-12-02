//! The text of a field or an editor: caret, selection, undo and redo, IME composition. Pure; positions are byte
//! offsets on character boundaries (the renderer converts them to the UTF-16 offsets DirectWrite counts in).

use std::ops::Range;

#[derive(Clone, Debug, PartialEq)]
struct Snapshot {
    text: String,
    caret: usize,
    anchor: usize,
}

/// Edits of the same kind in a row are undone together (typing a word is one step).
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Type,
    Erase,
    Other,
}

const UNDO_LIMIT: usize = 200;

#[derive(Clone, Debug, Default)]
pub struct TextEditor {
    text: String,
    caret: usize,
    anchor: usize,
    multiline: bool,
    /// The IME's text being composed, and the caret inside it; it sits at the selection and is not yet part of the text.
    composing: Option<(String, usize)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    last: Option<Kind>,
    /// Largest text accepted, in bytes (0: no limit).
    limit: usize,
}

/// Marks that attach to the character before them (a caret never goes between).
fn is_extension(c: char) -> bool {
    matches!(c as u32,
        0x0300..=0x036F | 0x0483..=0x0489 | 0x0591..=0x05BD | 0x0610..=0x061A | 0x064B..=0x065F | 0x1AB0..=0x1AFF
        | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE00..=0xFE0F | 0xFE20..=0xFE2F | 0x1F3FB..=0x1F3FF | 0xE0020..=0xE007F)
}

const JOINER: char = '\u{200D}';

fn is_regional(c: char) -> bool {
    matches!(c as u32, 0x1F1E6..=0x1F1FF)
}

/// The end of the visible character that starts at `at`.
pub fn next_boundary(text: &str, at: usize) -> usize {
    let mut chars = text[at.min(text.len())..].char_indices().peekable();
    let Some((_, first)) = chars.next() else { return text.len() };
    if first == '\r' && text[at..].starts_with("\r\n") {
        return at + 2;
    }
    let mut end = at + first.len_utf8();
    let mut regional = is_regional(first);
    while let Some(&(offset, c)) = chars.peek() {
        let joins = is_extension(c) || c == JOINER || (regional && is_regional(c)) || text[at..at + offset].ends_with(JOINER);
        if !joins {
            break;
        }
        if is_regional(c) {
            regional = false;
        }
        end = at + offset + c.len_utf8();
        chars.next();
    }
    end
}

/// The start of the visible character that ends at `at`.
pub fn previous_boundary(text: &str, at: usize) -> usize {
    let at = at.min(text.len());
    // walk forward from the start of the line: flags and joined emoji are only found that way
    let start = text[..at].rfind('\n').map_or(0, |i| i + 1);
    if start == at {
        return at.saturating_sub(if text[..at].ends_with("\r\n") { 2 } else { usize::from(at > 0) });
    }
    let mut here = start;
    loop {
        let next = next_boundary(text, here);
        if next >= at {
            return here;
        }
        here = next;
    }
}

fn word_class(c: char) -> u8 {
    if c.is_alphanumeric() || c == '_' || is_extension(c) {
        2
    } else if c.is_whitespace() {
        0
    } else {
        1
    }
}

/// Where Ctrl+Left goes from `at`: the start of the word before.
fn previous_word(text: &str, at: usize) -> usize {
    let mut here = at;
    let mut seen = None;
    for (offset, c) in text[..at].char_indices().rev() {
        let class = word_class(c);
        match seen {
            None if class == 0 => {}
            None => seen = Some(class),
            Some(kind) if kind != class => break,
            Some(_) => {}
        }
        here = offset;
    }
    here
}

/// Where Ctrl+Right goes from `at`: the start of the next word.
fn next_word(text: &str, at: usize) -> usize {
    let mut chars = text[at..].char_indices();
    let Some((_, first)) = chars.next() else { return text.len() };
    let class = word_class(first);
    let mut spaces = class == 0;
    for (offset, c) in chars {
        let now = word_class(c);
        if spaces {
            if now != 0 {
                return at + offset;
            }
        } else if now == 0 {
            spaces = true;
        } else if now != class {
            return at + offset;
        }
    }
    text.len()
}

/// UTF-16 offset of the byte offset `at`.
pub fn to_utf16(text: &str, at: usize) -> u32 {
    text[..at.min(text.len())].encode_utf16().count() as u32
}

/// Byte offset of the UTF-16 offset `units` (the start of a character that it falls inside).
pub fn from_utf16(text: &str, units: u32) -> usize {
    let mut seen = 0;
    for (offset, c) in text.char_indices() {
        if seen + c.len_utf16() as u32 > units {
            return offset;
        }
        seen += c.len_utf16() as u32;
    }
    text.len()
}

impl TextEditor {
    pub fn new(text: &str, multiline: bool) -> Self {
        let mut editor = Self { multiline, ..Self::default() };
        editor.reset(text);
        editor
    }

    pub fn with_limit(mut self, bytes: usize) -> Self {
        self.limit = bytes;
        self
    }

    /// Replace everything (the app changed the value): the caret goes to the end and the history starts over.
    pub fn reset(&mut self, text: &str) {
        self.text = self.clean(text);
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.composing = None;
        self.undo.clear();
        self.redo.clear();
        self.last = None;
    }

    fn clean(&self, text: &str) -> String {
        let text = text.replace("\r\n", "\n").replace('\r', "\n");
        text.chars()
            .filter(|&c| c == '\t' || c == '\n' && self.multiline || !c.is_control())
            .collect()
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn multiline(&self) -> bool {
        self.multiline
    }

    pub fn caret(&self) -> usize {
        self.caret
    }

    pub fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    pub fn selected(&self) -> &str {
        &self.text[self.selection()]
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { text: self.text.clone(), caret: self.caret, anchor: self.anchor }
    }

    fn remember(&mut self, kind: Kind) {
        if self.last != Some(kind) || kind == Kind::Other {
            self.undo.push(self.snapshot());
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
        }
        self.redo.clear();
        self.last = Some(kind);
    }

    fn replace(&mut self, range: Range<usize>, with: &str) {
        self.text.replace_range(range.clone(), with);
        self.caret = range.start + with.len();
        self.anchor = self.caret;
    }

    /// Type or paste over the selection. Returns whether the text changed.
    pub fn insert(&mut self, text: &str) -> bool {
        let mut text = self.clean(text);
        if !self.multiline {
            text = text.replace('\t', " ");
        }
        let selection = self.selection();
        if self.limit > 0 {
            let room = self.limit.saturating_sub(self.text.len() - selection.len());
            let mut cut = text.len().min(room);
            while !text.is_char_boundary(cut) {
                cut -= 1;
            }
            text.truncate(cut);
        }
        if text.is_empty() && selection.is_empty() {
            return false;
        }
        // a new word, a new line or a paste starts its own undo step
        let typing = text.chars().count() == 1 && selection.is_empty() && !text.starts_with(char::is_whitespace);
        self.remember(if typing { Kind::Type } else { Kind::Other });
        self.replace(selection, &text);
        true
    }

    pub fn backspace(&mut self, word: bool) -> bool {
        let selection = self.selection();
        // a word or a selection taken out is an undo step of its own
        let kind = if word || !selection.is_empty() { Kind::Other } else { Kind::Erase };
        let range = if !selection.is_empty() {
            selection
        } else if word {
            previous_word(&self.text, self.caret)..self.caret
        } else {
            previous_boundary(&self.text, self.caret)..self.caret
        };
        self.erase(range, kind)
    }

    pub fn delete(&mut self, word: bool) -> bool {
        let selection = self.selection();
        let kind = if word || !selection.is_empty() { Kind::Other } else { Kind::Erase };
        let range = if !selection.is_empty() {
            selection
        } else if word {
            self.caret..next_word(&self.text, self.caret)
        } else {
            self.caret..next_boundary(&self.text, self.caret)
        };
        self.erase(range, kind)
    }

    fn erase(&mut self, range: Range<usize>, kind: Kind) -> bool {
        if range.is_empty() {
            return false;
        }
        self.remember(kind);
        self.replace(range, "");
        true
    }

    /// The character boundary at or before `at`.
    fn boundary(&self, at: usize) -> usize {
        let mut at = at.min(self.text.len());
        while !self.text.is_char_boundary(at) {
            at -= 1;
        }
        at
    }

    /// Put the caret at `at` (extending the selection with `extend`).
    pub fn move_to(&mut self, at: usize, extend: bool) {
        let at = self.boundary(at);
        self.caret = at;
        if !extend {
            self.anchor = at;
        }
        self.last = None;
    }

    pub fn left(&mut self, extend: bool, word: bool) {
        let to = if !extend && !self.selection().is_empty() && !word {
            self.selection().start
        } else if word {
            previous_word(&self.text, self.caret)
        } else {
            previous_boundary(&self.text, self.caret)
        };
        self.move_to(to, extend);
    }

    pub fn right(&mut self, extend: bool, word: bool) {
        let to = if !extend && !self.selection().is_empty() && !word {
            self.selection().end
        } else if word {
            next_word(&self.text, self.caret)
        } else {
            next_boundary(&self.text, self.caret)
        };
        self.move_to(to, extend);
    }

    /// To the start of the line (a single-line field: of the text).
    pub fn home(&mut self, extend: bool, document: bool) {
        let to = if document { 0 } else { self.text[..self.caret].rfind('\n').map_or(0, |i| i + 1) };
        self.move_to(to, extend);
    }

    pub fn end(&mut self, extend: bool, document: bool) {
        let to = if document {
            self.text.len()
        } else {
            self.text[self.caret..].find('\n').map_or(self.text.len(), |i| self.caret + i)
        };
        self.move_to(to, extend);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.caret = self.text.len();
        self.last = None;
    }

    pub fn select_range(&mut self, start: usize, end: usize) {
        let len = self.text.len();
        self.anchor = self.boundary(start.min(len));
        self.caret = self.boundary(end.min(len));
        self.last = None;
    }

    pub fn select_word(&mut self, at: usize) {
        let at = self.boundary(at);
        let class = self.text[at..].chars().next().or_else(|| self.text[..at].chars().next_back()).map(word_class);
        let Some(class) = class else { return };
        let start = self.text[..at].char_indices().rev().take_while(|(_, c)| word_class(*c) == class).last().map_or(at, |(i, _)| i);
        let end = self.text[at..].char_indices().take_while(|(_, c)| word_class(*c) == class).last().map_or(at, |(i, c)| at + i + c.len_utf8());
        self.anchor = start;
        self.caret = end;
        self.last = None;
    }

    pub fn select_line(&mut self, at: usize) {
        let at = self.boundary(at);
        let start = self.text[..at].rfind('\n').map_or(0, |i| i + 1);
        let end = self.text[at..].find('\n').map_or(self.text.len(), |i| at + i);
        self.anchor = start;
        self.caret = end;
        self.last = None;
    }

    /// The selection, taken out of the text.
    pub fn cut(&mut self) -> Option<String> {
        let selection = self.selection();
        if selection.is_empty() {
            return None;
        }
        let taken = self.text[selection.clone()].to_owned();
        self.remember(Kind::Other);
        self.replace(selection, "");
        Some(taken)
    }

    pub fn undo(&mut self) -> bool {
        let Some(previous) = self.undo.pop() else { return false };
        self.redo.push(self.snapshot());
        (self.text, self.caret, self.anchor) = (previous.text, previous.caret, previous.anchor);
        self.last = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(next) = self.redo.pop() else { return false };
        self.undo.push(self.snapshot());
        (self.text, self.caret, self.anchor) = (next.text, next.caret, next.anchor);
        self.last = None;
        true
    }

    /// The IME is composing `text` with its caret after `cursor` characters.
    pub fn compose(&mut self, text: &str, cursor: usize) {
        if text.is_empty() {
            self.composing = None;
            return;
        }
        let at = text.char_indices().nth(cursor).map_or(text.len(), |(i, _)| i);
        self.composing = Some((text.to_owned(), at));
    }

    /// The IME finished: `text` becomes part of the text.
    pub fn commit(&mut self, text: &str) -> bool {
        self.composing = None;
        if text.is_empty() {
            return false;
        }
        self.remember(Kind::Other);
        let selection = self.selection();
        let text = self.clean(text);
        self.replace(selection, &text);
        true
    }

    pub fn cancel_composition(&mut self) {
        self.composing = None;
    }

    pub fn composing(&self) -> bool {
        self.composing.is_some()
    }

    /// What to draw: the text with the composition in place of the selection, the caret, the composed part to
    /// underline and the selection to highlight (empty while composing).
    pub fn shown(&self) -> Shown {
        let selection = self.selection();
        match &self.composing {
            Some((composed, cursor)) => {
                let mut text = self.text.clone();
                text.replace_range(selection.clone(), composed);
                let composed = selection.start..selection.start + composed.len();
                Shown { caret: composed.start + cursor, selection: composed.start..composed.start, composing: composed, text }
            }
            None => Shown { text: self.text.clone(), caret: self.caret, selection, composing: 0..0 },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub text: String,
    pub caret: usize,
    pub selection: Range<usize>,
    pub composing: Range<usize>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typing_erasing_and_undo_in_words() {
        let mut e = TextEditor::new("", false);
        for c in "hello world".chars() {
            e.insert(&c.to_string());
        }
        assert_eq!(e.text(), "hello world");
        e.undo();
        assert_eq!(e.text(), "hello ", "the second word is one step");
        e.undo();
        assert_eq!(e.text(), "hello");
        e.redo();
        e.redo();
        assert_eq!(e.text(), "hello world");
        assert!(e.backspace(true));
        assert_eq!(e.text(), "hello ");
        e.backspace(false);
        e.backspace(false);
        assert_eq!(e.text(), "hell");
        e.undo();
        assert_eq!(e.text(), "hello ");
    }

    #[test]
    fn selections_are_replaced_and_cut() {
        let mut e = TextEditor::new("one two three", false);
        e.home(false, false);
        e.right(true, true);
        assert_eq!(e.selected(), "one ");
        e.insert("1 ");
        assert_eq!(e.text(), "1 two three");
        e.select_all();
        assert_eq!(e.cut().as_deref(), Some("1 two three"));
        assert_eq!(e.text(), "");
        assert_eq!(e.cut(), None);
    }

    #[test]
    fn the_caret_does_not_split_characters() {
        let text = "a\u{0301}👨\u{200D}👩\u{200D}👧🇺🇦🇬🇧é";
        let mut e = TextEditor::new(text, false);
        e.home(false, false);
        let mut stops = vec![e.caret()];
        while e.caret() < text.len() {
            e.right(false, false);
            stops.push(e.caret());
        }
        let pieces: Vec<&str> = stops.windows(2).map(|w| &text[w[0]..w[1]]).collect();
        assert_eq!(pieces, ["a\u{0301}", "👨\u{200D}👩\u{200D}👧", "🇺🇦", "🇬🇧", "é"]);
        let mut back = vec![e.caret()];
        while e.caret() > 0 {
            e.left(false, false);
            back.push(e.caret());
        }
        back.reverse();
        assert_eq!(back, stops);
        e.end(false, false);
        e.backspace(false);
        e.backspace(false);
        assert_eq!(e.text(), "a\u{0301}👨\u{200D}👩\u{200D}👧🇺🇦");
    }

    #[test]
    fn single_line_drops_line_breaks_and_multiline_keeps_them() {
        let mut one = TextEditor::new("", false);
        one.insert("a\r\nb\u{7}c\td");
        assert_eq!(one.text(), "abc d");
        let mut many = TextEditor::new("", true);
        many.insert("a\r\nb\rc");
        assert_eq!(many.text(), "a\nb\nc");
        many.home(false, false);
        assert_eq!(many.caret(), 4);
        many.left(false, false);
        many.home(false, false);
        assert_eq!(many.caret(), 2);
        many.end(false, true);
        assert_eq!(many.caret(), 5);
    }

    #[test]
    fn words_and_lines_are_selected() {
        let mut e = TextEditor::new("привет, мир!\nвторая", true);
        e.select_word(2);
        assert_eq!(e.selected(), "привет");
        e.select_line(3);
        assert_eq!(e.selected(), "привет, мир!");
        e.select_word(e.text().len());
        assert_eq!(e.selected(), "вторая");
    }

    #[test]
    fn composition_is_shown_but_not_yet_text() {
        let mut e = TextEditor::new("ab", false);
        e.move_to(1, false);
        e.compose("にほ", 1);
        let shown = e.shown();
        assert_eq!(shown.text, "aにほb");
        assert_eq!(&shown.text[shown.composing.clone()], "にほ");
        assert_eq!(shown.caret, 1 + "に".len());
        assert_eq!(e.text(), "ab", "not part of the text yet");
        e.commit("日本");
        assert_eq!(e.text(), "a日本b");
        assert!(!e.composing());
        e.undo();
        assert_eq!(e.text(), "ab");
    }

    #[test]
    fn a_limit_cuts_on_a_character() {
        let mut e = TextEditor::new("", false).with_limit(5);
        e.insert("абв");
        assert_eq!(e.text(), "аб");
        assert!(!e.insert("в"), "full");
    }

    #[test]
    fn utf16_offsets_round_trip() {
        let text = "a😀б";
        for (offset, _) in text.char_indices() {
            assert_eq!(from_utf16(text, to_utf16(text, offset)), offset);
        }
        assert_eq!(to_utf16(text, text.len()), 4);
        assert_eq!(from_utf16(text, 2), 1, "inside the emoji: its start");
    }
}
