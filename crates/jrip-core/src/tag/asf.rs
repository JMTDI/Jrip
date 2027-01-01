//! Minimal ASF (WMA) tag reading and writing; lofty does not support ASF.

use std::path::Path;

use super::{Cover, FileInfo, Tags, leading_number};

type Guid = [u8; 16];

const fn guid(a: u32, b: u16, c: u16, d: [u8; 8]) -> Guid {
    let a = a.to_le_bytes();
    let b = b.to_le_bytes();
    let c = c.to_le_bytes();
    [
        a[0], a[1], a[2], a[3], b[0], b[1], c[0], c[1], d[0], d[1], d[2], d[3], d[4], d[5], d[6],
        d[7],
    ]
}

const HEADER: Guid = guid(
    0x75B22630,
    0x668E,
    0x11CF,
    [0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C],
);
const FILE_PROPERTIES: Guid = guid(
    0x8CABDCA1,
    0xA947,
    0x11CF,
    [0x8E, 0xE4, 0, 0xC0, 0x0C, 0x20, 0x53, 0x65],
);
const CONTENT_DESCRIPTION: Guid = guid(
    0x75B22633,
    0x668E,
    0x11CF,
    [0xA6, 0xD9, 0, 0xAA, 0, 0x62, 0xCE, 0x6C],
);
const EXTENDED_CONTENT: Guid = guid(
    0xD2D0A440,
    0xE307,
    0x11D2,
    [0x97, 0xF0, 0, 0xA0, 0xC9, 0x5E, 0xA8, 0x50],
);
const HEADER_EXTENSION: Guid = guid(
    0x5FBF03B5,
    0xA92E,
    0x11CF,
    [0x8E, 0xE3, 0, 0xC0, 0x0C, 0x20, 0x53, 0x65],
);
const RESERVED_1: Guid = guid(
    0xABD3D211,
    0xA9BA,
    0x11CF,
    [0x8E, 0xE6, 0, 0xC0, 0x0C, 0x20, 0x53, 0x65],
);
const METADATA_LIBRARY: Guid = guid(
    0x44231C94,
    0x9498,
    0x49D1,
    [0xA1, 0x41, 0x1D, 0x13, 0x4E, 0x45, 0x70, 0x54],
);

const TYPE_STRING: u16 = 0;
const TYPE_BYTES: u16 = 1;
const TYPE_BOOL: u16 = 2;

const MANAGED: [&str; 13] = [
    "TotalTracks",
    "WM/AlbumTitle",
    "WM/AlbumArtist",
    "WM/TrackNumber",
    "WM/PartOfSet",
    "WM/Year",
    "WM/Genre",
    "WM/Composer",
    "WM/ISRC",
    "WM/IsCompilation",
    "MusicBrainz/Album Id",
    "MusicBrainz/Track Id",
    "WM/Picture",
];

#[derive(Debug, Clone, PartialEq)]
struct Attribute {
    name: String,
    kind: u16,
    value: Vec<u8>,
}

impl Attribute {
    fn text(name: &str, value: &str) -> Self {
        Attribute {
            name: name.into(),
            kind: TYPE_STRING,
            value: utf16(value),
        }
    }
}

struct Object {
    id: Guid,
    data: Vec<u8>,
}

impl Object {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.id);
        out.extend_from_slice(&(self.data.len() as u64 + 24).to_le_bytes());
        out.extend_from_slice(&self.data);
    }
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn bytes(&mut self, n: usize) -> Result<&'a [u8], String> {
        if n > self.0.len() {
            return Err("truncated ASF data".into());
        }
        let (head, tail) = self.0.split_at(n);
        self.0 = tail;
        Ok(head)
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(u16::from_le_bytes(
            self.bytes(2)?.try_into().expect("two bytes"),
        ))
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(u32::from_le_bytes(
            self.bytes(4)?.try_into().expect("four bytes"),
        ))
    }

    fn objects(&mut self) -> Result<Vec<Object>, String> {
        let mut objects = Vec::new();
        while self.0.len() >= 24 {
            let id: Guid = self.bytes(16)?.try_into().expect("sixteen bytes");
            let size = u64::from_le_bytes(self.bytes(8)?.try_into().expect("eight bytes"));
            let body = usize::try_from(size)
                .ok()
                .and_then(|s| s.checked_sub(24))
                .ok_or("invalid ASF object size")?;
            objects.push(Object {
                id,
                data: self.bytes(body)?.to_vec(),
            });
        }
        Ok(objects)
    }
}

