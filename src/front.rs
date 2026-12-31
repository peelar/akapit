//! Front matter facts the app shows or routes by, slugs for new files, and today's date.

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FrontMatter {
    pub title: Option<String>,
    pub slug: Option<String>,
    pub date: Option<String>,
    /// `draft: true` or `published: false`.
    pub draft: bool,
}

/// Reads the top-level `key: value` lines of a front matter block. This is not a YAML parser:
/// nested values and lists are skipped, which is fine for the few scalar keys used here.
pub fn parse(front: &str) -> FrontMatter {
    let mut out = FrontMatter::default();
    for line in front.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        if key.starts_with([' ', '\t', '-']) {
            continue;
        }
        let value = unquote(value.trim());
        match key {
            "title" => out.title = Some(value).filter(|v| !v.is_empty()),
            "slug" => out.slug = Some(value).filter(|v| !v.is_empty()),
            "date" => out.date = Some(value).filter(|v| !v.is_empty()),
            "draft" => out.draft |= value == "true",
            "published" => out.draft |= value == "false",
            _ => {}
        }
    }
    out
}

fn unquote(value: &str) -> String {
    let quoted = |q: char| value.len() >= 2 && value.starts_with(q) && value.ends_with(q);
    if quoted('"') {
        value[1..value.len() - 1].replace("\\\"", "\"")
    } else if quoted('\'') {
        value[1..value.len() - 1].replace("''", "'")
    } else {
        value.to_string()
    }
}

/// A file name for a title: lowercase ASCII words joined by hyphens. Accented Latin letters lose
/// their accents (`Zażółć gęślą` becomes `zazolc-gesla`) instead of turning into hyphens.
pub fn slugify(title: &str) -> String {
    let mut slug = String::with_capacity(title.len());
    for c in title.chars().flat_map(char::to_lowercase) {
        match c {
            'a'..='z' | '0'..='9' => slug.push(c),
            _ => match unaccent(c) {
                Some(plain) => slug.push_str(plain),
                None if !slug.ends_with('-') => slug.push('-'),
                None => {}
            },
        }
    }
    slug.trim_matches('-').to_string()
}

fn unaccent(c: char) -> Option<&'static str> {
    Some(match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' | 'ą' | 'ā' | 'ă' => "a",
        'ç' | 'ć' | 'č' | 'ĉ' => "c",
        'ď' | 'đ' => "d",
        'è' | 'é' | 'ê' | 'ë' | 'ę' | 'ě' | 'ē' | 'ė' => "e",
        'ğ' | 'ĝ' => "g",
        'ì' | 'í' | 'î' | 'ï' | 'ī' | 'ı' | 'į' => "i",
        'ł' | 'ľ' | 'ĺ' => "l",
        'ñ' | 'ń' | 'ň' => "n",
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' | 'ø' | 'ő' | 'ō' => "o",
        'ř' | 'ŕ' => "r",
        'ś' | 'š' | 'ş' | 'ș' => "s",
        'ť' | 'ț' | 'ţ' => "t",
        'ù' | 'ú' | 'û' | 'ü' | 'ů' | 'ű' | 'ū' | 'ų' => "u",
        'ý' | 'ÿ' => "y",
        'ź' | 'ż' | 'ž' => "z",
        'ß' => "ss",
        'æ' => "ae",
        'œ' => "oe",
        'þ' => "th",
        _ => return None,
    })
}

/// Today's date in UTC as `YYYY-MM-DD`.
pub fn today() -> String {
    date_of(SystemTime::now())
}

/// The UTC date of a moment as `YYYY-MM-DD`.
pub fn date_of(time: SystemTime) -> String {
    let secs = time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    date_of_day((secs / 86_400) as i64)
}

/// The civil date of a day counted from 1970-01-01 (Howard Hinnant's `civil_from_days`).
fn date_of_day(days: i64) -> String {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era = (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let mp = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

/// Fills a new-file template. A title that holds a double quote is escaped, since templates put
/// it inside `title: "…"`.
pub fn fill_template(template: &str, title: &str, slug: &str) -> String {
    template.replace("{title}", &title.replace('"', "\\\"")).replace("{slug}", slug).replace("{date}", &today())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_scalar_keys_and_skips_nested_ones() {
        let front = "title: \"Staying out of the \\\"dumb zone\\\"\"\nreadNext:\n  slug: other-post\n  note: x\ndate: 2025-12-08\npublished: true\ntags:\n  - agents\n";
        let fm = parse(front);
        assert_eq!(fm.title.as_deref(), Some("Staying out of the \"dumb zone\""));
        assert_eq!(fm.slug, None, "a nested slug belongs to readNext, not the post");
        assert_eq!(fm.date.as_deref(), Some("2025-12-08"));
        assert!(!fm.draft);
    }

    #[test]
    fn a_post_is_a_draft_when_either_flag_says_so() {
        assert!(parse("draft: true\npublished: true").draft);
        assert!(parse("published: false").draft);
        assert!(parse("published: false\ndraft: false").draft);
        assert!(!parse("title: Colons: in a title").draft);
        assert_eq!(parse("title: Colons: in a title").title.as_deref(), Some("Colons: in a title"));
    }

    #[test]
    fn slugs_keep_letters_under_their_accents() {
        assert_eq!(slugify("Staying out of the LLM “dumb zone”!"), "staying-out-of-the-llm-dumb-zone");
        assert_eq!(slugify("Zażółć gęślą jaźń — Łódź"), "zazolc-gesla-jazn-lodz");
        assert_eq!(slugify("  100% C++ & Rust  "), "100-c-rust");
        assert_eq!(slugify("日本語"), "");
    }

    #[test]
    fn dates_cross_leap_days_and_year_ends() {
        assert_eq!(date_of_day(0), "1970-01-01");
        assert_eq!(date_of_day(19_782), "2024-02-29");
        assert_eq!(date_of_day(19_783), "2024-03-01");
        assert_eq!(date_of_day(20_818), "2026-12-31");
        assert_eq!(date_of_day(20_819), "2027-01-01");
    }

    #[test]
    fn templates_escape_quotes_in_titles() {
        let text = fill_template("title: \"{title}\"\nslug: {slug}\n", "The \"best\" post", "the-best-post");
        assert_eq!(text, "title: \"The \\\"best\\\" post\"\nslug: the-best-post\n");
    }
}
