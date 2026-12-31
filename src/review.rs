//! Suggestions and notes: what an agent proposes, and what the writer and an agent say to each
//! other about a passage.
//!
//! They are kept beside the document, not in it, so the file on disk (and the site built from
//! it) never holds a change nobody accepted. Each one remembers the passage it is about as a
//! range of the body, and the range moves as the text around it is edited.

use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// The name notes carry when the writer made them. Agents give their own.
pub const WRITER: &str = "writer";
/// Outcomes kept after an item is settled, so an agent can see what became of its work.
const CLOSED_KEPT: usize = 30;
/// The most cells a comparison table may take. Texts that would need more are treated as one
/// change.
const MAX_CELLS: usize = 6_000_000;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Kind {
    /// Replace the passage with `new`. An empty passage is text to insert.
    Suggestion { new: String },
    Note,
}

impl Kind {
    pub fn id(&self) -> &'static str {
        match self {
            Kind::Suggestion { .. } => "suggestion",
            Kind::Note => "note",
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub id: u32,
    #[serde(flatten)]
    pub kind: Kind,
    /// [`WRITER`], or the name an agent gave.
    pub from: String,
    /// The passage of the body it is about.
    pub start: usize,
    pub end: usize,
    /// The passage as it read when the item was stored, to find it again in a file that changed
    /// while it was closed.
    pub quote: String,
    /// The note, or why the change is suggested.
    pub text: String,
}

impl Item {
    pub fn range(&self) -> Range<usize> {
        self.start..self.end
    }

    pub fn by_writer(&self) -> bool {
        self.from == WRITER
    }

    pub fn suggestion(&self) -> Option<&str> {
        match &self.kind {
            Kind::Suggestion { new } => Some(new),
            Kind::Note => None,
        }
    }
}

/// What became of an item.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Closed {
    pub id: u32,
    pub kind: String,
    /// `accepted`, `rejected`, `resolved`, `replaced` by a newer suggestion for the same
    /// passage, or `outdated` once the passage was deleted.
    pub outcome: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(default)]
pub struct Review {
    /// In the order of their passages.
    pub items: Vec<Item>,
    pub closed: Vec<Closed>,
    last_id: u32,
    /// Counts changes, so the app knows when to store and redraw.
    #[serde(skip)]
    pub revision: u64,
}

impl Review {
    pub fn get(&self, id: u32) -> Option<&Item> {
        self.items.iter().find(|item| item.id == id)
    }

    /// Adds an item about `range` of `body` and returns its id. A suggestion takes the place of
    /// pending suggestions for the same passage, so asking again does not pile them up.
    pub fn add(&mut self, kind: Kind, from: &str, range: Range<usize>, body: &str, text: &str) -> u32 {
        if matches!(kind, Kind::Suggestion { .. }) {
            let overlaps = |item: &Item| item.suggestion().is_some() && ((item.start < range.end && range.start < item.end) || item.range() == range);
            for id in self.items.iter().filter(|item| overlaps(item)).map(|item| item.id).collect::<Vec<_>>() {
                self.close(id, "replaced");
            }
        }
        self.last_id += 1;
        let item = Item { id: self.last_id, kind, from: from.to_string(), start: range.start, end: range.end, quote: body[range.clone()].to_string(), text: text.to_string() };
        let at = self.items.partition_point(|other| other.start <= item.start);
        self.items.insert(at, item);
        self.revision += 1;
        self.last_id
    }

    /// Takes an item off the list and records what became of it.
    pub fn close(&mut self, id: u32, outcome: &str) -> Option<Item> {
        let at = self.items.iter().position(|item| item.id == id)?;
        let item = self.items.remove(at);
        self.closed.push(Closed { id, kind: item.kind.id().to_string(), outcome: outcome.to_string() });
        let extra = self.closed.len().saturating_sub(CLOSED_KEPT);
        self.closed.drain(..extra);
        self.revision += 1;
        Some(item)
    }

    /// Puts back an item whose settling was undone, at the passage it had then.
    pub fn reopen(&mut self, item: Item) {
        self.closed.retain(|closed| closed.id != item.id);
        if self.get(item.id).is_none() {
            let at = self.items.partition_point(|other| other.start <= item.start);
            self.items.insert(at, item);
        }
        self.revision += 1;
    }

    /// Moves the passages after `old`, which started at `at` in the body, became `new`. An edit
    /// in several places at once (replace all, a file another program rewrote) is taken apart,
    /// so the passages between its changes stay as they are.
    pub fn follow(&mut self, at: usize, old: &str, new: &str) {
        if old.is_empty() || new.is_empty() {
            return self.shift(at, at + old.len(), at + new.len());
        }
        // Last first, so the changes still to come keep their place.
        for change in differences(old, new, false).iter().rev() {
            let start = at + change.range.start;
            self.shift(start, at + change.range.end, start + change.new.len());
        }
    }

