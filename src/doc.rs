//! The open document: its text, what the scanner found in it, and how it relates to its file.

use std::ops::Range;
use std::path::{Path, PathBuf};

use rune::TextEdit;

use crate::front::{self, FrontMatter};
use crate::md::{self, Scan};
use crate::props::Props;

pub struct Doc {
    /// `None` for a scratch buffer that has no file yet.
    pub path: Option<PathBuf>,
    /// The front matter, shown as properties above the text.
    pub props: Props,
    /// The body: the text under the front matter. Offsets in `scan` are offsets into it.
    pub edit: TextEdit,
    pub scan: Scan,
    pub front: FrontMatter,
    /// The body revision `scan` was read from, and the properties revision `front` was.
    scanned: u64,
    front_read: u64,
    /// The revision that matches the file.
    saved: u64,
    /// The file's text, when it changed on disk while the editor held unsaved changes.
    pub conflict: Option<String>,
    /// The part of the body an outside edit (an agent, another editor) just replaced, shown
    /// highlighted for a moment.
    pub touched: Option<Range<usize>>,
}

impl Doc {
    pub fn scratch() -> Doc {
        Doc::from_text(None, String::new())
    }

    pub fn from_text(path: Option<PathBuf>, text: String) -> Doc {
        let (front_text, body) = text.split_at(md::body_start(&text));
        let props = Props::parse(front_text);
        let front = front::parse(front_text);
        let scan = md::scan(body);
        let mut edit = TextEdit::new(body);
        edit.set_caret(0);
        let revision = edit.content_revision();
        Doc { path, props, edit, scan, front, scanned: revision, front_read: 0, saved: revision, conflict: None, touched: None }
    }

    /// The whole file: front matter, then body.
    pub fn text(&self) -> String {
        format!("{}{}", self.props.text(), self.edit.text)
    }

    pub fn dirty(&self) -> bool {
        self.revision() != self.saved
    }

    /// Grows with every change to the body or the properties.
    pub fn revision(&self) -> u64 {
        self.edit.content_revision() + self.props.revision
    }

    /// Records that the file now holds the text of `revision`.
    pub fn mark_saved(&mut self, revision: u64) {
        self.saved = revision;
    }

    /// Reads the text again after it changed. Cheap to call when it did not.
    pub fn refresh(&mut self) {
        let revision = self.edit.content_revision();
        if revision != self.scanned {
            self.scan = md::scan(&self.edit.text);
            self.scanned = revision;
        }
        if self.props.revision != self.front_read {
            self.front = front::parse(&self.props.text());
            self.front_read = self.props.revision;
        }
    }

    /// The front matter title, else the first heading, else the file name.
    pub fn title(&self) -> String {
        if let Some(title) = &self.front.title {
            return title.clone();
        }
        if let Some(heading) = self.scan.headings.first() {
            return heading.title.clone();
        }
        self.path.as_deref().map_or_else(|| "Untitled".into(), file_title)
    }

    /// The body: the text without its front matter.
    pub fn body(&self) -> &str {
        &self.edit.text
    }

    /// 1-based line and column of the caret, counting lines from the top of the file.
    pub fn caret_position(&self) -> (usize, usize) {
        let caret = self.edit.focus.min(self.edit.text.len());
        let line = self.scan.line_at(caret);
        let line_start = self.scan.lines.get(line).map_or(0, |l| l.range.start);
        (self.props.line_count() + line + 1, self.edit.text[line_start.min(caret)..caret].chars().count() + 1)
    }

    /// Moves the caret to the start of a 1-based line of the file. A line in the front matter
    /// is the start of the body.
    pub fn go_to_line(&mut self, line: usize) {
        let in_body = line.saturating_sub(1).saturating_sub(self.props.line_count());
        let index = in_body.min(self.scan.lines.len().saturating_sub(1));
        if let Some(target) = self.scan.lines.get(index) {
            self.edit.set_caret(target.range.start);
        }
    }

