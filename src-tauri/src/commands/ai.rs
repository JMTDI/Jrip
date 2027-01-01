//! Reading a track list from photos of the disc.

use jrip_core::metadata::vision::{self, Endpoint};
use jrip_core::model::AlbumMetadata;
use jrip_core::settings::Settings;
use serde::Serialize;

use super::{Shared, blocking, text};
use crate::state::Guard;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PhotoResult {
    metadata: AlbumMetadata,
    notes: Vec<String>,
    model: String,
    /// The cover shown belongs to another release and should go.
    drop_cover: bool,
}

/// `images` are `data:` URLs; `metadata` is the draft the result is merged into.
#[tauri::command]
pub async fn read_photos(
    app: Shared<'_>,
    drive: String,
    metadata: AlbumMetadata,
    images: Vec<String>,
) -> Result<PhotoResult, String> {
    let app = app.inner().clone();
    blocking(move || {
        let (disc, matched_cover): (Vec<(u8, f64)>, bool) = app
            .drives
            .guard()
            .get(&drive)
            .and_then(|s| s.disc.as_ref())
            .map(|d| {
                let toc = &d.info.toc;
                let tracks = toc
                    .audio_track_numbers()
                    .into_iter()
                    .map(|n| (n, toc.track_seconds(n)))
                    .collect();
                (tracks, d.cover.is_some() && !d.own_cover)
            })
            .ok_or("There is no disc in this drive")?;
        let settings = app.settings();
        let endpoint = Endpoint::from_settings(&settings).map_err(text)?;
        let (listing, model) = vision::read_photos(&endpoint, &images, &disc).map_err(text)?;
        let drop_cover = matched_cover && vision::shows_other_release(&listing, &metadata);
        let (mut metadata, mut notes) = vision::apply(&listing, &metadata, &disc, &settings);
        if drop_cover {
            notes.push(
                "This is another album than the one matched, so its cover art will be removed. \
                 You can drop the right cover onto it."
                    .into(),
            );
        }
        if settings.unify_artists {
            metadata.use_known_spellings(&app.library.guard().artists());
        }
        Ok(PhotoResult {
            metadata,
            notes,
            model,
            drop_cover,
        })
    })
    .await
}

/// The models of the service chosen in `settings`, which need not be saved yet.
#[tauri::command]
pub async fn ai_models(settings: Settings) -> Result<Vec<String>, String> {
    blocking(move || {
        let endpoint = Endpoint::from_settings(&settings).map_err(text)?;
        vision::list_models(&endpoint).map_err(text)
    })
    .await
}
