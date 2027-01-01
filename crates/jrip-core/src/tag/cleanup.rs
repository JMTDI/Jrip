//! Capitalisation, "feat." credits and duplicate artist spellings.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Where featured artists are credited.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FeatStyle {
    /// Leave credits where they are, spelled "feat.".
    #[default]
    Keep,
    /// "Song (feat. Guest)" with the main artist only in the artist tag.
    Title,
    /// "Artist feat. Guest" in the artist tag.
    Artist,
}

const SMALL_WORDS: [&str; 19] = [
    "a", "an", "and", "as", "at", "but", "by", "for", "in", "nor", "of", "on", "or", "the", "to",
    "via", "vs", "vs.", "from",
];
const UPPER_WORDS: [&str; 9] = ["ac/dc", "dj", "mc", "ok", "tv", "uk", "usa", "u2", "nyc"];

fn is_all_one_case(s: &str) -> bool {
    let letters: Vec<char> = s
        .chars()
        .filter(|c| c.is_lowercase() || c.is_uppercase())
        .collect();
    !letters.is_empty()
        && (letters.iter().all(|c| c.is_uppercase()) || letters.iter().all(|c| c.is_lowercase()))
}

fn is_roman(word: &str) -> bool {
    let mut rest = word;
    let mut tens = 0;
    while let Some(r) = rest.strip_prefix('x') {
        rest = r;
        tens += 1;
    }
    let units = ["", "i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix"];
    !word.is_empty() && tens <= 3 && units.contains(&rest)
}

fn capitalize_first(s: &str) -> String {
    let mut done = false;
    s.chars()
        .flat_map(|c| {
            if !done && c.is_alphanumeric() {
                done = true;
                c.to_uppercase().collect::<Vec<_>>()
            } else {
                vec![c]
            }
        })
        .collect()
}