    /// Takes over the file's new text after an outside edit. Only the part of the body that
    /// differs is replaced, as one undo step, so the caret stays put, the change can be undone,
    /// and the rest of the text is not laid out again.
    pub fn apply_disk(&mut self, new: &str) {
        let caret = self.edit.focus;
        let changed = self.set_text(new);
        if let Some((start, old_end, new_end)) = changed {
            let grew = new_end as isize - old_end as isize;
            let caret = if caret <= start {
                caret
            } else if caret >= old_end {
                caret.saturating_add_signed(grew)
            } else {
                new_end
            };
            self.edit.set_caret(caret.min(self.edit.text.len()));
        }
        self.saved = self.revision();
        self.conflict = None;
        self.touched = changed.filter(|(start, _, new_end)| start < new_end).map(|(start, _, new_end)| self.whole_lines(start..new_end));
    }

    /// Makes the document read `new`: new properties when the front matter differs, and the
    /// differing span of the body replaced as one undo step. Returns that span as its start,
    /// its end in the old body and its end in the new one.
    fn set_text(&mut self, new: &str) -> Option<(usize, usize, usize)> {
        let (front_text, body) = new.split_at(md::body_start(new));
        if front_text != self.props.text() {
            let revision = self.props.revision + 1;
            self.props = Props::parse(front_text);
            self.props.revision = revision;
        }
        let span = (body != self.edit.text).then(|| changed_span(&self.edit.text, body));
        if let Some((start, old_end, new_end)) = span {
            self.edit.undo_group(|edit| {
                edit.set_selection(start, old_end);
                edit.insert(&body[start..new_end]);
            });
        }
        self.refresh();
        span
    }

    fn whole_lines(&self, range: Range<usize>) -> Range<usize> {
        let text = &self.edit.text;
        let start = text[..range.start].rfind('\n').map_or(0, |i| i + 1);
        let end = text[range.end..].find('\n').map_or(text.len(), |i| range.end + i);
        start..end
    }

    /// Replaces the selection, or inserts at the caret, as one undo step. The new text ends up
    /// selected so the writer sees what changed.
    pub fn replace_selection(&mut self, text: &str) {
        let (start, _) = self.edit.range();
        self.edit.undo_group(|edit| edit.insert(text));
        self.edit.set_selection(start, start + text.len());
        self.refresh();
    }

    /// Replaces the whole file's text, front matter included.
    pub fn replace_all(&mut self, text: &str) {
        if let Some((_, _, new_end)) = self.set_text(text) {
            self.edit.set_caret(new_end);
        }
    }

    /// Wraps the selection in `marker` (`**`, `_`, backticks), or unwraps it when it already is.
    /// With nothing selected, the caret ends up between a fresh pair.
    pub fn toggle_wrap(&mut self, marker: &str) {
        let (start, end) = self.edit.range();
        let n = marker.len();
        let text = &self.edit.text;
        let inside = text[start..end].starts_with(marker) && text[start..end].ends_with(marker) && end - start >= 2 * n;
        let outside = text[..start].ends_with(marker) && text[end..].starts_with(marker);
        self.edit.undo_group(|edit| {
            if inside {
                let inner = edit.text[start + n..end - n].to_string();
                edit.insert(&inner);
                edit.set_selection(start, start + inner.len());
            } else if outside {
                let inner = edit.text[start..end].to_string();
                edit.set_selection(start - n, end + n);
                edit.insert(&inner);
                edit.set_selection(start - n, end - n);
            } else {
                let inner = edit.text[start..end].to_string();
                edit.insert(&format!("{marker}{inner}{marker}"));
                edit.set_selection(start + n, end + n);
            }
        });
        self.refresh();
    }

    /// Turns the selection into a link and selects the `url` placeholder to type over.
    pub fn insert_link(&mut self) {
        let (start, end) = self.edit.range();
        let label = self.edit.text[start..end].to_string();
        self.edit.undo_group(|edit| edit.insert(&format!("[{label}](url)")));
        let url = start + label.len() + 3;
        self.edit.set_selection(url, url + 3);
        self.refresh();
    }