    /// Moves the passages after an edit that replaced `start..old_end` of the body with text
    /// that now ends at `new_end`. A passage that was edited inside grows or shrinks with it.
    /// Text typed right at an edge of a passage stays outside it.
    pub fn shift(&mut self, start: usize, old_end: usize, new_end: usize) {
        if old_end == new_end && start == old_end {
            return;
        }
        let after = |at: usize| at - old_end + new_end;
        let mut gone = Vec::new();
        for item in &mut self.items {
            let was_empty = item.start == item.end;
            item.start = if item.start < start { item.start } else if item.start >= old_end { after(item.start) } else { new_end };
            item.end = if item.end <= start { item.end } else if item.end >= old_end { after(item.end) } else { new_end };
            item.end = item.end.max(item.start);
            // A suggestion to change text that is no longer there has nothing left to change.
            if item.suggestion().is_some() && !was_empty && item.start == item.end {
                gone.push(item.id);
            }
        }
        for id in gone {
            self.close(id, "outdated");
        }
    }

    /// Finds each passage again in a body that may have changed since the items were stored.
    /// A suggestion whose passage is gone is dropped; a note stays where its passage was.
    fn relocate(&mut self, body: &str) {
        let mut gone = Vec::new();
        for item in &mut self.items {
            if body.get(item.start..item.end) == Some(item.quote.as_str()) {
                continue;
            }
            let nearest = (!item.quote.is_empty()).then(|| body.match_indices(&item.quote).map(|(at, _)| at).min_by_key(|at| at.abs_diff(item.start))).flatten();
            match nearest {
                Some(at) => (item.start, item.end) = (at, at + item.quote.len()),
                None if item.suggestion().is_some() => gone.push(item.id),
                None => {
                    let mut at = item.start.min(body.len());
                    while !body.is_char_boundary(at) {
                        at -= 1;
                    }
                    (item.start, item.end) = (at, at);
                }
            }
        }
        for id in gone {
            self.close(id, "outdated");
        }
        self.items.sort_by_key(|item| item.start);
    }

    /// The item whose passage holds `at`, edges included.
    pub fn at(&self, at: usize) -> Option<&Item> {
        self.items.iter().find(|item| item.start <= at && at <= item.end)
    }

    /// The next item in the direction asked, starting from `at` and going round at the ends.
    pub fn step(&self, at: usize, forward: bool) -> Option<&Item> {
        if forward {
            self.items.iter().find(|item| item.start > at).or(self.items.first())
        } else {
            self.items.iter().rev().find(|item| item.end < at).or(self.items.last())
        }
    }

    /// Where the stored review of the file at `path` lives.
    pub fn file(config_dir: &Path, path: &Path) -> PathBuf {
        // FNV-1a, spelt out because the file name has to stay the same from one build to the next.
        let hash = path.as_os_str().as_encoded_bytes().iter().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3));
        config_dir.join("review").join(format!("{hash:016x}.json"))
    }

    /// Reads what is pending for a file whose body now reads `body`.
    pub fn load(config_dir: &Path, path: &Path, body: &str) -> Review {
        let stored = std::fs::read_to_string(Review::file(config_dir, path)).ok().and_then(|text| serde_json::from_str::<Review>(&text).ok());
        let mut review = stored.unwrap_or_default();
        review.closed.clear();
        review.relocate(body);
        review.revision = 0;
        review
    }

    /// What to store for a body that reads `body`, or `None` when nothing is pending and the
    /// stored file can go.
    pub fn stored(&mut self, body: &str) -> Option<String> {
        if self.items.is_empty() {
            return None;
        }
        for item in &mut self.items {
            if let Some(quote) = body.get(item.start..item.end) {
                item.quote = quote.to_string();
            }
        }
        serde_json::to_string_pretty(self).ok()
    }
}

/// One difference between two texts: the range of the old text to replace, and what with.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub range: Range<usize>,
    pub new: String,
}

/// What it takes to turn `old` into `new`, as separate changes a reader can take one at a time.
/// Lines are matched first and words within the lines that differ; changes a couple of words
/// apart in the same line count as one.
pub fn changes(old: &str, new: &str) -> Vec<Change> {
    differences(old, new, true)
}

