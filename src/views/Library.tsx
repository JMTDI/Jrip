import { useEffect, useMemo, useState } from "react";
import type { Run } from "../App";
import { api, fileUrl, showInFolder } from "../api";
import { Cover, Modal, Status } from "../components/common";
import { date, fileSize, FORMAT_LABEL, hours } from "../format";
import type { AudioFormat, Entry, Library, TrackStatus } from "../types";

export type LibraryTab = "albums" | "shelf" | "problems" | "stats";

const TABS: [LibraryTab, string][] = [
  ["albums", "Albums"],
  ["shelf", "Shelf"],
  ["problems", "Problems"],
  ["stats", "Stats"],
];

interface Props {
  tab: LibraryTab;
  version: number;
  run: Run;
  toast: (text: string) => void;
  onTab: (tab: LibraryTab) => void;
  onEditTags: (files: string[]) => void;
  onRetrying: (drive: string) => void;
  onShowBook: (id: string) => void;
  onChanged: () => void;
}

const coverUrl = (entry: Entry) => (entry.cover ? fileUrl(entry.cover) : null);

function checks(entry: Entry) {
  const count = (status: TrackStatus) => entry.tracks.filter((t) => t.status === status).length;
  if (count("check")) return <span className="status-check">⚠ {count("check")}</span>;
  if (count("verified") === entry.tracks.length && entry.tracks.length > 0) {
    return <span className="status-verified">✓ Verified</span>;
  }
  if (count("consistent") || count("verified")) return <span className="status-consistent">✓ OK</span>;
  return null;
}

export function LibraryView(props: Props) {
  const { tab, version, run, onTab } = props;
  const [library, setLibrary] = useState<Library | null>(null);
  const [opened, setOpened] = useState<Entry | null>(null);

  const load = () => run(api.library().then(setLibrary));
  useEffect(() => {
    void load();
  }, [version]);

  const remove = async (entry: Entry) => {
    await run(api.removeEntry(entry.id));
    setOpened(null);
    await load();
  };

  const edit = async (ids: string[]) => {
    const files = await api.libraryFiles(ids);
    if (files.length) props.onEditTags(files);
    else props.toast("The audio files are no longer there.");
  };

  const problems = (library?.problems.length ?? 0) + (library?.bookProblems.length ?? 0);

  return (
    <div className="page">
      <div className="tabs" role="tablist">
        {TABS.map(([id, label]) => (
          <button key={id} role="tab" aria-selected={tab === id} className={tab === id ? "selected" : ""} onClick={() => onTab(id)}>
            {label}
            {id === "problems" && problems > 0 && ` (${problems})`}
          </button>
        ))}
      </div>
      {!library ? (
        <p className="muted">Loading…</p>
      ) : tab === "albums" ? (
        <Albums entries={library.entries} onOpen={setOpened} onEdit={(ids) => void run(edit(ids))} />
      ) : tab === "shelf" ? (
        <Shelf entries={library.entries} onOpen={setOpened} />
      ) : tab === "problems" ? (
        <Problems {...props} library={library} reload={load} />
      ) : (
        <StatsTab library={library} />
      )}
      {opened && (
        <Modal
          title={opened.album}
          onClose={() => setOpened(null)}
          footer={
            <>
              <button className="danger" onClick={() => void remove(opened)} title="The audio files are kept">
                Remove from library
              </button>
              <button onClick={() => void run(edit([opened.id]))}>Edit tags</button>
              <button onClick={() => void run(showInFolder(opened.tracks[0]?.file ?? opened.directory))}>
                Show files
              </button>
              <button className="primary" onClick={() => setOpened(null)}>
                Close
              </button>
            </>
          }
        >
          <EntryDetails entry={opened} />
        </Modal>
      )}
    </div>
  );
}

function EmptyLibrary() {
  return <p className="muted">Discs you rip show up here.</p>;
}

