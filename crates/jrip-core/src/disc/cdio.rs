//! Real drives through libcdio and libcdio-paranoia, loaded at runtime.

use std::cell::Cell;
use std::ffi::{CStr, CString, OsString, c_char, c_int, c_long, c_void};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use libloading::Library;

use super::{
    CdText, CdTextTrack, DiscInfo, DiscReader, DriveInfo, DriveProvider, DriveStatus, SECTOR_BYTES,
    SectorSink, SecureStats, Toc, TocTrack, status,
};
use crate::error::{Error, Result};

const DRIVER_UNKNOWN: c_int = 0;
const DRIVER_DEVICE: c_int = 11;
const TRACK_FORMAT_AUDIO: c_int = 0;
const INVALID_TRACK: u8 = 0xFF;
const CDTEXT_TITLE: c_int = 0;
const CDTEXT_PERFORMER: c_int = 1;
const CDTEXT_GENRE: c_int = 8;
const PARANOIA_MODE_FULL: c_int = 0xff;
const PARANOIA_MODE_NEVERSKIP: c_int = 0x20;
const PARANOIA_RETRIES: c_int = 20;
const CB_FIXUP_EDGE: c_int = 2;
const CB_FIXUP_ATOM: c_int = 3;
const CB_SKIP: c_int = 6;
const CB_FIXUP_DROPPED: c_int = 10;
const CB_FIXUP_DUPED: c_int = 11;
const CB_READERR: c_int = 12;

#[cfg(target_os = "windows")]
const BUNDLED_LIBRARY: &str = "jripcdio.dll";
#[cfg(target_os = "macos")]
const BUNDLED_LIBRARY: &str = "libjripcdio.dylib";
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const BUNDLED_LIBRARY: &str = "libjripcdio.so";

type Callback = unsafe extern "C" fn(c_long, c_int);

#[repr(C)]
struct HwInfo {
    vendor: [c_char; 9],
    model: [c_char; 17],
    revision: [c_char; 5],
}

macro_rules! api {
    ($($name:ident: $symbol:literal => fn($($arg:ty),*) $(-> $ret:ty)?;)*) => {
        struct Api {
            _libraries: Vec<Library>,
            $($name: unsafe extern "C" fn($($arg),*) $(-> $ret)?,)*
        }

        impl Api {
            fn from_libraries(libraries: Vec<Library>) -> Result<Api, String> {
                $(
                    let $name = {
                        let symbol = libraries.iter().find_map(|lib| {
                            // SAFETY: the signature matches the libcdio public headers.
                            unsafe {
                                lib.get::<unsafe extern "C" fn($($arg),*) $(-> $ret)?>($symbol)
                                    .ok()
                                    .map(|s| *s)
                            }
                        });
                        symbol.ok_or_else(|| {
                            format!("missing symbol {}", String::from_utf8_lossy($symbol))
                        })?
                    };
                )*
                Ok(Api { _libraries: libraries, $($name),* })
            }
        }
    };
}

