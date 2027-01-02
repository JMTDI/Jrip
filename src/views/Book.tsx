import { ask } from "@tauri-apps/plugin-dialog";
import { useEffect, useState } from "react";
import type { Run } from "../App";
import { api, chooseImage, showInFolder } from "../api";
import * as audio from "../audio";
import { Bar, Cover } from "../components/common";
import { duration, parseTime, SAMPLE_RATE } from "../format";
import type { BookInfo, BookView, Chapter, ChapterOp, Drive, ExportEvent } from "../types";
import { BookFields } from "./Books";

const PREVIEW_SECONDS = 5;

const seconds = (chapter: Chapter) =>
  chapter.segments.reduce((total, s) => total + (s.end - s.start), 0) / SAMPLE_RATE;

const discsOf = (chapter: Chapter) => [...new Set(chapter.segments.map((s) => s.disc))].join(", ");

export function BookPage({
  id,
  version,
  drive,
  exporting,
  run,
  toast,
  onClose,
}: {
  id: string;
  version: number;
  drive: Drive | null;
  exporting: ExportEvent | null;
  run: Run;
  toast: (text: string) => void;
  onClose: () => void;
}) {
  const [book, setBook] = useState<BookView | null>(null);
  const [draft, setDraft] = useState<BookInfo | null>(null);
  const [working, setWorking] = useState(false);

  useEffect(() => {
    void run(api.book(id).then(setBook));
  }, [id, version, run]);
  useEffect(() => audio.stop, []);

  if (!book) {
    return (
      <div className="page">
        <p className="muted">Loading…</p>
      </div>
    );
  }
  const { project } = book;
  const exportingNow = exporting?.type === "progress";
  const locked = book.busy || exportingNow || working;
  const info = draft ?? project.info;

  const chooseCover = async () => {
    const path = await chooseImage();
    if (typeof path === "string") await run(api.setBookCover(id, path).then(setBook));
  };

  const save = async () => {
    await run(
      api.updateBook(id, info).then((next) => {
        setBook(next);
        setDraft(null);
        toast("Saved.");
      }),
    );
  };

  const chapterOp = async (op: ChapterOp) => {
    setWorking(true);
    await run(api.chapterOp(id, op).then(setBook));
    setWorking(false);
  };

  const remove = async () => {
    const yes = await ask(
      `Delete “${project.info.title}” from Jrip? Its ripped disc audio is removed. Exported files stay.`,
      { title: "Jrip", kind: "warning" },
    );
    if (yes) await run(api.deleteBook(id).then(onClose));
  };

  const ripNext = () => drive && void run(api.ripBook(drive.id, id, null));

  const total = Math.max(project.info.discTotal, ...project.discs.map((d) => d.number), 0);

  return (
    <div className="page">
      <div className="row" style={{ alignItems: "flex-start", flexWrap: "nowrap" }}>
        <div style={{ width: 200, flexShrink: 0 }}>
          <Cover src={book.cover} onClick={locked ? undefined : () => void chooseCover()} title="Choose a cover image" />
        </div>
        <div className="grow">
          <BookFields info={info} onChange={setDraft} />
          {draft && (
            <div className="row" style={{ justifyContent: "flex-end", marginTop: 8 }}>
              <button onClick={() => setDraft(null)}>Discard</button>
              <button className="primary" disabled={locked || !info.title.trim()} onClick={() => void save()}>
                Save details
              </button>
            </div>
          )}
        </div>
      </div>

      <h2>Discs</h2>
      <div className="card">
        {book.nextDisc ? (
          <>
            <div className="row">
              <b className="grow">{book.busy ? "Ripping…" : `Insert disc ${book.nextDisc}`}</b>
              {drive?.disc && !drive.job && (
                <button className="primary" disabled={book.busy} onClick={ripNext}>
                  Rip the disc in {drive.name}
                </button>
              )}
            </div>
            <label className="small muted">
              <input
                type="checkbox"
                checked={book.active}
                onChange={() => void run(api.useBook(book.active ? null : id).then(() => api.book(id).then(setBook)))}
              />{" "}
              Add newly inserted discs to this book
            </label>
          </>
        ) : (
          <b>All discs are ripped.</b>
        )}
        <table>
          <tbody>
            {Array.from({ length: total }, (_, i) => i + 1).map((number) => {
              const disc = project.discs.find((d) => d.number === number);
              const done = disc?.tracks.filter((t) => t.status).length ?? 0;
              const problems = disc?.tracks.filter((t) => t.status === "check") ?? [];
              return (
                <tr key={number}>
                  <td className="tight">Disc {number}</td>
                  <td>
                    {!disc ? (
                      <span className="muted">Not ripped yet</span>
                    ) : done < disc.tracks.length ? (
                      <span className="status-consistent">
                        {done} of {disc.tracks.length} tracks ripped
                      </span>
                    ) : problems.length ? (
                      <span className="status-check" title={problems.map((t) => `Track ${t.number}: ${t.reason}`).join("\n")}>
                        ⚠ Check tracks {problems.map((t) => t.number).join(", ")}
                      </span>
                    ) : (
                      <span className="status-verified">✓ {done} tracks</span>
                    )}
                  </td>
                  <td className="tight">
                    {problems.length > 0 && (
                      <button
                        className="link"
                        disabled={locked}
                        onClick={() =>
                          void run(
                            api.retryBookTracks(id, number, problems.map((t) => t.number)).then((next) => {
                              setBook(next);
                              toast(`Insert disc ${number} to read those tracks again.`);
                            }),
                          )
                        }
                      >
                        Read again
                      </button>
                    )}{" "}
                    {disc && (
                      <button
                        className="link"
                        disabled={locked}
                        onClick={() => void run(api.removeBookDisc(id, number).then(setBook))}
                        title="Forget this disc's audio so it can be ripped again"
                      >
                        Remove
                      </button>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>

      <h2>Chapters</h2>
      <Chapters id={id} chapters={project.chapters} locked={locked} run={run} onOp={chapterOp} />

      <h2>Export</h2>
      <div className="card">
        <div className="row">
          <span className="grow muted">
            {project.info.output === "m4b"
              ? "One M4B file with chapter markers"
              : "One MP3 per track (per chapter, if you edit them)"}
          </span>
          {exportingNow ? (
            <button onClick={() => void run(api.cancelExport())}>Cancel</button>
          ) : (
            <button
              className="primary"
              disabled={locked || !project.chapters.length}
              onClick={() => void run(api.exportBook(id))}
            >
              {project.info.output === "m4b" ? "Export M4B" : "Export MP3s"}
            </button>
          )}
        </div>
        {exporting?.type === "progress" && <Bar value={exporting.fraction} />}
        {exporting?.type === "failed" && (
          <div className="banner bad">{exporting.cancelled ? "Export stopped." : exporting.message}</div>
        )}
        {exporting?.type === "done" && (
          <div className="banner good">
            Saved to {exporting.directory}{" "}
            <button className="link" onClick={() => void run(showInFolder(exporting.directory))}>
              Show files
            </button>
            {exporting.warnings.map((w) => (
              <div key={w} className="small muted">
                {w}
              </div>
            ))}
          </div>
        )}
        {exporting?.type !== "done" && project.exported.length > 0 && (
          <button className="link small" onClick={() => void run(showInFolder(project.exported[0]))}>
            Show the last export
          </button>
        )}
      </div>

      <div className="row" style={{ justifyContent: "flex-end", marginTop: 20 }}>
        <button className="danger" disabled={locked} onClick={() => void remove()}>
          Delete book…
        </button>
      </div>
    </div>
  );
}

function Chapters({
  id,
  chapters,
  locked,
  run,
  onOp,
}: {
  id: string;
  chapters: Chapter[];
  locked: boolean;
  run: Run;
  onOp: (op: ChapterOp) => Promise<void>;
}) {
  const [splitting, setSplitting] = useState<number | null>(null);
  const [splitAt, setSplitAt] = useState("");
  const total = chapters.reduce((sum, c) => sum + seconds(c), 0);
  const preview = (index: number, offset: number) =>
    void run(audio.play(api.previewChapter(id, index, offset, PREVIEW_SECONDS)));

  if (!chapters.length) {
    return <p className="muted">Chapters appear here once a disc is ripped.</p>;
  }

  const split = async (index: number) => {
    const at = parseTime(splitAt);
    if (at === null) return;
    await onOp({ type: "split", index, seconds: at });
    setSplitting(null);
  };

  return (
    <div className="card">
      <div className="row" style={{ marginBottom: 8 }}>
        <span className="grow muted">
          {chapters.length} chapters · {duration(total)}
        </span>
        <button disabled={locked} onClick={() => void onOp({ type: "fromSilence" })}>
          Chapters from pauses
        </button>
        <button disabled={locked} onClick={() => void onOp({ type: "perTrack" })}>
          One per track
        </button>
        <button disabled={locked} onClick={() => void onOp({ type: "joinDiscs" })}>
          Join across discs
        </button>
      </div>
      <table>
        <thead>
          <tr>
            <th className="number">#</th>
            <th>Title</th>
            <th className="time">Length</th>
            <th>Disc</th>
            <th />
          </tr>
        </thead>
        <tbody>
          {chapters.map((chapter, index) => (
            <tr key={`${index}-${chapter.title}-${seconds(chapter)}`}>
              <td className="number">{index + 1}</td>
              <td>
                <input
                  className="quiet"
                  aria-label={`Title of chapter ${index + 1}`}
                  defaultValue={chapter.title}
                  disabled={locked}
                  onKeyDown={(e) => e.key === "Enter" && e.currentTarget.blur()}
                  onBlur={(e) => {
                    const title = e.target.value.trim();
                    if (title && title !== chapter.title) void onOp({ type: "rename", index, title });
                  }}
                />
                {splitting === index && (
                  <form
                    className="row small"
                    onSubmit={(e) => {
                      e.preventDefault();
                      void split(index);
                    }}
                  >
                    Split at
                    <input
                      autoFocus
                      placeholder="m:ss"
                      style={{ width: 80 }}
                      value={splitAt}
                      onChange={(e) => setSplitAt(e.target.value)}
                    />
                    <button
                      type="button"
                      disabled={parseTime(splitAt) === null}
                      onClick={() => preview(index, parseTime(splitAt) ?? 0)}
                    >
                      ▶ Listen
                    </button>
                    <button type="submit" disabled={locked || parseTime(splitAt) === null}>
                      Split
                    </button>
                    <button type="button" className="plain" onClick={() => setSplitting(null)}>
                      Cancel
                    </button>
                  </form>
                )}
              </td>
              <td className="time">{duration(seconds(chapter))}</td>
              <td className="tight muted">{discsOf(chapter)}</td>
              <td className="tight">
                <button className="plain" title="Listen at the chapter break" onClick={() => preview(index, 0)}>
                  ▶
                </button>
                <button
                  className="plain"
                  disabled={locked}
                  onClick={() => {
                    setSplitting(index);
                    setSplitAt("");
                  }}
                >
                  Split…
                </button>
                <button className="plain" disabled={locked} onClick={() => void onOp({ type: "splitSilence", index })}>
                  Split at pauses
                </button>
                {index + 1 < chapters.length && (
                  <button className="plain" disabled={locked} onClick={() => void onOp({ type: "merge", index })}>
                    Merge ↓
                  </button>
                )}
              </td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}
