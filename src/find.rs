//! Find and replace in the open text.

use std::ops::Range;

/// The find bar while it is open.
#[derive(Default)]
pub struct Find {
    /// Whether the replace field shows too.
    pub replacing: bool,
    /// Where the query occurs in the body, in order.
    pub matches: Vec<Range<usize>>,
    /// The match the next step starts from, as an index into `matches`.
    pub current: Option<usize>,
}

/// Every place `query` occurs in `text`, without overlaps. Capitals in the query make the
/// search exact; without any, letters match whatever their case.
pub fn matches(text: &str, query: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    if query.is_empty() {
        return found;
    }
    let exact = query.chars().any(char::is_uppercase);
    if exact {
        found.extend(text.match_indices(query).map(|(at, part)| at..at + part.len()));
        return found;
    }
    // Compared a character at a time, because lowering a whole text can change its length
    // and with it every offset.
    let same = |a: char, b: char| a == b || a.to_lowercase().eq(b.to_lowercase());
    let mut at = 0;
    while at < text.len() {
        let mut rest = text[at..].chars();
        let hit = query.chars().all(|q| rest.next().is_some_and(|c| same(c, q)));
        if hit {
            let end = text.len() - rest.as_str().len();
            found.push(at..end);
            at = end;
        } else {
            at += text[at..].chars().next().map_or(1, char::len_utf8);
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found<'a>(text: &'a str, query: &str) -> Vec<&'a str> {
        matches(text, query).into_iter().map(|range| &text[range]).collect()
    }

    #[test]
    fn small_letters_match_any_case_and_capitals_only_themselves() {
        let text = "Agent, agent and AGENT. Żółw i żółw.";
        assert_eq!(found(text, "agent"), ["Agent", "agent", "AGENT"]);
        assert_eq!(found(text, "Agent"), ["Agent"]);
        assert_eq!(found(text, "żółw"), ["Żółw", "żółw"]);
        assert_eq!(matches(text, "żółw")[1], text.rfind("żółw").unwrap()..text.rfind("żółw").unwrap() + "żółw".len());
    }

    #[test]
    fn matches_do_not_overlap_and_an_empty_query_finds_nothing() {
        assert_eq!(matches("aaaa", "aa"), [0..2, 2..4]);
        assert_eq!(matches("anything", ""), []);
        assert_eq!(matches("short", "much longer than the text"), []);
        // A capital that lowers to two characters still counts once.
        assert_eq!(found("İstanbul istanbul", "istanbul"), ["istanbul"]);
    }
}
