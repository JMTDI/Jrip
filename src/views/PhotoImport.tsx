import { useCallback, useEffect, useRef, useState } from "react";
import { api, chooseImages, isImage, onFileDrop } from "../api";
import { Modal } from "../components/common";
import { duration } from "../format";
import type { AlbumMetadata, PhotoResult, Settings } from "../types";

const MAX_PHOTOS = 6;
const MAX_EDGE = 2000;

const SERVICES: Record<Settings["aiProvider"], string> = {
  local: "your local AI server",
  gemini: "Google Gemini",
  puter: "Puter",
};

/** Shrinks a photo, so uploads stay small and local models stay quick. */
async function shrink(source: string | HTMLVideoElement): Promise<string> {
  let picture: HTMLImageElement | HTMLVideoElement;
  let size: [number, number];
  if (typeof source === "string") {
    picture = new Image();
    picture.src = source;
    await picture.decode();
    size = [picture.naturalWidth, picture.naturalHeight];
  } else {
    picture = source;
    size = [source.videoWidth, source.videoHeight];
  }
  const scale = Math.min(1, MAX_EDGE / Math.max(...size));
  const canvas = document.createElement("canvas");
  canvas.width = Math.round(size[0] * scale);
  canvas.height = Math.round(size[1] * scale);
  canvas.getContext("2d")!.drawImage(picture, 0, 0, canvas.width, canvas.height);
  return canvas.toDataURL("image/jpeg", 0.88);
}

const dataUrl = (file: Blob) =>
  new Promise<string>((resolve, reject) => {
    const reader = new FileReader();
    reader.onload = () => resolve(reader.result as string);
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(file);
  });

const stop = (stream: MediaStream) => stream.getTracks().forEach((t) => t.stop());

