// Shapes of the data exchanged with the Rust side.

export type DriveStatus = "noDisc" | "trayOpen" | "notReady" | "ready" | "unknown";
export type TrackStatus = "verified" | "consistent" | "check";
export type RipStage = "reading" | "rereading" | "secure" | "finishing";
export type Kind = "music" | "audiobook";
export type AudioFormat =
  | "flac"
  | "alac"
  | "wav"
  | "aiff"
  | "wavpack"
  | "mp3"
  | "aac"
  | "opus"
  | "vorbis"
  | "wma"
  | "m4b";

export interface TrackMeta {
  number: number;
  title: string;
  artist: string;
  isrc: string;
  musicbrainzRecording: string;
}

export interface AlbumMetadata {
  album: string;
  albumArtist: string;
  year: number | null;
  genre: string;
  discNumber: number;
  discTotal: number;
  compilation: boolean;
  tracks: TrackMeta[];
  musicbrainzRelease: string;
  musicbrainzReleaseGroup: string;
  discogsRelease: number | null;
  barcode: string;
  label: string;
  catalog: string;
  country: string;
  format: string;
  /** Set when the details came from Rejoice Music. */
  rejoice?: RejoiceInfo | null;
}

export interface RejoiceInfo {
  albumId: string;
  songs: { number: number; instruments: boolean; drums: boolean }[];
}

export interface Match {
  source: "rejoice" | "musicbrainz" | "discogs";
  id: string;
  title: string;
  artist: string;
  date: string;
  country: string;
  label: string;
  catalog: string;
  barcode: string;
  format: string;
  disambiguation: string;
  exact: boolean;
  trackCount: number | null;
}

export interface Duplicate {
  album: string;
  rippedAt: number;
  directory: string;
}

export interface BookHint {
  id: string;
  title: string;
  author: string;
  discNumber: number;
  discTotal: number;
  state: "new" | "resume" | "repeated";
  warnings: string[];
}

export interface Disc {
  discId: string;
  revision: number;
  tracks: { number: number; seconds: number }[];
  identifying: boolean;
  matches: Match[];
  selected: number | null;
  metadata: AlbumMetadata;
  /** Tracks the Rejoice Music filters leave unticked. */
  skipped: { number: number; reason: string }[];
  cover: string | null;
  cdText: boolean;
  errors: string[];
  duplicates: Duplicate[];
  book: BookHint | null;
}

export interface TrackReport {
  track: number;
  status: TrackStatus;
  reason: string;
  crc32: number;
  confidence: number | null;
  skippedSectors: number;
  samples: number;
}

export interface Job {
  kind: Kind;
  title: string;
  cover: string | null;
  tracks: number[];
  track: number;
  stage: RipStage;
  fraction: number;
  overall: number;
  reports: TrackReport[];
}

export type Outcome =
  | {
      type: "music";
      album: string;
      artist: string;
      cover: string | null;
      tracks: TrackReport[];
      directory: string;
      warnings: string[];
    }
  | {
      type: "book";
      bookId: string;
      title: string;
      discNumber: number;
      nextDisc: number | null;
      problems: number[];
      warnings: string[];
    }
  | { type: "failed"; title: string; message: string; cancelled: boolean };

export interface Drive {
  id: string;
  name: string;
  status: DriveStatus;
  error: string | null;
  disc: Disc | null;
  job: Job | null;
  last: Outcome | null;
}

export interface Progress {
  drive: string;
  track: number;
  stage: RipStage;
  fraction: number;
  overall: number;
}

export interface Quality {
  flacLevel: number;
  mp3: "v0" | "v2" | "cbr320" | "cbr192";
  aacKbps: number;
  opusKbps: number;
  vorbisQuality: number;
  wmaKbps: number;
  m4bKbps: number;
}

export interface Settings {
  outputDir: string;
  format: AudioFormat;
  quality: Quality;
  ripMode: "auto" | "fast" | "secure";
  readOffset: number;
  ejectAfter: boolean;
  autoRip: boolean;
  theme: "system" | "dark" | "light";
  musicTemplate: string;
  compilationTemplate: string;
  bookTemplate: string;
  bookMp3Template: string;
  fixCapitalization: boolean;
  featStyle: "keep" | "title" | "artist";
  unifyArtists: boolean;
  embedCover: boolean;
  folderImage: boolean;
  musicbrainzEnabled: boolean;
  rejoiceEnabled: boolean;
  rejoiceInstruments: "keep" | "skip" | "only";
  rejoiceSkipDrums: boolean;
  ctdbEnabled: boolean;
  discogsToken: string;
  ffmpegPath: string;
  silenceDb: number;
  silenceSeconds: number;
  levelVolume: boolean;
  targetLufs: number;
  desktopNotifications: boolean;
  ntfyTopic: string;
  ntfyServer: string;
  ntfyToken: string;
  aiProvider: "local" | "gemini" | "puter";
  aiLocalUrl: string;
  aiLocalKey: string;
  aiLocalModel: string;
  aiGeminiKey: string;
  aiGeminiModel: string;
  aiPuterToken: string;
  aiPuterModel: string;
}

