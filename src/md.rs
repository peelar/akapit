//! Markdown source scanner.
//!
//! The editor shows Markdown as plain text and paints styling over it, so this finds what to
//! style (and where paragraphs and headings are) without building a document tree. It reads the
//! source one line at a time: block syntax decides the line's kind, then inline syntax is matched
//! within the line.

use std::ops::Range;

/// What a run of source text is, as a set of flags, so nested syntax adds up
/// (`**bold _and italic_**`).
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Style(pub u16);

impl Style {
    pub const NONE: Style = Style(0);
    pub const STRONG: Style = Style(1);
    pub const EMPH: Style = Style(1 << 1);
    /// Inline code and the text of fenced code blocks.
    pub const CODE: Style = Style(1 << 2);
    /// The text of a link, an autolink or a bare URL.
    pub const LINK: Style = Style(1 << 3);
    /// A link's destination.
    pub const URL: Style = Style(1 << 4);
    /// Syntax characters: `#`, `*`, backticks, brackets, list bullets.
    pub const MARKER: Style = Style(1 << 5);
    pub const QUOTE: Style = Style(1 << 6);
    pub const STRIKE: Style = Style(1 << 7);
    /// HTML tags and comments: there, but not prose.
    pub const META: Style = Style(1 << 8);
    pub const HEADING: Style = Style(1 << 10);
    /// A line of a fenced code block, including the fences. Always with `CODE`.
    pub const FENCED: Style = Style(1 << 11);

    pub const fn has(self, other: Style) -> bool {
        self.0 & other.0 == other.0
    }

    pub const fn with(self, other: Style) -> Style {
        Style(self.0 | other.0)
    }
}

/// A styled byte range. Runs are in source order and never overlap; unstyled text has no run.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Run {
    pub range: Range<usize>,
    pub style: Style,
    /// Heading level 1 to 6, or 0 outside a heading.
    pub level: u8,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum LineKind {
    Text,
    Blank,
    Heading(u8),
    /// A fence line or a line inside a fenced code block.
    Code,
    Quote,
    Rule,
}

/// One source line, without its line break.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Line {
    pub range: Range<usize>,
    pub kind: LineKind,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Heading {
    pub level: u8,
    pub title: String,
    pub at: usize,
}

/// Markup a reader does not need to see: the `**` around bold text, a heading's `#`, a link's
/// address. It can be hidden while the caret is outside `scope`, the whole of what it marks.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Hide {
    pub range: Range<usize>,
    pub scope: Range<usize>,
}

#[derive(Clone, Default, Debug)]
pub struct Scan {
    pub runs: Vec<Run>,
    /// In source order. List bullets, rules and code fences are not among them: without those
    /// the text would read differently.
    pub hides: Vec<Hide>,
    pub lines: Vec<Line>,
    /// Paragraph-sized blocks: runs of lines between blank lines. A fenced code block is one
    /// block. Focus mode lights the block that holds the caret.
    pub blocks: Vec<Range<usize>>,
    pub headings: Vec<Heading>,
    /// Words, counted the way most blogs do: runs of non-whitespace.
    pub words: usize,
}

impl Scan {
    /// The block that holds byte offset `at`, if it is inside one or at its end.
    pub fn block_at(&self, at: usize) -> Option<&Range<usize>> {
        let i = self.blocks.partition_point(|b| b.end < at);
        self.blocks.get(i).filter(|b| b.start <= at)
    }

    /// 0-based line index of byte offset `at`.
    pub fn line_at(&self, at: usize) -> usize {
        self.lines.partition_point(|l| l.range.end < at).min(self.lines.len().saturating_sub(1))
    }