    /// Tab indents a list item by two spaces and elsewhere inserts four at the caret. With
    /// `outdent`, up to two leading spaces come off the caret's line.
    pub fn indent(&mut self, outdent: bool) {
        let (start, end) = self.edit.range();
        let line = self.scan.line_at(start);
        let Some(range) = self.scan.lines.get(line).map(|l| l.range.clone()) else { return };
        let text = &self.edit.text[range.clone()];
        if outdent {
            let spaces = text.bytes().take(2).take_while(|b| *b == b' ').count();
            if spaces == 0 {
                return;
            }
            self.edit.undo_group(|edit| {
                edit.set_selection(range.start, range.start + spaces);
                edit.insert("");
            });
            self.edit.set_selection(start.saturating_sub(spaces).max(range.start), end.saturating_sub(spaces).max(range.start));
        } else if list_prefix(text).is_some() {
            self.edit.undo_group(|edit| {
                edit.set_caret(range.start);
                edit.insert("  ");
            });
            self.edit.set_selection(start + 2, end + 2);
        } else {
            self.edit.undo_group(|edit| edit.insert("    "));
        }
        self.refresh();
    }

    /// Return inside a list or quote starts the next item with the same marker, and Return on an
    /// empty item ends the list. Returns false when the caret is not in one, so the editor
    /// inserts its plain line break.
    pub fn continue_list(&mut self) -> bool {
        let (start, end) = self.edit.range();
        if start != end {
            return false;
        }
        let line = self.scan.line_at(start);
        let Some(range) = self.scan.lines.get(line).map(|l| l.range.clone()) else { return false };
        if start != range.end || self.scan.lines[line].kind == md::LineKind::Code {
            return false;
        }
        let text = self.edit.text[range.clone()].to_string();
        let Some(prefix) = list_prefix(&text) else { return false };
        self.edit.undo_group(|edit| {
            if text.len() == prefix.len() {
                edit.set_selection(range.start, range.end);
                edit.insert("");
            } else {
                edit.insert(&format!("\n{}", next_prefix(&prefix)));
            }
        });
        self.refresh();
        true
    }
}

/// A readable name for a file without a title: its name without `.md`.
pub fn file_title(path: &Path) -> String {
    path.file_stem().unwrap_or_default().to_string_lossy().into_owned()
}

/// Where `old` and `new` differ: the shared prefix length, then the end of the differing part in
/// each. All three are character boundaries in their string.
fn changed_span(old: &str, new: &str) -> (usize, usize, usize) {
    let (a, b) = (old.as_bytes(), new.as_bytes());
    let mut prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    while !(old.is_char_boundary(prefix) && new.is_char_boundary(prefix)) {
        prefix -= 1;
    }
    let room = a.len().min(b.len()) - prefix;
    let mut suffix = a.iter().rev().zip(b.iter().rev()).take(room).take_while(|(x, y)| x == y).count();
    while !(old.is_char_boundary(a.len() - suffix) && new.is_char_boundary(b.len() - suffix)) {
        suffix -= 1;
    }
    (prefix, a.len() - suffix, b.len() - suffix)
}

/// The indent, quote marks and list marker a line starts with, including a task checkbox.
fn list_prefix(line: &str) -> Option<String> {
    let indent = line.len() - line.trim_start_matches([' ', '\t', '>']).len();
    let rest = &line[indent..];
    let bytes = rest.as_bytes();
    let marker = match bytes.first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(b) if b.is_ascii_digit() => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if matches!(bytes.get(digits), Some(b'.' | b')')) { digits + 1 } else { 0 }
        }
        _ => 0,
    };
    if marker == 0 {
        // A quote without a list in it still continues as a quote.
        return line[..indent].contains('>').then(|| line[..indent].to_string());
    }
    if bytes.get(marker) != Some(&b' ') {
        return None;
    }
    let mut len = indent + marker + 1;
    let task = &line[len..];
    if task.starts_with("[ ] ") || task.starts_with("[x] ") || task.starts_with("[X] ") {
        len += 4;
    }
    Some(line[..len].to_string())
}