export interface PhotoResult {
  metadata: AlbumMetadata;
  notes: string[];
  model: string;
  /** The cover shown belongs to another release and should go. */
  dropCover: boolean;
}

export interface AppInfo {
  version: string;
  platform: string;
  ffmpegVersion: string | null;
  ffmpegPath: string | null;
  ffmpegError: string | null;
  driveError: string | null;
  dataDir: string;
  outputDir: string;
}

export interface Tags {
  title: string;
  artist: string;
  album: string;
  albumArtist: string;
  year: number | null;
  genre: string;
  track: number | null;
  trackTotal: number | null;
  disc: number | null;
  discTotal: number | null;
  composer: string;
  comment: string;
  compilation: boolean;
  isrc: string;
  musicbrainzRelease: string;
  musicbrainzRecording: string;
  audiobook: boolean;
}

export interface ScannedFile {
  path: string;
  tags: Tags;
  hasCover: boolean;
  durationSeconds: number;
  error: string | null;
}

export interface Applied {
  path: string;
  newPath: string;
  error: string | null;
}

export interface CleanupOptions {
  capitalization: boolean;
  featStyle: Settings["featStyle"];
  unifyArtists: boolean;
}

export interface SpellingGroup {
  canonical: string;
  variants: string[];
}

export interface LibraryTrack {
  number: number;
  title: string;
  artist: string;
  file: string;
  status: TrackStatus | null;
  reason: string;
}

export interface Entry {
  id: string;
  kind: Kind;
  discId: string;
  album: string;
  artist: string;
  year: number | null;
  genre: string;
  discNumber: number;
  discTotal: number;
  format: AudioFormat;
  directory: string;
  cover: string | null;
  rippedAt: number;
  audioSeconds: number;
  ripSeconds: number;
  tracks: LibraryTrack[];
}

export interface Problem {
  id: string;
  discId: string;
  date: number;
  format: AudioFormat;
  kind: Kind;
  metadata: AlbumMetadata;
  directory: string;
  tracks: number[];
  reasons: Record<string, string>;
}

export interface BookProblem {
  id: string;
  title: string;
  disc: number;
  tracks: number[];
  reasons: string[];
}

export interface Stats {
  discs: number;
  albums: number;
  audiobooks: number;
  tracks: number;
  audioSeconds: number;
  ripSeconds: number;
  verified: number;
  consistent: number;
  check: number;
  problemDiscs: number;
  bytes: number;
  formats: Record<string, number>;
  genres: [string, number][];
  artists: [string, number][];
}

export interface Library {
  entries: Entry[];
  problems: Problem[];
  bookProblems: BookProblem[];
  stats: Stats;
}

export interface BookInfo {
  title: string;
  author: string;
  narrator: string;
  series: string;
  seriesNumber: string;
  year: number | null;
  genre: string;
  discTotal: number;
  output: "m4b" | "mp3";
  autoJoin: boolean;
  musicbrainzRelease: string;
}

export interface Segment {
  disc: number;
  track: number;
  start: number;
  end: number;
}

export interface Chapter {
  title: string;
  segments: Segment[];
}

export interface BookDisc {
  number: number;
  discId: string;
  tracks: { number: number; samples: number; status: TrackStatus | null; reason: string }[];
  loudness: number | null;
}

export interface BookProject {
  id: string;
  info: BookInfo;
  discs: BookDisc[];
  chapters: Chapter[];
  exported: string[];
}

export interface BookView {
  project: BookProject;
  cover: string | null;
  nextDisc: number | null;
  busy: boolean;
  active: boolean;
}

export interface BookSummary {
  id: string;
  title: string;
  author: string;
  series: string;
  discTotal: number;
  discsDone: number;
  nextDisc: number | null;
  exported: boolean;
  updated: number;
  cover: string | null;
}

export type ChapterOp =
  | { type: "rename"; index: number; title: string }
  | { type: "merge"; index: number }
  | { type: "split"; index: number; seconds: number }
  | { type: "splitSilence"; index: number }
  | { type: "fromSilence" }
  | { type: "perTrack" }
  | { type: "joinDiscs" };

export type ExportEvent =
  | { type: "progress"; id: string; fraction: number }
  | { type: "done"; id: string; directory: string; warnings: string[] }
  | { type: "failed"; id: string; message: string; cancelled: boolean };