/** Reads the disc's track list from photos with the AI service chosen in Settings. */
export function PhotoImport({
  drive,
  metadata,
  provider,
  onApply,
  onSettings,
  onClose,
}: {
  drive: string;
  metadata: AlbumMetadata;
  provider: Settings["aiProvider"];
  onApply: (result: PhotoResult) => void;
  onSettings: () => void;
  onClose: () => void;
}) {
  const [photos, setPhotos] = useState<string[]>([]);
  const [camera, setCamera] = useState<MediaStream | null>(null);
  const [reading, setReading] = useState(false);
  const [seconds, setSeconds] = useState(0);
  const [result, setResult] = useState<PhotoResult | null>(null);
  const [error, setError] = useState("");
  const video = useRef<HTMLVideoElement>(null);
  const open = useRef(true);

  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);

  useEffect(() => {
    if (!reading) return;
    const started = Date.now();
    setSeconds(0);
    const timer = setInterval(() => setSeconds(Math.floor((Date.now() - started) / 1000)), 1000);
    return () => clearInterval(timer);
  }, [reading]);

  useEffect(() => {
    if (!camera) return;
    if (video.current) video.current.srcObject = camera;
    return () => stop(camera);
  }, [camera]);

  const add = useCallback(async (sources: (string | HTMLVideoElement)[]) => {
    try {
      const added: string[] = [];
      for (const source of sources) added.push(await shrink(source));
      setPhotos((all) => [...all, ...added].slice(0, MAX_PHOTOS));
      setError("");
    } catch {
      setError("That picture could not be read. Use a JPEG or PNG photo.");
    }
  }, []);

  const addFiles = useCallback(
    async (paths: string[]) => {
      try {
        await add(await Promise.all(paths.slice(0, MAX_PHOTOS).map(api.imagePreview)));
      } catch (e) {
        setError(String(e));
      }
    },
    [add],
  );

  useEffect(() => {
    const onPaste = (e: ClipboardEvent) => {
      const files = Array.from(e.clipboardData?.files ?? []).filter((f) => f.type.startsWith("image/"));
      if (!files.length) return;
      e.preventDefault();
      void Promise.all(files.map(dataUrl)).then(add);
    };
    window.addEventListener("paste", onPaste);
    const drops = onFileDrop((paths) => void addFiles(paths.filter(isImage)));
    return () => {
      window.removeEventListener("paste", onPaste);
      void drops.then((unlisten) => unlisten());
    };
  }, [add, addFiles]);

  const openCamera = async () => {
    setError("");
    try {
      const stream = await navigator.mediaDevices.getUserMedia({
        video: { facingMode: "environment", width: { ideal: 1920 }, height: { ideal: 1080 } },
      });
      if (open.current) setCamera(stream);
      else stop(stream);
    } catch (e) {
      const why = e instanceof Error ? e.message || e.name : String(e);
      setError(`The camera can’t be used (${why}). Choose a photo instead, such as one taken with your phone.`);
    }
  };

  const choose = async () => {
    const paths = await chooseImages();
    if (paths) await addFiles(paths);
  };

  const read = async () => {
    setCamera(null);
    setReading(true);
    setError("");
    try {
      const next = await api.readPhotos(drive, metadata, photos);
      if (open.current) setResult(next);
    } catch (e) {
      if (open.current) setError(String(e));
    } finally {
      if (open.current) setReading(false);
    }
  };

  if (result) {
    const found = result.metadata;
    return (
      <Modal
        title="Check the track list"
        onClose={onClose}
        footer={
          <>
            <button onClick={() => setResult(null)}>Back</button>
            <button
              className="primary"
              onClick={() => {
                onApply(result);
                onClose();
              }}
            >
              Use these details
            </button>
          </>
        }
      >
        {result.notes.map((note) => (
          <div key={note} className="banner warn">
            {note}
          </div>
        ))}
        <p className="selectable">
          <b>{found.album || "Unknown album"}</b> — {found.albumArtist}
          <span className="muted">
            {[found.year, found.genre].filter(Boolean).map((v) => ` · ${v}`)}
          </span>
        </p>
        <table className="preview selectable">
          <tbody>
            {found.tracks.map((t) => (
              <tr key={t.number}>
                <td className="number">{t.number}</td>
                <td>{t.title}</td>
                <td className="muted">{t.artist !== found.albumArtist && t.artist}</td>
              </tr>
            ))}
          </tbody>
        </table>
        <p className="small muted">Read by {result.model}. You can still edit everything afterwards.</p>
      </Modal>
    );
  }

  return (
    <Modal
      title="Import tracks from a photo"
      onClose={onClose}
      footer={
        <>
          <button onClick={onClose}>Cancel</button>
          <button className="primary" disabled={!photos.length || reading} onClick={() => void read()}>
            {reading ? "Reading…" : "Read track list"}
          </button>
        </>
      }
    >
      <p className="muted">
        Photograph the back of the case, the disc or the booklet. The photos are sent to {SERVICES[provider]}.
      </p>
      <div className="row">
        <button disabled={reading || photos.length >= MAX_PHOTOS || !!camera} onClick={() => void openCamera()}>
          Use camera
        </button>
        <button disabled={reading || photos.length >= MAX_PHOTOS} onClick={() => void choose()}>
          Choose photos…
        </button>
        <span className="small muted">or paste or drop pictures here</span>
      </div>
      {camera && (
        <div className="camera">
          <video ref={video} autoPlay playsInline muted />
          <div className="row">
            <button
              className="primary"
              disabled={photos.length >= MAX_PHOTOS}
              onClick={() => video.current?.videoWidth && void add([video.current])}
            >
              Take photo
            </button>
            <button onClick={() => setCamera(null)}>Close camera</button>
          </div>
        </div>
      )}
      {photos.length > 0 && (
        <div className="photos">
          {photos.map((photo, i) => (
            <figure key={i}>
              <img src={photo} alt={`Photo ${i + 1}`} />
              <button
                aria-label={`Remove photo ${i + 1}`}
                disabled={reading}
                onClick={() => setPhotos((all) => all.filter((_, j) => j !== i))}
              >
                ✕
              </button>
            </figure>
          ))}
        </div>
      )}
      {reading && (
        <p role="status">
          Reading the photos… {duration(seconds)}
          {provider === "local" && " · Without a graphics card, a local model can take 10 minutes or more."}
        </p>
      )}
      {error && (
        <div className="banner bad" role="alert">
          {error}{" "}
          <button className="link" onClick={onSettings}>
            AI settings
          </button>
        </div>
      )}
    </Modal>
  );
}
