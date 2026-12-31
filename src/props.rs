//! Front matter shown as properties: one row per key with a field for its value, instead of a
//! block of YAML at the top of the text.
//!
//! This is not a YAML parser. It reads the lines it understands (`key: value`, switches, plain
//! lists, nested keys) into rows and keeps every other line as it is. A row remembers the lines
//! it came from and writes itself anew only once it is edited, so opening and saving a file
//! never reformats what was not touched.

use rune::TextEdit;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Kind {
    Text,
    /// `true` or `false`, shown as a checkbox.
    Bool,
    /// A list of plain values, shown separated by commas. It is written `[a, b]` when `flow`,
    /// else one `- item` per line.
    List { flow: bool, item_indent: String },
    /// A key whose value is the more deeply indented rows under it.
    Group,
    /// A line shown as it is: a comment, a block of text, anything else.
    Raw,
}

pub struct Row {
    pub kind: Kind,
    /// The whitespace the line starts with. Nested keys have some.
    pub indent: String,
    pub key: String,
    /// What the row's field holds: the value without its quotes, a list's items separated by
    /// commas, or the whole line for [`Kind::Raw`].
    pub edit: TextEdit,
    /// The field's text when the row was read. The row is rewritten once the two differ.
    read: String,
    /// The line or lines as they were in the file.
    raw: String,
    quote: Option<char>,
}

impl Row {
    fn new(kind: Kind, indent: &str, key: &str, value: String, raw: String, quote: Option<char>) -> Row {
        Row { kind, indent: indent.to_string(), key: key.to_string(), edit: TextEdit::new(value.clone()), read: value, raw, quote }
    }

    fn raw(line: &str) -> Row {
        Row::new(Kind::Raw, "", "", line.trim_end_matches(['\n', '\r']).to_string(), line.to_string(), None)
    }

    pub fn checked(&self) -> bool {
        self.edit.text == "true"
    }

    /// A list's items, as typed between the commas.
    fn items(&self) -> impl Iterator<Item = &str> {
        self.edit.text.split(',').map(str::trim).filter(|item| !item.is_empty())
    }

    fn lines(&self, eol: &str) -> String {
        if self.edit.text == self.read {
            return self.raw.clone();
        }
        let (indent, key) = (&self.indent, &self.key);
        match &self.kind {
            Kind::Raw => format!("{}{eol}", self.edit.text),
            Kind::Group => self.raw.clone(),
            Kind::Text | Kind::Bool => match scalar(self.edit.text.trim(), self.quote) {
                value if value.is_empty() => format!("{indent}{key}:{eol}"),
                value => format!("{indent}{key}: {value}{eol}"),
            },
            Kind::List { flow: false, item_indent } if self.items().next().is_some() => {
                let items: String = self.items().map(|item| format!("{item_indent}- {}{eol}", scalar(item, None))).collect();
                format!("{indent}{key}:{eol}{items}")
            }
            Kind::List { .. } => {
                let items: Vec<String> = self.items().map(|item| scalar(item, None)).collect();
                format!("{indent}{key}: [{}]{eol}", items.join(", "))
            }
        }
    }
}

#[derive(Default)]
pub struct Props {
    /// The fence lines with their line breaks, and the blank lines between the closing fence
    /// and the body. All empty when the document has no front matter.
    open: String,
    close: String,
    gap: String,
    pub rows: Vec<Row>,
    /// Counts changes, so the document knows when it differs from its file.
    pub revision: u64,
    /// The field under the rows that takes a new `key: value`.
    pub add: TextEdit,
}

impl Props {
    /// Reads a front matter block: both fences, the lines between them, and the blank lines
    /// after. An empty string is a document without front matter.
    pub fn parse(front: &str) -> Props {
        let lines: Vec<&str> = front.split_inclusive('\n').collect();
        let Some(close_at) = lines.iter().rposition(|line| matches!(line.trim_end(), "---" | "...")).filter(|&at| at > 0) else {
            return Props::default();
        };
        Props {
            open: lines[0].to_string(),
            close: lines[close_at].to_string(),
            gap: lines[close_at + 1..].concat(),
            rows: parse_rows(&lines[1..close_at]),
            revision: 0,
            add: TextEdit::new(""),
        }
    }