    /// Finds text as a page shows it back in the source `src` this scan was made from: where
    /// the passage that reads `shown` starts, moved on by as much of it as `before` holds.
    /// Only letters and digits are compared, because a page sets quotes, dashes and markup
    /// differently than the source spells them.
    pub fn locate(&self, src: &str, shown: &str, before: &str) -> Option<usize> {
        let fold = |text: &str| text.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect::<Vec<char>>();
        // The letters and digits a reader sees, each with where it is in the source.
        let mut letters: Vec<(char, usize)> = Vec::new();
        let mut runs = self.runs.iter().peekable();
        for (at, c) in src.char_indices() {
            while runs.peek().is_some_and(|run| run.range.end <= at) {
                runs.next();
            }
            let markup = runs.peek().is_some_and(|run| run.range.start <= at && (run.style.has(Style::MARKER) || run.style.has(Style::META)));
            if !markup && c.is_alphanumeric() {
                letters.extend(c.to_lowercase().map(|lower| (lower, at)));
            }
        }
        let shown = fold(shown);
        let starts_at = |needle: &[char]| (!needle.is_empty() && needle.len() <= letters.len()).then(|| (0..=letters.len() - needle.len()).find(|&i| letters[i..i + needle.len()].iter().map(|(c, _)| c).eq(needle))).flatten();
        // A page may add to a paragraph (a footnote mark, a component), so its start is enough.
        let (first, whole) = match starts_at(&shown) {
            Some(first) => (first, true),
            None => (starts_at(&shown[..shown.len().min(24)])?, false),
        };
        let into = fold(before).len();
        // Past the last letter of the passage is its end, not the start of the next one.
        let last = if whole { first + shown.len() - 1 } else { letters.len() - 1 };
        let mut at = if first + into <= last { letters[first + into].1 } else { letters[last].1 + 1 };
        while !src.is_char_boundary(at) {
            at += 1;
        }
        Some(at)
    }

    /// The headings above offset `at`, outermost first: the section the caret is in.
    pub fn heading_path(&self, at: usize) -> Vec<&Heading> {
        let mut path: Vec<&Heading> = Vec::new();
        for h in self.headings.iter().take_while(|h| h.at <= at) {
            path.retain(|p| p.level < h.level);
            path.push(h);
        }
        path
    }
}

const FENCE: Style = Style::CODE.with(Style::FENCED);

/// Scans the body of a document: the text after its front matter (see [`body_start`]).
pub fn scan(src: &str) -> Scan {
    let mut out = Scan::default();
    let mut pos = 0;
    let mut fence: Option<(u8, usize)> = None;
    let mut block: Option<Range<usize>> = None;

    for raw in src.split_inclusive('\n') {
        let start = pos;
        pos += raw.len();
        let text = raw.trim_end_matches(['\n', '\r']);
        let end = start + text.len();
        let range = start..end;

        if let Some((ch, len)) = fence {
            let closes = fence_run(text).is_some_and(|(c, n, rest)| c == ch && n >= len && rest.trim().is_empty());
            let style = if closes { FENCE.with(Style::MARKER) } else { FENCE };
            push(&mut out.runs, range.clone(), style, 0);
            out.lines.push(Line { range: range.clone(), kind: LineKind::Code });
            extend(&mut block, &range);
            if closes {
                fence = None;
            }
            continue;
        }

        if text.trim().is_empty() {
            out.lines.push(Line { range, kind: LineKind::Blank });
            close(&mut block, &mut out.blocks);
            continue;
        }
        extend(&mut block, &range);

        if let Some((ch, len, _)) = fence_run(text) {
            fence = Some((ch, len));
            push(&mut out.runs, range.clone(), FENCE.with(Style::MARKER), 0);
            out.lines.push(Line { range, kind: LineKind::Code });
            continue;
        }

        let indent = text.len() - text.trim_start_matches(' ').len();
        let rest = &text[indent..];
        let at = start + indent;

        if indent <= 3 {
            if let Some(level) = heading_level(rest) {
                let hashes = at..at + level as usize;
                push(&mut out.runs, hashes.clone(), Style::HEADING.with(Style::MARKER), level);
                let body = trim_closing_hashes(src, hashes.end..end);
                let spaces = src[hashes.end..body.end].len() - src[hashes.end..body.end].trim_start().len();
                hide(&mut out.hides, hashes.start..hashes.end + spaces, range.clone());
                inline(src, hashes.end..body.end, Style::HEADING, level, &mut out.runs, &mut out.hides);
                push(&mut out.runs, body.end..end, Style::HEADING.with(Style::MARKER), level);
                hide(&mut out.hides, body.end..end, range.clone());
                out.headings.push(Heading { level, title: src[body.clone()].trim().to_string(), at: start });
                out.lines.push(Line { range, kind: LineKind::Heading(level) });
                continue;
            }
            if is_rule(rest) {
                push(&mut out.runs, at..end, Style::MARKER, 0);
                out.lines.push(Line { range, kind: LineKind::Rule });
                continue;
            }
            if rest.starts_with('>') {
                // Nested quotes (`> > text`) keep peeling markers off the front.
                let mut cursor = at;
                while src[cursor..end].starts_with('>') {
                    let after = cursor + 1 + usize::from(src[cursor + 1..end].starts_with(' '));
                    push(&mut out.runs, cursor..after, Style::QUOTE.with(Style::MARKER), 0);
                    hide(&mut out.hides, cursor..after, range.clone());
                    cursor = after;
                }
                let cursor = list_marker(src, cursor..end, Style::QUOTE, &mut out.runs);
                inline(src, cursor..end, Style::QUOTE, 0, &mut out.runs, &mut out.hides);
                out.lines.push(Line { range, kind: LineKind::Quote });
                continue;
            }
        }

        let cursor = list_marker(src, at..end, Style::NONE, &mut out.runs);
        inline(src, cursor..end, Style::NONE, 0, &mut out.runs, &mut out.hides);
        out.lines.push(Line { range, kind: LineKind::Text });
    }
    close(&mut block, &mut out.blocks);
    if out.lines.is_empty() || src.ends_with('\n') {
        out.lines.push(Line { range: src.len()..src.len(), kind: LineKind::Blank });
    }

    out.words = src.split_whitespace().count();
    out
}