api! {
    open: b"cdio_open" => fn(*const c_char, c_int) -> *mut c_void;
    destroy: b"cdio_destroy" => fn(*mut c_void);
    free: b"cdio_free" => fn(*mut c_void);
    get_devices: b"cdio_get_devices" => fn(c_int) -> *mut *mut c_char;
    free_device_list: b"cdio_free_device_list" => fn(*mut *mut c_char);
    first_track: b"cdio_get_first_track_num" => fn(*const c_void) -> u8;
    num_tracks: b"cdio_get_num_tracks" => fn(*const c_void) -> u8;
    track_lsn: b"cdio_get_track_lsn" => fn(*const c_void, u8) -> i32;
    last_lsn: b"cdio_get_disc_last_lsn" => fn(*const c_void) -> i32;
    track_format: b"cdio_get_track_format" => fn(*const c_void, u8) -> c_int;
    mcn: b"cdio_get_mcn" => fn(*const c_void) -> *mut c_char;
    isrc: b"cdio_get_track_isrc" => fn(*const c_void, u8) -> *mut c_char;
    hwinfo: b"cdio_get_hwinfo" => fn(*const c_void, *mut HwInfo) -> bool;
    cdtext: b"cdio_get_cdtext" => fn(*mut c_void) -> *mut c_void;
    cdtext_get: b"cdtext_get_const" => fn(*const c_void, c_int, u8) -> *const c_char;
    eject_drive: b"cdio_eject_media_drive" => fn(*const c_char) -> c_int;
    cdda_identify: b"cdio_cddap_identify_cdio" => fn(*mut c_void, c_int, *mut *mut c_char) -> *mut c_void;
    cdda_open: b"cdio_cddap_open" => fn(*mut c_void) -> c_int;
    cdda_close: b"cdio_cddap_close_no_free_cdio" => fn(*mut c_void) -> bool;
    cdda_read: b"cdio_cddap_read" => fn(*mut c_void, *mut c_void, i32, c_long) -> c_long;
    cdda_verbose: b"cdio_cddap_verbose_set" => fn(*mut c_void, c_int, c_int);
    paranoia_init: b"cdio_paranoia_init" => fn(*mut c_void) -> *mut c_void;
    paranoia_free: b"cdio_paranoia_free" => fn(*mut c_void);
    paranoia_modeset: b"cdio_paranoia_modeset" => fn(*mut c_void, c_int);
    paranoia_seek: b"cdio_paranoia_seek" => fn(*mut c_void, i32, c_int) -> i32;
    paranoia_read: b"cdio_paranoia_read_limited" => fn(*mut c_void, Option<Callback>, c_int) -> *mut i16;
}

/// Sets of libraries to try, most preferred first.
fn candidates(extra_dirs: &[PathBuf]) -> Vec<Vec<OsString>> {
    let mut sets = Vec::new();
    if let Some(path) = std::env::var_os("JRIP_CDIO_LIB") {
        sets.push(vec![path]);
    }
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    for dir in extra_dirs.iter().chain(exe_dir.iter()) {
        let path = dir.join(BUNDLED_LIBRARY);
        if path.is_file() {
            sets.push(vec![path.into_os_string()]);
        }
    }
    #[cfg(target_os = "linux")]
    sets.push(
        [
            "libcdio.so.19",
            "libcdio_cdda.so.2",
            "libcdio_paranoia.so.2",
        ]
        .map(OsString::from)
        .to_vec(),
    );
    #[cfg(target_os = "macos")]
    for prefix in ["/opt/homebrew/lib", "/usr/local/lib"] {
        sets.push(
            [
                "libcdio.dylib",
                "libcdio_cdda.dylib",
                "libcdio_paranoia.dylib",
            ]
            .map(|n| Path::new(prefix).join(n).into_os_string())
            .to_vec(),
        );
    }
    sets
}

fn load(extra_dirs: &[PathBuf]) -> Result<Api> {
    let mut failures = Vec::new();
    for set in candidates(extra_dirs) {
        let loaded: std::result::Result<Vec<Library>, _> = set
            .iter()
            // SAFETY: these are libcdio libraries with no unsafe initialisers.
            .map(|name| unsafe { Library::new(name) })
            .collect();
        match loaded {
            Ok(libs) => match Api::from_libraries(libs) {
                Ok(api) => return Ok(api),
                Err(e) => failures.push(e),
            },
            Err(e) => failures.push(e.to_string()),
        }
    }
    Err(Error::DriveLibrary(failures.join("; ")))
}

thread_local! {
    static PARANOIA_STATS: Cell<SecureStats> = const { Cell::new(SecureStats {
        corrected: 0,
        skipped: 0,
        read_errors: 0,
    }) };
}

unsafe extern "C" fn paranoia_callback(_position: c_long, mode: c_int) {
    PARANOIA_STATS.with(|cell| {
        let mut stats = cell.get();
        match mode {
            CB_FIXUP_EDGE | CB_FIXUP_ATOM | CB_FIXUP_DROPPED | CB_FIXUP_DUPED => {
                stats.corrected += 1;
            }
            CB_SKIP => stats.skipped += 1,
            CB_READERR => stats.read_errors += 1,
            _ => {}
        }
        cell.set(stats);
    });
}