function Albums({
  entries,
  onOpen,
  onEdit,
}: {
  entries: Entry[];
  onOpen: (entry: Entry) => void;
  onEdit: (ids: string[]) => void;
}) {
  const [query, setQuery] = useState("");
  const [selected, setSelected] = useState<Set<string>>(new Set());
  const shown = useMemo(() => {
    const q = query.trim().toLowerCase();
    return entries
      .filter((e) => !q || `${e.album} ${e.artist} ${e.genre}`.toLowerCase().includes(q))
      .sort((a, b) => b.rippedAt - a.rippedAt);
  }, [entries, query]);

  if (!entries.length) return <EmptyLibrary />;
  const toggle = (id: string) => {
    const next = new Set(selected);
    if (!next.delete(id)) next.add(id);
    setSelected(next);
  };

  return (
    <>
      <div className="row" style={{ marginBottom: 10 }}>
        <input
          className="grow"
          type="search"
          placeholder="Search albums, artists or genres"
          value={query}
          onChange={(e) => setQuery(e.target.value)}
        />
        <button disabled={!selected.size} onClick={() => onEdit([...selected])}>
          Edit tags together{selected.size > 0 && ` (${selected.size})`}
        </button>
      </div>
      <div className="card scroll-x">
        <table>
          <thead>
            <tr>
              <th />
              <th />
              <th>Album</th>
              <th>Artist</th>
              <th>Year</th>
              <th>Disc</th>
              <th>Format</th>
              <th>Checked</th>
              <th>Ripped</th>
            </tr>
          </thead>
          <tbody>
            {shown.map((e) => (
              <tr key={e.id}>
                <td className="tight">
                  <input
                    type="checkbox"
                    aria-label={`Select ${e.album}`}
                    checked={selected.has(e.id)}
                    onChange={() => toggle(e.id)}
                  />
                </td>
                <td className="tight">
                  {e.cover ? <img className="thumb" src={coverUrl(e)!} alt="" /> : <div className="thumb" />}
                </td>
                <td>
                  <button className="link" onClick={() => onOpen(e)}>
                    {e.album}
                  </button>
                  {e.kind === "audiobook" && <span className="badge">Audiobook</span>}
                </td>
                <td>{e.artist}</td>
                <td>{e.year}</td>
                <td>{e.discTotal > 1 ? `${e.discNumber}/${e.discTotal}` : ""}</td>
                <td>{FORMAT_LABEL[e.format]}</td>
                <td className="tight">{checks(e)}</td>
                <td className="tight muted">{date(e.rippedAt)}</td>
              </tr>
            ))}
          </tbody>
        </table>
        {!shown.length && <p className="muted">Nothing matches.</p>}
      </div>
    </>
  );
}

function Shelf({ entries, onOpen }: { entries: Entry[]; onOpen: (entry: Entry) => void }) {
  if (!entries.length) return <EmptyLibrary />;
  const sorted = [...entries].sort(
    (a, b) => a.artist.localeCompare(b.artist) || (a.year ?? 0) - (b.year ?? 0) || a.album.localeCompare(b.album),
  );
  return (
    <div className="shelf">
      {sorted.map((e) => (
        <button key={e.id} className="shelf-item" onClick={() => onOpen(e)} title={`${e.artist} – ${e.album}`}>
          <Cover src={coverUrl(e)} />
          <div className="ellipsis">
            <b>{e.album}</b>
          </div>
          <div className="ellipsis muted small">
            {e.artist}
            {e.discTotal > 1 && ` · disc ${e.discNumber}`}
          </div>
        </button>
      ))}
    </div>
  );
}

