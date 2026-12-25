import { useEffect, useMemo, useRef, useState, type MutableRefObject } from "react";
import { Cover } from "./Cover";
import { clock, keyColour, mixesWith, pick, wheel, type Library, type Song, type SortBy } from "./live";
import { KIND_LABEL } from "./scan";

const ROW = 26;
const HEADS: [SortBy, string][] = [["title", "Title"], ["artist", "Artist"], ["bpm", "BPM"], ["key", "Key"], ["length", "Length"]];

/** Lets a console's browse knob and load buttons use the list. */
export interface Remote { go: (by: number) => void; load: (deck: number) => void; songs: () => Song[]; chosen: () => Song | undefined }
interface Props { remote: MutableRefObject<Remote | null>; library: Library | null; reading: string; playingKey: string | null; loaded: (string | null)[]; load: (song: Song, deck?: number) => void }

/** The song list. Only the rows on screen exist, so thousands of songs stay quick. */
export function Songs({ remote, library, reading, playingKey, loaded, load }: Props) {
  const [list, setList] = useState(-1);
  const [search, setSearch] = useState("");
  const [by, setBy] = useState<SortBy>("title");
  const [down, setDown] = useState(false);
  const [at, setAt] = useState(0);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(400);
  const box = useRef<HTMLDivElement>(null);
  const songs = useMemo(() => (library ? pick(library.songs, list < 0 ? null : library.lists[list]?.songs ?? null, search, by, down) : []), [library, list, search, by, down]);

  useEffect(() => setList(-1), [library?.songs]);
  useEffect(() => { setAt(0); box.current?.scrollTo(0, 0); }, [library, list, search, by, down]);
  useEffect(() => {
    if (!box.current) return;
    const size = new ResizeObserver(([e]) => setHeight(e.contentRect.height));
    size.observe(box.current);
    return () => size.disconnect();
  }, []);

  const go = (to: number) => {
    const next = Math.max(0, Math.min(songs.length - 1, to));
    setAt(next);
    const b = box.current;
    if (b && next * ROW < b.scrollTop) b.scrollTop = next * ROW;
    if (b && (next + 1) * ROW > b.scrollTop + b.clientHeight) b.scrollTop = (next + 1) * ROW - b.clientHeight;
  };
  remote.current = { songs: () => songs, chosen: () => songs[at], go: (by) => go(at + by), load: (deck) => { if (songs[at]) load(songs[at], deck); } };
  const first = Math.max(0, Math.floor(top / ROW) - 4);
  const shown = songs.slice(first, first + Math.ceil(height / ROW) + 8);

  return (
    <section className="songs">
      <nav aria-label="Crates and folders">
        <button className={list < 0 ? "on" : ""} onClick={() => setList(-1)}><em />All songs<span>{library?.songs.length ?? 0}</span></button>
        {library?.lists.map((l, i) => (
          <button key={`${l.kind}${l.name}`} className={list === i ? "on" : ""} title={`${KIND_LABEL[l.kind]}: ${l.name}`} onClick={() => setList(i)}><em className={l.kind} />{l.name}<span>{l.songs.length}</span></button>
        ))}
      </nav>
      <div className="song-list">
        <div className="song head">
          <span />
          {HEADS.map(([id, label]) => <button key={id} aria-label={`Sort by ${label}`} onClick={() => { setDown(by === id && !down); setBy(id); }}>{label}{by === id ? (down ? " ▾" : " ▴") : ""}</button>)}
          <input type="search" placeholder="Search" aria-label="Search songs" value={search} onChange={(e) => setSearch(e.target.value)} onKeyDown={(e) => { if (e.key === "ArrowDown" || e.key === "Enter") { e.preventDefault(); box.current?.focus(); } }} />
        </div>
        <div className="rows" ref={box} tabIndex={0} aria-label="Songs. Arrow keys choose, Enter loads, Shift and left or right loads that deck."
          onScroll={(e) => setTop(e.currentTarget.scrollTop)}
          onKeyDown={(e) => {
            if (e.target !== e.currentTarget) return;
            const song = songs[at];
            if (e.key === "ArrowDown") go(at + 1);
            else if (e.key === "ArrowUp") go(at - 1);
            else if (e.key === "PageDown") go(at + 10);
            else if (e.key === "PageUp") go(at - 10);
            else if (e.key === "Enter" && song) load(song);
            else if (e.shiftKey && e.key === "ArrowLeft" && song) load(song, 0);
            else if (e.shiftKey && e.key === "ArrowRight" && song) load(song, 1);
            else return;
            e.preventDefault();
          }}>
          {!songs.length && <p className="empty">{reading || (library ? "No songs match." : "Choose your music folder above to see your songs and crates.")}</p>}
          <div style={{ height: songs.length * ROW, position: "relative" }}>
            {shown.map((s, k) => {
              const i = first + k;
              const mixes = mixesWith(s.key, playingKey);
              const deck = loaded.indexOf(s.path);
              return (
                <div key={s.path} className={`song ${i === at ? "on" : ""} ${i % 2 ? "odd" : ""} ${deck >= 0 ? "used" : ""}`} style={{ top: i * ROW }} onClick={() => setAt(i)} onDoubleClick={() => load(s)}>
                  <Cover path={s.path} />
                  <span title={s.path}>{deck >= 0 && <i className="deck-n">{deck + 1}</i>}{s.title}</span><span>{s.artist}</span>
                  <span className="num">{s.bpm?.toFixed(1)}</span>
                  <span className={mixes ? "mixes" : ""} style={{ color: keyColour(s.key) }} title={mixes ? "Mixes well with the song playing" : undefined}>{wheel(s.key)}</span>
                  <span className="num">{s.length ? clock(s.length) : ""}</span>
                  <span className="to"><button tabIndex={-1} aria-label={`Load ${s.title} on deck 1`} onClick={() => load(s, 0)}>1</button><button tabIndex={-1} aria-label={`Load ${s.title} on deck 2`} onClick={() => load(s, 1)}>2</button></span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </section>
  );
}