    pub fn exists(&self) -> bool {
        !self.open.is_empty()
    }

    /// The front matter as it goes in the file.
    pub fn text(&self) -> String {
        let eol = self.eol();
        let rows: String = self.rows.iter().map(|row| row.lines(eol)).collect();
        format!("{}{rows}{}{}", self.open, self.close, self.gap)
    }

    /// How many lines of the file the front matter takes.
    pub fn line_count(&self) -> usize {
        self.text().matches('\n').count()
    }

    fn eol(&self) -> &'static str {
        if self.open.ends_with("\r\n") { "\r\n" } else { "\n" }
    }

    /// The field of row `index`. A handler that fires for a row that is gone gets the add
    /// field, which is always there.
    pub fn field(&mut self, index: usize) -> &mut TextEdit {
        match self.rows.get_mut(index) {
            Some(row) => &mut row.edit,
            None => &mut self.add,
        }
    }

    pub fn toggle(&mut self, index: usize) {
        if let Some(row) = self.rows.get_mut(index).filter(|row| row.kind == Kind::Bool) {
            row.edit = TextEdit::new(if row.checked() { "false" } else { "true" });
            self.revision += 1;
        }
    }

    /// Removes a row, with the rows nested under it when it is a group.
    pub fn remove(&mut self, index: usize) {
        let Some(row) = self.rows.get(index) else { return };
        let depth = row.indent.len();
        let nested = if row.kind == Kind::Group { self.rows[index + 1..].iter().take_while(|r| r.kind != Kind::Raw && r.indent.len() > depth).count() } else { 0 };
        self.rows.drain(index..=index + nested);
        if self.rows.is_empty() {
            (self.open, self.close, self.gap) = Default::default();
        }
        self.revision += 1;
    }

    /// Adds what is typed in the add field as a new row: `key: value`, or just a key. Returns
    /// the new row's index.
    pub fn add_typed(&mut self) -> Option<usize> {
        let typed = self.add.text.trim().to_string();
        if typed.is_empty() {
            return None;
        }
        let line = if split_pair(&typed).is_some() || typed.starts_with('#') { typed } else { format!("{typed}:") };
        if !self.exists() {
            (self.open, self.close, self.gap) = ("---\n".into(), "---\n".into(), "\n".into());
        }
        let eol = self.eol();
        self.rows.extend(parse_rows(&[&format!("{line}{eol}")]));
        self.add = TextEdit::new("");
        self.revision += 1;
        Some(self.rows.len() - 1)
    }
}

fn indent_of(line: &str) -> &str {
    &line[..line.len() - line.trim_start_matches([' ', '\t']).len()]
}

/// Splits `key: value` into the indent, the key and the value. Keys are plain words; a quoted
/// or otherwise unusual key leaves the line to be shown as it is.
fn split_pair(line: &str) -> Option<(&str, &str, &str)> {
    let indent = indent_of(line);
    let rest = &line[indent.len()..];
    let colon = rest.match_indices(':').map(|(i, _)| i).find(|&i| rest[i + 1..].is_empty() || rest[i + 1..].starts_with([' ', '\t']))?;
    let key = &rest[..colon];
    let plain = !key.is_empty() && !key.starts_with('-') && key.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | ' '));
    plain.then(|| (indent, key, rest[colon + 1..].trim()))
}

fn parse_rows(lines: &[&str]) -> Vec<Row> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        i += 1;
        let Some((indent, key, value)) = split_pair(line.trim_end_matches(['\n', '\r'])) else {
            rows.push(Row::raw(line));
            continue;
        };
        if value.is_empty() {
            if let Some((items, item_indent, end)) = block_list(lines, i, indent.len()) {
                let raw = lines[i - 1..end].concat();
                rows.push(Row::new(Kind::List { flow: false, item_indent }, indent, key, items.join(", "), raw, None));
                i = end;
                continue;
            }
            let nested = lines.get(i).is_some_and(|next| !next.trim().is_empty() && indent_of(next).len() > indent.len());
            rows.push(Row::new(if nested { Kind::Group } else { Kind::Text }, indent, key, String::new(), line.to_string(), None));
        } else if value.starts_with(['|', '>']) && value.len() <= 3 {
            // A block of text: the indented lines under the key are its value.
            rows.push(Row::raw(line));
            while i < lines.len() && (lines[i].trim().is_empty() || indent_of(lines[i]).len() > indent.len()) {
                rows.push(Row::raw(lines[i]));
                i += 1;
            }
        } else if value == "true" || value == "false" {
            rows.push(Row::new(Kind::Bool, indent, key, value.to_string(), line.to_string(), None));
        } else if let Some(items) = flow_list(value) {
            rows.push(Row::new(Kind::List { flow: true, item_indent: String::new() }, indent, key, items.join(", "), line.to_string(), None));
        } else if value.starts_with(['[', '{', '&', '*', '!']) {
            rows.push(Row::raw(line));
        } else {
            let (shown, quote) = unquote(value);
            rows.push(Row::new(Kind::Text, indent, key, shown, line.to_string(), quote));
        }
    }
    rows
}

