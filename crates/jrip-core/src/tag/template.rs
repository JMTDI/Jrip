//! Folder and file name templates such as `{albumartist}/[{year} - ]{album}/{track} - {title}`.
//!
//! `{name}` inserts a value and `[...]` is dropped when any value inside it is empty.

use std::path::{Path, PathBuf};

pub const DEFAULT_MUSIC: &str = "{albumartist}/[{year} - ]{album}/[{disc}-]{track} - {title}";
pub const DEFAULT_COMPILATION: &str =
    "{albumartist}/[{year} - ]{album}/[{disc}-]{track} - {artist} - {title}";
pub const DEFAULT_BOOK: &str = "Audiobooks/{author}/[{series}/][{seriesnum} - ]{title}";
pub const DEFAULT_BOOK_MP3: &str =
    "Audiobooks/{author}/[{series}/][{seriesnum} - ]{title}/{track} - {chapter}";

pub const TOKENS: [&str; 15] = [
    "albumartist",
    "artist",
    "album",
    "year",
    "genre",
    "disc",
    "discs",
    "track",
    "title",
    "author",
    "narrator",
    "series",
    "seriesnum",
    "composer",
    "chapter",
];

#[derive(Debug, Clone, Default)]
pub struct Values {
    pub album_artist: String,
    pub artist: String,
    pub album: String,
    pub year: Option<u32>,
    pub genre: String,
    pub disc: Option<u32>,
    pub disc_total: Option<u32>,
    pub track: Option<u32>,
    /// Digits for `{track}`, never fewer than 2.
    pub track_width: usize,
    pub title: String,
    pub author: String,
    pub narrator: String,
    pub series: String,
    pub series_num: String,
    pub composer: String,
    pub chapter: String,
}

impl Values {
    fn get(&self, token: &str) -> Option<String> {
        let number = |v: Option<u32>| v.map(|n| n.to_string()).unwrap_or_default();
        Some(match token {
            "albumartist" => self.album_artist.clone(),
            "artist" => self.artist.clone(),
            "album" => self.album.clone(),
            "year" => number(self.year),
            "genre" => self.genre.clone(),
            // Only multi-disc releases show a disc number.
            "disc" => match self.disc_total {
                Some(t) if t > 1 => number(self.disc),
                _ => String::new(),
            },
            "discs" => number(self.disc_total),
            "track" => self
                .track
                .map(|n| format!("{n:0width$}", width = self.track_width.max(2)))
                .unwrap_or_default(),
            "title" => self.title.clone(),
            "author" => self.author.clone(),
            "narrator" => self.narrator.clone(),
            "series" => self.series.clone(),
            "seriesnum" => self.series_num.clone(),
            "composer" => self.composer.clone(),
            "chapter" => self.chapter.clone(),
            _ => return None,
        })
    }
}

enum Node {
    Text(String),
    Token(String),
    Separator,
    Optional(Vec<Node>),
}

fn parse(template: &str) -> Result<Vec<Node>, String> {
    let mut stack: Vec<Vec<Node>> = vec![Vec::new()];
    let mut chars = template.chars();
    let mut text = String::new();
    let flush = |text: &mut String, stack: &mut Vec<Vec<Node>>| {
        if !text.is_empty() {
            stack
                .last_mut()
                .expect("root group")
                .push(Node::Text(std::mem::take(text)));
        }
    };
    while let Some(c) = chars.next() {
        match c {
            '{' => {
                flush(&mut text, &mut stack);
                let token: String = chars.by_ref().take_while(|&c| c != '}').collect();
                if !TOKENS.contains(&token.as_str()) {
                    return Err(format!("Unknown field {{{token}}}"));
                }
                stack
                    .last_mut()
                    .expect("root group")
                    .push(Node::Token(token));
            }
            '[' => {
                flush(&mut text, &mut stack);
                stack.push(Vec::new());
            }
            ']' if stack.len() > 1 => {
                flush(&mut text, &mut stack);
                let group = stack.pop().expect("checked length");
                stack
                    .last_mut()
                    .expect("root group")
                    .push(Node::Optional(group));
            }
            '/' | '\\' => {
                flush(&mut text, &mut stack);
                stack.last_mut().expect("root group").push(Node::Separator);
            }
            c => text.push(c),
        }
    }
    flush(&mut text, &mut stack);
    if stack.len() != 1 {
        return Err("Unclosed [".into());
    }
    Ok(stack.pop().expect("root group"))
}

/// Checks a template; the error is shown in Settings.
pub fn validate(template: &str) -> Result<(), String> {
    let nodes = parse(template)?;
    if !nodes.iter().any(|n| !matches!(n, Node::Separator)) {
        return Err("The template is empty".into());
    }
    Ok(())
}