fn utf16(s: &str) -> Vec<u8> {
    s.encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect()
}

fn from_utf16(data: &[u8]) -> String {
    let units = data
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| u16::from_le_bytes(c))
        .take_while(|&u| u != 0);
    char::decode_utf16(units)
        .map(|c| c.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

struct Header {
    objects: Vec<Object>,
    /// Size of the header object in the original file.
    size: usize,
}

fn parse(file: &[u8]) -> Result<Header, String> {
    let mut r = Reader(file);
    if r.bytes(16)? != HEADER {
        return Err("not an ASF file".into());
    }
    let size = u64::from_le_bytes(r.bytes(8)?.try_into().expect("eight bytes")) as usize;
    if size < 30 || size > file.len() {
        return Err("invalid ASF header".into());
    }
    let mut body = Reader(&file[30..size]);
    Ok(Header {
        objects: body.objects()?,
        size,
    })
}

fn parse_extended(data: &[u8]) -> Result<Vec<Attribute>, String> {
    let mut r = Reader(data);
    (0..r.u16()?)
        .map(|_| {
            let n = usize::from(r.u16()?);
            let name = from_utf16(r.bytes(n)?);
            let kind = r.u16()?;
            let n = usize::from(r.u16()?);
            Ok(Attribute {
                name,
                kind,
                value: r.bytes(n)?.to_vec(),
            })
        })
        .collect()
}

fn write_extended(attributes: &[Attribute]) -> Vec<u8> {
    let mut out = (attributes.len() as u16).to_le_bytes().to_vec();
    for a in attributes {
        let name = utf16(&a.name);
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&name);
        out.extend_from_slice(&a.kind.to_le_bytes());
        out.extend_from_slice(&(a.value.len() as u16).to_le_bytes());
        out.extend_from_slice(&a.value);
    }
    out
}

fn parse_library(data: &[u8]) -> Result<Vec<Attribute>, String> {
    let mut r = Reader(data);
    (0..r.u16()?)
        .map(|_| {
            r.u16()?; // language
            r.u16()?; // stream
            let name_len = usize::from(r.u16()?);
            let kind = r.u16()?;
            let data_len = r.u32()? as usize;
            let name = from_utf16(r.bytes(name_len)?);
            Ok(Attribute {
                name,
                kind,
                value: r.bytes(data_len)?.to_vec(),
            })
        })
        .collect()
}

fn write_library(attributes: &[Attribute]) -> Vec<u8> {
    let mut out = (attributes.len() as u16).to_le_bytes().to_vec();
    for a in attributes {
        let name = utf16(&a.name);
        out.extend_from_slice(&[0; 4]);
        out.extend_from_slice(&(name.len() as u16).to_le_bytes());
        out.extend_from_slice(&a.kind.to_le_bytes());
        out.extend_from_slice(&(a.value.len() as u32).to_le_bytes());
        out.extend_from_slice(&name);
        out.extend_from_slice(&a.value);
    }
    out
}

/// Child objects of a header extension object.
fn extension_children(data: &[u8]) -> Result<Vec<Object>, String> {
    let mut r = Reader(data);
    r.bytes(18)?;
    let n = r.u32()? as usize;
    Reader(r.bytes(n)?).objects()
}

fn header_extension(children: &[Object]) -> Object {
    let mut body = Vec::new();
    for child in children {
        child.write(&mut body);
    }
    let mut data = RESERVED_1.to_vec();
    data.extend_from_slice(&6u16.to_le_bytes());
    data.extend_from_slice(&(body.len() as u32).to_le_bytes());
    data.extend_from_slice(&body);
    Object {
        id: HEADER_EXTENSION,
        data,
    }
}