/// Copies a string owned by libcdio, dropping empty values.
unsafe fn c_string(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    // SAFETY: caller guarantees a NUL-terminated string.
    let s = unsafe { CStr::from_ptr(ptr) }
        .to_string_lossy()
        .trim()
        .to_string();
    (!s.is_empty()).then_some(s)
}

struct Handle {
    api: Arc<Api>,
    cdio: *mut c_void,
}

impl Handle {
    fn open(api: Arc<Api>, source: &str) -> Result<Handle> {
        let path = CString::new(source).map_err(|_| Error::DriveNotFound(source.to_string()))?;
        // SAFETY: valid C string; libcdio returns NULL on failure.
        let cdio = unsafe { (api.open)(path.as_ptr(), DRIVER_UNKNOWN) };
        if cdio.is_null() {
            return Err(Error::Unreadable(format!("cannot open {source}")));
        }
        Ok(Handle { api, cdio })
    }

    fn toc(&self) -> Result<Toc> {
        let api = &self.api;
        // SAFETY: `cdio` is a valid handle for the whole function.
        unsafe {
            let first = (api.first_track)(self.cdio);
            let count = (api.num_tracks)(self.cdio);
            if first == INVALID_TRACK || count == INVALID_TRACK || count == 0 {
                return Err(Error::NoDisc);
            }
            let mut tracks = Vec::with_capacity(usize::from(count));
            for number in first..first.saturating_add(count) {
                let lsn = (api.track_lsn)(self.cdio, number);
                let start = u32::try_from(lsn)
                    .map_err(|_| Error::Unreadable(format!("no start for track {number}")))?;
                tracks.push(TocTrack {
                    number,
                    start,
                    audio: (api.track_format)(self.cdio, number) == TRACK_FORMAT_AUDIO,
                });
            }
            let leadout = u32::try_from((api.last_lsn)(self.cdio))
                .ok()
                .filter(|&l| l > 0)
                .ok_or_else(|| Error::Unreadable("no lead-out".into()))?;
            if !tracks.iter().any(|t| t.audio) {
                return Err(Error::NoAudio);
            }
            Ok(Toc::new(tracks, leadout))
        }
    }

    fn cdtext(&self, toc: &Toc) -> Option<CdText> {
        let api = &self.api;
        // SAFETY: the CD-TEXT object is owned by the cdio handle.
        unsafe {
            let text = (api.cdtext)(self.cdio);
            if text.is_null() {
                return None;
            }
            let field = |f: c_int, track: u8| c_string((api.cdtext_get)(text, f, track));
            let mut result = CdText {
                title: field(CDTEXT_TITLE, 0),
                performer: field(CDTEXT_PERFORMER, 0),
                genre: field(CDTEXT_GENRE, 0),
                tracks: Default::default(),
            };
            for number in toc.audio_track_numbers() {
                let track = CdTextTrack {
                    title: field(CDTEXT_TITLE, number),
                    performer: field(CDTEXT_PERFORMER, number),
                };
                if track.title.is_some() || track.performer.is_some() {
                    result.tracks.insert(number, track);
                }
            }
            (!result.is_empty()).then_some(result)
        }
    }

    /// Takes a string allocated by libcdio and frees it.
    unsafe fn take_string(&self, ptr: *mut c_char) -> Option<String> {
        if ptr.is_null() {
            return None;
        }
        // SAFETY: `ptr` came from libcdio and is freed exactly once.
        unsafe {
            let value = c_string(ptr);
            (self.api.free)(ptr.cast());
            value
        }
    }

    fn info(&self, with_isrc: bool) -> Result<DiscInfo> {
        let toc = self.toc()?;
        let cdtext = self.cdtext(&toc);
        // SAFETY: handle is valid.
        let mcn = unsafe { self.take_string((self.api.mcn)(self.cdio)) }
            .filter(|m| m.chars().any(|c| c != '0'));
        let mut info = DiscInfo {
            cdtext,
            mcn,
            ..DiscInfo::from_toc(toc)
        };
        if with_isrc {
            for number in info.toc.audio_track_numbers() {
                // SAFETY: handle is valid.
                if let Some(isrc) = unsafe { self.take_string((self.api.isrc)(self.cdio, number)) }
                {
                    info.isrcs.insert(number, isrc);
                }
            }
        }
        Ok(info)
    }