/// The changes between two texts, with those close together counted as one when `join` is set.
fn differences(old: &str, new: &str, join: bool) -> Vec<Change> {
    let (old_lines, new_lines) = (Tokens::lines(old), Tokens::lines(new));
    let mut out = Vec::new();
    for (a, b) in differing(&old_lines.parts, &new_lines.parts) {
        let (old_at, new_at) = (old_lines.span(&a), new_lines.span(&b));
        let (old_part, new_part) = (&old[old_at.clone()], &new[new_at]);
        let (old_words, new_words) = (Tokens::words(old_part), Tokens::words(new_part));
        let mut hunks: Vec<(Range<usize>, Range<usize>)> = Vec::new();
        for (a, b) in differing(&old_words.parts, &new_words.parts) {
            let (a, b) = (old_words.span(&a), new_words.span(&b));
            // A change that spans lines stands alone.
            let one_line = |hunk: &(Range<usize>, Range<usize>)| !old_part[hunk.0.clone()].contains('\n') && !new_part[hunk.1.clone()].contains('\n');
            let here = (a.clone(), b.clone());
            match hunks.last_mut().filter(|last| join && one_line(last) && one_line(&here) && close_together(&old_part[last.0.end..a.start])) {
                Some(last) => (last.0.end, last.1.end) = (a.end, b.end),
                None => hunks.push((a, b)),
            }
        }
        out.extend(hunks.into_iter().map(|(a, b)| Change { range: old_at.start + a.start..old_at.start + a.end, new: new_part[b].to_string() }));
    }
    out
}

/// Whether the unchanged text between two changes is short enough to read them as one.
fn close_together(between: &str) -> bool {
    !between.contains('\n') && between.split_whitespace().filter(|word| word.chars().any(char::is_alphanumeric)).count() < 3
}

/// A text cut into pieces, with where each piece starts.
struct Tokens<'a> {
    parts: Vec<&'a str>,
    starts: Vec<usize>,
}