fn picture_value(cover: &Cover) -> Vec<u8> {
    let mut v = vec![3]; // front cover
    v.extend_from_slice(&(cover.data.len() as u32).to_le_bytes());
    v.extend_from_slice(&utf16(cover.mime));
    v.extend_from_slice(&utf16(""));
    v.extend_from_slice(&cover.data);
    v
}

fn parse_picture(value: &[u8]) -> Option<Cover> {
    let len = u32::from_le_bytes(value.get(1..5)?.try_into().ok()?) as usize;
    let data = value.get(value.len().checked_sub(len)?..)?;
    Cover::from_bytes(data.to_vec())
}

fn attributes(tags: &Tags) -> Vec<Attribute> {
    let number = |v: Option<u32>| v.map(|v| v.to_string()).unwrap_or_default();
    let disc = match (tags.disc, tags.disc_total) {
        (Some(d), Some(t)) => format!("{d}/{t}"),
        (d, _) => number(d),
    };
    let mut list: Vec<Attribute> = [
        ("WM/AlbumTitle", tags.album.clone()),
        ("WM/AlbumArtist", tags.album_artist.clone()),
        ("WM/TrackNumber", number(tags.track)),
        ("TotalTracks", number(tags.track_total)),
        ("WM/PartOfSet", disc),
        ("WM/Year", number(tags.year)),
        ("WM/Genre", tags.genre.clone()),
        ("WM/Composer", tags.composer.clone()),
        ("WM/ISRC", tags.isrc.clone()),
        ("MusicBrainz/Album Id", tags.musicbrainz_release.clone()),
        ("MusicBrainz/Track Id", tags.musicbrainz_recording.clone()),
    ]
    .into_iter()
    .filter(|(_, v)| !v.is_empty())
    .map(|(n, v)| Attribute::text(n, &v))
    .collect();
    if tags.compilation {
        list.push(Attribute {
            name: "WM/IsCompilation".into(),
            kind: TYPE_BOOL,
            value: 1u32.to_le_bytes().to_vec(),
        });
    }
    list
}

pub fn write(path: &Path, tags: &Tags, cover: Option<&Cover>) -> Result<(), String> {
    let file = std::fs::read(path).map_err(|e| e.to_string())?;
    let header = parse(&file)?;
    let mut objects = header.objects;

    let mut extended = Vec::new();
    let mut library = Vec::new();
    let mut extension_objects = Vec::new();
    for object in &objects {
        if object.id == EXTENDED_CONTENT {
            extended = parse_extended(&object.data)?;
        } else if object.id == HEADER_EXTENSION {
            for child in extension_children(&object.data)? {
                if child.id == METADATA_LIBRARY {
                    library = parse_library(&child.data)?;
                } else {
                    extension_objects.push(child);
                }
            }
        }
    }
    let replaced = |a: &Attribute| {
        MANAGED.contains(&a.name.as_str()) && (a.name != "WM/Picture" || cover.is_some())
    };
    extended.retain(|a| !replaced(a));
    library.retain(|a| !replaced(a));
    extended.extend(attributes(tags));
    if let Some(cover) = cover {
        library.push(Attribute {
            name: "WM/Picture".into(),
            kind: TYPE_BYTES,
            value: picture_value(cover),
        });
    }

    objects.retain(|o| ![CONTENT_DESCRIPTION, EXTENDED_CONTENT, HEADER_EXTENSION].contains(&o.id));
    let strings = [&tags.title, &tags.artist, "", &tags.comment, ""].map(utf16);
    let mut content = Vec::new();
    for s in &strings {
        content.extend_from_slice(&(s.len() as u16).to_le_bytes());
    }
    for s in &strings {
        content.extend_from_slice(s);
    }
    objects.push(Object {
        id: CONTENT_DESCRIPTION,
        data: content,
    });
    objects.push(Object {
        id: EXTENDED_CONTENT,
        data: write_extended(&extended),
    });
    if !library.is_empty() {
        extension_objects.push(Object {
            id: METADATA_LIBRARY,
            data: write_library(&library),
        });
    }
    objects.push(header_extension(&extension_objects));

    let mut body = Vec::new();
    for object in &objects {
        object.write(&mut body);
    }
    let header_size = 30 + body.len();
    let file_size = (header_size + file.len() - header.size) as u64;
    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(&HEADER);
    out.extend_from_slice(&(header_size as u64).to_le_bytes());
    out.extend_from_slice(&(objects.len() as u32).to_le_bytes());
    out.extend_from_slice(&[1, 2]);
    out.extend_from_slice(&body);
    out.extend_from_slice(&file[header.size..]);

    // The File Properties object stores the total file size after a 16-byte file id.
    let mut offset = 30;
    for object in &objects {
        if object.id == FILE_PROPERTIES && object.data.len() >= 24 {
            let at = offset + 24 + 16;
            out[at..at + 8].copy_from_slice(&file_size.to_le_bytes());
        }
        offset += 24 + object.data.len();
    }

    let temp = path.with_extension("wma.part");
    std::fs::write(&temp, out).map_err(|e| e.to_string())?;
    std::fs::rename(&temp, path).map_err(|e| e.to_string())
}

