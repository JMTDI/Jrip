import { useEffect, useState } from "react";
import type { Run } from "../App";
import { api, openLink, showInFolder } from "../api";
import type { AppInfo } from "../types";

export const DISCOGS_NOTICE =
  "This application uses Discogs’ API but is not affiliated with, sponsored or endorsed by Discogs. “Discogs” is a trademark of Zink Media, LLC.";

const SHORTCUTS: [string, string][] = [
  ["Enter", "Rip the disc"],
  ["Esc", "Back, close, or cancel ripping"],
  ["Ctrl+E", "Eject"],
  ["Ctrl+R", "Read the disc again"],
  ["Ctrl+M", "Choose another match"],
  ["Ctrl+L", "Library"],
  ["Ctrl+B", "Audiobooks"],
  ["Ctrl+T", "Re-tag files"],
  ["Ctrl+O", "Open audio files"],
  ["Ctrl+,", "Settings"],
  ["Ctrl+1–9", "Switch drive"],
];

const LINKS: [string, string][] = [
  ["Rejoice Music", "https://app.rejoicemusic.org"],
  ["MusicBrainz", "https://musicbrainz.org"],
  ["Cover Art Archive", "https://coverartarchive.org"],
  ["CUETools Database", "http://db.cuetools.net"],
  ["Discogs", "https://www.discogs.com"],
  ["libcdio", "https://www.gnu.org/software/libcdio/"],
  ["FFmpeg", "https://ffmpeg.org"],
];

export function About({ info, run }: { info: AppInfo | null; run: Run }) {
  const [licenses, setLicenses] = useState<string | null>(null);
  const [notices, setNotices] = useState<string | null>(null);
  const mac = info?.platform.startsWith("macos");

  useEffect(() => {
    void run(api.licenses().then(setLicenses));
  }, [run]);

  return (
    <div className="page">
      <h1>Jrip {info?.version}</h1>
      <p className="muted selectable">
        {info?.platform}
        {info?.ffmpegVersion && ` · FFmpeg ${info.ffmpegVersion}`}
      </p>
      <p>
        Free software under the GNU General Public License, version 3 or later.{" "}
        <button className="link" onClick={() => void run(openLink("https://github.com/JMTDI/Jrip"))}>
          Source code
        </button>
      </p>
      <p>
        Disc details from Rejoice Music (with its permission) and MusicBrainz, cover art from the Cover Art Archive,
        verification from the CUETools Database. Optional matches: Discogs. {DISCOGS_NOTICE}
      </p>
      <div className="row">
        {LINKS.map(([name, url]) => (
          <button key={name} className="link" onClick={() => void run(openLink(url))}>
            {name}
          </button>
        ))}
      </div>
      {info && (
        <p className="small muted selectable">
          Library and settings: {info.dataDir}{" "}
          <button className="link" onClick={() => void run(showInFolder(info.dataDir))}>
            Show
          </button>
        </p>
      )}

      <h2>Keyboard shortcuts</h2>
      <div className="card">
        <table>
          <tbody>
            {SHORTCUTS.map(([keys, action]) => (
              <tr key={keys}>
                <td className="tight">
                  <kbd>{mac ? keys.replace("Ctrl+", "⌘") : keys}</kbd>
                </td>
                <td>{action}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>

      <h2>Third-party licenses</h2>
      <pre className="licenses card">{licenses ?? "Loading…"}</pre>
      {notices === null ? (
        <button
          className="link"
          onClick={() =>
            void run(import("../../THIRD_PARTY_NOTICES.txt?raw").then((file) => setNotices(file.default)))
          }
        >
          Show copyright notices and license texts
        </button>
      ) : (
        <pre className="licenses card">{notices}</pre>
      )}
    </div>
  );
}
