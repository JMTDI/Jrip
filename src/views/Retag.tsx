import { useEffect, useState } from "react";
import type { Run } from "../App";
import { api, chooseAudio, chooseFolder, chooseImage } from "../api";
import { Cover } from "../components/common";
import { toNumber } from "../format";
import type { CleanupOptions, Settings, SpellingGroup, Tags } from "../types";

export interface Incoming {
  paths: string[];
  /** Start a new list instead of adding to the current one. */
  replace: boolean;
  image?: string;
  nonce: number;
}

interface Row {
  path: string;
  tags: Tags;
  saved: Tags;
  hasCover: boolean;
  error: string | null;
  selected: boolean;
}

type TextField = "title" | "artist" | "album" | "albumArtist" | "genre" | "composer";
type NumberField = "year" | "track" | "disc" | "discTotal";

const COLUMNS: { key: TextField | "year" | "track" | "disc"; label: string; width: number }[] = [
  { key: "track", label: "#", width: 44 },
  { key: "title", label: "Title", width: 220 },
  { key: "artist", label: "Artist", width: 170 },
  { key: "album", label: "Album", width: 190 },
  { key: "albumArtist", label: "Album artist", width: 160 },
  { key: "year", label: "Year", width: 60 },
  { key: "genre", label: "Genre", width: 100 },
  { key: "disc", label: "Disc", width: 44 },
  { key: "composer", label: "Composer", width: 130 },
];

const NUMERIC = new Set(["year", "track", "disc", "discTotal"]);

const changed = (row: Row) => JSON.stringify(row.tags) !== JSON.stringify(row.saved);

const fileName = (path: string) => path.split(/[\\/]/).pop() ?? path;

interface Batch {
  album: string;
  albumArtist: string;
  artist: string;
  genre: string;
  composer: string;
  year: string;
  disc: string;
  discTotal: string;
  compilation: "" | "yes" | "no";
}

const EMPTY_BATCH: Batch = {
  album: "",
  albumArtist: "",
  artist: "",
  genre: "",
  composer: "",
  year: "",
  disc: "",
  discTotal: "",
  compilation: "",
};