impl<'a> Tokens<'a> {
    fn of(parts: Vec<&'a str>) -> Tokens<'a> {
        let mut starts = Vec::with_capacity(parts.len() + 1);
        let mut at = 0;
        for part in &parts {
            starts.push(at);
            at += part.len();
        }
        starts.push(at);
        Tokens { parts, starts }
    }

    fn lines(text: &'a str) -> Tokens<'a> {
        Tokens::of(text.split_inclusive('\n').collect())
    }

    /// Words, runs of spaces, and every other character on its own.
    fn words(text: &'a str) -> Tokens<'a> {
        let class = |c: char| if c.is_alphanumeric() || c == '\'' || c == '’' { 1 } else if c == ' ' { 2 } else { 0 };
        let mut parts = Vec::new();
        let mut from = 0;
        let mut current = 0;
        for (at, c) in text.char_indices() {
            let kind = class(c);
            if at > from && (kind == 0 || kind != current) {
                parts.push(&text[from..at]);
                from = at;
            }
            current = kind;
        }
        if from < text.len() {
            parts.push(&text[from..]);
        }
        Tokens::of(parts)
    }

    /// The bytes that pieces `range` cover.
    fn span(&self, range: &Range<usize>) -> Range<usize> {
        self.starts[range.start]..self.starts[range.end]
    }
}

/// The stretches where two lists differ, as index ranges into each, in order. What lies between
/// two stretches is the same in both.
fn differing<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(Range<usize>, Range<usize>)> {
    let prefix = a.iter().zip(b).take_while(|(x, y)| x == y).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(x, y)| x == y).count();
    let (a, b) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let (n, m) = (a.len(), b.len());
    if n == 0 && m == 0 {
        return Vec::new();
    }
    if n == 0 || m == 0 || n.saturating_mul(m) > MAX_CELLS {
        return vec![(prefix..prefix + n, prefix..prefix + m)];
    }
    // common[i][j] is how many pieces a[i..] and b[j..] can keep in common.
    let width = m + 1;
    let mut common = vec![0u32; (n + 1) * width];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            common[i * width + j] = if a[i] == b[j] { common[(i + 1) * width + j + 1] + 1 } else { common[(i + 1) * width + j].max(common[i * width + j + 1]) };
        }
    }
    let mut out = Vec::new();
    let (mut i, mut j) = (0, 0);
    let mut from = (0, 0);
    while i < n && j < m {
        if a[i] == b[j] {
            if from != (i, j) {
                out.push((prefix + from.0..prefix + i, prefix + from.1..prefix + j));
            }
            (i, j) = (i + 1, j + 1);
            from = (i, j);
        } else if common[(i + 1) * width + j] >= common[i * width + j + 1] {
            i += 1;
        } else {
            j += 1;
        }
    }
    if from != (n, m) {
        out.push((prefix + from.0..prefix + n, prefix + from.1..prefix + m));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies changes to the text they were made for.
    fn apply(old: &str, changes: &[Change]) -> String {
        let mut text = old.to_string();
        for change in changes.iter().rev() {
            text.replace_range(change.range.clone(), &change.new);
        }
        text
    }

    /// Each change as `old -> new`.
    fn shown(old: &str, new: &str) -> Vec<String> {
        let found = changes(old, new);
        assert_eq!(apply(old, &found), new, "the changes must add up to the new text");
        found.iter().map(|c| format!("{} -> {}", &old[c.range.clone()], c.new)).collect()
    }

    #[test]
    fn changes_far_apart_stay_separate_and_close_ones_join() {
        let old = "The quick brown fox jumps over the lazy dog and then it goes back home again.\n";
        let new = "A quick red fox jumps over the lazy dog and then it walks back home again.\n";
        assert_eq!(shown(old, new), ["The quick brown -> A quick red", "goes -> walks"]);
    }

    #[test]
    fn changes_in_other_paragraphs_are_found_line_by_line() {
        let old = "# Title\n\nFirst paragraph stays.\n\nSecond paragraph is here.\n\nThird one.\n";
        let new = "# Title\n\nFirst paragraph stays.\n\nSecond paragraph was here.\n\nA new paragraph.\n\nThird one!\n";
        assert_eq!(shown(old, new), ["is -> was", " -> A new paragraph.\n\n", ". -> !"]);
    }

    #[test]
    fn insertions_deletions_and_unicode_keep_to_whole_words() {
        assert_eq!(shown("zażółć gęślą jaźń", "zażółć piękną jaźń"), ["gęślą -> piękną"]);
        assert_eq!(shown("keep this\n", "keep all of this\n"), [" -> all of "]);
        assert_eq!(shown("one two three four five six\n", "one two five six\n"), ["three four  -> "]);
        assert_eq!(shown("same", "same"), Vec::<String>::new());
        assert_eq!(shown("", "new text"), [" -> new text"]);
        assert_eq!(shown("it's fine", "it is fine"), ["it's -> it is"]);
    }

    #[test]
    fn a_text_too_long_to_compare_is_one_change() {
        let old: String = (0..3000).map(|i| format!("a{i} ")).collect();
        let new: String = (0..3000).map(|i| format!("b{i} ")).collect();
        let found = changes(&old, &new);
        assert_eq!(found.len(), 1);
        assert_eq!(apply(&old, &found), new);
    }

    fn review(body: &str, passages: &[&str]) -> Review {
        let mut review = Review::default();
        for passage in passages {
            let start = body.find(passage).unwrap();
            review.add(Kind::Note, WRITER, start..start + passage.len(), body, "note");
        }
        review
    }

    fn passages<'a>(review: &Review, body: &'a str) -> Vec<&'a str> {
        review.items.iter().map(|item| &body[item.range()]).collect()
    }

    /// Replaces `old` with `new` in the body and tells the review.
    fn edit(review: &mut Review, body: &mut String, old: &str, new: &str) {
        let start = body.find(old).unwrap();
        body.replace_range(start..start + old.len(), new);
        review.shift(start, start + old.len(), start + new.len());
    }

    #[test]
    fn passages_follow_edits_around_and_inside_them() {
        let mut body = "Alpha beta gamma delta epsilon.".to_string();
        let mut review = review(&body, &["beta", "delta"]);

        edit(&mut review, &mut body, "Alpha", "A much longer opening");
        assert_eq!(passages(&review, &body), ["beta", "delta"]);
        edit(&mut review, &mut body, "epsilon", "e");
        assert_eq!(passages(&review, &body), ["beta", "delta"]);
        edit(&mut review, &mut body, "elt", "ELTELT");
        assert_eq!(passages(&review, &body), ["beta", "dELTELTa"], "an edit inside a passage stays inside it");

        // Typing at either edge of a passage does not become part of it.
        let at = body.find("beta").unwrap();
        body.insert_str(at, "very ");
        review.shift(at, at, at + 5);
        let end = body.find("beta").unwrap() + 4;
        body.insert_str(end, "max");
        review.shift(end, end, end + 3);
        assert_eq!(passages(&review, &body), ["beta", "dELTELTa"]);
    }

    #[test]
    fn an_edit_in_several_places_leaves_the_passages_between_them_alone() {
        let mut body = "An agent reads.\n\nThe agent, a keen agent, writes notes.\n\nAnother agent wakes up.\n".to_string();
        let mut review = review(&body, &["reads", "a keen agent", "writes notes", "wakes up"]);
        let replaced = body.replace("agent", "robot");
        review.follow(0, &body, &replaced);
        body = replaced;
        assert_eq!(passages(&review, &body), ["reads", "a keen robot", "writes notes", "wakes up"]);
        assert!(review.closed.is_empty());

        // Taken back, with the unchanged ends left out as the editor does.
        let (old, new) = (&body[3..body.len() - 11], "agent reads.\n\nThe agent, a keen agent, writes notes.\n\nAnother agent");
        review.follow(3, old, new);
        body = format!("An {new} wakes up.\n");
        assert_eq!(passages(&review, &body), ["reads", "a keen agent", "writes notes", "wakes up"]);
    }

    #[test]
    fn deleting_a_passage_drops_its_suggestion_but_keeps_its_note() {
        let mut body = "Keep this. Change this part. Keep that.".to_string();
        let mut review = review(&body, &["Change this part."]);
        let start = body.find("Change").unwrap();
        let suggestion = review.add(Kind::Suggestion { new: "Changed.".into() }, "agent", start..start + 17, &body, "");
        let insertion = review.add(Kind::Suggestion { new: " More.".into() }, "agent", body.len()..body.len(), &body, "");

        edit(&mut review, &mut body, " Change this part.", "");
        assert_eq!(review.items.iter().map(|i| (i.kind.id(), i.range())).collect::<Vec<_>>(), [("note", 10..10), ("suggestion", body.len()..body.len())]);
        assert_eq!(review.closed, [Closed { id: suggestion, kind: "suggestion".into(), outcome: "outdated".into() }]);
        assert_eq!(review.get(insertion).unwrap().suggestion(), Some(" More."));
    }

    #[test]
    fn a_new_suggestion_replaces_the_pending_one_for_the_same_passage() {
        let body = "One two three four.";
        let mut review = Review::default();
        let first = review.add(Kind::Suggestion { new: "2".into() }, "agent", 4..7, body, "");
        let note = review.add(Kind::Note, WRITER, 4..7, body, "why?");
        let beside = review.add(Kind::Suggestion { new: "3".into() }, "agent", 8..13, body, "");
        let second = review.add(Kind::Suggestion { new: "TWO".into() }, "agent", 0..7, body, "");
        assert_eq!(review.items.iter().map(|i| i.id).collect::<Vec<_>>(), [second, note, beside]);
        assert_eq!(review.closed, [Closed { id: first, kind: "suggestion".into(), outcome: "replaced".into() }]);
    }

    #[test]
    fn stepping_goes_round_and_at_finds_the_passage_under_the_caret() {
        let body = "Alpha beta gamma delta.";
        let review = review(body, &["beta", "delta"]);
        let ids: Vec<u32> = review.items.iter().map(|i| i.id).collect();
        assert_eq!(review.step(0, true).map(|i| i.id), Some(ids[0]));
        assert_eq!(review.step(8, true).map(|i| i.id), Some(ids[1]));
        assert_eq!(review.step(20, true).map(|i| i.id), Some(ids[0]), "past the last, the first comes next");
        assert_eq!(review.step(8, false).map(|i| i.id), Some(ids[1]), "before the first, the last comes next");
        assert_eq!(review.at(10).map(|i| i.id), Some(ids[0]));
        assert_eq!(review.at(12), None);
    }

    #[test]
    fn a_stored_review_finds_its_passages_in_a_file_that_changed_meanwhile() {
        let dir = std::env::temp_dir().join(format!("akapit-review-{}", std::process::id()));
        let path = Path::new("/posts/a.md");
        let body = "First. The passage. Last.";
        let mut review = review(body, &["The passage."]);
        review.add(Kind::Suggestion { new: "End.".into() }, "agent", 20..25, body, "shorter");
        let file = Review::file(&dir, path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, review.stored(body).unwrap()).unwrap();

        let same = Review::load(&dir, path, body);
        assert_eq!(same.items, review.items);

        let moved = Review::load(&dir, path, "A new opening. First. The passage. Last.");
        assert_eq!(moved.items.iter().map(|i| i.range()).collect::<Vec<_>>(), [22..34, 35..40]);

        let rewritten = Review::load(&dir, path, "Nothing of it is left.");
        assert_eq!(rewritten.items.iter().map(|i| (i.kind.id(), i.range())).collect::<Vec<_>>(), [("note", 7..7)]);

        assert_eq!(Review::load(&dir, Path::new("/posts/other.md"), body), Review::default());
        assert_eq!(Review::default().stored(body), None, "nothing pending leaves nothing to store");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