/// The `- item` lines from `start` on, when they are all plain values: the items, their indent,
/// and the index of the line after them.
fn block_list(lines: &[&str], start: usize, depth: usize) -> Option<(Vec<String>, String, usize)> {
    let mut items = Vec::new();
    let mut item_indent: Option<&str> = None;
    let mut end = start;
    for line in &lines[start..] {
        let text = line.trim_end_matches(['\n', '\r']);
        let indent = indent_of(text);
        let Some(item) = text[indent.len()..].strip_prefix("- ") else { break };
        if indent.len() < depth || item_indent.is_some_and(|first| first != indent) {
            break;
        }
        let item = item.trim();
        if item.is_empty() || split_pair(item).is_some() || item.starts_with(['[', '{', '|', '>', '&', '*', '!', '#']) {
            return None;
        }
        item_indent = Some(indent);
        items.push(unquote(item).0);
        end += 1;
    }
    Some((items, item_indent?.to_string(), end))
}

/// The items of `[a, b]`, when they are all plain values.
fn flow_list(value: &str) -> Option<Vec<String>> {
    let inner = value.strip_prefix('[')?.strip_suffix(']')?;
    if inner.contains(['[', ']', '{', '}', '"', '\'']) {
        return None;
    }
    Some(inner.split(',').map(str::trim).filter(|item| !item.is_empty()).map(str::to_string).collect())
}

fn unquote(value: &str) -> (String, Option<char>) {
    let quoted = |q: char| value.len() >= 2 && value.starts_with(q) && value.ends_with(q);
    if quoted('"') {
        (value[1..value.len() - 1].replace("\\\"", "\"").replace("\\\\", "\\"), Some('"'))
    } else if quoted('\'') {
        (value[1..value.len() - 1].replace("''", "'"), Some('\''))
    } else {
        (value.to_string(), None)
    }
}