export function Retag({
  incoming,
  settings,
  run,
  toast,
}: {
  incoming: Incoming | null;
  settings: Settings;
  run: Run;
  toast: (text: string) => void;
}) {
  const [rows, setRows] = useState<Row[]>([]);
  const [busy, setBusy] = useState(false);
  const [batch, setBatch] = useState<Batch>(EMPTY_BATCH);
  const [cover, setCover] = useState<{ path: string; preview: string } | null>(null);
  const [current, setCurrent] = useState<string | null>(null);
  const [refile, setRefile] = useState(false);
  const [cleanup, setCleanup] = useState<CleanupOptions>({
    capitalization: true,
    featStyle: settings.featStyle,
    unifyArtists: settings.unifyArtists,
  });
  const [spellings, setSpellings] = useState<SpellingGroup[] | null>(null);

  const selected = rows.filter((r) => r.selected);

  const add = async (paths: string[], replace: boolean) => {
    setBusy(true);
    await run(
      api.scanFiles(paths).then((files) => {
        setSpellings(null);
        setRows((before) => {
          const kept = replace ? [] : before;
          const known = new Set(kept.map((r) => r.path));
          const added = files
            .filter((f) => !known.has(f.path))
            .map((f) => ({ path: f.path, tags: f.tags, saved: f.tags, hasCover: f.hasCover, error: f.error, selected: !f.error }));
          return [...kept, ...added];
        });
        if (!files.length) toast("No audio files found there.");
      }),
    );
    setBusy(false);
  };

  const pickCover = async (path: string) => {
    await run(api.imagePreview(path).then((preview) => setCover({ path, preview })));
  };

  useEffect(() => {
    if (!incoming) return;
    if (incoming.image) void pickCover(incoming.image);
    if (incoming.paths.length) void add(incoming.paths, incoming.replace);
  }, [incoming?.nonce]);

  // Show the existing cover of the row being edited.
  const [existing, setExisting] = useState<string | null>(null);
  const currentRow = rows.find((r) => r.path === current) ?? selected[0] ?? rows[0];
  useEffect(() => {
    setExisting(null);
    if (!currentRow?.hasCover) return;
    let stale = false;
    void api.fileCover(currentRow.path).then((c) => !stale && setExisting(c));
    return () => {
      stale = true;
    };
  }, [currentRow?.path, currentRow?.hasCover]);

  const update = (path: string, patch: Partial<Tags>) =>
    setRows((all) => all.map((r) => (r.path === path ? { ...r, tags: { ...r.tags, ...patch } } : r)));

  const updateSelected = (change: (tags: Tags, index: number) => Tags) => {
    let index = 0;
    setRows(rows.map((r) => (r.selected ? { ...r, tags: change(r.tags, index++) } : r)));
  };

  const applyBatch = () => {
    const patch: Partial<Tags> = {};
    for (const key of ["album", "albumArtist", "artist", "genre", "composer"] as const) {
      if (batch[key].trim()) patch[key] = batch[key].trim();
    }
    for (const key of ["year", "disc", "discTotal"] as const) {
      const n = toNumber(batch[key]);
      if (n !== null) patch[key] = n;
    }
    if (batch.compilation) patch.compilation = batch.compilation === "yes";
    if (!Object.keys(patch).length) return;
    updateSelected((tags) => ({ ...tags, ...patch }));
    setBatch(EMPTY_BATCH);
  };

  const numberTracks = () =>
    updateSelected((tags, i) => ({ ...tags, track: i + 1, trackTotal: selected.length }));

  const clean = async () => {
    const targets = selected;
    await run(
      api.cleanupTags(
        targets.map((r) => r.tags),
        cleanup,
      ).then((cleaned) => {
        const byPath = new Map(targets.map((r, i) => [r.path, cleaned[i]]));
        setRows((all) => all.map((r) => (byPath.has(r.path) ? { ...r, tags: byPath.get(r.path)! } : r)));
      }),
    );
  };

  const findSpellings = async () => {
    const names = rows.flatMap((r) => [r.tags.artist, r.tags.albumArtist]).filter(Boolean);
    await run(api.duplicateArtists(names).then(setSpellings));
  };

  const unify = (group: SpellingGroup, name: string) => {
    const variants = new Set([group.canonical, ...group.variants]);
    const fix = (value: string) => (variants.has(value) ? name : value);
    setRows((all) =>
      all.map((r) => ({ ...r, tags: { ...r.tags, artist: fix(r.tags.artist), albumArtist: fix(r.tags.albumArtist) } })),
    );
    setSpellings((all) => all?.filter((g) => g !== group) ?? null);
  };

  const pending = selected.filter((r) => changed(r) || cover || refile);

  const save = async () => {
    setBusy(true);
    await run(
      api
        .applyTags(
          pending.map((r) => ({ path: r.path, tags: r.tags })),
          cover?.path ?? null,
          refile,
        )
        .then((results) => {
          const byPath = new Map(results.map((r) => [r.path, r]));
          setRows((all) =>
            all.map((row) => {
              const result = byPath.get(row.path);
              if (!result) return row;
              if (result.error) return { ...row, error: result.error };
              return { ...row, path: result.newPath, saved: row.tags, error: null, hasCover: row.hasCover || !!cover };
            }),
          );
          const failed = results.filter((r) => r.error).length;
          toast(failed ? `${failed} files could not be saved.` : `Saved ${results.length} files.`);
          setCover(null);
        }),
    );
    setBusy(false);
  };

  const browseFiles = async () => {
    const files = await chooseAudio();
    if (files) await add(Array.isArray(files) ? files : [files], false);
  };

  const browseFolder = async () => {
    const folder = await chooseFolder("Choose a folder of audio files");
    if (typeof folder === "string") await add([folder], false);
  };

  const chooseCover = async () => {
    const path = await chooseImage();
    if (typeof path === "string") await pickCover(path);
  };

  const opener = (
    <div className="row">
      <button onClick={() => void browseFiles()} disabled={busy}>
        Add files…
      </button>
      <button onClick={() => void browseFolder()} disabled={busy}>
        Add folder…
      </button>
    </div>
  );

  if (!rows.length) {
    return (
      <div className="empty">
        <h2>Re-tag existing files</h2>
        <p className="muted">{busy ? "Reading tags…" : "Drop audio files or folders here, or add them."}</p>
        {opener}
      </div>
    );
  }

  const allSelected = selected.length === rows.length;
  const batchInput = (key: keyof Batch, placeholder: string, width?: number) => (
    <input
      key={key}
      placeholder={placeholder}
      aria-label={placeholder}
      style={width ? { width } : { flex: 1, minWidth: 140 }}
      value={batch[key]}
      inputMode={NUMERIC.has(key) ? "numeric" : undefined}
      onChange={(e) => setBatch({ ...batch, [key]: e.target.value })}
    />
  );

  return (
    <div className="page" style={{ maxWidth: "none" }}>
      <div className="row" style={{ marginBottom: 10 }}>
        <span className="grow muted">
          {rows.length} files, {selected.length} selected{busy && " · working…"}
        </span>
        {opener}
        <button onClick={() => setRows(rows.filter((r) => !r.selected))} disabled={!selected.length}>
          Remove from list
        </button>
      </div>

      <div className="card scroll-x" style={{ padding: 0, maxHeight: "45vh", overflow: "auto" }}>
        <table style={{ width: "max-content", minWidth: "100%" }}>
          <thead>
            <tr>
              <th>
                <input
                  type="checkbox"
                  aria-label="Select all"
                  checked={allSelected}
                  onChange={() => setRows(rows.map((r) => ({ ...r, selected: !allSelected })))}
                />
              </th>
              <th>File</th>
              {COLUMNS.map((c) => (
                <th key={c.key}>{c.label}</th>
              ))}
            </tr>
          </thead>
          <tbody>
            {rows.map((row) => (
              <tr key={row.path} className={row.path === currentRow?.path ? "active" : undefined} onFocus={() => setCurrent(row.path)}>
                <td className="tight">
                  <input
                    type="checkbox"
                    aria-label={`Select ${fileName(row.path)}`}
                    checked={row.selected}
                    onChange={() => setRows(rows.map((r) => (r === row ? { ...r, selected: !r.selected } : r)))}
                  />
                </td>
                <td className="tight" title={row.error ? `${row.path}\n${row.error}` : row.path}>
                  {row.error && <span className="status-check">⚠ </span>}
                  {changed(row) && <span className="status-consistent">● </span>}
                  <span className="ellipsis" style={{ display: "inline-block", maxWidth: 180, verticalAlign: "bottom" }}>
                    {fileName(row.path)}
                  </span>
                </td>
                {COLUMNS.map(({ key, width }) => (
                  <td key={key}>
                    <input
                      className="quiet"
                      style={{ width }}
                      aria-label={`${key} of ${fileName(row.path)}`}
                      inputMode={NUMERIC.has(key) ? "numeric" : undefined}
                      value={row.tags[key] ?? ""}
                      onChange={(e) =>
                        update(
                          row.path,
                          NUMERIC.has(key)
                            ? { [key as NumberField]: toNumber(e.target.value) }
                            : { [key as TextField]: e.target.value },
                        )
                      }
                    />
                  </td>
                ))}
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <div className="row" style={{ alignItems: "flex-start", flexWrap: "nowrap" }}>
        <div className="grow">
          <h2>Set on all selected</h2>
          <form
            className="row"
            onSubmit={(e) => {
              e.preventDefault();
              applyBatch();
            }}
          >
            {batchInput("album", "Album")}
            {batchInput("albumArtist", "Album artist")}
            {batchInput("artist", "Artist")}
            {batchInput("genre", "Genre")}
            {batchInput("composer", "Composer")}
            {batchInput("year", "Year", 70)}
            {batchInput("disc", "Disc", 60)}
            {batchInput("discTotal", "of", 60)}
            <select
              aria-label="Compilation"
              value={batch.compilation}
              onChange={(e) => setBatch({ ...batch, compilation: e.target.value as Batch["compilation"] })}
            >
              <option value="">Compilation: keep</option>
              <option value="yes">Compilation: yes</option>
              <option value="no">Compilation: no</option>
            </select>
            <button type="submit" disabled={!selected.length}>
              Apply
            </button>
            <button type="button" onClick={numberTracks} disabled={!selected.length}>
              Number tracks
            </button>
          </form>

          <h2>Clean up selected</h2>
          <div className="row">
            <label>
              <input
                type="checkbox"
                checked={cleanup.capitalization}
                onChange={(e) => setCleanup({ ...cleanup, capitalization: e.target.checked })}
              />{" "}
              Capitalization
            </label>
            <label>
              Featured artists{" "}
              <select
                value={cleanup.featStyle}
                onChange={(e) => setCleanup({ ...cleanup, featStyle: e.target.value as CleanupOptions["featStyle"] })}
              >
                <option value="keep">Leave where they are</option>
                <option value="title">Put “feat.” in title</option>
                <option value="artist">Put “feat.” in artist</option>
              </select>
            </label>
            <label>
              <input
                type="checkbox"
                checked={cleanup.unifyArtists}
                onChange={(e) => setCleanup({ ...cleanup, unifyArtists: e.target.checked })}
              />{" "}
              Match library spellings
            </label>
            <button onClick={() => void clean()} disabled={!selected.length}>
              Clean up
            </button>
            <button onClick={() => void findSpellings()}>Find duplicate artist spellings</button>
          </div>
          {spellings && !spellings.length && <p className="muted small">No duplicate spellings found.</p>}
          {spellings?.map((group) => (
            <div key={group.canonical} className="row small" style={{ marginTop: 6 }}>
              <span>{[group.canonical, ...group.variants].join("  ·  ")}</span>
              {[group.canonical, ...group.variants].map((name) => (
                <button key={name} onClick={() => unify(group, name)}>
                  Use “{name}”
                </button>
              ))}
            </div>
          ))}
        </div>

        <div style={{ width: 160, flexShrink: 0 }}>
          <h2>Cover</h2>
          <Cover src={cover?.preview ?? existing} onClick={() => void chooseCover()} title="Choose a new cover" />
          <p className="small muted">
            {cover ? (
              <>
                Added to selected files on save.{" "}
                <button className="link" onClick={() => setCover(null)}>
                  Undo
                </button>
              </>
            ) : (
              "Click or drop an image to replace."
            )}
          </p>
        </div>
      </div>

      <div className="row" style={{ marginTop: 18, justifyContent: "flex-end" }}>
        <label title={`${settings.musicTemplate}\n${settings.compilationTemplate}`}>
          <input type="checkbox" checked={refile} onChange={(e) => setRefile(e.target.checked)} /> Move and rename using
          the folder template
        </label>
        <button className="primary" disabled={busy || !pending.length} onClick={() => void save()}>
          Save {pending.length} {pending.length === 1 ? "file" : "files"}
        </button>
      </div>
    </div>
  );
}