pub fn read(path: &Path) -> Result<FileInfo, String> {
    let file = std::fs::read(path).map_err(|e| e.to_string())?;
    let header = parse(&file)?;
    let mut info = FileInfo::default();
    let mut list = Vec::new();
    for object in &header.objects {
        if object.id == CONTENT_DESCRIPTION {
            let mut r = Reader(&object.data);
            let lengths = [r.u16()?, r.u16()?, r.u16()?, r.u16()?, r.u16()?];
            let mut values = Vec::new();
            for len in lengths {
                values.push(from_utf16(r.bytes(usize::from(len))?));
            }
            info.tags.title = values[0].clone();
            info.tags.artist = values[1].clone();
            info.tags.comment = values[3].clone();
        } else if object.id == EXTENDED_CONTENT {
            list.extend(parse_extended(&object.data)?);
        } else if object.id == HEADER_EXTENSION {
            for child in extension_children(&object.data)? {
                if child.id == METADATA_LIBRARY {
                    list.extend(parse_library(&child.data)?);
                }
            }
        } else if object.id == FILE_PROPERTIES && object.data.len() >= 64 {
            // Play duration in 100 ns units, minus the preroll in milliseconds.
            let u = |at: usize| {
                u64::from_le_bytes(object.data[at..at + 8].try_into().expect("eight bytes"))
            };
            let seconds = u(40) as f64 / 1e7 - u(56) as f64 / 1e3;
            info.duration_seconds = seconds.max(0.0);
        }
    }
    for a in list {
        let text = || from_utf16(&a.value);
        let tags = &mut info.tags;
        match a.name.as_str() {
            "WM/AlbumTitle" => tags.album = text(),
            "WM/AlbumArtist" => tags.album_artist = text(),
            "WM/TrackNumber" => tags.track = leading_number(&text()),
            "TotalTracks" => tags.track_total = leading_number(&text()),
            "WM/PartOfSet" => {
                let value = text();
                tags.disc = leading_number(&value);
                tags.disc_total = value.split_once('/').and_then(|(_, t)| leading_number(t));
            }
            "WM/Year" => tags.year = leading_number(&text()),
            "WM/Genre" => tags.genre = text(),
            "WM/Composer" => tags.composer = text(),
            "WM/ISRC" => tags.isrc = text(),
            "WM/IsCompilation" => tags.compilation = a.value.first() == Some(&1),
            "MusicBrainz/Album Id" => tags.musicbrainz_release = text(),
            "MusicBrainz/Track Id" => tags.musicbrainz_recording = text(),
            "WM/Picture" => info.cover = parse_picture(&a.value),
            _ => {}
        }
    }
    Ok(info)
}