/// Renders nodes into components; returns false if a value inside was empty.
fn render_nodes(nodes: &[Node], values: &Values, out: &mut Vec<String>) -> bool {
    let mut complete = true;
    for node in nodes {
        let current = out.last_mut().expect("at least one component");
        match node {
            Node::Text(t) => current.push_str(t),
            Node::Token(t) => {
                let value = values.get(t).unwrap_or_default();
                complete &= !value.trim().is_empty();
                // Separators inside values must not create folders.
                current.push_str(&value.replace(['/', '\\'], "-"));
            }
            Node::Separator => out.push(String::new()),
            Node::Optional(children) => {
                let mut group = vec![String::new()];
                if render_nodes(children, values, &mut group) {
                    let mut parts = group.into_iter();
                    if let Some(first) = parts.next() {
                        current.push_str(&first);
                    }
                    out.extend(parts);
                }
            }
        }
    }
    complete
}

/// The relative path (without extension) for a file, with safe components.
pub fn render(template: &str, values: &Values) -> Result<PathBuf, String> {
    let nodes = parse(template)?;
    let mut components = vec![String::new()];
    render_nodes(&nodes, values, &mut components);
    let path: PathBuf = components
        .iter()
        .filter(|c| !c.trim().is_empty())
        .map(|c| sanitize(c))
        .collect();
    if path.as_os_str().is_empty() {
        return Err("The template produced an empty name".into());
    }
    Ok(path)
}

/// Makes one path component valid on Windows, macOS and Linux.
pub fn sanitize(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            ':' => out.push_str(" -"),
            '/' | '\\' | '|' => out.push('-'),
            '"' => out.push('\''),
            '<' => out.push('('),
            '>' => out.push(')'),
            '?' | '*' => {}
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    let mut out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut end = out.len().min(180);
    while !out.is_char_boundary(end) {
        end -= 1;
    }
    out.truncate(end);
    let mut out = out.trim_end_matches(['.', ' ']).trim_start().to_string();
    if out.starts_with('.') {
        out.replace_range(..1, "_");
    }
    let stem = out
        .split('.')
        .next()
        .unwrap_or_default()
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || (stem.len() == 4
            && (stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.ends_with(|c: char| c.is_ascii_digit()));
    if reserved {
        out.insert(stem.len(), '_');
    }
    if out.is_empty() {
        out = "Unknown".into();
    }
    out
}

/// `dir/name.ext`, or `name (2).ext` and so on if it is taken.
pub fn unique_path(base: &Path, extension: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let with = |suffix: String| {
        let mut name = base.file_name().unwrap_or_default().to_os_string();
        name.push(suffix);
        if !extension.is_empty() {
            name.push(".");
            name.push(extension);
        }
        base.with_file_name(name)
    };
    let mut path = with(String::new());
    let mut n = 2;
    while taken(&path) {
        path = with(format!(" ({n})"));
        n += 1;
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album() -> Values {
        Values {
            album_artist: "AC/DC".into(),
            artist: "AC/DC".into(),
            album: "Live: In Paris?".into(),
            year: Some(1979),
            disc: Some(1),
            disc_total: Some(1),
            track: Some(3),
            title: "Title".into(),
            ..Values::default()
        }
    }

    #[test]
    fn renders_default_layout_safely() {
        let path = render(DEFAULT_MUSIC, &album()).unwrap();
        assert_eq!(
            path,
            ["AC-DC", "1979 - Live - In Paris", "03 - Title"]
                .iter()
                .collect::<PathBuf>()
        );
    }

    #[test]
    fn optional_parts_depend_on_values() {
        let mut values = album();
        values.year = None;
        values.disc_total = Some(2);
        values.disc = Some(2);
        let path = render(DEFAULT_MUSIC, &values).unwrap();
        assert_eq!(path.components().count(), 3);
        assert!(path.to_string_lossy().contains("2-03 - Title"));
        let mut book = Values {
            author: "A".into(),
            title: "B".into(),
            ..Values::default()
        };
        assert_eq!(
            render(DEFAULT_BOOK, &book).unwrap(),
            ["Audiobooks", "A", "B"].iter().collect::<PathBuf>()
        );
        book.series = "S".into();
        book.series_num = "2".into();
        assert_eq!(
            render(DEFAULT_BOOK, &book).unwrap(),
            ["Audiobooks", "A", "S", "2 - B"]
                .iter()
                .collect::<PathBuf>()
        );
    }

    #[test]
    fn rejects_bad_templates_and_reserved_names() {
        assert!(validate("{nope}").is_err());
        assert!(validate("[{year}").is_err());
        assert_eq!(sanitize("con"), "con_");
        assert_eq!(sanitize("LPT1.txt"), "LPT1_.txt");
        assert_eq!(sanitize("ends. "), "ends");
        assert_eq!(sanitize("..."), "Unknown");
        assert_eq!(sanitize(&"é".repeat(200)).len(), 180);
    }

    #[test]
    fn unique_paths_are_numbered() {
        let path = unique_path(Path::new("/m/a"), "flac", |p| !p.ends_with("a (3).flac"));
        assert_eq!(path, Path::new("/m/a (3).flac"));
    }
}