fn extend(block: &mut Option<Range<usize>>, line: &Range<usize>) {
    match block {
        Some(b) => b.end = line.end,
        None => *block = Some(line.clone()),
    }
}

fn close(block: &mut Option<Range<usize>>, blocks: &mut Vec<Range<usize>>) {
    if let Some(b) = block.take() {
        blocks.push(b);
    }
}

fn hide(hides: &mut Vec<Hide>, range: Range<usize>, scope: Range<usize>) {
    if range.start < range.end {
        hides.push(Hide { range, scope });
    }
}

fn push(runs: &mut Vec<Run>, range: Range<usize>, style: Style, level: u8) {
    if range.start < range.end && (style != Style::NONE || level != 0) {
        runs.push(Run { range, style, level });
    }
}

/// Where the body of a document starts: after a front matter block that opens it (`---` to
/// `---`) and the blank lines under that, or at 0 when there is none.
pub fn body_start(src: &str) -> usize {
    let mut lines = src.split_inclusive('\n');
    if lines.next().is_none_or(|first| first.trim_end() != "---") {
        return 0;
    }
    let mut pos = src.find('\n').map_or(src.len(), |i| i + 1);
    for line in lines {
        pos += line.len();
        if matches!(line.trim_end(), "---" | "...") {
            return pos + (src[pos..].len() - src[pos..].trim_start().len());
        }
    }
    0
}

/// A line that opens or closes a fenced code block: the fence character, its length, and what
/// follows it (the info string).
fn fence_run(text: &str) -> Option<(u8, usize, &str)> {
    let trimmed = text.trim_start_matches(' ');
    if text.len() - trimmed.len() > 3 {
        return None;
    }
    let ch = *trimmed.as_bytes().first()?;
    if ch != b'`' && ch != b'~' {
        return None;
    }
    let len = trimmed.bytes().take_while(|&b| b == ch).count();
    let rest = &trimmed[len..];
    (len >= 3 && !(ch == b'`' && rest.contains('`'))).then_some((ch, len, rest))
}

fn heading_level(rest: &str) -> Option<u8> {
    let hashes = rest.bytes().take_while(|&b| b == b'#').count();
    let after = rest.as_bytes().get(hashes);
    ((1..=6).contains(&hashes) && matches!(after, None | Some(b' ' | b'\t'))).then_some(hashes as u8)
}

/// A heading may end in a run of `#`: `## Title ##`. Returns the range without it.
fn trim_closing_hashes(src: &str, range: Range<usize>) -> Range<usize> {
    let text = src[range.clone()].trim_end();
    let without = text.trim_end_matches('#');
    if without.len() < text.len() && (without.is_empty() || without.ends_with(' ')) {
        range.start..range.start + without.trim_end().len()
    } else {
        range.start..range.start + text.len()
    }
}

