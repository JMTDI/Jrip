import { convertFileSrc, invoke } from "@tauri-apps/api/core";
import { getCurrentWebview } from "@tauri-apps/api/webview";
import { open } from "@tauri-apps/plugin-dialog";
import { openUrl, revealItemInDir } from "@tauri-apps/plugin-opener";
import type {
  AlbumMetadata,
  Applied,
  AppInfo,
  BookInfo,
  BookSummary,
  BookView,
  ChapterOp,
  CleanupOptions,
  Drive,
  Library,
  PhotoResult,
  ScannedFile,
  Settings,
  SpellingGroup,
  Tags,
} from "./types";

export const api = {
  appInfo: () => invoke<AppInfo>("app_info"),
  appReady: () => invoke<void>("app_ready"),
  licenses: () => invoke<string>("licenses"),
  settings: () => invoke<Settings>("get_settings"),
  defaultSettings: () => invoke<Settings>("default_settings"),
  saveSettings: (settings: Settings) => invoke<Settings>("save_settings", { settings }),
  testNotification: (settings: Settings) => invoke<void>("test_notification", { settings }),
  aiModels: (settings: Settings) => invoke<string[]>("ai_models", { settings }),
  readPhotos: (drive: string, metadata: AlbumMetadata, images: string[]) =>
    invoke<PhotoResult>("read_photos", { drive, metadata, images }),

  drives: () => invoke<Drive[]>("get_drives"),
  rescan: (drive?: string) => invoke<void>("rescan", { drive }),
  selectMatch: (drive: string, index: number) => invoke<void>("select_match", { drive, index }),
  searchMatches: (drive: string, artist: string, title: string) =>
    invoke<void>("search_matches", { drive, artist, title }),
  setCover: (drive: string, path: string | null) => invoke<void>("set_cover", { drive, path }),
  eject: (drive: string) => invoke<void>("eject", { drive }),
  startRip: (drive: string, metadata: AlbumMetadata, tracks: number[]) =>
    invoke<void>("start_rip", { drive, metadata, tracks }),
  cancelRip: (drive: string) => invoke<void>("cancel_rip", { drive }),
  dismissResult: (drive: string) => invoke<void>("dismiss_result", { drive }),
  cleanMetadata: (metadata: AlbumMetadata) =>
    invoke<AlbumMetadata>("clean_metadata", { metadata }),

  library: () => invoke<Library>("get_library"),
  removeEntry: (id: string) => invoke<void>("remove_entry", { id }),
  dismissProblem: (id: string) => invoke<void>("dismiss_problem", { id }),
  retryProblem: (id: string) => invoke<string>("retry_problem", { id }),
  libraryFiles: (ids: string[]) => invoke<string[]>("library_files", { ids }),

  scanFiles: (paths: string[]) => invoke<ScannedFile[]>("scan_files", { paths }),
  cleanupTags: (tags: Tags[], options: CleanupOptions) =>
    invoke<Tags[]>("cleanup_tags", { tags, options }),
  duplicateArtists: (names: string[]) =>
    invoke<SpellingGroup[]>("duplicate_artists", { names }),
  fileCover: (path: string) => invoke<string | null>("file_cover", { path }),
  imagePreview: (path: string) => invoke<string>("image_preview", { path }),
  applyTags: (
    changes: { path: string; tags: Tags }[],
    coverPath: string | null,
    refile: boolean,
  ) => invoke<Applied[]>("apply_tags", { changes, coverPath, refile }),

  books: () => invoke<BookSummary[]>("list_books"),
  createBook: (info: BookInfo, drive: string | null) =>
    invoke<BookView>("create_book", { info, drive }),
  book: (id: string) => invoke<BookView>("get_book", { id }),
  updateBook: (id: string, info: BookInfo) => invoke<BookView>("update_book", { id, info }),
  deleteBook: (id: string) => invoke<void>("delete_book", { id }),
  setBookCover: (id: string, path: string | null) =>
    invoke<BookView>("set_book_cover", { id, path }),
  useBook: (id: string | null) => invoke<void>("use_book", { id }),
  ripBook: (drive: string, id: string, number: number | null) =>
    invoke<void>("rip_book", { drive, id, number }),
  removeBookDisc: (id: string, number: number) =>
    invoke<BookView>("remove_book_disc", { id, number }),
  retryBookTracks: (id: string, disc: number, tracks: number[]) =>
    invoke<BookView>("retry_book_tracks", { id, disc, tracks }),
  chapterOp: (id: string, op: ChapterOp) => invoke<BookView>("chapter_op", { id, op }),
  previewChapter: (id: string, chapter: number, offset: number, radius: number) =>
    invoke<ArrayBuffer>("preview_chapter", { id, chapter, offset, radius }),
  exportBook: (id: string) => invoke<void>("export_book", { id }),
  cancelExport: () => invoke<void>("cancel_export"),
};

export const AUDIO_EXTENSIONS = [
  "flac",
  "m4a",
  "m4b",
  "mp3",
  "ogg",
  "opus",
  "wav",
  "aif",
  "aiff",
  "wv",
  "wma",
];
export const IMAGE_EXTENSIONS = ["jpg", "jpeg", "png"];
export const isImage = (path: string) =>
  IMAGE_EXTENSIONS.includes(path.split(".").pop()?.toLowerCase() ?? "");

export const chooseImage = () =>
  open({ filters: [{ name: "Image", extensions: IMAGE_EXTENSIONS }] });

export const chooseImages = () =>
  open({ multiple: true, filters: [{ name: "Image", extensions: IMAGE_EXTENSIONS }] });

export const chooseFolder = (title: string) => open({ directory: true, title });

export const chooseAudio = () =>
  open({ multiple: true, filters: [{ name: "Audio", extensions: AUDIO_EXTENSIONS }] });

export const showInFolder = (path: string) => revealItemInDir(path);
export const openLink = (url: string) => openUrl(url);
export const fileUrl = (path: string) => convertFileSrc(path);

export const onFileDrop = (handler: (paths: string[]) => void) =>
  getCurrentWebview().onDragDropEvent((event) => {
    if (event.payload.type === "drop") handler(event.payload.paths);
  });
