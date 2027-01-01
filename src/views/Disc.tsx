import { useState } from "react";
import type { Run, View } from "../App";
import { api, chooseImage, openLink, showInFolder } from "../api";
import { Bar, Cover, DiscArt, Status } from "../components/common";
import { Menu } from "../components/Menu";
import {
  date,
  duration,
  setAlbumArtist,
  showArtists,
  SOURCE_LABEL,
  STAGE_LABEL,
  swapArtistTitle,
  toNumber,
} from "../format";
import type {
  AlbumMetadata,
  AppInfo,
  Drive,
  Outcome,
  Settings,
  TrackMeta,
  TrackReport,
} from "../types";

interface Props {
  drive: Drive | null;
  info: AppInfo | null;
  settings: Settings | null;
  metadata: AlbumMetadata | undefined;
  excluded: number[];
  choosing: boolean;
  onExclude: (numbers: number[]) => void;
  onEdit: (metadata: AlbumMetadata) => void;
  onRip: (asMusic?: boolean) => void;
  onCancel: () => void;
  onMatches: () => void;
  onPhotos: () => void;
  onShow: (view: View) => void;
  run: Run;
}

export function DiscView(props: Props) {
  const { drive, info, metadata } = props;
  if (!drive) {
    return (
      <Empty title={info?.driveError ? "CD drives are unavailable" : "No CD drive found"}>
        <p className="muted">{info?.driveError ?? "Connect a CD or DVD drive. Jrip will notice it."}</p>
      </Empty>
    );
  }
  if (!drive.disc || !metadata) {
    return <NoDisc {...props} drive={drive} />;
  }
  return <DiscDetails {...props} drive={drive} metadata={metadata} />;
}

function Empty({ title, children }: { title: string; children?: React.ReactNode }) {
  return (
    <div className="empty">
      <DiscArt />
      <h2>{title}</h2>
      {children}
    </div>
  );
}

function NoDisc({ drive, info, onShow, run }: Props & { drive: Drive }) {
  const reading = drive.status === "notReady" || (drive.status === "ready" && !drive.error);
  return (
    <Empty title={drive.error ? "This disc can’t be read" : reading ? "Reading disc…" : "Insert a disc"}>
      {info?.ffmpegError && <FfmpegMissing error={info.ffmpegError} onShow={onShow} />}
      {drive.last && <Result outcome={drive.last} drive={drive.id} onShow={onShow} run={run} />}
      {drive.error ? (
        <>
          <p className="muted">{drive.error}</p>
          <div className="row">
            <button onClick={() => void run(api.rescan(drive.id))}>Try again</button>
            <button onClick={() => void run(api.eject(drive.id))}>Eject</button>
          </div>
        </>
      ) : (
        <p className="muted">
          Jrip looks it up automatically.
          <br />
          Drop audio files or folders here to re-tag them.
        </p>
      )}
    </Empty>
  );
}

function FfmpegMissing({ error, onShow }: { error: string; onShow: (view: View) => void }) {
  return (
    <div className="banner bad">
      FFmpeg is needed to save tracks: {error}{" "}
      <button className="link" onClick={() => onShow({ name: "settings" })}>
        Set its location
      </button>
    </div>
  );
}

function Result({
  outcome,
  drive,
  onShow,
  run,
}: {
  outcome: Outcome;
  drive: string;
  onShow: (view: View) => void;
  run: Run;
}) {
  const dismiss = (
    <button className="link" onClick={() => void run(api.dismissResult(drive))}>
      Dismiss
    </button>
  );
  if (outcome.type === "failed") {
    return (
      <div className="banner bad" role="status">
        <b>{outcome.cancelled ? "Ripping stopped" : "Ripping failed"}</b>
        {!outcome.cancelled && `: ${outcome.message}`} {dismiss}
      </div>
    );
  }
  if (outcome.type === "book") {
    return (
      <div className={`banner ${outcome.problems.length ? "warn" : "good"}`} role="status">
        <b>
          Disc {outcome.discNumber} of “{outcome.title}” is done.
        </b>{" "}
        {outcome.nextDisc ? `Insert disc ${outcome.nextDisc}.` : "All discs are in."}
        {outcome.problems.length > 0 && <div>Check tracks {outcome.problems.join(", ")}.</div>}
        <Warnings list={outcome.warnings} />
        <div className="row">
          <button className="link" onClick={() => onShow({ name: "book", id: outcome.bookId })}>
            Open book
          </button>
          {dismiss}
        </div>
      </div>
    );
  }
  const count = (status: TrackReport["status"]) => outcome.tracks.filter((t) => t.status === status).length;
  const summary = [
    count("verified") && `${count("verified")} verified`,
    count("consistent") && `${count("consistent")} consistent`,
    count("check") && `${count("check")} to check`,
  ]
    .filter(Boolean)
    .join(", ");
  return (
    <div className={`banner ${count("check") ? "warn" : "good"}`} role="status">
      <b>Ripped “{outcome.album}”</b> · {outcome.tracks.length} tracks: {summary}
      {count("check") > 0 && <div>Problem tracks are listed in Library → Problems for another try.</div>}
      <Warnings list={outcome.warnings} />
      <div className="row">
        <button className="link" onClick={() => void run(showInFolder(outcome.directory))}>
          Show files
        </button>
        {dismiss}
      </div>
    </div>
  );
}

