//! A three-disc audiobook with the mock drive and a real FFmpeg: disc checks,
//! resume, chapters, joining across discs, preview and export.

use std::path::Path;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};

use jrip_core::audiobook::analyze::LoudnessMeter;
use jrip_core::audiobook::{
    BookInfo, BookOutput, BookProject, BookRipContext, BookStore, ChapterOp, DiscHints, DiscState,
    ExportContext, apply_chapter_op, check_disc, export, preview, rip_disc,
};
use jrip_core::disc::mock::{MockDisc, MockDriveProvider};
use jrip_core::disc::{DriveProvider, DriveStatus, SECTORS_PER_SECOND};
use jrip_core::encode::Ffmpeg;
use jrip_core::error::Error;
use jrip_core::rip::{RipEvent, TrackStatus};
use jrip_core::settings::Settings;
use jrip_core::tag;

fn ffmpeg() -> Option<Ffmpeg> {
    // `locate` falls back to a system FFmpeg, which would hide a broken JRIP_FFMPEG.
    if let Some(path) = std::env::var_os("JRIP_FFMPEG") {
        let ffmpeg = Ffmpeg::new(path);
        ffmpeg.version().expect("JRIP_FFMPEG does not run");
        return Some(ffmpeg);
    }
    match Ffmpeg::locate(None, &[]) {
        Ok(f) => Some(f),
        Err(e) => {
            eprintln!("skipping: {e}");
            None
        }
    }
}

/// Two 20-second tracks; disc 2 carries on mid-sentence from disc 1.
fn disc(n: u32) -> MockDisc {
    let seconds = 20 * SECTORS_PER_SECOND;
    let mut disc = MockDisc::new(&[seconds, seconds + n], u64::from(n)).with_cdtext(
        &format!("Treasure Island (Disc {n})"),
        "Robert Louis Stevenson",
        &["Track 1", "Track 2"],
    );
    if n != 2 {
        disc = disc.with_silence(1, 0.0, 2.5);
    }
    disc.with_silence(2, 10.0, 2.5)
}

struct Book {
    _dir: tempfile::TempDir,
    books: BookStore,
    drives: MockDriveProvider,
    settings: Settings,
    ffmpeg: Ffmpeg,
    project: BookProject,
}

impl Book {
    fn new(ffmpeg: Ffmpeg) -> Self {
        let dir = tempfile::tempdir().unwrap();
        let books = BookStore::new(dir.path().join("books"));
        let project = books
            .create(BookInfo {
                title: "Treasure Island".into(),
                author: "Robert Louis Stevenson".into(),
                narrator: "Alex Reader".into(),
                disc_total: 3,
                ..BookInfo::default()
            })
            .unwrap();
        Book {
            drives: MockDriveProvider::new().with_drive("d", Some(disc(1))),
            settings: Settings {
                target_lufs: -23.0,
                ..Settings::default()
            },
            _dir: dir,
            books,
            ffmpeg,
            project,
        }
    }

    fn out(&self) -> std::path::PathBuf {
        self._dir.path().join("out")
    }

    fn check(&self, disc: &MockDisc) -> jrip_core::audiobook::DiscCheck {
        let hints = DiscHints {
            title: disc.info.cdtext.as_ref().and_then(|c| c.title.clone()),
            ..DiscHints::default()
        };
        check_disc(&self.project, &disc.info, &hints)
    }

    fn rip(
        &mut self,
        number: u32,
        cancel_at_track: Option<u8>,
    ) -> Result<jrip_core::audiobook::DiscResult, Error> {
        let cancel = AtomicBool::new(false);
        let context = BookRipContext {
            settings: &self.settings,
            books: &self.books,
            ffmpeg: &self.ffmpeg,
            database: None,
        };
        rip_disc(
            &self.drives,
            "d",
            &mut self.project,
            number,
            &context,
            &cancel,
            &mut |event| {
                if let RipEvent::Progress { track, .. } = event
                    && Some(track) == cancel_at_track
                {
                    cancel.store(true, Ordering::Relaxed);
                }
            },
        )
    }

    fn insert_and_rip(&mut self, number: u32) {
        self.drives.insert("d", disc(number));
        self.rip(number, None).unwrap();
    }

    fn op(&mut self, op: ChapterOp) -> Result<(), Error> {
        apply_chapter_op(
            &self.books,
            &mut self.project,
            &self.ffmpeg,
            &self.settings,
            op,
        )
    }

    fn lengths(&self) -> Vec<u64> {
        self.project
            .chapters
            .iter()
            .map(|c| (c.len() + 22_050) / 44_100)
            .collect()
    }

    fn export(&mut self) -> jrip_core::audiobook::ExportResult {
        let output_dir = self.out();
        let context = ExportContext {
            settings: &self.settings,
            output_dir: &output_dir,
            ffmpeg: &self.ffmpeg,
        };
        let mut last = 0.0;
        let result = export(
            &self.books,
            &mut self.project,
            &context,
            &AtomicBool::new(false),
            &mut |p| {
                assert!(p >= last);
                last = p;
            },
        )
        .unwrap();
        assert!((last - 1.0).abs() < 0.001, "{last}");
        result
    }
}

