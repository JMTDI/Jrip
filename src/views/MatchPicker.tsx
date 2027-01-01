import { useState, type FormEvent } from "react";
import type { Run } from "../App";
import { api, openLink } from "../api";
import { Modal } from "../components/common";
import { SOURCE_LABEL } from "../format";
import type { Drive, Match } from "../types";

function details(m: Match) {
  return [m.date, m.country, m.label, m.catalog, m.format, m.barcode, m.disambiguation]
    .filter(Boolean)
    .join(" · ");
}

export function MatchPicker({ drive, run, onClose }: { drive: Drive; run: Run; onClose: () => void }) {
  const disc = drive.disc!;
  const [artist, setArtist] = useState(disc.metadata.albumArtist.replace(/^Unknown Artist$/, ""));
  const [title, setTitle] = useState(disc.metadata.album.replace(/^Unknown Album$/, ""));
  const [busy, setBusy] = useState(false);

  const search = async (event: FormEvent) => {
    event.preventDefault();
    setBusy(true);
    await run(api.searchMatches(drive.id, artist, title));
    setBusy(false);
  };

  const pick = (index: number) => {
    void run(api.selectMatch(drive.id, index));
    onClose();
  };

  return (
    <Modal title="Choose the matching release" onClose={onClose}>
      <form className="row" onSubmit={(e) => void search(e)}>
        <input className="grow" placeholder="Artist" value={artist} onChange={(e) => setArtist(e.target.value)} />
        <input className="grow" placeholder="Album" value={title} onChange={(e) => setTitle(e.target.value)} />
        <button type="submit" disabled={busy || !(artist.trim() || title.trim())}>
          {busy ? "Searching…" : "Search"}
        </button>
      </form>
      <p className="small muted">
        {disc.matches.length === 0
          ? "No releases match this disc yet. Search by name above."
          : "Several pressings can share the same disc; pick the one that matches your case."}
      </p>
      {disc.matches.map((m, index) => (
        <button
          key={`${m.source}-${m.id}`}
          className={`match ${disc.selected === index ? "selected" : ""}`}
          onClick={() => pick(index)}
        >
          <b>{m.title}</b> — {m.artist}
          {m.exact && <span className="badge good">Matches this disc</span>}
          {m.source !== "musicbrainz" && <span className="badge">{SOURCE_LABEL[m.source]}</span>}
          {m.trackCount !== null && m.trackCount !== disc.tracks.length && (
            <span className="badge">{m.trackCount} tracks</span>
          )}
          <div className="small muted">{details(m)}</div>
        </button>
      ))}
      {disc.matches.some((m) => m.source === "discogs") && (
        <p className="small">
          <button className="link" onClick={() => void run(openLink("https://www.discogs.com"))}>
            Data provided by Discogs.
          </button>
        </p>
      )}
    </Modal>
  );
}
