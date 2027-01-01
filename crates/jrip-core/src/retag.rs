//! Re-tagging existing files: scanning, cleanup, batch writes and re-filing.

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};
use crate::settings::Settings;
use crate::tag::cleanup::{
    FeatStyle, apply_feat, duplicate_spellings, fold, split_feat, title_case,
};
use crate::tag::{self, Cover, Tags, template};

const MAX_FILES: usize = 5000;
const IMAGE_EXTENSIONS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScannedFile {
    pub path: PathBuf,
    pub tags: Tags,
    pub has_cover: bool,
    pub duration_seconds: f64,
    /// Why the file could not be read.
    pub error: Option<String>,
}

fn collect(path: &Path, depth: usize, found: &mut BTreeSet<PathBuf>) {
    if found.len() >= MAX_FILES || depth > 8 {
        return;
    }
    if path.is_dir() {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        entries.sort();
        for entry in entries {
            let hidden = entry
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'));
            if !hidden && !entry.is_symlink() {
                collect(&entry, depth + 1, found);
            }
        }
    } else if path.is_file() && tag::is_audio_file(path) {
        found.insert(path.to_path_buf());
    }
}

/// Reads the audio files at `paths`, looking inside folders.
pub fn scan(paths: &[PathBuf]) -> Vec<ScannedFile> {
    let mut found = BTreeSet::new();
    for path in paths {
        collect(path, 0, &mut found);
    }
    let mut files: Vec<ScannedFile> = found
        .into_iter()
        .map(|path| match tag::read(&path) {
            Ok(info) => ScannedFile {
                tags: info.tags,
                has_cover: info.cover.is_some(),
                duration_seconds: info.duration_seconds,
                error: None,
                path,
            },
            Err(e) => ScannedFile {
                tags: Tags::default(),
                has_cover: false,
                duration_seconds: 0.0,
                error: Some(e.to_string()),
                path,
            },
        })
        .collect();
    files.sort_by(|a, b| {
        (a.path.parent(), a.tags.disc, a.tags.track, &a.path).cmp(&(
            b.path.parent(),
            b.tags.disc,
            b.tags.track,
            &b.path,
        ))
    });
    files
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CleanupOptions {
    pub capitalization: bool,
    pub feat_style: FeatStyle,
    pub unify_artists: bool,
}

/// Replaces spellings of an artist with the most common or already known one.
fn unify(tags: &mut [Tags], known: &[String]) {
    let mains: Vec<String> = tags
        .iter()
        .flat_map(|t| [split_feat(&t.artist).0, t.album_artist.clone()])
        .collect();
    // Known names count twice so the library's spelling wins.
    let names = mains
        .iter()
        .map(String::as_str)
        .chain(known.iter().chain(known).map(String::as_str));
    let groups = duplicate_spellings(names);
    let canonical = |name: &str| {
        let name = name.trim();
        groups
            .iter()
            .find(|g| g.variants.iter().any(|v| v == name))
            .map(|g| g.canonical.clone())
    };
    for t in tags {
        if let Some(c) = canonical(&t.album_artist) {
            t.album_artist = c;
        }
        let (main, guests) = split_feat(&t.artist);
        if let Some(c) = canonical(&main) {
            t.artist = match guests {
                Some(g) => format!("{c} feat. {g}"),
                None => c,
            };
        }
    }
}

/// Applies the chosen cleanups; `known_artists` are the library's spellings.
pub fn cleanup(tags: &mut [Tags], options: &CleanupOptions, known_artists: &[String]) {
    for t in tags.iter_mut() {
        if options.capitalization {
            for text in [
                &mut t.title,
                &mut t.artist,
                &mut t.album,
                &mut t.album_artist,
            ] {
                *text = title_case(text);
            }
        }
        (t.title, t.artist) = apply_feat(options.feat_style, &t.title, &t.artist);
    }
    if options.unify_artists {
        unify(tags, known_artists);
    }
}

/// The known spelling of `name`, if it is spelled differently there.
pub fn known_spelling(name: &str, known: &[String]) -> Option<String> {
    let key = fold(name);
    if key.is_empty() || known.iter().any(|k| k == name) {
        return None;
    }
    known.iter().find(|k| fold(k) == key).cloned()
}

#[derive(Debug, Clone, Deserialize)]
pub struct Change {
    pub path: PathBuf,
    pub tags: Tags,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Applied {
    pub path: PathBuf,
    /// Where the file is now.
    pub new_path: PathBuf,
    pub error: Option<String>,
}

/// The place a file belongs according to the folder templates, or `None` if
/// its tags are too sparse to name it.
fn destination(
    settings: &Settings,
    root: &Path,
    path: &Path,
    tags: &Tags,
) -> Result<Option<PathBuf>> {
    if tags.title.is_empty() || (tags.artist.is_empty() && tags.album_artist.is_empty()) {
        return Ok(None);
    }
    let format = if tags.audiobook {
        &settings.book_template
    } else if tags.compilation {
        &settings.compilation_template
    } else {
        &settings.music_template
    };
    let album_artist = if tags.album_artist.is_empty() {
        &tags.artist
    } else {
        &tags.album_artist
    };
    let values = template::Values {
        album_artist: album_artist.clone(),
        artist: tags.artist.clone(),
        album: tags.album.clone(),
        year: tags.year,
        genre: tags.genre.clone(),
        disc: tags.disc,
        disc_total: tags.disc_total,
        track: tags.track,
        title: if tags.audiobook {
            tags.album.clone()
        } else {
            tags.title.clone()
        },
        author: album_artist.clone(),
        narrator: tags.composer.clone(),
        composer: tags.composer.clone(),
        ..template::Values::default()
    };
    // Chapter files of an MP3 book stay where they are.
    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default();
    if tags.audiobook && extension != "m4b" {
        return Ok(None);
    }
    let relative = template::render(format, &values).map_err(Error::other)?;
    let base = root.join(relative);
    let mut target = base.clone().into_os_string();
    target.push(".");
    target.push(&extension);
    if Path::new(&target) == path {
        return Ok(Some(path.to_path_buf()));
    }
    Ok(Some(template::unique_path(&base, &extension, |p| {
        p.exists() && p != path
    })))
}

fn move_file(from: &Path, to: &Path) -> Result<()> {
    if let Some(parent) = to.parent() {
        std::fs::create_dir_all(parent).map_err(Error::file(parent))?;
    }
    if std::fs::rename(from, to).is_err() {
        // Renaming fails across drives.
        std::fs::copy(from, to).map_err(Error::file(to))?;
        std::fs::remove_file(from).map_err(Error::file(from))?;
    }
    Ok(())
}

/// Takes folder images along and removes folders emptied by moves.
fn tidy(moved: &[(PathBuf, PathBuf)], root: &Path) {
    let mut done = HashSet::new();
    for (from, to) in moved {
        let (Some(old), Some(new)) = (from.parent(), to.parent()) else {
            continue;
        };
        if old == new || !done.insert(old.to_path_buf()) {
            continue;
        }
        let Ok(entries) = std::fs::read_dir(old) else {
            continue;
        };
        let rest: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
        let only_images = rest.iter().all(|p| {
            p.is_file()
                && p.extension().is_some_and(|e| {
                    IMAGE_EXTENSIONS.contains(&e.to_string_lossy().to_lowercase().as_str())
                })
        });
        if !only_images {
            continue;
        }
        for image in rest {
            let target = new.join(image.file_name().unwrap_or_default());
            if !target.exists() {
                let _ = move_file(&image, &target);
            }
        }
        let mut folder = old;
        // Only folders inside the output folder are removed.
        while folder != root && folder.starts_with(root) && std::fs::remove_dir(folder).is_ok() {
            match folder.parent() {
                Some(parent) => folder = parent,
                None => break,
            }
        }
        if !old.starts_with(root) {
            let _ = std::fs::remove_dir(old);
        }
    }
}

/// Writes new tags, then moves files to match the templates under `refile_root`.
pub fn apply(
    changes: &[Change],
    cover: Option<&Cover>,
    settings: &Settings,
    refile_root: Option<&Path>,
) -> Vec<Applied> {
    let mut moved = Vec::new();
    let results = changes
        .iter()
        .map(|change| {
            let path = change.path.clone();
            let outcome = tag::write(&path, &change.tags, cover).and_then(|()| {
                let Some(root) = refile_root else {
                    return Ok(path.clone());
                };
                let Some(target) = destination(settings, root, &path, &change.tags)? else {
                    return Ok(path.clone());
                };
                if target != path {
                    move_file(&path, &target)?;
                    moved.push((path.clone(), target.clone()));
                }
                Ok(target)
            });
            match outcome {
                Ok(new_path) => Applied {
                    path,
                    new_path,
                    error: None,
                },
                Err(e) => Applied {
                    new_path: path.clone(),
                    path,
                    error: Some(e.to_string()),
                },
            }
        })
        .collect();
    if let Some(root) = refile_root {
        tidy(&moved, root);
    }
    results
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tags(title: &str, artist: &str) -> Tags {
        Tags {
            title: title.into(),
            artist: artist.into(),
            album_artist: split_feat(artist).0,
            ..Tags::default()
        }
    }

    #[test]
    fn cleanup_capitalizes_credits_guests_and_unifies_artists() {
        let mut list = vec![
            tags("ONE DAY", "THE BEATLES"),
            tags("two (ft. Yoko)", "Beatles"),
            tags("Three", "Beatles"),
        ];
        let options = CleanupOptions {
            capitalization: true,
            feat_style: FeatStyle::Artist,
            unify_artists: true,
        };
        cleanup(&mut list, &options, &["The Beatles".into()]);
        assert_eq!(list[0].title, "One Day");
        assert_eq!(list[1].title, "Two");
        assert_eq!(list[1].artist, "The Beatles feat. Yoko");
        assert!(list.iter().all(|t| t.album_artist == "The Beatles"));
        assert_eq!(
            known_spelling("beatles", &["The Beatles".into()]),
            Some("The Beatles".into())
        );
        assert_eq!(known_spelling("The Beatles", &["The Beatles".into()]), None);
        assert_eq!(known_spelling("Queen", &["The Beatles".into()]), None);
    }
}
