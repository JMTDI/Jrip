import { useEffect, useState, type ReactNode } from "react";
import type { Run } from "../App";
import { api, chooseFolder, openLink } from "../api";
import { FORMAT_LABEL } from "../format";
import type { AppInfo, AudioFormat, Quality, Settings } from "../types";
import { DISCOGS_NOTICE } from "./About";

const KBPS: Partial<Record<AudioFormat, [keyof Quality, number[]]>> = {
  aac: ["aacKbps", [128, 160, 192, 256, 320]],
  opus: ["opusKbps", [96, 128, 160, 192, 256]],
  wma: ["wmaKbps", [128, 160, 192, 256, 320]],
  m4b: ["m4bKbps", [64, 96, 128, 160]],
};

const TOKENS =
  "{albumartist} {artist} {album} {year} {genre} {disc} {discs} {track} {title} {author} {narrator} {series} {seriesnum} {composer} {chapter}";

const AI_FIELDS = {
  local: { key: "aiLocalKey", model: "aiLocalModel" },
  gemini: { key: "aiGeminiKey", model: "aiGeminiModel" },
  puter: { key: "aiPuterToken", model: "aiPuterModel" },
} as const;

/** The settings a model list depends on, so a stale list is not offered. */
const aiSource = (s: Settings) => [s.aiProvider, s.aiLocalUrl, s[AI_FIELDS[s.aiProvider].key]].join("\n");

/** Anyone who knows an ntfy topic can read it, so make it hard to guess. */
const randomTopic = () =>
  "jrip-" + Array.from(crypto.getRandomValues(new Uint8Array(12)), (b) => (b % 36).toString(36)).join("");