/// Capitalises one word that is known to need it.
fn case_word(word: &str) -> String {
    let lower = word.to_lowercase();
    let core: &str = lower.trim_matches(|c: char| !c.is_alphanumeric());
    if UPPER_WORDS.contains(&core) || is_roman(core) {
        return lower.replacen(core, &core.to_uppercase(), 1);
    }
    // "U.S.A." style abbreviations.
    let dotted = core.split('.').collect::<Vec<_>>();
    if dotted.len() > 1 && dotted.iter().all(|p| p.chars().count() <= 1) {
        return lower.to_uppercase();
    }
    if core.starts_with(|c: char| c.is_ascii_digit()) {
        return lower;
    }
    lower
        .split('-')
        .map(|part| {
            let mut cased = capitalize_first(part);
            let chars: Vec<char> = cased.chars().collect();
            // O'Neill, D'Angelo, McCartney.
            if chars.len() > 3 && chars[1] == '\'' && "ODL".contains(chars[0]) {
                cased = format!("{}'{}", chars[0], capitalize_first(&cased[2..]));
            } else if chars.len() > 3 && cased.starts_with("Mc") {
                cased = format!("Mc{}", capitalize_first(&cased[2..]));
            }
            cased
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Title-cases text, keeping deliberate capitals in mixed-case input.
pub fn title_case(text: &str) -> String {
    let reshape = is_all_one_case(text);
    let words: Vec<&str> = text.split_whitespace().collect();
    let last = words.len().saturating_sub(1);
    let mut result: Vec<String> = Vec::with_capacity(words.len());
    for (i, word) in words.iter().enumerate() {
        let lower = word.to_lowercase();
        let starts_part = i == 0
            || lower.starts_with(['(', '['])
            || result
                .last()
                .is_some_and(|p| p.ends_with([':', '-', '–', '—', '/', '.', '?', '!']));
        let ends_part = i == last || lower.ends_with([')', ']', ':']);
        let core = lower.trim_matches(|c: char| !c.is_alphanumeric() && c != '.');
        let small = SMALL_WORDS.contains(&core);
        let capitalised_small = SMALL_WORDS.iter().any(|s| *word == capitalize_first(s));
        let cased = if small && !starts_part && !ends_part && (reshape || capitalised_small) {
            lower
        } else if reshape || (*word == lower && !small) || (*word == lower && starts_part) {
            case_word(word)
        } else {
            word.to_string()
        };
        result.push(cased);
    }
    result.join(" ")
}

/// Finds a featuring marker: (start of credit including brackets, names, rest after it).
fn find_feat(text: &str) -> Option<(usize, String, String)> {
    let lower = text.to_ascii_lowercase();
    for (marker, needs_bracket) in [
        ("featuring ", false),
        ("feat. ", false),
        ("ft. ", false),
        ("feat ", true),
        ("ft ", true),
    ] {
        let mut from = 0;
        while let Some(found) = lower[from..].find(marker) {
            let at = from + found;
            from = at + marker.len();
            let before = text[..at].trim_end_matches(' ');
            let bracket = before.chars().last().filter(|c| matches!(c, '(' | '['));
            let spaced = text[..at].ends_with(' ') || bracket.is_some();
            if !spaced || before.is_empty() || (needs_bracket && bracket.is_none()) {
                continue;
            }
            let after = &text[at + marker.len()..];
            let (names, rest, start) = match bracket {
                Some(open) => {
                    let close = if open == '(' { ')' } else { ']' };
                    let end = after.find(close).unwrap_or(after.len());
                    let rest = after.get(end + 1..).unwrap_or_default();
                    (&after[..end], rest, before.len() - 1)
                }
                None => {
                    // The credit ends where a bracketed part begins.
                    let end = after.find([' ', '(']).map_or(after.len(), |_| {
                        after.find(" (").or(after.find(" [")).unwrap_or(after.len())
                    });
                    (&after[..end], &after[end..], at)
                }
            };
            let names = names.trim().to_string();
            if !names.is_empty() {
                return Some((start, names, rest.to_string()));
            }
        }
    }
    None
}

/// Splits "Artist feat. Guest" or "Song (ft. Guest)" into the main part and the guests.
pub fn split_feat(text: &str) -> (String, Option<String>) {
    match find_feat(text) {
        Some((start, names, rest)) => {
            let head = text[..start].trim_end();
            let main = format!("{head} {}", rest.trim()).trim().to_string();
            (main, Some(names))
        }
        None => (text.trim().to_string(), None),
    }
}

/// Rewrites every featuring marker as "feat.".
fn normalize_marker(text: &str) -> String {
    match find_feat(text) {
        Some((start, names, rest)) => {
            let head = &text[..start];
            let opened = text[start..].starts_with(['(', '[']);
            let credit = if opened {
                let open = &text[start..start + 1];
                let close = if open == "(" { ")" } else { "]" };
                format!("{open}feat. {names}{close}")
            } else {
                format!("feat. {names}")
            };
            format!("{head}{credit}{rest}").trim().to_string()
        }
        None => text.to_string(),
    }
}

/// Applies the featuring style to a title and artist pair.
pub fn apply_feat(style: FeatStyle, title: &str, artist: &str) -> (String, String) {
    if style == FeatStyle::Keep {
        return (normalize_marker(title), normalize_marker(artist));
    }
    let (main_title, from_title) = split_feat(title);
    let (main_artist, from_artist) = split_feat(artist);
    let mut guests: Vec<String> = Vec::new();
    for g in from_artist.into_iter().chain(from_title) {
        if !guests.iter().any(|o| fold(o) == fold(&g)) {
            guests.push(g);
        }
    }
    if guests.is_empty() {
        return (title.to_string(), artist.to_string());
    }
    let guests = guests.join(", ");
    match style {
        FeatStyle::Title => (format!("{main_title} (feat. {guests})"), main_artist),
        _ => (main_title, format!("{main_artist} feat. {guests}")),
    }
}

/// A key that is equal for different spellings of the same name.
pub fn fold(name: &str) -> String {
    let plain: String = name
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase()
        .replace('&', " and ")
        .replace(['\'', '’', '.'], "");
    let words: Vec<&str> = plain
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    let words = match words.as_slice() {
        ["the", rest @ ..] if !rest.is_empty() => rest,
        [rest @ .., "the"] if !rest.is_empty() => rest,
        all => all,
    };
    words.join("")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SpellingGroup {
    /// The suggested spelling.
    pub canonical: String,
    /// All spellings found, including the canonical one.
    pub variants: Vec<String>,
}

/// Groups names that differ only in case, accents, punctuation or "the".
pub fn duplicate_spellings<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<SpellingGroup> {
    let mut groups: BTreeMap<String, BTreeMap<&str, usize>> = BTreeMap::new();
    for name in names.into_iter().map(str::trim).filter(|n| !n.is_empty()) {
        *groups
            .entry(fold(name))
            .or_default()
            .entry(name)
            .or_default() += 1;
    }
    groups
        .into_values()
        .filter(|g| g.len() > 1)
        .filter_map(|g| {
            // Most used, then mixed case, then accented spelling.
            let canonical = g
                .iter()
                .max_by_key(|(name, count)| {
                    (
                        **count,
                        !is_all_one_case(name),
                        name.chars().filter(|c| !c.is_ascii()).count(),
                        name.len(),
                    )
                })
                .map(|(name, _)| name.to_string())?;
            Some(SpellingGroup {
                canonical,
                variants: g.keys().map(|n| n.to_string()).collect(),
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn capitalisation() {
        assert_eq!(
            title_case("THE DARK SIDE OF THE MOON"),
            "The Dark Side of the Moon"
        );
        assert_eq!(title_case("rock and roll part ii"), "Rock and Roll Part II");
        assert_eq!(
            title_case("AC/DC LIVE IN THE U.S.A."),
            "AC/DC Live in the U.S.A."
        );
        assert_eq!(
            title_case("DON'T STOP (THE 2ND MIX)"),
            "Don't Stop (The 2nd Mix)"
        );
        assert_eq!(title_case("paul mccartney"), "Paul McCartney");
        // Deliberate capitals survive in mixed-case input.
        assert_eq!(
            title_case("iPhone Songs Of The MGMT"),
            "iPhone Songs of the MGMT"
        );
    }

    #[test]
    fn featuring_styles() {
        assert_eq!(
            apply_feat(FeatStyle::Title, "Song", "Main ft. Guest"),
            ("Song (feat. Guest)".into(), "Main".into())
        );
        assert_eq!(
            apply_feat(FeatStyle::Artist, "Song (Featuring Guest) [Live]", "Main"),
            ("Song [Live]".into(), "Main feat. Guest".into())
        );
        assert_eq!(
            apply_feat(FeatStyle::Keep, "Song [ft Guest]", "Main"),
            ("Song [feat. Guest]".into(), "Main".into())
        );
        assert_eq!(
            split_feat("A Feat of Strength"),
            ("A Feat of Strength".into(), None)
        );
    }

    #[test]
    fn spelling_groups() {
        let groups = duplicate_spellings([
            "Beyoncé",
            "Beyonce",
            "Beyoncé",
            "The Beatles",
            "Beatles",
            "Simon & Garfunkel",
            "Simon and Garfunkel",
            "Queen",
        ]);
        assert_eq!(groups.len(), 3);
        assert!(
            groups
                .iter()
                .any(|g| g.canonical == "Beyoncé" && g.variants.len() == 2)
        );
        assert!(groups.iter().any(|g| g.canonical == "The Beatles"));
    }
}
