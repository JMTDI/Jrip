import type { AlbumMetadata, AudioFormat, Match, RipStage, TrackStatus } from "./types";

export const SAMPLE_RATE = 44100;

export function duration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const rest = String(s % 60).padStart(2, "0");
  return h ? `${h}:${String(m).padStart(2, "0")}:${rest}` : `${m}:${rest}`;
}

/** Accepts "90", "1:30" or "1:02:03"; returns null when it is not a time. */
export function parseTime(text: string): number | null {
  const parts = text.trim().split(":");
  if (parts.length > 3 || !parts.every((p) => /^\d+(\.\d+)?$/.test(p))) return null;
  return parts.reduce((total, part) => total * 60 + Number(part), 0);
}

export function hours(seconds: number): string {
  const minutes = Math.round(seconds / 60);
  return minutes < 60 ? `${minutes} min` : `${(minutes / 60).toFixed(1)} h`;
}

export function fileSize(bytes: number): string {
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  const mb = bytes / (1024 * 1024);
  return mb < 1024 ? `${mb.toFixed(1)} MB` : `${(mb / 1024).toFixed(2)} GB`;
}

export function date(seconds: number): string {
  return new Date(seconds * 1000).toLocaleDateString(undefined, {
    year: "numeric",
    month: "short",
    day: "numeric",
  });
}

export const STATUS_LABEL: Record<TrackStatus, string> = {
  verified: "Verified",
  consistent: "Consistent",
  check: "Check this",
};

export const SOURCE_LABEL: Record<Match["source"], string> = {
  rejoice: "Rejoice Music",
  musicbrainz: "MusicBrainz",
  discogs: "Discogs",
};

export const STAGE_LABEL: Record<RipStage, string> = {
  reading: "Reading",
  rereading: "Reading again to compare",
  secure: "Secure reading",
  finishing: "Finishing",
};

export const FORMAT_LABEL: Record<AudioFormat, string> = {
  flac: "FLAC",
  alac: "ALAC",
  wav: "WAV",
  aiff: "AIFF",
  wavpack: "WavPack",
  mp3: "MP3",
  aac: "AAC",
  opus: "Opus",
  vorbis: "Ogg Vorbis",
  wma: "WMA",
  m4b: "M4B",
};

/** Whether the tracks need their own artist column. */
export function showArtists(metadata: AlbumMetadata): boolean {
  return (
    metadata.compilation ||
    metadata.tracks.some((t) => t.artist && t.artist !== metadata.albumArtist)
  );
}

/** Changes the album artist, carrying along tracks that used the old one. */
export function setAlbumArtist(metadata: AlbumMetadata, artist: string): AlbumMetadata {
  return {
    ...metadata,
    albumArtist: artist,
    tracks: metadata.tracks.map((t) =>
      !t.artist || t.artist === metadata.albumArtist ? { ...t, artist } : t,
    ),
  };
}

/** Swaps "Artist - Title" style fields that were entered the wrong way round. */
export function swapArtistTitle(metadata: AlbumMetadata): AlbumMetadata {
  return {
    ...metadata,
    tracks: metadata.tracks.map((t) => ({ ...t, artist: t.title, title: t.artist })),
  };
}

export function toNumber(text: string): number | null {
  const n = Number.parseInt(text, 10);
  return Number.isFinite(n) && n > 0 ? n : null;
}

/** "Treasure Island (Disc 2)" → "Treasure Island". */
export function bookTitle(album: string): string {
  return album.replace(/[\s,:-]*[([]?\b(disc|disk|cd|part)\b\s*\d+.*$/i, "").trim() || album;
}
