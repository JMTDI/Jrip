import { listen } from "@tauri-apps/api/event";
import { getCurrentWindow } from "@tauri-apps/api/window";
import { ask } from "@tauri-apps/plugin-dialog";
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from "react";
import { api, chooseAudio, isImage, onFileDrop } from "./api";
import { Menu, type MenuItem } from "./components/Menu";
import { bookTitle } from "./format";
import type { AlbumMetadata, AppInfo, Drive, ExportEvent, Progress, Settings, TrackReport } from "./types";
import { About } from "./views/About";
import { BookPage } from "./views/Book";
import { Books, NewBookModal } from "./views/Books";
import { DiscView } from "./views/Disc";
import { LibraryView, type LibraryTab } from "./views/Library";
import { MatchPicker } from "./views/MatchPicker";
import { PhotoImport } from "./views/PhotoImport";
import { Retag, type Incoming } from "./views/Retag";
import { SettingsView } from "./views/Settings";

export type View =
  | { name: "disc" }
  | { name: "library"; tab: LibraryTab }
  | { name: "retag" }
  | { name: "books" }
  | { name: "book"; id: string }
  | { name: "settings" }
  | { name: "about" };

/** Runs a command and shows its error, if any. */
export type Run = (task: Promise<unknown>) => Promise<void>;

interface Toast {
  id: number;
  text: string;
}

const TITLES: Record<View["name"], string> = {
  disc: "",
  library: "Library",
  retag: "Re-tag files",
  books: "Audiobooks",
  book: "Audiobook",
  settings: "Settings",
  about: "About",
};