/// A value as YAML: in the quotes it had, or in double quotes when it would not read back as
/// the same text without them.
fn scalar(value: &str, quote: Option<char>) -> String {
    let double = || format!("\"{}\"", value.replace('\\', "\\\\").replace('"', "\\\""));
    let risky = value.starts_with(['!', '&', '*', '[', ']', '{', '}', '|', '>', '@', '`', '"', '\'', '%', '#', ',', '?'])
        || value.starts_with("- ")
        || value == "-"
        || value.contains(": ")
        || value.ends_with(':')
        || value.contains(" #");
    match quote {
        Some('\'') => format!("'{}'", value.replace('\'', "''")),
        Some(_) => double(),
        None if risky => double(),
        None => value.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const POST: &str = "---\ntitle: \"Staying out: the \\\"dumb\\\" zone\"\ntitleAccent: Memento Pattern\nreadNext:\n  slug: next-post\n  note: 'It''s next'\n# a comment\ndescription: >\n  Folded text\n  on two lines.\ndate: 2025-12-08\npublished: true\ntags:\n  - agents\n  - \"context: engineering\"\naliases: [one, two]\nimage: { src: a.png }\nempty:\n---\n\n";

    fn kinds(props: &Props) -> Vec<(&str, Kind, &str)> {
        props.rows.iter().map(|row| (row.key.as_str(), row.kind.clone(), row.edit.text.as_str())).collect()
    }

    fn set(props: &mut Props, key: &str, value: &str) {
        let row = props.rows.iter_mut().find(|row| row.key == key).unwrap_or_else(|| panic!("no row {key}"));
        row.edit = TextEdit::new(value);
    }

    #[test]
    fn rows_show_values_without_their_yaml_dressing() {
        let props = Props::parse(POST);
        let block = Kind::List { flow: false, item_indent: "  ".into() };
        let flow = Kind::List { flow: true, item_indent: String::new() };
        assert_eq!(
            kinds(&props),
            [
                ("title", Kind::Text, "Staying out: the \"dumb\" zone"),
                ("titleAccent", Kind::Text, "Memento Pattern"),
                ("readNext", Kind::Group, ""),
                ("slug", Kind::Text, "next-post"),
                ("note", Kind::Text, "It's next"),
                ("", Kind::Raw, "# a comment"),
                ("", Kind::Raw, "description: >"),
                ("", Kind::Raw, "  Folded text"),
                ("", Kind::Raw, "  on two lines."),
                ("date", Kind::Text, "2025-12-08"),
                ("published", Kind::Bool, "true"),
                ("tags", block, "agents, context: engineering"),
                ("aliases", flow, "one, two"),
                ("", Kind::Raw, "image: { src: a.png }"),
                ("empty", Kind::Text, ""),
            ]
        );
        assert_eq!(props.rows[3].indent, "  ");
    }

    #[test]
    fn an_untouched_block_is_written_back_byte_for_byte() {
        for source in [POST, "---\r\ntitle: A\r\ntags:\r\n- a\r\n- b\r\n---\r\n", "---\n---\n", "---\n\n  odd :: line\n- stray\n...\n\n\n"] {
            assert_eq!(Props::parse(source).text(), source);
        }
        let none = Props::parse("");
        assert!(!none.exists());
        assert_eq!((none.text().as_str(), none.line_count()), ("", 0));
        assert_eq!(Props::parse(POST).line_count(), 20);
    }

    #[test]
    fn an_edit_rewrites_only_its_own_row_and_quotes_what_needs_it() {
        let mut props = Props::parse(POST);
        set(&mut props, "title", "A \"new\" title");
        set(&mut props, "titleAccent", "Why: because");
        set(&mut props, "note", "Don't");
        set(&mut props, "date", "2026-01-02");
        set(&mut props, "tags", "agents, writing ,, #meta");
        set(&mut props, "aliases", "");
        set(&mut props, "empty", "now set");
        props.toggle(10);
        let expected = POST
            .replace("title: \"Staying out: the \\\"dumb\\\" zone\"", "title: \"A \\\"new\\\" title\"")
            .replace("titleAccent: Memento Pattern", "titleAccent: \"Why: because\"")
            .replace("note: 'It''s next'", "note: 'Don''t'")
            .replace("date: 2025-12-08", "date: 2026-01-02")
            .replace("published: true", "published: false")
            .replace("  - agents\n  - \"context: engineering\"\n", "  - agents\n  - writing\n  - \"#meta\"\n")
            .replace("aliases: [one, two]", "aliases: []")
            .replace("empty:\n", "empty: now set\n");
        assert_eq!(props.text(), expected);

        // Emptying a block list leaves an empty list, and a toggle back restores the line.
        set(&mut props, "tags", " ");
        props.toggle(10);
        assert!(props.text().contains("published: true\ntags: []\naliases"));
    }

    #[test]
    fn rows_are_added_and_removed() {
        let mut props = Props::parse("");
        props.add = TextEdit::new("  ");
        assert_eq!(props.add_typed(), None);
        props.add = TextEdit::new("title: First");
        assert_eq!(props.add_typed(), Some(0));
        props.add = TextEdit::new("draft");
        assert_eq!(props.add_typed(), Some(1));
        assert_eq!(props.text(), "---\ntitle: First\ndraft:\n---\n\n");
        assert_eq!((props.add.text.as_str(), props.revision), ("", 2));

        props.remove(0);
        assert_eq!(props.text(), "---\ndraft:\n---\n\n");
        props.remove(0);
        assert_eq!(props.text(), "", "the last row takes the fences with it");

        // Removing a group removes what is nested under it.
        let mut props = Props::parse(POST);
        props.remove(2);
        assert_eq!(kinds(&props)[2].2, "# a comment");
        assert!(!props.text().contains("slug"));
    }
}