fn is_rule(rest: &str) -> bool {
    let mut marks = rest.bytes().filter(|b| !b.is_ascii_whitespace());
    let Some(first) = marks.next() else { return false };
    matches!(first, b'-' | b'*' | b'_') && marks.clone().all(|b| b == first) && marks.count() >= 2
}

/// Styles a list bullet or number, and a task checkbox after it. Returns where the item's text
/// starts.
fn list_marker(src: &str, range: Range<usize>, base: Style, runs: &mut Vec<Run>) -> usize {
    let text = &src[range.clone()];
    let bytes = text.as_bytes();
    let marker_len = match bytes.first() {
        Some(b'-' | b'*' | b'+') => 1,
        Some(b) if b.is_ascii_digit() => {
            let digits = bytes.iter().take_while(|b| b.is_ascii_digit()).count();
            if digits <= 9 && matches!(bytes.get(digits), Some(b'.' | b')')) { digits + 1 } else { return range.start }
        }
        _ => return range.start,
    };
    if !matches!(bytes.get(marker_len), Some(b' ' | b'\t')) {
        return range.start;
    }
    let mut cursor = range.start + marker_len;
    push(runs, range.start..cursor, base.with(Style::MARKER), 0);
    cursor += 1;
    let task = &src[cursor..range.end];
    if task.len() >= 3 && matches!(&task.as_bytes()[..3], b"[ ]" | b"[x]" | b"[X]") && matches!(task.as_bytes().get(3), None | Some(b' ')) {
        push(runs, cursor..cursor + 3, base.with(Style::MARKER), 0);
        cursor += 3;
    }
    cursor
}

/// Matches inline syntax inside `range`, which never spans a line break.
fn inline(src: &str, range: Range<usize>, base: Style, level: u8, runs: &mut Vec<Run>, hides: &mut Vec<Hide>) {
    let bytes = src.as_bytes();
    let end = range.end;
    let mut plain_from = range.start;
    let mut i = range.start;
    // Text between pieces of syntax keeps the style of what it is inside (bold, a heading).
    macro_rules! flush {
        ($to:expr) => {
            push(runs, plain_from..$to, base, level)
        };
    }

    while i < end {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                let ticks = run_len(bytes, i, end, b'`');
                match find_code_close(bytes, i + ticks, end, ticks) {
                    Some(close) => {
                        flush!(i);
                        let code = base.with(Style::CODE);
                        push(runs, i..i + ticks, code.with(Style::MARKER), level);
                        push(runs, i + ticks..close, code, level);
                        push(runs, close..close + ticks, code.with(Style::MARKER), level);
                        hide(hides, i..i + ticks, i..close + ticks);
                        hide(hides, close..close + ticks, i..close + ticks);
                        i = close + ticks;
                        plain_from = i;
                    }
                    None => i += ticks,
                }
            }
            b'[' | b'!' => {
                let open = if bytes[i] == b'!' { i + 1 } else { i };
                let link = (bytes.get(open) == Some(&b'[') && open < end).then(|| link_at(bytes, open, end)).flatten();
                match link {
                    Some(link) => {
                        flush!(i);
                        let marker = base.with(Style::MARKER);
                        push(runs, i..open + 1, marker, level);
                        // An image keeps its address in view, and a footnote its brackets:
                        // without them nothing says what they are.
                        let plain_link = !link.footnote && open == i;
                        if plain_link {
                            hide(hides, i..open + 1, i..link.end);
                        }
                        if link.footnote {
                            push(runs, open + 1..link.text_end, base.with(Style::LINK), level);
                        } else {
                            inline(src, open + 1..link.text_end, base.with(Style::LINK), level, runs, hides);
                        }
                        if plain_link {
                            hide(hides, link.text_end..link.end, i..link.end);
                        }
                        push(runs, link.text_end..link.dest.start, marker, level);
                        push(runs, link.dest.clone(), marker.with(Style::URL), level);
                        push(runs, link.dest.end..link.end, marker, level);
                        i = link.end;
                        plain_from = i;
                    }
                    None => i += 1,
                }
            }
            b'<' => match bytes[i..end].iter().position(|&b| b == b'>').map(|n| i + n) {
                Some(close) if is_autolink(&src[i + 1..close]) => {
                    flush!(i);
                    push(runs, i..i + 1, base.with(Style::MARKER), level);
                    push(runs, i + 1..close, base.with(Style::LINK), level);
                    push(runs, close..close + 1, base.with(Style::MARKER), level);
                    hide(hides, i..i + 1, i..close + 1);
                    hide(hides, close..close + 1, i..close + 1);
                    i = close + 1;
                    plain_from = i;
                }
                Some(close) if is_html_tag(&src[i + 1..close]) => {
                    flush!(i);
                    push(runs, i..close + 1, base.with(Style::META), level);
                    i = close + 1;
                    plain_from = i;
                }
                _ => i += 1,
            },
            ch @ (b'*' | b'_' | b'~') => {
                let len = run_len(bytes, i, end, ch);
                let added = match (ch, len) {
                    (b'~', 2) => Some(Style::STRIKE),
                    (b'~', _) => None,
                    (_, 1) => Some(Style::EMPH),
                    (_, 2) => Some(Style::STRONG),
                    (_, 3) => Some(Style::STRONG.with(Style::EMPH)),
                    _ => None,
                };
                let close = added.filter(|_| can_open(src, i, len, end, ch)).and_then(|_| find_delim_close(src, i + len, end, ch, len));
                match (added, close) {
                    (Some(added), Some(close)) => {
                        flush!(i);
                        push(runs, i..i + len, base.with(Style::MARKER), level);
                        hide(hides, i..i + len, i..close + len);
                        inline(src, i + len..close, base.with(added), level, runs, hides);
                        push(runs, close..close + len, base.with(Style::MARKER), level);
                        hide(hides, close..close + len, i..close + len);
                        i = close + len;
                        plain_from = i;
                    }
                    _ => i += len,
                }
            }
            b'h' if is_url_start(src, i, range.start) => {
                let url_end = i + bare_url_len(&src[i..end]);
                flush!(i);
                push(runs, i..url_end, base.with(Style::LINK), level);
                i = url_end;
                plain_from = i;
            }
            _ => i += 1,
        }
    }
    flush!(end.max(plain_from));
}