export function App() {
  const [drives, setDrives] = useState<Drive[]>([]);
  const [selected, setSelected] = useState<string | null>(null);
  const [view, setView] = useState<View>({ name: "disc" });
  const [settings, setSettings] = useState<Settings | null>(null);
  const [info, setInfo] = useState<AppInfo | null>(null);
  const [toasts, setToasts] = useState<Toast[]>([]);
  const [drafts, setDrafts] = useState<Record<string, { revision: number; metadata: AlbumMetadata }>>({});
  // Tracks the user unticked; until then the Rejoice Music filters decide.
  const [picks, setPicks] = useState<Record<string, { revision: number; excluded: number[] }>>({});
  const [modal, setModal] = useState<"matches" | "newBook" | "photos" | null>(null);
  const [exporting, setExporting] = useState<ExportEvent | null>(null);
  const [version, setVersion] = useState(0);
  const [incoming, setIncoming] = useState<Incoming | null>(null);
  const [retagOpened, setRetagOpened] = useState(false);
  const toastId = useRef(0);
  const ready = useRef(false);
  const mainRef = useRef<HTMLElement>(null);

  useLayoutEffect(() => {
    if (mainRef.current) mainRef.current.scrollTop = 0;
  }, [view]);

  const drive = drives.find((d) => d.id === selected) ?? drives[0] ?? null;
  const canImportPhotos = !!drive?.disc && !drive.disc.book && !drive.job;
  const changed = useCallback(() => setVersion((v) => v + 1), []);

  const toast = useCallback((text: string) => {
    const id = ++toastId.current;
    setToasts((all) => [...all.slice(-3), { id, text }]);
    window.setTimeout(() => setToasts((all) => all.filter((t) => t.id !== id)), 8000);
  }, []);

  const run: Run = useCallback(
    async (task) => {
      try {
        await task;
      } catch (error) {
        toast(String(error));
      }
    },
    [toast],
  );

  useEffect(() => {
    const subscriptions = [
      listen<Drive[]>("drives", (e) => setDrives(e.payload)),
      listen<Progress>("progress", ({ payload }) =>
        setDrives((all) =>
          all.map((d) => (d.id === payload.drive && d.job ? { ...d, job: { ...d.job, ...payload } } : d)),
        ),
      ),
      listen<{ drive: string; report: TrackReport }>("track", ({ payload }) =>
        setDrives((all) =>
          all.map((d) =>
            d.id === payload.drive && d.job
              ? {
                  ...d,
                  job: {
                    ...d.job,
                    reports: [...d.job.reports.filter((r) => r.track !== payload.report.track), payload.report],
                  },
                }
              : d,
          ),
        ),
      ),
      listen<string>("notice", (e) => toast(e.payload)),
      listen("books", changed),
      listen<ExportEvent>("export", (e) => {
        setExporting(e.payload);
        if (e.payload.type !== "progress") changed();
      }),
    ];
    // Listen before asking for the snapshot, so no update is missed.
    void Promise.all(subscriptions).then(() => api.drives().then(setDrives));
    void run(api.settings().then(setSettings));
    void run(api.appInfo().then(setInfo));
    return () => subscriptions.forEach((s) => void s.then((unlisten) => unlisten()));
  }, [run, toast, changed]);

  useEffect(() => {
    if (!settings || ready.current) return;
    ready.current = true;
    requestAnimationFrame(() => requestAnimationFrame(() => void api.appReady()));
  }, [settings]);

  useEffect(() => {
    document.documentElement.dataset.theme = settings?.theme ?? "system";
  }, [settings?.theme]);

  const openRetag = (paths: string[], replace: boolean, image?: string) => {
    setIncoming({ paths, replace, image, nonce: Date.now() });
    setRetagOpened(true);
    setView({ name: "retag" });
  };

  const show = (next: View) => {
    if (next.name === "retag") setRetagOpened(true);
    setView(next);
  };

  const metadata =
    drive?.disc && drafts[drive.id]?.revision === drive.disc.revision
      ? drafts[drive.id].metadata
      : drive?.disc?.metadata;

  const edit = (next: AlbumMetadata) => {
    if (!drive?.disc) return;
    setDrafts((all) => ({ ...all, [drive.id]: { revision: drive.disc!.revision, metadata: next } }));
  };

  const pick = drive?.disc && picks[drive.id]?.revision === drive.disc.revision ? picks[drive.id] : null;
  const excluded = pick?.excluded ?? (metadata?.rejoice ? (drive?.disc?.skipped.map((s) => s.number) ?? []) : []);
  // Tick boxes show once something is left out, or when asked for.
  const choosing = !!pick || excluded.length > 0;

  const exclude = (numbers: number[]) => {
    if (!drive?.disc) return;
    setPicks((all) => ({ ...all, [drive.id]: { revision: drive.disc!.revision, excluded: numbers } }));
  };

  const rip = (asMusic = false) => {
    if (!drive?.disc || drive.job || !metadata) return;
    const book = drive.disc.book;
    if (book && !asMusic) {
      void run(book.state === "repeated" ? api.eject(drive.id) : api.ripBook(drive.id, book.id, book.discNumber));
      return;
    }
    const all = drive.disc.tracks.map((t) => t.number);
    // Audiobook discs show no tick boxes, so nothing is left out of them.
    const chosen = book ? all : all.filter((n) => !excluded.includes(n));
    if (chosen.length === 0) {
      toast("Tick at least one track to rip.");
      return;
    }
    // An empty list rips every track.
    void run(api.startRip(drive.id, metadata, chosen.length === all.length ? [] : chosen));
  };

  const cancel = async () => {
    if (drive?.job && (await ask("Stop ripping this disc?", { title: "Jrip", kind: "warning" }))) {
      void run(api.cancelRip(drive.id));
    }
  };

  const browseAudio = async () => {
    const files = await chooseAudio();
    if (files) openRetag(Array.isArray(files) ? files : [files], false);
  };

  // Re-registered on every render so the handlers always see current state.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector("[data-modal]")) return;
      const target = e.target as HTMLElement;
      const typing = target.closest("input, textarea, select");
      const mod = e.ctrlKey || e.metaKey;
      if (e.key === "Escape") {
        if (typing) target.blur();
        else if (view.name !== "disc") setView({ name: "disc" });
        else if (drive?.job) void cancel();
        return;
      }
      if (!mod) {
        if (e.key === "Enter" && view.name === "disc" && !typing && !target.closest("button")) {
          e.preventDefault();
          rip();
        }
        return;
      }
      const actions: Record<string, () => void> = {
        e: () => drive && void run(api.eject(drive.id)),
        r: () => void run(api.rescan(drive?.id)),
        m: () => drive?.disc && setModal("matches"),
        ",": () => show({ name: "settings" }),
        l: () => show({ name: "library", tab: "albums" }),
        b: () => show({ name: "books" }),
        t: () => show({ name: "retag" }),
        o: () => void browseAudio(),
        p: () => canImportPhotos && setModal("photos"),
      };
      const key = e.key.toLowerCase();
      if (actions[key]) {
        e.preventDefault();
        actions[key]();
      } else if (/^[1-9]$/.test(key) && drives[Number(key) - 1]) {
        e.preventDefault();
        setSelected(drives[Number(key) - 1].id);
        setView({ name: "disc" });
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  });

  useEffect(() => {
    const subscription = onFileDrop((paths) => {
      // The photo dialog takes its own drops.
      if (modal === "photos") return;
      const image = paths.find(isImage);
      const others = paths.filter((p) => !isImage(p));
      if (view.name === "retag") openRetag(others, false, image);
      else if (others.length) openRetag(others, false);
      else if (image && view.name === "book") void run(api.setBookCover(view.id, image).then(changed));
      else if (image && view.name === "disc" && drive?.disc) void run(api.setCover(drive.id, image));
    });
    return () => void subscription.then((unlisten) => unlisten());
  });

  const busy = drives.some((d) => d.job) || exporting?.type === "progress";
  const running = drives.filter((d) => d.job).length;
  // A finished rip changes the library, audiobooks and problem list.
  useEffect(changed, [running, changed]);

  useEffect(() => {
    const subscription = getCurrentWindow().onCloseRequested(async (event) => {
      if (busy && !(await ask("Jrip is still working. Quit anyway?", { title: "Jrip", kind: "warning" }))) {
        event.preventDefault();
      }
    });
    return () => void subscription.then((unlisten) => unlisten());
  }, [busy]);

  const items: (MenuItem | null)[] = [
    { label: "Disc", shortcut: "Esc", run: () => show({ name: "disc" }) },
    { label: "Library", shortcut: "Ctrl+L", run: () => show({ name: "library", tab: "albums" }) },
    { label: "Audiobooks", shortcut: "Ctrl+B", run: () => show({ name: "books" }) },
    { label: "Re-tag files", shortcut: "Ctrl+T", run: () => show({ name: "retag" }) },
    { label: "Open audio files…", shortcut: "Ctrl+O", run: () => void browseAudio() },
    null,
    { label: "Choose another match…", shortcut: "Ctrl+M", disabled: !drive?.disc, run: () => setModal("matches") },
    { label: "Import tracks from a photo…", shortcut: "Ctrl+P", disabled: !canImportPhotos, run: () => setModal("photos") },
    { label: "Rip as an audiobook…", disabled: !drive?.disc || !!drive.job, run: () => setModal("newBook") },
    {
      label: "Choose tracks to rip",
      disabled: !drive?.disc || !!drive.job || !!drive.disc.book || choosing,
      run: () => {
        exclude(excluded);
        show({ name: "disc" });
      },
    },
    { label: "Read disc again", shortcut: "Ctrl+R", disabled: !!drive?.job, run: () => void run(api.rescan(drive?.id)) },
    { label: "Eject", shortcut: "Ctrl+E", disabled: !drive || !!drive.job, run: () => drive && void run(api.eject(drive.id)) },
    null,
    { label: "Settings", shortcut: "Ctrl+,", run: () => show({ name: "settings" }) },
    { label: "About Jrip", run: () => show({ name: "about" }) },
  ];

  return (
    <div className="app">
      <header>
        <span className="title">Jrip</span>
        {view.name !== "disc" && (
          <button className="plain" onClick={() => setView({ name: "disc" })}>
            ← Disc
          </button>
        )}
        {view.name !== "disc" && <span className="muted">{TITLES[view.name]}</span>}
        {view.name === "disc" &&
          drives.length > 1 &&
          drives.map((d) => (
            <button
              key={d.id}
              className={`tab ${d.id === drive?.id ? "selected" : ""}`}
              onClick={() => setSelected(d.id)}
              title={d.id}
            >
              <span className={`dot ${d.job ? "busy" : d.disc ? "ready" : ""}`} />
              {d.name}
              {d.job && ` ${Math.round(d.job.overall * 100)}%`}
            </button>
          ))}
        <span className="spacer" />
        <Menu items={items} />
      </header>
      <main ref={mainRef}>
        {view.name === "disc" && (
          <DiscView
            drive={drive}
            info={info}
            settings={settings}
            metadata={metadata}
            excluded={excluded}
            choosing={choosing}
            onExclude={exclude}
            onEdit={edit}
            onRip={rip}
            onCancel={() => void cancel()}
            onMatches={() => setModal("matches")}
            onPhotos={() => setModal("photos")}
            onShow={show}
            run={run}
          />
        )}
        {view.name === "library" && (
          <LibraryView
            tab={view.tab}
            version={version}
            run={run}
            toast={toast}
            onTab={(tab) => setView({ name: "library", tab })}
            onEditTags={(files) => openRetag(files, true)}
            onRetrying={(id) => {
              setSelected(id);
              setView({ name: "disc" });
            }}
            onShowBook={(id) => setView({ name: "book", id })}
            onChanged={changed}
          />
        )}
        {retagOpened && settings && (
          <div hidden={view.name !== "retag"}>
            <Retag incoming={incoming} settings={settings} run={run} toast={toast} />
          </div>
        )}
        {view.name === "books" && (
          <Books version={version} run={run} onOpen={(id) => setView({ name: "book", id })} drive={drive} />
        )}
        {view.name === "book" && (
          <BookPage
            key={view.id}
            id={view.id}
            version={version}
            drive={drive}
            exporting={exporting && exporting.id === view.id ? exporting : null}
            run={run}
            toast={toast}
            onClose={() => setView({ name: "books" })}
          />
        )}
        {view.name === "settings" && settings && (
          <SettingsView settings={settings} info={info} onSaved={(s) => {
            setSettings(s);
            void run(api.appInfo().then(setInfo));
          }} run={run} />
        )}
        {view.name === "about" && <About info={info} run={run} />}
      </main>
      {modal === "matches" && drive?.disc && (
        <MatchPicker drive={drive} run={run} onClose={() => setModal(null)} />
      )}
      {modal === "photos" && canImportPhotos && settings && metadata && (
        <PhotoImport
          // A swapped disc starts over, so photos never tag the wrong one.
          key={`${drive!.id}:${drive!.disc!.discId}`}
          drive={drive!.id}
          metadata={metadata}
          provider={settings.aiProvider}
          onApply={({ metadata: next, dropCover }) => {
            edit(next);
            if (dropCover) void run(api.setCover(drive!.id, null));
          }}
          onSettings={() => {
            setModal(null);
            show({ name: "settings" });
          }}
          onClose={() => setModal(null)}
        />
      )}
      {modal === "newBook" && drive?.disc && metadata && (
        <NewBookModal
          drive={drive.id}
          defaults={{
            title: bookTitle(metadata.album),
            author: metadata.albumArtist === "Unknown Artist" ? "" : metadata.albumArtist,
            year: metadata.year,
            discTotal: metadata.discTotal > 1 ? metadata.discTotal : 0,
            musicbrainzRelease: metadata.musicbrainzRelease,
          }}
          confirm="Create and rip disc 1"
          run={run}
          onClose={() => setModal(null)}
          onCreated={(book) => {
            setModal(null);
            setView({ name: "disc" });
            void run(api.ripBook(drive.id, book.project.id, null));
          }}
        />
      )}
      <div className="toasts">
        {toasts.map((t) => (
          <div key={t.id} className="toast" role="alert" onClick={() => setToasts((all) => all.filter((x) => x.id !== t.id))}>
            {t.text}
          </div>
        ))}
      </div>
    </div>
  );
}