    fn name(&self) -> Option<String> {
        let mut hw = HwInfo {
            vendor: [0; 9],
            model: [0; 17],
            revision: [0; 5],
        };
        // SAFETY: `hw` has the layout of cdio_hwinfo_t.
        unsafe {
            if !(self.api.hwinfo)(self.cdio, &mut hw) {
                return None;
            }
            let vendor = c_string(hw.vendor.as_ptr()).unwrap_or_default();
            let model = c_string(hw.model.as_ptr()).unwrap_or_default();
            let name = format!("{vendor} {model}").trim().to_string();
            (!name.is_empty()).then_some(name)
        }
    }
}

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: destroyed once.
        unsafe { (self.api.destroy)(self.cdio) }
    }
}

struct CdioReader {
    info: DiscInfo,
    drive: *mut c_void,
    paranoia: *mut c_void,
    // Dropped last: the cdda and paranoia objects borrow it.
    handle: Handle,
}

// SAFETY: the pointers are only used by the thread that owns the reader at any time.
unsafe impl Send for CdioReader {}

impl CdioReader {
    fn new(handle: Handle) -> Result<CdioReader> {
        let info = handle.info(true)?;
        let api = handle.api.clone();
        // SAFETY: the cdio handle outlives the cdda object.
        let drive = unsafe { (api.cdda_identify)(handle.cdio, 0, std::ptr::null_mut()) };
        if drive.is_null() {
            return Err(Error::Unreadable("the drive cannot read audio".into()));
        }
        // SAFETY: `drive` was just identified.
        unsafe {
            (api.cdda_verbose)(drive, 0, 0);
            if (api.cdda_open)(drive) != 0 {
                (api.cdda_close)(drive);
                return Err(Error::Unreadable("could not open the audio tracks".into()));
            }
        }
        Ok(CdioReader {
            info,
            drive,
            paranoia: std::ptr::null_mut(),
            handle,
        })
    }
}

impl Drop for CdioReader {
    fn drop(&mut self) {
        let api = &self.handle.api;
        // SAFETY: each object is released once, paranoia before cdda.
        unsafe {
            if !self.paranoia.is_null() {
                (api.paranoia_free)(self.paranoia);
            }
            (api.cdda_close)(self.drive);
        }
    }
}

impl DiscReader for CdioReader {
    fn info(&self) -> &DiscInfo {
        &self.info
    }

    fn read(&mut self, lsn: u32, buf: &mut [u8]) -> Result<()> {
        let sectors = buf.len() / SECTOR_BYTES;
        let mut done = 0;
        // libcdio reads only a few sectors per call (8 to 25, depending on the
        // system) and returns how many it got.
        while done < sectors {
            let at = lsn as usize + done;
            let rest = &mut buf[done * SECTOR_BYTES..];
            // SAFETY: `rest` holds `sectors - done` whole sectors.
            let read = unsafe {
                (self.handle.api.cdda_read)(
                    self.drive,
                    rest.as_mut_ptr().cast(),
                    at as i32,
                    (sectors - done) as c_long,
                )
            };
            if read <= 0 {
                return Err(Error::Unreadable(format!("read error at sector {at}")));
            }
            done += read as usize;
        }
        Ok(())
    }

