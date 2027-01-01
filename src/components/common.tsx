import { useEffect, type ReactNode } from "react";
import { STATUS_LABEL } from "../format";
import type { TrackReport, TrackStatus } from "../types";

export function Cover({ src, onClick, title }: { src: string | null; onClick?: () => void; title?: string }) {
  const picture = src ? (
    <img src={src} alt="Cover" draggable={false} />
  ) : (
    <DiscArt />
  );
  return onClick ? (
    <button className="cover" onClick={onClick} title={title}>
      {picture}
    </button>
  ) : (
    <div className="cover" title={title}>
      {picture}
    </div>
  );
}

export function DiscArt() {
  return (
    <svg viewBox="0 0 100 100" aria-hidden="true" fill="none" stroke="currentColor">
      <circle cx="50" cy="50" r="46" strokeWidth="3" />
      <circle cx="50" cy="50" r="14" strokeWidth="3" />
      <circle cx="50" cy="50" r="5" strokeWidth="3" />
      <path d="M50 12a38 38 0 0 1 38 38" strokeWidth="3" />
    </svg>
  );
}

export function Bar({ value, className = "" }: { value: number; className?: string }) {
  return (
    <div className={`bar ${className}`} role="progressbar" aria-valuenow={Math.round(value * 100)}>
      <div style={{ width: `${Math.min(1, Math.max(0, value)) * 100}%` }} />
    </div>
  );
}

export function Status({ status, report }: { status?: TrackStatus | null; report?: TrackReport }) {
  const value = report?.status ?? status;
  if (!value) return null;
  const detail = [
    report?.reason,
    report?.confidence ? `${report.confidence} matching rips in the database` : "",
  ]
    .filter(Boolean)
    .join(" · ");
  return (
    <span className={`status-${value}`} title={detail || undefined}>
      {value === "check" ? "⚠ " : "✓ "}
      {STATUS_LABEL[value]}
    </span>
  );
}

export function Modal({
  title,
  onClose,
  children,
  footer,
}: {
  title: string;
  onClose: () => void;
  children: ReactNode;
  footer?: ReactNode;
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopImmediatePropagation();
      onClose();
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [onClose]);

  return (
    <div className="scrim" onMouseDown={(e) => e.target === e.currentTarget && onClose()}>
      <div className="modal" role="dialog" aria-label={title} data-modal>
        <h2>{title}</h2>
        <div className="body">{children}</div>
        <div className="foot">{footer ?? <button onClick={onClose}>Close</button>}</div>
      </div>
    </div>
  );
}