export function SettingsView({
  settings,
  info,
  onSaved,
  run,
}: {
  settings: Settings;
  info: AppInfo | null;
  onSaved: (settings: Settings) => void;
  run: Run;
}) {
  const [draft, setDraft] = useState(settings);
  const dirty = JSON.stringify(draft) !== JSON.stringify(settings);
  useEffect(() => setDraft(settings), [settings]);
  const [models, setModels] = useState<{ source: string; list: string[] } | null>(null);
  const [checking, setChecking] = useState(false);
  const [tested, setTested] = useState("");

  const set = <K extends keyof Settings>(key: K, value: Settings[K]) => setDraft((d) => ({ ...d, [key]: value }));
  const quality = (key: keyof Quality, value: Quality[keyof Quality]) =>
    set("quality", { ...draft.quality, [key]: value });

  const save = () => void run(api.saveSettings(draft).then(onSaved));

  const testNotification = () =>
    void run(api.testNotification(draft).then(() => setTested(JSON.stringify(draft))));

  const checkAi = async () => {
    setChecking(true);
    const source = aiSource(draft);
    await run(api.aiModels(draft).then((list) => setModels({ source, list })));
    setChecking(false);
  };

  const toggle = (key: BooleanKey, label: string, hint?: ReactNode) => (
    <>
      <span />
      <label>
        <input type="checkbox" checked={draft[key]} onChange={(e) => set(key, e.target.checked)} /> {label}
      </label>
      {hint && <div className="hint">{hint}</div>}
    </>
  );

  const text = (key: TextKey, label: string, placeholder = "", password = false) => (
    <>
      <label htmlFor={key}>{label}</label>
      <input
        id={key}
        type={password ? "password" : "text"}
        autoComplete="off"
        spellCheck={false}
        value={draft[key]}
        placeholder={placeholder}
        onChange={(e) => set(key, e.target.value)}
      />
    </>
  );

  const number = (key: NumberKey, label: string, step: number, hint?: string) => (
    <>
      <label htmlFor={key}>{label}</label>
      <input
        id={key}
        type="number"
        step={step}
        style={{ width: 110 }}
        value={Number.isNaN(draft[key]) ? "" : draft[key]}
        onChange={(e) => set(key, e.target.value === "" ? 0 : Number(e.target.value))}
      />
      {hint && <div className="hint">{hint}</div>}
    </>
  );

  const browse = async (key: "outputDir", title: string) => {
    const folder = await chooseFolder(title);
    if (typeof folder === "string") set(key, folder);
  };

  const link = (url: string, label: string) => (
    <button type="button" className="link" onClick={() => void run(openLink(url))}>
      {label}
    </button>
  );

  const aiModel = AI_FIELDS[draft.aiProvider].model;
  const listed = models?.source === aiSource(draft) ? models.list : null;

  const bitrate = (format: AudioFormat, label: string) => {
    const entry = KBPS[format];
    if (!entry) return null;
    const [key, values] = entry;
    return (
      <>
        <label htmlFor={key}>{label}</label>
        <select id={key} value={draft.quality[key]} onChange={(e) => quality(key, Number(e.target.value))}>
          {values.map((v) => (
            <option key={v} value={v}>
              {v} kbps
            </option>
          ))}
        </select>
      </>
    );
  };

  return (
    <form
      className="page"
      onSubmit={(e) => {
        e.preventDefault();
        save();
      }}
    >
      <h2>Output</h2>
      <div className="card form">
        <label htmlFor="outputDir">Music folder</label>
        <div className="row" style={{ flexWrap: "nowrap" }}>
          <input
            id="outputDir"
            className="grow"
            value={draft.outputDir}
            placeholder={info?.outputDir ?? "Music/Jrip"}
            onChange={(e) => set("outputDir", e.target.value)}
          />
          <button type="button" onClick={() => void browse("outputDir", "Choose where to save music")}>
            Browse…
          </button>
        </div>
        <label htmlFor="format">Format</label>
        <select id="format" value={draft.format} onChange={(e) => set("format", e.target.value as AudioFormat)}>
          {Object.entries(FORMAT_LABEL).map(([value, label]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
        </select>
        {draft.format === "flac" && (
          <>
            <label htmlFor="flacLevel">Compression</label>
            <select id="flacLevel" value={draft.quality.flacLevel} onChange={(e) => quality("flacLevel", Number(e.target.value))}>
              {[0, 1, 2, 3, 4, 5, 6, 7, 8].map((v) => (
                <option key={v} value={v}>
                  Level {v}
                  {v === 5 ? " (default)" : v === 8 ? " (smallest)" : ""}
                </option>
              ))}
            </select>
          </>
        )}
        {draft.format === "mp3" && (
          <>
            <label htmlFor="mp3">Quality</label>
            <select id="mp3" value={draft.quality.mp3} onChange={(e) => quality("mp3", e.target.value as Quality["mp3"])}>
              <option value="v0">Variable V0 (about 245 kbps)</option>
              <option value="v2">Variable V2 (about 190 kbps)</option>
              <option value="cbr320">320 kbps</option>
              <option value="cbr192">192 kbps</option>
            </select>
          </>
        )}
        {draft.format === "vorbis" && (
          <>
            <label htmlFor="vorbis">Quality</label>
            <select id="vorbis" value={draft.quality.vorbisQuality} onChange={(e) => quality("vorbisQuality", Number(e.target.value))}>
              {[3, 4, 5, 6, 7, 8, 9, 10].map((v) => (
                <option key={v} value={v}>
                  q{v}
                </option>
              ))}
            </select>
          </>
        )}
        {bitrate(draft.format, "Bitrate")}
        {draft.format !== "m4b" && bitrate("m4b", "Audiobook M4B bitrate")}
      </div>

      <h2>Ripping</h2>
      <div className="card form">
        <label htmlFor="ripMode">Reading</label>
        <select id="ripMode" value={draft.ripMode} onChange={(e) => set("ripMode", e.target.value as Settings["ripMode"])}>
          <option value="auto">Auto: fast, verify, re-read on problems</option>
          <option value="fast">Always fast</option>
          <option value="secure">Always secure</option>
        </select>
        {number("readOffset", "Read offset (samples)", 1, "Your drive model's offset. Leave 0 if unknown.")}
        {toggle("ejectAfter", "Eject the disc when done")}
        {toggle("autoRip", "Start ripping when a disc is inserted", "Discs already in the library are skipped.")}
      </div>

      <h2>Tags and files</h2>
      <div className="card form">
        {toggle("fixCapitalization", "Fix capitalization of new matches")}
        <label htmlFor="featStyle">Featured artists</label>
        <select id="featStyle" value={draft.featStyle} onChange={(e) => set("featStyle", e.target.value as Settings["featStyle"])}>
          <option value="keep">Leave where they are</option>
          <option value="title">Put “feat.” in the title</option>
          <option value="artist">Put “feat.” in the artist</option>
        </select>
        {toggle("unifyArtists", "Use library spellings for known artists")}
        {toggle("embedCover", "Embed cover art in files")}
        {toggle("folderImage", "Save cover.jpg in the album folder")}
        {text("musicTemplate", "Album template")}
        {text("compilationTemplate", "Compilation template")}
        {text("bookTemplate", "Audiobook template")}
        {text("bookMp3Template", "Audiobook MP3 template")}
        <div className="hint selectable">
          {TOKENS}. Use / for folders. [Text in brackets] is left out when a value inside it is empty.
        </div>
      </div>

      <h2>Online lookups</h2>
      <div className="card form">
        {toggle(
          "rejoiceEnabled",
          "Look up discs on Rejoice Music first",
          "Used with Rejoice Music’s permission, for track listings only; Jrip never downloads their audio.",
        )}
        {draft.rejoiceEnabled && (
          <>
            <label htmlFor="rejoiceInstruments">Instrumental tracks</label>
            <select
              id="rejoiceInstruments"
              value={draft.rejoiceInstruments}
              onChange={(e) => set("rejoiceInstruments", e.target.value as Settings["rejoiceInstruments"])}
            >
              <option value="keep">Rip all tracks</option>
              <option value="skip">Leave out tracks with instruments</option>
              <option value="only">Rip only tracks with instruments</option>
            </select>
            {toggle("rejoiceSkipDrums", "Leave out tracks with drums")}
            <div className="hint">These apply to discs matched on Rejoice Music. You can still tick tracks by hand.</div>
          </>
        )}
        {toggle("musicbrainzEnabled", "Look up discs on MusicBrainz and the Cover Art Archive")}
        {toggle(
          "ctdbEnabled",
          "Verify rips with the CUETools Database",
          "Read-only lookups; nothing is uploaded. Without it, Jrip reads twice and compares.",
        )}
        <label htmlFor="discogsToken">Discogs token</label>
        <input
          id="discogsToken"
          type="password"
          autoComplete="off"
          value={draft.discogsToken}
          placeholder="Optional"
          onChange={(e) => set("discogsToken", e.target.value)}
        />
        <div className="hint">
          Adds Discogs matches.{" "}
          <button type="button" className="link" onClick={() => void run(openLink("https://www.discogs.com/settings/developers"))}>
            Create a personal token
          </button>
          . {DISCOGS_NOTICE}
        </div>
      </div>

      <h2>Notifications</h2>
      <div className="card form">
        {toggle("desktopNotifications", "Notify me when a job ends", "Only while Jrip is in the background.")}
        <label htmlFor="ntfyTopic">ntfy topic</label>
        <div className="row" style={{ flexWrap: "nowrap" }}>
          <input
            id="ntfyTopic"
            className="grow"
            autoComplete="off"
            spellCheck={false}
            value={draft.ntfyTopic}
            placeholder="Off"
            onChange={(e) => set("ntfyTopic", e.target.value)}
          />
          <button type="button" onClick={() => set("ntfyTopic", randomTopic())}>
            Generate
          </button>
        </div>
        <div className="hint">
          For push notifications on your phone, subscribe to this topic in the {link("https://ntfy.sh", "ntfy app")}.
          Anyone who knows the topic can read it, so keep it hard to guess.
        </div>
        {draft.ntfyTopic.trim() !== "" && (
          <>
            {text("ntfyServer", "ntfy server", "https://ntfy.sh")}
            {text("ntfyToken", "Access token", "Only for protected topics", true)}
          </>
        )}
        <span />
        <div className="row">
          <button type="button" onClick={testNotification}>
            Send a test
          </button>
          {tested === JSON.stringify(draft) && <span className="muted small">Sent.</span>}
        </div>
      </div>

      <h2>Track lists from photos</h2>
      <div className="card form">
        <label htmlFor="aiProvider">AI service</label>
        <select
          id="aiProvider"
          value={draft.aiProvider}
          onChange={(e) => set("aiProvider", e.target.value as Settings["aiProvider"])}
        >
          <option value="local">Local AI (Ollama, LM Studio, llama.cpp…)</option>
          <option value="gemini">Google Gemini</option>
          <option value="puter">Puter</option>
        </select>
        {draft.aiProvider === "local" && (
          <>
            {text("aiLocalUrl", "Server address", "http://localhost:11434/v1")}
            {text("aiLocalKey", "API key", "Only if the server needs one", true)}
          </>
        )}
        {draft.aiProvider === "gemini" && (
          <>
            {text("aiGeminiKey", "API key", "", true)}
            <div className="hint">{link("https://aistudio.google.com/apikey", "Create a Gemini API key")}.</div>
          </>
        )}
        {draft.aiProvider === "puter" && (
          <>
            {text("aiPuterToken", "Auth token", "", true)}
            <div className="hint">
              {link("https://puter.com/dashboard#account", "Create a token on your Puter account page")}.
            </div>
          </>
        )}
        <label htmlFor={aiModel}>Model</label>
        <div className="row" style={{ flexWrap: "nowrap" }}>
          {listed ? (
            <select id={aiModel} className="grow" value={draft[aiModel]} onChange={(e) => set(aiModel, e.target.value)}>
              <option value="">Automatic</option>
              {[...new Set([draft[aiModel], ...listed])].filter(Boolean).map((m) => (
                <option key={m} value={m}>
                  {m}
                </option>
              ))}
            </select>
          ) : (
            <input
              id={aiModel}
              className="grow"
              autoComplete="off"
              spellCheck={false}
              value={draft[aiModel]}
              placeholder="Automatic"
              onChange={(e) => set(aiModel, e.target.value)}
            />
          )}
          <button type="button" disabled={checking} onClick={() => void checkAi()}>
            {checking ? "Checking…" : "Check connection"}
          </button>
        </div>
        <div className="hint">
          {listed && `Connected: ${listed.length} ${listed.length === 1 ? "model" : "models"}. `}
          {draft.aiProvider === "local"
            ? "Needs a model that reads images. Photos go only to this server."
            : "Photos are sent to this service only when you import them."}
        </div>
      </div>

      <h2>Audiobooks</h2>
      <div className="card form">
        {number("silenceDb", "Pause level (dB)", 1, "Quieter than this counts as a pause.")}
        {number("silenceSeconds", "Shortest pause (seconds)", 0.1)}
        {toggle("levelVolume", "Level the volume between discs")}
        {number("targetLufs", "Target loudness (LUFS)", 0.5)}
      </div>

      <h2>App</h2>
      <div className="card form">
        <label htmlFor="theme">Theme</label>
        <select id="theme" value={draft.theme} onChange={(e) => set("theme", e.target.value as Settings["theme"])}>
          <option value="system">Match the system</option>
          <option value="dark">Dark</option>
          <option value="light">Light</option>
        </select>
        {text("ffmpegPath", "FFmpeg path", info?.ffmpegPath ?? "Bundled FFmpeg")}
        <div className="hint">
          {info?.ffmpegVersion ? `Using FFmpeg ${info.ffmpegVersion}.` : (info?.ffmpegError ?? "")} Leave empty to use
          the bundled one.
        </div>
      </div>

      <div className="row" style={{ justifyContent: "flex-end", position: "sticky", bottom: 0, padding: "10px 0", background: "var(--bg)" }}>
        <button type="button" className="plain" onClick={() => void run(api.defaultSettings().then(setDraft))}>
          Restore defaults
        </button>
        {dirty && (
          <button type="button" onClick={() => setDraft(settings)}>
            Discard
          </button>
        )}
        <button type="submit" className="primary" disabled={!dirty}>
          Save settings
        </button>
      </div>
    </form>
  );
}

type KeysOfType<T> = { [K in keyof Settings]: Settings[K] extends T ? K : never }[keyof Settings];
type BooleanKey = KeysOfType<boolean>;
type NumberKey = KeysOfType<number>;
type TextKey =
  | "musicTemplate"
  | "compilationTemplate"
  | "bookTemplate"
  | "bookMp3Template"
  | "ffmpegPath"
  | "ntfyServer"
  | "ntfyToken"
  | "aiLocalUrl"
  | "aiLocalKey"
  | "aiGeminiKey"
  | "aiPuterToken";