function Warnings({ list }: { list: string[] }) {
  return (
    <>
      {list.map((warning) => (
        <div key={warning} className="small muted">
          {warning}
        </div>
      ))}
    </>
  );
}

function DiscDetails({
  drive,
  info,
  settings,
  metadata,
  excluded,
  choosing,
  onExclude,
  onEdit,
  onRip,
  onCancel,
  onMatches,
  onPhotos,
  onShow,
  run,
}: Props & { drive: Drive; metadata: AlbumMetadata }) {
  const [artistColumn, setArtistColumn] = useState(false);
  const disc = drive.disc!;
  const job = drive.job;
  const book = disc.book;
  const locked = !!job;
  const artists = !book && (artistColumn || showArtists(metadata));
  const reports = new Map<number, TrackReport>(
    (job?.reports ?? (drive.last?.type === "music" ? drive.last.tracks : [])).map((r) => [r.track, r]),
  );
  const match = disc.selected !== null ? disc.matches[disc.selected] : null;
  // A photo of another release drops the matched release from the details.
  const matched = {
    rejoice: metadata.rejoice,
    musicbrainz: metadata.musicbrainzRelease,
    discogs: metadata.discogsRelease,
  };
  const replaced = !!match && !matched[match.source];
  const waiting = disc.identifying && disc.matches.length === 0;
  const picking = choosing && !book && !job;
  const chosen = disc.tracks.filter((t) => !excluded.includes(t.number)).length;
  const reasons = new Map(metadata.rejoice ? disc.skipped.map((s) => [s.number, s.reason]) : []);

  const change = (patch: Partial<AlbumMetadata>) => onEdit({ ...metadata, ...patch });
  const changeTrack = (number: number, patch: Partial<TrackMeta>) =>
    change({ tracks: metadata.tracks.map((t) => (t.number === number ? { ...t, ...patch } : t)) });

  const chooseCover = async () => {
    const path = await chooseImage();
    if (typeof path === "string") await run(api.setCover(drive.id, path));
  };

  const tools = [
    { label: "Import tracks from a photo…", run: onPhotos },
    {
      label: "Clean up tags",
      run: () => void run(api.cleanMetadata(metadata).then(onEdit)),
    },
    { label: "Swap artists and titles", run: () => onEdit(swapArtistTitle(metadata)) },
    {
      label: "Use album artist on all tracks",
      run: () => change({ tracks: metadata.tracks.map((t) => ({ ...t, artist: metadata.albumArtist })) }),
    },
    {
      label: "Various Artists compilation",
      run: () => onEdit({ ...setAlbumArtist(metadata, "Various Artists"), compilation: true }),
    },
    { label: artistColumn ? "Hide track artists" : "Show track artists", run: () => setArtistColumn(!artistColumn) },
  ];

  const ripLabel = !book
    ? chosen < disc.tracks.length
      ? `Rip ${chosen} of ${disc.tracks.length} tracks`
      : "Rip"
    : book.state === "repeated"
      ? "Eject"
      : `Rip disc ${book.discNumber}${book.discTotal ? ` of ${book.discTotal}` : ""}`;

  return (
    <div className="disc">
      <div className="cover-column">
        <Cover
          src={job?.cover ?? disc.cover}
          onClick={locked ? undefined : () => void chooseCover()}
          title={locked ? undefined : "Choose a cover image, or drop one here"}
        />
        <div className="small muted">
          {disc.identifying
            ? "Looking up disc…"
            : replaced
              ? "Details from a photo"
              : match
                ? `Matched on ${SOURCE_LABEL[match.source]}`
                : disc.cdText
                  ? "Details from CD-Text"
                  : "No match found"}
          {disc.cover && !locked && (
            <>
              {" · "}
              <button className="link" onClick={() => void run(api.setCover(drive.id, null))}>
                Remove cover
              </button>
            </>
          )}
          {match?.source === "discogs" && (
            <div>
              <button className="link" onClick={() => void run(openLink(`https://www.discogs.com/release/${match.id}`))}>
                Data provided by Discogs.
              </button>
            </div>
          )}
        </div>
      </div>

      <div className="details">
        {info?.ffmpegError && <FfmpegMissing error={info.ffmpegError} onShow={onShow} />}
        {!job && drive.last && <Result outcome={drive.last} drive={drive.id} onShow={onShow} run={run} />}
        {disc.errors.map((error) => (
          <div key={error} className="banner warn">
            {error}
          </div>
        ))}
        {!job && book && (
          <div className={`banner ${book.state === "repeated" || book.warnings.length ? "warn" : ""}`}>
            <b>
              {book.state === "repeated"
                ? `Disc ${book.discNumber} of “${book.title}” is already ripped.`
                : book.state === "resume"
                  ? `Resume disc ${book.discNumber} of “${book.title}”.`
                  : `This disc joins “${book.title}” as disc ${book.discNumber}.`}
            </b>
            <Warnings list={book.warnings} />
            <div className="row">
              <button className="link" onClick={() => onShow({ name: "book", id: book.id })}>
                Open book
              </button>
              <button className="link" onClick={() => onRip(true)}>
                Rip as music instead
              </button>
              <button className="link" onClick={() => void run(api.useBook(null))}>
                Stop adding discs to this book
              </button>
            </div>
          </div>
        )}
        {!job && !book && disc.duplicates.length > 0 && drive.last?.type !== "music" && (
          <div className="banner warn">
            You ripped this disc before: “{disc.duplicates[0].album}” on {date(disc.duplicates[0].rippedAt)}.{" "}
            <button className="link" onClick={() => void run(showInFolder(disc.duplicates[0].directory))}>
              Show files
            </button>
          </div>
        )}

        {book ? (
          <div className="book-heading">
            <div className="album-title">{book.title}</div>
            <div className="album-artist">{book.author}</div>
            <div className="muted">
              Disc {book.discNumber}
              {book.discTotal > 0 && ` of ${book.discTotal}`}
            </div>
          </div>
        ) : (
          <>
            <input
              className="quiet album-title"
              aria-label="Album title"
              placeholder="Album title"
              value={metadata.album}
              disabled={locked}
              onChange={(e) => change({ album: e.target.value })}
            />
            <input
              className="quiet album-artist"
              aria-label="Album artist"
              placeholder="Album artist"
              value={metadata.albumArtist}
              disabled={locked}
              onChange={(e) => onEdit(setAlbumArtist(metadata, e.target.value))}
            />
            <div className="meta-row">
              <label>
                Year
                <input
                  className="quiet"
                  style={{ width: 64 }}
                  inputMode="numeric"
                  value={metadata.year ?? ""}
                  disabled={locked}
                  onChange={(e) => change({ year: toNumber(e.target.value) })}
                />
              </label>
              <label>
                Genre
                <input
                  className="quiet"
                  style={{ width: 140 }}
                  value={metadata.genre}
                  disabled={locked}
                  onChange={(e) => change({ genre: e.target.value })}
                />
              </label>
              <label>
                Disc
                <input
                  className="quiet"
                  style={{ width: 40 }}
                  inputMode="numeric"
                  aria-label="Disc number"
                  value={metadata.discNumber || ""}
                  disabled={locked}
                  onChange={(e) => change({ discNumber: toNumber(e.target.value) ?? 0 })}
                />
                of
                <input
                  className="quiet"
                  style={{ width: 40 }}
                  inputMode="numeric"
                  aria-label="Number of discs"
                  value={metadata.discTotal || ""}
                  disabled={locked}
                  onChange={(e) => change({ discTotal: toNumber(e.target.value) ?? 0 })}
                />
              </label>
              <label>
                <input
                  type="checkbox"
                  checked={metadata.compilation}
                  disabled={locked}
                  onChange={(e) => change({ compilation: e.target.checked })}
                />
                Compilation
              </label>
              {!locked && (
                <>
                  {disc.matches.length > 0 && (
                    <button className="link" onClick={onMatches}>
                      {disc.matches.length === 1 ? "1 match" : `${disc.matches.length} matches`}
                    </button>
                  )}
                  {disc.matches.length === 0 && !disc.identifying && (
                    <>
                      <button className="link" onClick={onMatches}>
                        Search by name
                      </button>
                      <button className="link" onClick={onPhotos}>
                        Read from a photo
                      </button>
                    </>
                  )}
                  <Menu label="Tag tools ▾" items={tools} />
                </>
              )}
            </div>
          </>
        )}

        <div className="tracks">
          <table>
            <thead>
              <tr>
                {picking && (
                  <th className="tight">
                    <input
                      type="checkbox"
                      aria-label="Rip all tracks"
                      checked={excluded.length === 0}
                      onChange={(e) => onExclude(e.target.checked ? [] : disc.tracks.map((t) => t.number))}
                    />
                  </th>
                )}
                <th className="number">#</th>
                <th>Title</th>
                {artists && <th>Artist</th>}
                <th className="time">Length</th>
                <th className="state">Status</th>
              </tr>
            </thead>
            <tbody>
              {disc.tracks.map(({ number, seconds }) => {
                const track = metadata.tracks.find((t) => t.number === number);
                const report = reports.get(number);
                const active = job?.track === number;
                const leftOut = job ? !job.tracks.includes(number) : picking && excluded.includes(number);
                return (
                  <tr key={number} className={active ? "active" : leftOut ? "left-out" : undefined}>
                    {picking && (
                      <td className="tight">
                        <input
                          type="checkbox"
                          aria-label={`Rip track ${number}`}
                          checked={!excluded.includes(number)}
                          onChange={(e) =>
                            onExclude(
                              e.target.checked ? excluded.filter((n) => n !== number) : [...excluded, number],
                            )
                          }
                        />
                      </td>
                    )}
                    <td className="number">{number}</td>
                    <td>
                      <input
                        className="quiet"
                        aria-label={`Title of track ${number}`}
                        value={track?.title ?? ""}
                        disabled={locked || !track || !!book}
                        onChange={(e) => changeTrack(number, { title: e.target.value })}
                      />
                    </td>
                    {artists && (
                      <td>
                        <input
                          className="quiet"
                          aria-label={`Artist of track ${number}`}
                          value={track?.artist ?? ""}
                          disabled={locked || !track}
                          onChange={(e) => changeTrack(number, { artist: e.target.value })}
                        />
                      </td>
                    )}
                    <td className="time">{duration(seconds)}</td>
                    <td className="state">
                      {report ? (
                        <Status report={report} />
                      ) : active ? (
                        <Bar className="mini-bar" value={job.fraction} />
                      ) : job?.tracks.includes(number) ? (
                        <span className="muted small">Waiting</span>
                      ) : leftOut && reasons.has(number) ? (
                        <span className="muted small">{reasons.get(number)}</span>
                      ) : null}
                    </td>
                  </tr>
                );
              })}
            </tbody>
          </table>
        </div>
      </div>

      <div className="actions">
        {job ? (
          <>
            <div className="row">
              <span className="grow">
                {STAGE_LABEL[job.stage]} track {job.track}
                {settings?.ripMode === "auto" && job.stage === "secure" && " (a read did not match)"}
              </span>
              <span className="muted">{Math.round(job.overall * 100)}%</span>
            </div>
            <Bar value={job.overall} />
            <button className="rip-button" onClick={onCancel}>
              Cancel
            </button>
          </>
        ) : (
          <div className="row" style={{ flexWrap: "nowrap" }}>
            <button
              className="primary rip-button"
              disabled={waiting}
              onClick={() => onRip()}
              title="Enter"
            >
              {waiting ? "Looking up disc…" : ripLabel}
            </button>
            <button className="rip-button" style={{ width: "auto" }} onClick={() => void run(api.eject(drive.id))} title="Eject">
              ⏏
            </button>
          </div>
        )}
        {waiting && (
          <button className="link small" onClick={() => onRip()}>
            Rip now without waiting
          </button>
        )}
      </div>
    </div>
  );
}