/// What FFmpeg says about a file, including its chapters.
fn describe(ffmpeg: &Ffmpeg, path: &Path) -> String {
    let output = Command::new(ffmpeg.path())
        .args(["-hide_banner", "-i"])
        .arg(path)
        .output()
        .unwrap();
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn loudness_and_seconds(ffmpeg: &Ffmpeg, path: &Path) -> (f64, f64) {
    let pcm = ffmpeg.decoder(path).unwrap().read_all().unwrap();
    let mut meter = LoudnessMeter::default();
    meter.push(&pcm);
    (meter.integrated().unwrap(), pcm.len() as f64 / 176_400.0)
}

#[test]
fn new_books_save_one_mp3_per_track() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let mut book = Book::new(ffmpeg);
    book.insert_and_rip(1);
    book.insert_and_rip(2);
    // Disc 2 carries on mid-sentence, and the tracks still stay apart.
    let result = book.export();
    assert_eq!(result.files.len(), 4);
    assert!(
        result
            .files
            .iter()
            .all(|f| f.extension().is_some_and(|e| e == "mp3"))
    );
}

#[test]
fn three_disc_book() {
    let Some(ffmpeg) = ffmpeg() else { return };
    let mut book = Book::new(ffmpeg);
    book.project.info.auto_join = true;

    let check = book.check(&disc(1));
    assert_eq!((check.disc_number, check.state), (1, DiscState::New));
    assert!(check.warnings.is_empty(), "{:?}", check.warnings);
    let result = book.rip(1, None).unwrap();
    assert_eq!(result.next_disc, Some(2));
    assert!(result.problems.is_empty());
    assert_eq!(book.drives.status("d"), DriveStatus::NoDisc);
    assert_eq!(book.lengths(), [20, 20]);
    assert!(
        book.project.discs[0]
            .tracks
            .iter()
            .all(|t| t.status == Some(TrackStatus::Consistent))
    );

    let again = book.check(&disc(1));
    assert_eq!(again.state, DiscState::Repeated);
    assert_eq!(again.warnings, ["This is disc 1 again. Insert disc 2."]);

    let wrong = MockDisc::new(&[500, 600], 9).with_cdtext("Greatest Hits", "Someone", &[]);
    let check = book.check(&wrong);
    assert_eq!(check.state, DiscState::New);
    assert!(check.warnings[0].contains("Greatest Hits"));

    let third = disc(3);
    let skipped = check_disc(
        &book.project,
        &third.info,
        &DiscHints {
            disc_number: Some(3),
            ..DiscHints::default()
        },
    );
    assert_eq!(skipped.disc_number, 3);
    assert_eq!(
        skipped.warnings,
        ["This looks like disc 3, but disc 2 is next."]
    );

    // Stop during the second track, then carry on from where it stopped.
    book.drives.insert("d", disc(2));
    assert!(matches!(book.rip(2, Some(2)), Err(Error::Cancelled)));
    let saved = book.books.load(&book.project.id).unwrap();
    assert_eq!(saved.discs[1].missing_tracks(), [2]);
    assert_eq!(saved.next_disc(), Some(2));
    assert_eq!(book.books.list().len(), 1);
    book.project = saved;
    assert_eq!(book.check(&disc(2)).state, DiscState::Resume);
    assert!(book.rip(1, None).is_err(), "disc 1 is a different CD");
    let result = book.rip(2, None).unwrap();
    assert_eq!(result.next_disc, Some(3));

    // The chapter running from disc 1 onto disc 2 was joined.
    assert_eq!(book.lengths(), [20, 40, 20]);
    let joined = &book.project.chapters[1];
    assert_eq!(joined.segments.len(), 2);
    assert_eq!((joined.segments[0].disc, joined.segments[1].disc), (1, 2));

    book.insert_and_rip(3);
    assert_eq!(book.project.next_disc(), None);
    // Disc 3 starts with a pause, so its first chapter stays separate.
    assert_eq!(book.lengths(), [20, 40, 20, 20, 20]);

    book.op(ChapterOp::Rename {
        index: 0,
        title: "The Old Sea Dog".into(),
    })
    .unwrap();
    book.op(ChapterOp::SplitSilence { index: 1 }).unwrap();
    assert_eq!(book.lengths(), [20, 11, 29, 20, 20, 20]);
    book.op(ChapterOp::Merge { index: 1 }).unwrap();
    assert_eq!(book.lengths(), [20, 40, 20, 20, 20]);
    book.op(ChapterOp::Split {
        index: 2,
        seconds: 5.0,
    })
    .unwrap();
    assert_eq!(book.lengths(), [20, 40, 5, 15, 20, 20]);
    assert_eq!(book.project.chapters[0].title, "The Old Sea Dog");
    assert_eq!(book.project.chapters[2].title, "Chapter 3");
    assert!(book.op(ChapterOp::Merge { index: 5 }).is_err());

    book.op(ChapterOp::PerTrack).unwrap();
    assert_eq!(book.lengths(), [20; 6]);
    book.op(ChapterOp::JoinDiscs).unwrap();
    assert_eq!(book.lengths(), [20, 40, 20, 20, 20]);

    let total: u64 = book.lengths().iter().sum();
    book.op(ChapterOp::FromSilence).unwrap();
    let lengths = book.lengths();
    assert!(lengths.len() > 3, "{lengths:?}");
    assert!(lengths.iter().all(|&l| l >= 9), "{lengths:?}");
    assert!(lengths.iter().sum::<u64>().abs_diff(total) <= 2);

    book.op(ChapterOp::PerTrack).unwrap();
    book.op(ChapterOp::JoinDiscs).unwrap();

    // Preview across the disc change in the joined chapter.
    let wav = preview(
        &book.books,
        &mut book.project,
        &book.ffmpeg,
        &book.settings,
        1,
        20.0,
        3.0,
    )
    .unwrap();
    assert_eq!(&wav[..4], b"RIFF");
    assert_eq!(wav.len(), 44 + 6 * 176_400);

    book.project.info.output = BookOutput::M4b;
    let result = book.export();
    assert!(result.warnings.is_empty(), "{:?}", result.warnings);
    let m4b = &result.files[0];
    assert_eq!(
        m4b,
        &book
            .out()
            .join("Audiobooks/Robert Louis Stevenson/Treasure Island.m4b")
    );
    let text = describe(&book.ffmpeg, m4b);
    assert_eq!(text.matches("Chapter #0:").count(), 5, "{text}");
    assert!(text.contains("start 20.000000, end 60.0"), "{text}");
    assert!(
        text.lines()
            .any(|l| l.trim_start().starts_with("media_type") && l.ends_with(": 2")),
        "marked as an audiobook: {text}"
    );
    let (loudness, seconds) = loudness_and_seconds(&book.ffmpeg, m4b);
    assert!((loudness + 23.0).abs() < 1.0, "{loudness}");
    assert!((seconds - 120.0).abs() < 0.3, "{seconds}");
    let info = tag::read(m4b).unwrap();
    assert_eq!(info.tags.title, "Treasure Island");
    assert_eq!(info.tags.artist, "Robert Louis Stevenson");
    assert_eq!(info.tags.composer, "Alex Reader");
    assert_eq!(info.tags.comment, "Read by Alex Reader");
    assert!(info.tags.audiobook);
    assert_eq!(
        book.export().files[0],
        m4b.with_file_name("Treasure Island (2).m4b")
    );

    book.project.info.output = BookOutput::Mp3;
    book.settings.level_volume = false;
    let result = book.export();
    assert_eq!(result.files.len(), 5);
    let mut library = jrip_core::library::Library::open(&book.out());
    let id = library
        .record_book(&book.project, &result.files, None)
        .unwrap();
    assert_eq!(
        library
            .record_book(&book.project, &result.files, None)
            .unwrap(),
        id
    );
    let stats = library.stats();
    assert_eq!(
        (stats.audiobooks, stats.tracks, stats.consistent),
        (1, 5, 5)
    );
    assert_eq!(
        result.files[1],
        book.out()
            .join("Audiobooks/Robert Louis Stevenson/Treasure Island/02 - Chapter 2.mp3")
    );
    let info = tag::read(&result.files[1]).unwrap();
    assert_eq!(info.tags.title, "Chapter 2");
    assert_eq!((info.tags.track, info.tags.track_total), (Some(2), Some(5)));
    assert!((info.duration_seconds - 40.0).abs() < 0.3);
    let (loudness, _) = loudness_and_seconds(&book.ffmpeg, &result.files[1]);
    assert!(loudness > -18.0, "unleveled: {loudness}");

    // Fix a bad track and a wrongly added disc.
    let mut project = book.project.clone();
    book.books.retry_tracks(&mut project, 3, &[2]).unwrap();
    assert_eq!(project.next_disc(), Some(3));
    assert_eq!(project.discs[2].missing_tracks(), [2]);
    book.books.remove_disc(&mut project, 2).unwrap();
    assert_eq!(project.discs.len(), 2);
    assert!(!book.books.dir(&project.id).join("discs/2").exists());
    assert!(
        project
            .chapters
            .iter()
            .flat_map(|c| &c.segments)
            .all(|s| s.disc != 2)
    );
    book.project = project;
    assert_eq!(book.export().warnings.len(), 1);
    book.books.delete(&book.project.id).unwrap();
    assert!(book.books.list().is_empty());
}

#[test]
fn rejects_bad_input() {
    let dir = tempfile::tempdir().unwrap();
    let books = BookStore::new(dir.path());
    assert!(books.create(BookInfo::default()).is_err());
    assert!(books.load("../escape").is_err());
    assert!(books.load("abc").is_err());
    assert!(books.list().is_empty());
}
