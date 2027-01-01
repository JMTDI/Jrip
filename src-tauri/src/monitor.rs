//! Watches the drives and looks up each newly inserted disc.

use std::sync::Arc;
use std::time::Duration;

use jrip_core::audiobook::DiscState;
use jrip_core::disc::DriveStatus;
use jrip_core::metadata::rejoice;
use jrip_core::model::AlbumMetadata;

use crate::jobs;
use crate::state::{App, Disc, Guard, Slot};

const POLL: Duration = Duration::from_millis(1500);

pub fn spawn(app: Arc<App>) {
    let _ = std::thread::Builder::new()
        .name("drive-monitor".into())
        .spawn(move || {
            let mut tick = 0u32;
            loop {
                // macOS only lists drives that hold media, so list on every pass there.
                let list = cfg!(target_os = "macos") || tick.is_multiple_of(4);
                poll(&app, list);
                tick = tick.wrapping_add(1);
                std::thread::sleep(POLL);
            }
        });
}

fn refresh_list(app: &App) -> bool {
    let Some(provider) = &app.provider else {
        return false;
    };
    let list = match provider.drives() {
        Ok(list) => list,
        Err(e) => {
            app.notice(e.to_string());
            return false;
        }
    };
    let mut drives = app.drives.guard();
    let before = drives.len();
    drives.retain(|id, slot| slot.job.is_some() || list.iter().any(|d| &d.id == id));
    let mut changed = drives.len() != before;
    for info in list {
        if !drives.contains_key(&info.id) {
            drives.insert(info.id.clone(), Slot::new(info));
            changed = true;
        }
    }
    changed
}

fn poll(app: &Arc<App>, list: bool) {
    let mut changed = list && refresh_list(app);
    let Ok(provider) = app.provider() else {
        return;
    };
    let idle: Vec<String> = app
        .drives
        .guard()
        .iter()
        .filter(|(_, s)| s.job.is_none())
        .map(|(id, _)| id.clone())
        .collect();
    for id in idle {
        let status = provider.status(&id);
        let read = {
            let mut drives = app.drives.guard();
            let Some(slot) = drives.get_mut(&id).filter(|s| s.job.is_none()) else {
                continue;
            };
            changed |= slot.status != status;
            slot.status = status;
            match status {
                DriveStatus::Ready | DriveStatus::Unknown => slot.disc.is_none() && !slot.failed,
                DriveStatus::NoDisc | DriveStatus::TrayOpen => {
                    if slot.disc.is_some() || slot.failed {
                        slot.disc = None;
                        slot.failed = false;
                        slot.error = None;
                        changed = true;
                    }
                    false
                }
                DriveStatus::NotReady => false,
            }
        };
        if read {
            changed |= read_disc(app, &id);
        }
    }
    if changed {
        app.emit_drives();
    }
}

fn read_disc(app: &Arc<App>, drive: &str) -> bool {
    let Ok(provider) = app.provider() else {
        return false;
    };
    let result = provider.read_disc(drive);
    let settings = app.settings();
    let generation = app.next_number();
    {
        let mut drives = app.drives.guard();
        let Some(slot) = drives.get_mut(drive).filter(|s| s.job.is_none()) else {
            return false;
        };
        match result {
            Ok(info) => {
                let mut metadata = AlbumMetadata::from_disc(&info);
                metadata.apply_cleanup(settings.fix_capitalization, settings.feat_style);
                slot.error = None;
                slot.last = None;
                slot.disc = Some(Disc {
                    disc_id: info.disc_id(),
                    info,
                    generation,
                    revision: generation,
                    identifying: true,
                    matches: Vec::new(),
                    selected: None,
                    metadata,
                    cover: None,
                    own_cover: false,
                    errors: Vec::new(),
                    duplicates: Vec::new(),
                    book: None,
                });
            }
            // Without status reporting, an empty drive is not an error.
            Err(jrip_core::Error::NoDisc) if slot.status == DriveStatus::Unknown => return false,
            Err(e) => {
                slot.failed = true;
                slot.error = Some(e.to_string());
                return true;
            }
        }
    }
    let app = app.clone();
    let drive = drive.to_string();
    std::thread::spawn(move || identify(&app, &drive, generation));
    true
}

/// Applies `change` to the disc in `drive` if it is still the same one.
fn update(app: &App, drive: &str, generation: u64, change: impl FnOnce(&mut Disc)) -> bool {
    match app
        .drives
        .guard()
        .get_mut(drive)
        .and_then(|s| s.disc.as_mut())
        .filter(|d| d.generation == generation)
    {
        Some(disc) => {
            change(disc);
            true
        }
        None => false,
    }
}

fn identify(app: &Arc<App>, drive: &str, generation: u64) {
    let settings = app.settings();
    let Some(info) = app
        .drives
        .guard()
        .get(drive)
        .and_then(|s| s.disc.as_ref())
        .map(|d| d.info.clone())
    else {
        return;
    };
    let mut result = app.metadata.identify(&info, &settings);
    if settings.unify_artists {
        let known = app.library.guard().artists();
        result.metadata.use_known_spellings(&known);
    }
    let chosen = result.selected.and_then(|i| result.matches.get(i)).cloned();
    let revision = app.next_number();
    let current = update(app, drive, generation, |disc| {
        disc.matches = result.matches;
        disc.selected = result.selected;
        disc.metadata = result.metadata;
        disc.errors = result.errors;
        disc.revision = revision;
        disc.identifying = chosen.is_some();
    });
    if !current {
        return;
    }
    app.refresh_hints(drive);
    app.emit_drives();

    if let Some(chosen) = chosen {
        let cover = app.metadata.cover(&chosen, &settings);
        update(app, drive, generation, |disc| {
            disc.identifying = false;
            match cover {
                // Keep a cover the user added while this one was downloading.
                Ok(cover) if disc.cover.is_none() => disc.cover = cover,
                Ok(_) => {}
                Err(e) => disc.report(e),
            }
        });
        app.emit_drives();
    }
    auto_rip(app, drive, generation);
}

fn auto_rip(app: &Arc<App>, drive: &str, generation: u64) {
    let settings = app.settings();
    if !settings.auto_rip {
        return;
    }
    let Some((audio, metadata, duplicate, book)) = app
        .drives
        .guard()
        .get(drive)
        .and_then(|s| s.disc.as_ref())
        .filter(|d| d.generation == generation)
        .map(|d| {
            (
                d.info.toc.audio_track_numbers(),
                d.metadata.clone(),
                !d.duplicates.is_empty(),
                d.book.clone(),
            )
        })
    else {
        return;
    };
    let started = match book {
        Some(book) if book.state != DiscState::Repeated => {
            jobs::start_book(app, drive, &book.id, book.disc_number)
        }
        Some(_) => return,
        None if duplicate => {
            app.notice("Auto-rip skipped: this disc is already in your library.");
            return;
        }
        None => {
            let skipped = rejoice::skipped(&metadata, &settings);
            // An empty list rips every track.
            let tracks: Vec<u8> = if skipped.is_empty() {
                Vec::new()
            } else {
                audio
                    .into_iter()
                    .filter(|n| skipped.iter().all(|s| s.number != *n))
                    .collect()
            };
            if tracks.is_empty() && !skipped.is_empty() {
                app.notice(
                    "Auto-rip skipped: your Rejoice Music filters leave out every track on this disc.",
                );
                return;
            }
            jobs::start_music(app, drive, metadata, tracks)
        }
    };
    if let Err(e) = started {
        app.notice(e);
    }
}
