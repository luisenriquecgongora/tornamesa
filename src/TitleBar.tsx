import { getCurrentWindow } from "@tauri-apps/api/window";
import { useEffect, useState, type ReactNode } from "react";
import { DeckLogo } from "./Logo";

/** Windows gets our own title bar (tauri.windows.conf.json); a Mac keeps its own buttons. */
const OWN_BUTTONS = navigator.userAgent.includes("Windows");

/** The top of the window: logo, screens and the window's buttons. Dragging it moves the window. */
export function TitleBar({ children, playing }: { children: ReactNode; playing: () => boolean }) {
  const [sure, setSure] = useState(false);
  useEffect(() => {
    if (!sure) return;
    const forget = setTimeout(() => setSure(false), 4000);
    return () => clearTimeout(forget);
  }, [sure]);
  const close = () => {
    // One wrong click must not stop the music.
    if (playing() && !sure) return setSure(true);
    getCurrentWindow().close();
  };
  return (
    <div className="titlebar" data-tauri-drag-region>
      <DeckLogo size={26} />
      <b data-tauri-drag-region>TORNAMESA</b>
      {children}
      <span className="grow" data-tauri-drag-region />
      {sure && <span className="warn" role="alert">Still working. Press close again to stop it.</span>}
      {OWN_BUTTONS && (
        <div className="window-buttons">
          <button aria-label="Minimise" onClick={() => getCurrentWindow().minimize()}><svg viewBox="0 0 10 10"><path d="M0 5h10" /></svg></button>
          <button aria-label="Maximise or restore" onClick={() => getCurrentWindow().toggleMaximize()}><svg viewBox="0 0 10 10"><path d="M.5.5h9v9h-9z" /></svg></button>
          <button className="close" aria-label="Close" onClick={close}><svg viewBox="0 0 10 10"><path d="M0 0l10 10M10 0L0 10" /></svg></button>
        </div>
      )}
    </div>
  );
}