function EntryDetails({ entry }: { entry: Entry }) {
  return (
    <>
      <div className="row" style={{ alignItems: "flex-start", flexWrap: "nowrap" }}>
        <div style={{ width: 180, flexShrink: 0 }}>
          <Cover src={coverUrl(entry)} />
        </div>
        <div className="grow selectable">
          <div className="album-artist">{entry.artist}</div>
          <p className="muted">
            {[entry.year, entry.genre, entry.discTotal > 1 && `Disc ${entry.discNumber} of ${entry.discTotal}`]
              .filter(Boolean)
              .join(" · ")}
          </p>
          <p className="small muted">
            {FORMAT_LABEL[entry.format]} · {hours(entry.audioSeconds)} of audio · ripped {date(entry.rippedAt)}
            <br />
            {entry.directory}
          </p>
        </div>
      </div>
      <table>
        <tbody>
          {entry.tracks.map((t) => (
            <tr key={`${t.number}-${t.file}`}>
              <td className="number">{t.number}</td>
              <td>
                {t.title}
                {t.artist && t.artist !== entry.artist && <span className="muted"> — {t.artist}</span>}
              </td>
              <td className="state">
                <Status status={t.status} />
              </td>
              <td className="small muted">{t.status === "check" && t.reason}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </>
  );
}

function Problems({
  library,
  reload,
  run,
  toast,
  onRetrying,
  onShowBook,
  onChanged,
}: Props & { library: Library; reload: () => Promise<void> }) {
  const { problems, bookProblems } = library;
  if (!problems.length && !bookProblems.length) {
    return <p className="muted">No problem discs. Tracks that could not be read reliably are listed here.</p>;
  }

  const retry = (id: string) => void run(api.retryProblem(id).then(onRetrying));
  const dismiss = (id: string) => void run(api.dismissProblem(id).then(reload));
  const retryBook = (id: string, title: string, disc: number, tracks: number[]) =>
    void run(
      api.retryBookTracks(id, disc, tracks).then(() => {
        toast(`Insert disc ${disc} of “${title}” to read those tracks again.`);
        onChanged();
        onShowBook(id);
      }),
    );

  return (
    <>
      <p className="muted">Clean the disc, insert it again and retry. Only the problem tracks are read.</p>
      {problems.map((p) => (
        <div key={p.id} className="card">
          <div className="row">
            <div className="grow">
              <b>{p.metadata.album}</b> — {p.metadata.albumArtist}
              <div className="small muted">
                {date(p.date)} · {FORMAT_LABEL[p.format]}
              </div>
            </div>
            <button onClick={() => retry(p.id)}>Retry</button>
            <button className="plain" onClick={() => dismiss(p.id)}>
              Dismiss
            </button>
          </div>
          {p.tracks.map((n) => (
            <div key={n} className="small">
              Track {n}
              {p.reasons[String(n)] && `: ${p.reasons[String(n)]}`}
            </div>
          ))}
        </div>
      ))}
      {bookProblems.map((p) => (
        <div key={`${p.id}-${p.disc}`} className="card">
          <div className="row">
            <div className="grow">
              <b>{p.title}</b> · disc {p.disc}
              <span className="badge">Audiobook</span>
            </div>
            <button onClick={() => retryBook(p.id, p.title, p.disc, p.tracks)}>Retry</button>
            <button className="plain" onClick={() => onShowBook(p.id)}>
              Open book
            </button>
          </div>
          {p.tracks.map((n, i) => (
            <div key={n} className="small">
              Track {n}
              {p.reasons[i] && `: ${p.reasons[i]}`}
            </div>
          ))}
        </div>
      ))}
    </>
  );
}

function Stat({ value, label }: { value: string | number; label: string }) {
  return (
    <div className="card stat">
      <b>{value}</b>
      <span className="muted">{label}</span>
    </div>
  );
}

function StatsTab({ library }: { library: Library }) {
  const s = library.stats;
  return (
    <>
      <div className="stat-grid">
        <Stat value={s.discs} label="Discs ripped" />
        <Stat value={s.albums} label="Albums" />
        <Stat value={s.audiobooks} label="Audiobooks" />
        <Stat value={s.tracks} label="Tracks" />
        <Stat value={hours(s.audioSeconds)} label="Audio" />
        <Stat value={hours(s.ripSeconds)} label="Time spent ripping" />
        <Stat value={fileSize(s.bytes)} label="Files on disk" />
        <Stat value={s.problemDiscs} label="Problem discs" />
      </div>
      <h2>Verification</h2>
      <div className="card row">
        <span className="status-verified">{s.verified} verified</span>
        <span className="status-consistent">{s.consistent} consistent</span>
        <span className="status-check">{s.check} to check</span>
      </div>
      <Top title="Formats" rows={Object.entries(s.formats).map(([f, n]) => [FORMAT_LABEL[f as AudioFormat] ?? f, n])} />
      <Top title="Artists" rows={s.artists} />
      <Top title="Genres" rows={s.genres} />
    </>
  );
}

function Top({ title, rows }: { title: string; rows: [string, number][] }) {
  if (!rows.length) return null;
  const max = Math.max(...rows.map(([, n]) => n));
  return (
    <>
      <h2>{title}</h2>
      <div className="card">
        <table>
          <tbody>
            {rows.map(([name, count]) => (
              <tr key={name}>
                <td className="tight">{name}</td>
                <td>
                  <div className="bar">
                    <div style={{ width: `${(count / max) * 100}%` }} />
                  </div>
                </td>
                <td className="number">{count}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </>
  );
}