    fn read_secure(
        &mut self,
        lsn: u32,
        sectors: u32,
        sink: &mut SectorSink<'_>,
    ) -> Result<SecureStats> {
        let api = self.handle.api.clone();
        if self.paranoia.is_null() {
            // SAFETY: `drive` is open.
            self.paranoia = unsafe { (api.paranoia_init)(self.drive) };
            if self.paranoia.is_null() {
                return Err(Error::Unreadable("could not start secure reading".into()));
            }
            // SAFETY: valid paranoia object.
            unsafe {
                (api.paranoia_modeset)(self.paranoia, PARANOIA_MODE_FULL ^ PARANOIA_MODE_NEVERSKIP);
            }
        }
        PARANOIA_STATS.with(|s| s.set(SecureStats::default()));
        // SAFETY: valid paranoia object; SEEK_SET = 0.
        unsafe { (api.paranoia_seek)(self.paranoia, lsn as i32, 0) };
        let mut sector = vec![0u8; SECTOR_BYTES];
        let mut failed = 0;
        for _ in 0..sectors {
            // SAFETY: returns NULL or a pointer to one sector of samples.
            let data = unsafe {
                (api.paranoia_read)(self.paranoia, Some(paranoia_callback), PARANOIA_RETRIES)
            };
            if data.is_null() {
                sector.fill(0);
                failed += 1;
            } else {
                // SAFETY: paranoia returns 1176 samples (2352 bytes).
                let samples = unsafe { std::slice::from_raw_parts(data, SECTOR_BYTES / 2) };
                for (out, sample) in sector.as_chunks_mut::<2>().0.iter_mut().zip(samples) {
                    *out = sample.to_le_bytes();
                }
            }
            sink(&sector)?;
        }
        let mut stats = PARANOIA_STATS.with(Cell::get);
        stats.skipped += failed;
        Ok(stats)
    }
}

pub struct CdioDriveProvider {
    api: Arc<Api>,
    names: Mutex<std::collections::HashMap<String, String>>,
}

impl CdioDriveProvider {
    /// Loads libcdio, looking first in `library_dirs` (bundled copies).
    pub fn new(library_dirs: &[PathBuf]) -> Result<Self> {
        Ok(CdioDriveProvider {
            api: Arc::new(load(library_dirs)?),
            names: Mutex::default(),
        })
    }

    fn device_paths(&self) -> Vec<String> {
        // SAFETY: the list is NULL terminated and freed with the matching call.
        unsafe {
            let list = (self.api.get_devices)(DRIVER_DEVICE);
            if list.is_null() {
                return Vec::new();
            }
            let mut paths = Vec::new();
            let mut i = 0;
            while !(*list.add(i)).is_null() {
                if let Some(path) = c_string(*list.add(i))
                    && !paths.contains(&path)
                {
                    paths.push(path);
                }
                i += 1;
            }
            (self.api.free_device_list)(list);
            paths
        }
    }

    fn drive_name(&self, path: &str) -> String {
        if let Some(name) = self.names.lock().unwrap().get(path) {
            return name.clone();
        }
        let name = Handle::open(self.api.clone(), path)
            .ok()
            .and_then(|h| h.name());
        match name {
            Some(name) => {
                self.names
                    .lock()
                    .unwrap()
                    .insert(path.to_string(), name.clone());
                name
            }
            None => path.to_string(),
        }
    }
}

impl DriveProvider for CdioDriveProvider {
    fn drives(&self) -> Result<Vec<DriveInfo>> {
        Ok(self
            .device_paths()
            .into_iter()
            .map(|id| DriveInfo {
                name: self.drive_name(&id),
                id,
            })
            .collect())
    }

    fn status(&self, drive: &str) -> DriveStatus {
        status::query(drive)
    }

    fn read_disc(&self, drive: &str) -> Result<DiscInfo> {
        Handle::open(self.api.clone(), drive)?.info(false)
    }

    fn open(&self, drive: &str) -> Result<Box<dyn DiscReader>> {
        let handle = Handle::open(self.api.clone(), drive)?;
        Ok(Box::new(CdioReader::new(handle)?))
    }

    fn eject(&self, drive: &str) -> Result<()> {
        let path = CString::new(drive).map_err(|_| Error::DriveNotFound(drive.to_string()))?;
        // SAFETY: valid C string.
        let code = unsafe { (self.api.eject_drive)(path.as_ptr()) };
        if code == 0 {
            return Ok(());
        }
        status::eject_fallback(drive)
            .map_err(|e| Error::other(format!("Could not eject {drive}: {e}")))
    }
}