/// The prefix of the item after one that starts with `prefix`: the next number, an empty
/// checkbox.
fn next_prefix(prefix: &str) -> String {
    let digits_at = prefix.find(|c: char| c.is_ascii_digit());
    let mut next = match digits_at {
        Some(at) => {
            let digits: String = prefix[at..].chars().take_while(char::is_ascii_digit).collect();
            let number = digits.parse::<u64>().map_or(1, |n| n + 1);
            format!("{}{number}{}", &prefix[..at], &prefix[at + digits.len()..])
        }
        None => prefix.to_string(),
    };
    for done in ["[x] ", "[X] "] {
        if next.ends_with(done) {
            next.truncate(next.len() - done.len());
            next.push_str("[ ] ");
        }
    }
    next
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(text: &str) -> Doc {
        Doc::from_text(Some("/posts/my-post.md".into()), text.into())
    }

    /// A document with the selection marked by `|…|`, or the caret by a single `|`.
    fn with_selection(marked: &str) -> Doc {
        let first = marked.find('|').expect("mark the caret with |");
        let text = marked.replacen('|', "", 2);
        let second = marked[first + 1..].find('|').map_or(first, |i| first + i);
        let mut doc = doc(&text);
        doc.edit.set_selection(first, second);
        doc
    }

    fn marked(doc: &Doc) -> String {
        let (start, end) = doc.edit.range();
        let mut text = doc.text().to_string();
        text.insert(end, '|');
        if start != end {
            text.insert(start, '|');
        }
        text
    }

    #[test]
    fn the_front_matter_becomes_properties_and_the_body_is_the_text() {
        let source = "---\ntitle: Hello\n---\n\nBody text.\n";
        let post = doc(source);
        assert_eq!((post.body(), post.edit.focus), ("Body text.\n", 0));
        assert_eq!(post.props.rows[0].edit.text, "Hello");
        assert_eq!(post.text(), source);
        assert_eq!(post.title(), "Hello");
        assert_eq!(doc("# From heading\n").title(), "From heading");
        assert_eq!(doc("no heading").title(), "my-post");
        assert_eq!(Doc::scratch().title(), "Untitled");
        assert!(!post.dirty());
    }

    #[test]
    fn editing_a_property_changes_the_file_the_title_and_whether_it_is_saved() {
        let mut post = doc("---\ntitle: Hello\ndraft: true\n---\n\nBody.\n");
        post.props.rows[0].edit = TextEdit::new("Goodbye");
        post.props.revision += 1;
        post.refresh();
        assert_eq!(post.text(), "---\ntitle: Goodbye\ndraft: true\n---\n\nBody.\n");
        assert_eq!(post.title(), "Goodbye");
        assert!(post.dirty());
        post.mark_saved(post.revision());
        assert!(!post.dirty());

        post.props.toggle(1);
        post.refresh();
        assert!(!post.front.draft);
        assert!(post.dirty());
    }

    #[test]
    fn lines_are_counted_from_the_top_of_the_file() {
        let mut post = doc("---\ntitle: Hello\n---\n\nOne\nTwo\n");
        assert_eq!(post.caret_position(), (5, 1));
        post.go_to_line(6);
        assert_eq!(post.caret_position(), (6, 1));
        post.go_to_line(2);
        assert_eq!(post.caret_position(), (5, 1), "a line of the front matter is the start of the body");
    }

    #[test]
    fn an_outside_edit_reaches_the_properties_too() {
        let mut post = doc("---\ntitle: Hello\n---\n\nBody.\n");
        post.edit.set_caret(3);
        post.apply_disk("---\ntitle: Renamed\ndraft: true\n---\n\nBody.\n");
        assert_eq!(post.title(), "Renamed");
        assert!(post.front.draft);
        assert_eq!((post.dirty(), post.touched.clone(), post.edit.focus), (false, None, 3));

        post.replace_all("Just text now.\n");
        assert!(!post.props.exists());
        assert_eq!(post.text(), "Just text now.\n");
        assert!(post.dirty());
    }

    #[test]
    fn an_outside_edit_replaces_only_what_changed_and_keeps_the_caret() {
        let mut post = doc("First line.\nSecond liné.\nThird line.\n");
        let caret = post.text().find("Third").unwrap() + 2;
        post.edit.set_caret(caret);
        post.apply_disk("First line.\nSecond linè, rewritten by an agent.\nThird line.\n");
        assert_eq!(post.text(), "First line.\nSecond linè, rewritten by an agent.\nThird line.\n");
        assert_eq!(&post.text()[post.edit.focus..], "ird line.\n", "the caret stays on the same character");
        assert_eq!(&post.text()[post.touched.clone().unwrap()], "Second linè, rewritten by an agent.");
        assert!(!post.dirty(), "the text now matches the file");

        post.edit.undo();
        assert_eq!(post.text(), "First line.\nSecond liné.\nThird line.\n", "one undo takes the outside edit back");
        assert!(post.dirty());
    }

    #[test]
    fn changed_span_handles_edges_and_repeats() {
        assert_eq!(changed_span("abc", "abc"), (3, 3, 3));
        assert_eq!(changed_span("", "new"), (0, 0, 3));
        assert_eq!(changed_span("aaa", "aaaa"), (3, 3, 4));
        assert_eq!(changed_span("xay", "xy"), (1, 2, 1));
        // é and è share their first byte; the span must not split the character.
        assert_eq!(changed_span("é", "è"), (0, 2, 2));
    }

    #[test]
    fn wrapping_toggles_and_keeps_the_selection_on_the_words() {
        let mut post = with_selection("make |this| bold");
        post.toggle_wrap("**");
        assert_eq!(marked(&post), "make **|this|** bold");
        post.toggle_wrap("**");
        assert_eq!(marked(&post), "make |this| bold");

        let mut whole = with_selection("an |_emphasised_| word");
        whole.toggle_wrap("_");
        assert_eq!(marked(&whole), "an |emphasised| word");

        let mut empty = with_selection("type here: |");
        empty.toggle_wrap("`");
        assert_eq!(marked(&empty), "type here: `|`");
    }

    #[test]
    fn a_link_selects_its_url_to_type_over() {
        let mut post = with_selection("read |the docs| first");
        post.insert_link();
        assert_eq!(marked(&post), "read [the docs](|url|) first");
    }

    #[test]
    fn return_continues_lists_and_ends_them_on_an_empty_item() {
        let next = |marked_text: &str| {
            let mut post = with_selection(marked_text);
            post.continue_list().then(|| marked(&post))
        };
        assert_eq!(next("- one|").as_deref(), Some("- one\n- |"));
        assert_eq!(next("  9. nine|").as_deref(), Some("  9. nine\n  10. |"));
        assert_eq!(next("- [x] done|").as_deref(), Some("- [x] done\n- [ ] |"));
        assert_eq!(next("> quoted|").as_deref(), Some("> quoted\n> |"));
        assert_eq!(next("- one\n- |").as_deref(), Some("- one\n|"), "an empty item ends the list");
        assert_eq!(next("plain text|"), None);
        assert_eq!(next("- mid|dle"), None, "only at the end of the line");
        assert_eq!(next("```\n- in code|\n```"), None);
        assert_eq!(next("-not a list|"), None);
    }

    #[test]
    fn tab_indents_list_items_and_shift_tab_takes_it_back() {
        let mut post = with_selection("- one\n- tw|o");
        post.indent(false);
        assert_eq!(marked(&post), "- one\n  - tw|o");
        post.indent(true);
        assert_eq!(marked(&post), "- one\n- tw|o");
        post.indent(true);
        assert_eq!(marked(&post), "- one\n- tw|o", "nothing left to take off");

        let mut prose = with_selection("word|");
        prose.indent(false);
        assert_eq!(marked(&prose), "word    |");
    }

    #[test]
    fn caret_position_counts_characters_not_bytes() {
        let mut post = doc("zażółć\ngęślą jaźń");
        post.edit.set_caret(post.text().find("jaźń").unwrap());
        assert_eq!(post.caret_position(), (2, 7));
        post.go_to_line(1);
        assert_eq!(post.caret_position(), (1, 1));
        post.go_to_line(99);
        assert_eq!(post.caret_position(), (2, 1));
    }
}