fn run_len(bytes: &[u8], at: usize, end: usize, ch: u8) -> usize {
    bytes[at..end].iter().take_while(|&&b| b == ch).count()
}

/// The start of a backtick run of exactly `ticks` length that closes a code span.
fn find_code_close(bytes: &[u8], from: usize, end: usize, ticks: usize) -> Option<usize> {
    let mut i = from;
    while i < end {
        if bytes[i] == b'`' {
            let len = run_len(bytes, i, end, b'`');
            if len == ticks {
                return Some(i);
            }
            i += len;
        } else {
            i += 1;
        }
    }
    None
}

fn can_open(src: &str, at: usize, len: usize, end: usize, ch: u8) -> bool {
    let after = src[at + len..end].chars().next();
    let before = src[..at].chars().next_back();
    after.is_some_and(|c| !c.is_whitespace()) && !(ch == b'_' && before.is_some_and(char::is_alphanumeric))
}

/// The start of the delimiter run that closes one opened with `len` of `ch`. Only a run of the
/// same length closes it, which keeps `*a **b** c*` and `**a *b* c**` nesting the way they read.
fn find_delim_close(src: &str, from: usize, end: usize, ch: u8, len: usize) -> Option<usize> {
    let bytes = src.as_bytes();
    let mut i = from;
    while i < end {
        match bytes[i] {
            b'\\' => i += 2,
            b'`' => {
                let ticks = run_len(bytes, i, end, b'`');
                i = find_code_close(bytes, i + ticks, end, ticks).map_or(i + ticks, |close| close + ticks);
            }
            b if b == ch => {
                let run = run_len(bytes, i, end, ch);
                let before = src[..i].chars().next_back();
                let after = src[i + run..end].chars().next();
                let closes = run == len
                    && i > from
                    && before.is_some_and(|c| !c.is_whitespace())
                    && !(ch == b'_' && after.is_some_and(char::is_alphanumeric));
                if closes {
                    return Some(i);
                }
                i += run;
            }
            _ => i += 1,
        }
    }
    None
}

