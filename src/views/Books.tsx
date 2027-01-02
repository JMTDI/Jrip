import { useEffect, useState, type FormEvent } from "react";
import type { Run } from "../App";
import { api, fileUrl } from "../api";
import { Cover, Modal } from "../components/common";
import { toNumber } from "../format";
import type { BookInfo, BookSummary, BookView, Drive } from "../types";

export const NEW_BOOK: BookInfo = {
  title: "",
  author: "",
  narrator: "",
  series: "",
  seriesNumber: "",
  year: null,
  genre: "Audiobook",
  discTotal: 0,
  output: "mp3",
  autoJoin: false,
  musicbrainzRelease: "",
};

/** The fields shared by the new-book dialog and the book page. */
export function BookFields({ info, onChange }: { info: BookInfo; onChange: (info: BookInfo) => void }) {
  const text = (key: "title" | "author" | "narrator" | "series" | "seriesNumber" | "genre", label: string) => (
    <>
      <label htmlFor={`book-${key}`}>{label}</label>
      <input id={`book-${key}`} value={info[key]} onChange={(e) => onChange({ ...info, [key]: e.target.value })} />
    </>
  );
  return (
    <div className="form">
      {text("title", "Title")}
      {text("author", "Author")}
      {text("narrator", "Narrator")}
      {text("series", "Series")}
      {text("seriesNumber", "Number in series")}
      <label htmlFor="book-year">Year</label>
      <input
        id="book-year"
        inputMode="numeric"
        value={info.year ?? ""}
        onChange={(e) => onChange({ ...info, year: toNumber(e.target.value) })}
      />
      {text("genre", "Genre")}
      <label htmlFor="book-discs">Number of discs</label>
      <input
        id="book-discs"
        inputMode="numeric"
        placeholder="Unknown"
        value={info.discTotal || ""}
        onChange={(e) => onChange({ ...info, discTotal: toNumber(e.target.value) ?? 0 })}
      />
      <label htmlFor="book-output">Save as</label>
      <select
        id="book-output"
        value={info.output}
        onChange={(e) => {
          const output = e.target.value as BookInfo["output"];
          // Only a single file needs chapters joined across discs; separate files follow the tracks.
          onChange({ ...info, output, autoJoin: output === "m4b" });
        }}
      >
        <option value="mp3">One MP3 per track</option>
        <option value="m4b">One M4B file with chapters</option>
      </select>
      <span />
      <label>
        <input type="checkbox" checked={info.autoJoin} onChange={(e) => onChange({ ...info, autoJoin: e.target.checked })} />{" "}
        Join chapters that continue onto the next disc
      </label>
    </div>
  );
}

export function NewBookModal({
  drive,
  defaults,
  confirm = "Create",
  run,
  onClose,
  onCreated,
}: {
  /** The drive whose disc cover the book starts with. */
  drive: string | null;
  defaults: Partial<BookInfo>;
  confirm?: string;
  run: Run;
  onClose: () => void;
  onCreated: (book: BookView) => void;
}) {
  const [info, setInfo] = useState<BookInfo>({ ...NEW_BOOK, ...defaults });
  const submit = (e?: FormEvent) => {
    e?.preventDefault();
    if (info.title.trim()) void run(api.createBook(info, drive).then(onCreated));
  };
  return (
    <Modal
      title="New audiobook"
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>Cancel</button>
          <button className="primary" disabled={!info.title.trim()} onClick={() => submit()}>
            {confirm}
          </button>
        </>
      }
    >
      <p className="muted">Enter these once; they are used for every disc.</p>
      <form onSubmit={submit}>
        <BookFields info={info} onChange={setInfo} />
        <button type="submit" hidden />
      </form>
    </Modal>
  );
}

export function Books({
  version,
  run,
  drive,
  onOpen,
}: {
  version: number;
  run: Run;
  drive: Drive | null;
  onOpen: (id: string) => void;
}) {
  const [books, setBooks] = useState<BookSummary[] | null>(null);
  const [creating, setCreating] = useState(false);

  useEffect(() => {
    void run(api.books().then(setBooks));
  }, [version, run]);

  return (
    <div className="page">
      <div className="row" style={{ marginBottom: 14 }}>
        <p className="muted grow">Rip a book over several discs into one M4B or a set of MP3s.</p>
        <button className="primary" onClick={() => setCreating(true)}>
          New audiobook
        </button>
      </div>
      {books && !books.length && <p className="muted">No audiobooks yet. Insert the first disc, then choose New audiobook.</p>}
      <div className="shelf">
        {books?.map((book) => (
          <button key={book.id} className="shelf-item" onClick={() => onOpen(book.id)}>
            <Cover src={book.cover ? fileUrl(book.cover) : null} />
            <div className="ellipsis">
              <b>{book.title}</b>
            </div>
            <div className="ellipsis small muted">{book.author}</div>
            <div className="small muted">
              {book.exported
                ? "Exported"
                : book.nextDisc
                  ? `Next: disc ${book.nextDisc}${book.discTotal ? ` of ${book.discTotal}` : ""}`
                  : `${book.discsDone} discs ripped`}
            </div>
          </button>
        ))}
      </div>
      {creating && (
        <NewBookModal
          drive={drive?.disc ? drive.id : null}
          defaults={drive?.disc ? { discTotal: drive.disc.metadata.discTotal > 1 ? drive.disc.metadata.discTotal : 0 } : {}}
          run={run}
          onClose={() => setCreating(false)}
          onCreated={(book) => {
            setCreating(false);
            onOpen(book.project.id);
          }}
        />
      )}
    </div>
  );
}
