import { useEffect, useRef, useState } from "react";

export interface MenuItem {
  label: string;
  shortcut?: string;
  run: () => void;
  disabled?: boolean;
}

const mac = navigator.userAgent.includes("Mac");

function keys(shortcut: string) {
  return mac ? shortcut.replace("Ctrl+", "⌘") : shortcut;
}

/** A drop-down (the "☰" menu by default); `null` draws a separator. */
export function Menu({ items, label = "☰" }: { items: (MenuItem | null)[]; label?: string }) {
  const [open, setOpen] = useState(false);
  const wrap = useRef<HTMLDivElement>(null);

  useEffect(() => {
    if (!open) return;
    const outside = (e: MouseEvent) => !wrap.current?.contains(e.target as Node) && setOpen(false);
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      e.stopImmediatePropagation();
      setOpen(false);
    };
    window.addEventListener("mousedown", outside);
    window.addEventListener("keydown", onKey, true);
    return () => {
      window.removeEventListener("mousedown", outside);
      window.removeEventListener("keydown", onKey, true);
    };
  }, [open]);

  return (
    <div className="menu-wrap" ref={wrap}>
      <button className="plain" aria-label={label === "☰" ? "Menu" : undefined} aria-expanded={open} onClick={() => setOpen(!open)}>
        {label}
      </button>
      {open && (
        <div className="menu" role="menu">
          {items.map((item, i) =>
            item ? (
              <button
                key={item.label}
                role="menuitem"
                disabled={item.disabled}
                onClick={() => {
                  setOpen(false);
                  item.run();
                }}
              >
                <span>{item.label}</span>
                {item.shortcut && <kbd>{keys(item.shortcut)}</kbd>}
              </button>
            ) : (
              <hr key={i} />
            ),
          )}
        </div>
      )}
    </div>
  );
}