struct Link {
    /// Where the link text ends: the `]`.
    text_end: usize,
    /// The destination, between the parentheses or second pair of brackets. Empty for `[text]`
    /// footnotes.
    dest: Range<usize>,
    end: usize,
    footnote: bool,
}

/// Parses `[text](dest)`, `[text][ref]` or `[^note]` whose `[` is at `open`.
fn link_at(bytes: &[u8], open: usize, end: usize) -> Option<Link> {
    let text_end = matching(bytes, open, end, b'[', b']')?;
    if bytes.get(open + 1) == Some(&b'^') && text_end > open + 2 {
        return Some(Link { text_end, dest: text_end..text_end, end: text_end + 1, footnote: true });
    }
    let (opener, closer) = match bytes.get(text_end + 1).filter(|_| text_end + 1 < end)? {
        b'(' => (b'(', b')'),
        b'[' => (b'[', b']'),
        _ => return None,
    };
    let dest_end = matching(bytes, text_end + 1, end, opener, closer)?;
    Some(Link { text_end, dest: text_end + 2..dest_end, end: dest_end + 1, footnote: false })
}

/// The index of the bracket that closes the one at `open`, counting nested pairs and skipping
/// escapes.
fn matching(bytes: &[u8], open: usize, end: usize, opener: u8, closer: u8) -> Option<usize> {
    let mut depth = 0usize;
    let mut i = open;
    while i < end {
        match bytes[i] {
            b'\\' => i += 1,
            b if b == opener => depth += 1,
            b if b == closer => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn is_autolink(inner: &str) -> bool {
    let scheme = inner.split_once(':').map(|(s, _)| s);
    let is_url = scheme.is_some_and(|s| s.len() >= 2 && s.chars().all(|c| c.is_ascii_alphabetic()));
    let is_mail = inner.contains('@') && inner.contains('.');
    !inner.is_empty() && !inner.contains(char::is_whitespace) && (is_url || is_mail)
}

fn is_html_tag(inner: &str) -> bool {
    let name = inner.trim_start_matches('/');
    inner.starts_with("!--") || name.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
}

fn is_url_start(src: &str, at: usize, line_start: usize) -> bool {
    let rest = &src[at..];
    let boundary = at == line_start || src[..at].chars().next_back().is_some_and(|c| !c.is_alphanumeric());
    boundary && (rest.starts_with("http://") || rest.starts_with("https://"))
}

fn bare_url_len(rest: &str) -> usize {
    let len = rest.find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"' | '`')).unwrap_or(rest.len());
    // Punctuation that ends a sentence is not part of the address.
    rest[..len].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', '\'', '*', '_']).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every run as `(text, style)`, which reads better in assertions than byte ranges.
    fn styled(src: &str) -> Vec<(&str, Style)> {
        scan(src).runs.iter().map(|r| (&src[r.range.clone()], r.style)).collect()
    }

    fn style_of(src: &str, text: &str) -> Style {
        let found = styled(src).into_iter().find(|(t, _)| *t == text);
        found.unwrap_or_else(|| panic!("no run for {text:?} in {:?}", styled(src))).1
    }

    #[test]
    fn nested_emphasis_matches_runs_of_the_same_length() {
        let src = "*a **b** c* and **d *e* f**";
        assert_eq!(style_of(src, "b"), Style::EMPH.with(Style::STRONG));
        assert_eq!(style_of(src, "a "), Style::EMPH);
        assert_eq!(style_of(src, "e"), Style::STRONG.with(Style::EMPH));
        assert_eq!(style_of(src, " f"), Style::STRONG);
    }

    #[test]
    fn stray_delimiters_stay_plain() {
        assert!(styled("2 * 3 * 4 and snake_case_name and a * b").is_empty());
        assert!(styled("an unclosed **bold and `tick").is_empty());
    }

    #[test]
    fn emphasis_markers_inside_code_are_not_syntax() {
        let src = "use `a*b*c` and *real*";
        assert_eq!(style_of(src, "a*b*c"), Style::CODE);
        assert_eq!(style_of(src, "real"), Style::EMPH);
    }

    #[test]
    fn links_split_into_text_and_destination() {
        let src = "see [the *docs*](https://example.com/a_(b)) now";
        assert_eq!(style_of(src, "the "), Style::LINK);
        assert_eq!(style_of(src, "docs"), Style::LINK.with(Style::EMPH));
        assert_eq!(style_of(src, "https://example.com/a_(b)"), Style::MARKER.with(Style::URL));
        assert_eq!(style_of("![alt](/img.png)", "!["), Style::MARKER);
        assert_eq!(style_of("go to https://peelar.dev/x. Then", "https://peelar.dev/x"), Style::LINK);
        assert_eq!(style_of("a note[^1] here", "^1"), Style::LINK);
    }

    #[test]
    fn headings_carry_their_level_and_inline_styles() {
        let src = "## The *Guy* With No Memory ##\ntext\n#not a heading";
        let scan = scan(src);
        assert_eq!(scan.headings, vec![Heading { level: 2, title: "The *Guy* With No Memory".into(), at: 0 }]);
        let guy = scan.runs.iter().find(|r| &src[r.range.clone()] == "Guy").unwrap();
        assert_eq!((guy.style, guy.level), (Style::HEADING.with(Style::EMPH), 2));
        assert_eq!(scan.lines[0].kind, LineKind::Heading(2));
        assert_eq!(scan.lines[2].kind, LineKind::Text);
    }

    #[test]
    fn the_body_starts_after_the_front_matter_and_its_blank_lines() {
        let src = "---\ntitle: \"A post\"\ntags:\n  - one\n---\n\nFirst paragraph here.\n\nSecond.\n";
        assert_eq!(&src[body_start(src)..], "First paragraph here.\n\nSecond.\n");
        assert_eq!(body_start("---\na: 1\n...\nBody"), 13);
        // A fence that never closes, or one that does not open the document, is not front matter.
        assert_eq!(body_start("---\nno closing fence\n"), 0);
        assert_eq!(body_start("Text\n---\na: 1\n---\n"), 0);
        assert_eq!(body_start(""), 0);
        // In the body, a lone `---` is a rule.
        assert_eq!(scan("Text\n\n---\n").lines[2].kind, LineKind::Rule);
    }

    #[test]
    fn fenced_code_ignores_markdown_and_blank_lines_inside_it() {
        let src = "before\n\n```rust\nlet a = *b*;\n\n# not a heading\n```\n\nafter *x*";
        let scan = scan(src);
        assert_eq!(scan.headings, vec![]);
        assert_eq!(scan.blocks.len(), 3);
        assert_eq!(&src[scan.blocks[1].clone()], "```rust\nlet a = *b*;\n\n# not a heading\n```");
        assert_eq!(style_of(src, "let a = *b*;"), Style::CODE.with(Style::FENCED));
        assert_eq!(style_of(src, "x"), Style::EMPH);
        assert_eq!(scan.lines.iter().filter(|l| l.kind == LineKind::Code).count(), 5);
    }

    #[test]
    fn quotes_lists_and_rules() {
        let src = "> quoted **bold**\n\n- [x] done\n12. item\n\n* * *\n-not a list";
        assert_eq!(style_of(src, "> "), Style::QUOTE.with(Style::MARKER));
        assert_eq!(style_of(src, "bold"), Style::QUOTE.with(Style::STRONG));
        assert_eq!(style_of(src, "[x]"), Style::MARKER);
        assert_eq!(style_of(src, "12."), Style::MARKER);
        assert_eq!(style_of(src, "* * *"), Style::MARKER);
        let scan = scan(src);
        assert_eq!(scan.lines[0].kind, LineKind::Quote);
        assert_eq!(scan.lines[5].kind, LineKind::Rule);
        assert_eq!(scan.lines[6].kind, LineKind::Text);
    }

    #[test]
    fn markup_that_can_hide_knows_what_it_belongs_to() {
        let src = "## A **bold** title ##\n\n> Quoted [link](https://x.dev) and `code`.\n\n- item with _emphasis_\n\n![image](a.png) and a note[^1] <https://y.dev>\n\n---\n";
        let scan = scan(src);
        let hidden: Vec<(&str, &str)> = scan.hides.iter().map(|h| (&src[h.range.clone()], &src[h.scope.clone()])).collect();
        assert_eq!(
            hidden,
            [
                ("## ", "## A **bold** title ##"),
                ("**", "**bold**"),
                ("**", "**bold**"),
                (" ##", "## A **bold** title ##"),
                ("> ", "> Quoted [link](https://x.dev) and `code`."),
                ("[", "[link](https://x.dev)"),
                ("](https://x.dev)", "[link](https://x.dev)"),
                ("`", "`code`"),
                ("`", "`code`"),
                ("_", "_emphasis_"),
                ("_", "_emphasis_"),
                ("<", "<https://y.dev>"),
                (">", "<https://y.dev>"),
            ],
            "list bullets, images, footnotes and rules stay in view"
        );
        assert!(scan.hides.windows(2).all(|pair| pair[0].range.end <= pair[1].range.start), "in order, without overlaps");
    }

    #[test]
    fn text_from_the_page_is_found_back_in_the_source() {
        let src = "# The Title\n\nIt's a **bold** claim, see [the docs](https://docs.dev/the-title) for more.\n\n- first item\n- second “item”\n\nIt's the end.\n";
        let scan = scan(src);
        let at = |shown: &str, before: &str| scan.locate(src, shown, before).map(|at| &src[at..]);
        // Curly quotes, no markup, and the link's address is not part of what was shown.
        assert!(at("It’s a bold claim, see the docs for more.", "").unwrap().starts_with("It's a **bold**"));
        assert!(at("It’s a bold claim, see the docs for more.", "It’s a bold claim, see the ").unwrap().starts_with("docs](https"));
        assert!(at("The Title", "The ").unwrap().starts_with("Title\n"), "the heading, not the address that also spells it");
        assert!(at("second “item”", "").unwrap().starts_with("second"));
        assert!(at("first item", "first item").unwrap().starts_with("\n- second"), "past the last letter is the end of the passage, not the next one");
        assert!(at("It’s the end.", "It’s the end.").unwrap().starts_with(".\n"));
        assert!(at("It’s a bold claim, see the docs for more.¹ And a component the page added", "").unwrap().starts_with("It's a **bold**"), "the start is enough");
        assert_eq!(at("Nowhere in the text", ""), None);
        assert_eq!(at("…", ""), None);
    }

    #[test]
    fn block_at_finds_the_paragraph_under_the_caret() {
        let src = "one\ntwo\n\nthree\n";
        let scan = scan(src);
        assert_eq!(scan.block_at(0), Some(&(0..7)));
        assert_eq!(scan.block_at(7), Some(&(0..7)));
        assert_eq!(scan.block_at(8), None);
        assert_eq!(scan.block_at(11), Some(&(9..14)));
        assert_eq!(scan.block_at(15), None);
        assert_eq!((scan.line_at(0), scan.line_at(5), scan.line_at(8), scan.line_at(15)), (0, 1, 2, 4));
    }

    #[test]
    fn heading_path_is_the_section_around_the_caret() {
        let src = "# A\n\n## B\n\n### C\n\n## D\n\ntext";
        let scan = scan(src);
        let titles = |at| scan.heading_path(at).iter().map(|h| h.title.as_str()).collect::<Vec<_>>();
        assert_eq!(titles(src.find("### C").unwrap() + 2), ["A", "B", "C"]);
        assert_eq!(titles(src.len()), ["A", "D"]);
    }

    #[test]
    fn runs_are_ordered_and_stay_on_character_boundaries() {
        let src = "# Zażółć *gęślą* jaźń — “quotes” `kod` [łącze](http://x.pl/ż)\n> **ąę** ~~ść~~ <b>x</b>\n";
        let scan = scan(src);
        let mut last = 0;
        for run in &scan.runs {
            assert!(run.range.start >= last, "{run:?} overlaps the run before it");
            assert!(src.is_char_boundary(run.range.start) && src.is_char_boundary(run.range.end));
            last = run.range.end;
        }
        assert_eq!(style_of(src, "ść"), Style::QUOTE.with(Style::STRIKE));
        assert_eq!(style_of(src, "<b>"), Style::QUOTE.with(Style::META));
    }
}
