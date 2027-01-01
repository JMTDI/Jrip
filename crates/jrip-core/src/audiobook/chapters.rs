//! Pure operations on a book's chapter list.

use serde::{Deserialize, Serialize};

use crate::error::{Error, Result};

/// A range of samples inside one ripped track.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub disc: u32,
    pub track: u8,
    pub start: u64,
    pub end: u64,
}

impl Segment {
    pub fn len(&self) -> u64 {
        self.end.saturating_sub(self.start)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Reading order.
    fn key(&self) -> (u32, u8, u64) {
        (self.disc, self.track, self.start)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Chapter {
    pub title: String,
    pub segments: Vec<Segment>,
}

impl Chapter {
    pub fn len(&self) -> u64 {
        self.segments.iter().map(Segment::len).sum()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn contains_track(&self, disc: u32, track: u8) -> bool {
        self.segments
            .iter()
            .any(|s| s.disc == disc && s.track == track)
    }
}

pub fn default_title(number: usize) -> String {
    format!("Chapter {number}")
}

fn is_default_title(title: &str) -> bool {
    title
        .strip_prefix("Chapter ")
        .is_some_and(|n| n.parse::<usize>().is_ok())
}

/// Keeps automatic "Chapter N" titles in order after edits.
pub fn renumber(chapters: &mut [Chapter]) {
    for (i, chapter) in chapters.iter_mut().enumerate() {
        if is_default_title(&chapter.title) {
            chapter.title = default_title(i + 1);
        }
    }
}

/// Joins adjacent segments of the same track.
fn coalesce(segments: &mut Vec<Segment>) {
    let mut out: Vec<Segment> = Vec::with_capacity(segments.len());
    for s in segments.drain(..) {
        match out.last_mut() {
            Some(last) if last.disc == s.disc && last.track == s.track && last.end == s.start => {
                last.end = s.end;
            }
            _ => out.push(s),
        }
    }
    *segments = out;
}

/// Adds a chapter for a newly ripped track, keeping disc and track order.
pub fn insert_track(chapters: &mut Vec<Chapter>, disc: u32, track: u8, samples: u64) {
    if samples == 0 || chapters.iter().any(|c| c.contains_track(disc, track)) {
        return;
    }
    let segment = Segment {
        disc,
        track,
        start: 0,
        end: samples,
    };
    let at = chapters
        .iter()
        .position(|c| c.segments.first().is_some_and(|s| s.key() > segment.key()))
        .unwrap_or(chapters.len());
    chapters.insert(
        at,
        Chapter {
            title: default_title(at + 1),
            segments: vec![segment],
        },
    );
    renumber(chapters);
}

fn check(chapters: &[Chapter], index: usize) -> Result<()> {
    if index < chapters.len() {
        Ok(())
    } else {
        Err(Error::other("That chapter does not exist"))
    }
}

/// Joins a chapter with the one after it.
pub fn merge(chapters: &mut Vec<Chapter>, index: usize) -> Result<()> {
    check(chapters, index + 1)?;
    let next = chapters.remove(index + 1);
    let chapter = &mut chapters[index];
    if is_default_title(&chapter.title) && !is_default_title(&next.title) {
        chapter.title = next.title;
    }
    chapter.segments.extend(next.segments);
    coalesce(&mut chapter.segments);
    renumber(chapters);
    Ok(())
}

/// Splits at `positions` (samples from the start of the chapter).
pub fn split(chapters: &mut Vec<Chapter>, index: usize, positions: &[u64]) -> Result<()> {
    check(chapters, index)?;
    let length = chapters[index].len();
    let mut positions: Vec<u64> = positions
        .iter()
        .copied()
        .filter(|&p| p > 0 && p < length)
        .collect();
    positions.sort_unstable();
    positions.dedup();
    if positions.is_empty() {
        return Err(Error::other("The split point is outside the chapter"));
    }
    let title = chapters[index].title.clone();
    let mut parts: Vec<Vec<Segment>> = vec![Vec::new()];
    let mut offset = 0;
    let mut cuts = positions.into_iter().peekable();
    for mut segment in chapters[index].segments.clone() {
        while let Some(&cut) = cuts.peek()
            && cut < offset + segment.len()
        {
            let at = segment.start + (cut - offset);
            if at > segment.start {
                parts
                    .last_mut()
                    .expect("never empty")
                    .push(Segment { end: at, ..segment });
                offset = cut;
                segment.start = at;
            }
            parts.push(Vec::new());
            cuts.next();
        }
        offset += segment.len();
        parts.last_mut().expect("never empty").push(segment);
    }
    let new = parts
        .into_iter()
        .filter(|p| !p.is_empty())
        .enumerate()
        .map(|(i, segments)| Chapter {
            title: if i == 0 || is_default_title(&title) {
                title.clone()
            } else {
                format!("{title} ({})", i + 1)
            },
            segments,
        });
    chapters.splice(index..=index, new.collect::<Vec<_>>());
    renumber(chapters);
    Ok(())
}

pub fn rename(chapters: &mut [Chapter], index: usize, title: &str) -> Result<()> {
    check(chapters, index)?;
    let title = title.trim();
    chapters[index].title = if title.is_empty() {
        default_title(index + 1)
    } else {
        title.to_string()
    };
    Ok(())
}

/// Every segment in reading order as one long chapter.
pub fn whole(chapters: &[Chapter]) -> Chapter {
    let mut segments: Vec<Segment> = chapters
        .iter()
        .flat_map(|c| c.segments.iter().copied())
        .collect();
    segments.sort_by_key(Segment::key);
    coalesce(&mut segments);
    Chapter {
        title: default_title(1),
        segments,
    }
}

/// Split points in the middle of each silence, leaving no chapter shorter than
/// `min_samples`.
pub fn cuts_from_silences(
    silences: &[std::ops::Range<u64>],
    length: u64,
    min_samples: u64,
) -> Vec<u64> {
    let mut cuts = Vec::new();
    let mut last = 0;
    for s in silences {
        let middle = s.start + (s.end - s.start) / 2;
        if middle >= last + min_samples && middle + min_samples <= length {
            cuts.push(middle);
            last = middle;
        }
    }
    cuts
}

/// Drops a disc's audio from every chapter.
pub fn remove_disc(chapters: &mut Vec<Chapter>, disc: u32) {
    for chapter in chapters.iter_mut() {
        chapter.segments.retain(|s| s.disc != disc);
    }
    chapters.retain(|c| !c.segments.is_empty());
    renumber(chapters);
}

/// The index of the chapter that ends disc `disc` and continues on the next.
pub fn disc_boundary(chapters: &[Chapter], disc: u32) -> Option<usize> {
    chapters.windows(2).position(|pair| {
        pair[0].segments.last().is_some_and(|s| s.disc == disc)
            && pair[1].segments.first().is_some_and(|s| s.disc > disc)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book() -> Vec<Chapter> {
        let mut chapters = Vec::new();
        for (disc, track) in [(1, 1), (1, 2), (2, 1), (2, 2)] {
            insert_track(&mut chapters, disc, track, 1000);
        }
        chapters
    }

    fn lengths(chapters: &[Chapter]) -> Vec<u64> {
        chapters.iter().map(Chapter::len).collect()
    }

    #[test]
    fn tracks_are_inserted_in_disc_order() {
        let mut chapters = Vec::new();
        insert_track(&mut chapters, 2, 1, 10);
        insert_track(&mut chapters, 1, 1, 20);
        insert_track(&mut chapters, 1, 1, 20);
        assert_eq!(lengths(&chapters), [20, 10]);
        assert_eq!(chapters[0].title, "Chapter 1");
        assert_eq!(chapters[1].title, "Chapter 2");
    }

    #[test]
    fn merge_split_and_rename() {
        let mut chapters = book();
        merge(&mut chapters, 1).unwrap();
        assert_eq!(lengths(&chapters), [1000, 2000, 1000]);
        assert_eq!(chapters[2].title, "Chapter 3");
        assert_eq!(disc_boundary(&chapters, 1), None);

        split(&mut chapters, 1, &[250]).unwrap();
        assert_eq!(lengths(&chapters), [1000, 250, 1750, 1000]);
        assert_eq!(chapters[2].segments.len(), 2);

        rename(&mut chapters, 2, "The Island").unwrap();
        split(&mut chapters, 2, &[750, 1000]).unwrap();
        assert_eq!(chapters[2].title, "The Island");
        assert_eq!(chapters[3].title, "The Island (2)");
        assert_eq!(
            chapters[3].segments,
            [Segment {
                disc: 2,
                track: 1,
                start: 0,
                end: 250
            }]
        );
        assert!(split(&mut chapters, 0, &[1000]).is_err());
        assert!(merge(&mut chapters, 99).is_err());

        let all = whole(&chapters);
        assert_eq!(all.len(), 4000);
        assert_eq!(all.segments.len(), 4);
    }

    #[test]
    fn disc_boundaries_and_silence_cuts() {
        let chapters = book();
        assert_eq!(disc_boundary(&chapters, 1), Some(1));
        assert_eq!(disc_boundary(&chapters, 2), None);
        let cuts = cuts_from_silences(&[0..20, 190..210, 220..240, 980..1000], 1000, 100);
        assert_eq!(cuts, [200]);
    }
}
