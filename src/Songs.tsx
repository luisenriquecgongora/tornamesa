import { useEffect, useMemo, useRef, useState, type MutableRefObject } from "react";
import { Cover } from "./Cover";
import { clock, keyColour, mixesWith, pick, wheel, type Library, type Song, type SortBy } from "./live";
import { dropFrom, lists, type OwnCrate } from "./crates";
import { crates, find, folders, grow, parts, JOIN } from "./tree";
import { DRAG, Explorer } from "./Explorer";

const ROW = 26;
const HEADS: [SortBy, string][] = [["title", "Title"], ["artist", "Artist"], ["bpm", "BPM"], ["key", "Key"], ["length", "Length"]];

/** Lets a console's browse knob and load buttons use the list. */
export interface Remote { go: (by: number) => void; load: (deck: number) => void; songs: () => Song[]; chosen: () => Song | undefined }
interface Props { remote: MutableRefObject<Remote | null>; library: Library | null; own: OwnCrate[]; setOwn: (o: OwnCrate[]) => void; reading: string; playingKey: string | null; loaded: (string | null)[]; load: (song: Song, deck?: number) => void }

/** The song list. Only the rows on screen exist, so thousands of songs stay quick. */
export function Songs({ remote, library, own, setOwn, reading, playingKey, loaded, load }: Props) {
  const [list, setList] = useState(() => localStorage.getItem("tornamesa.list") ?? "");
  const [picked, setPicked] = useState<Set<string>>(new Set());
  const [search, setSearch] = useState("");
  const [by, setBy] = useState<SortBy>("title");
  const [down, setDown] = useState(false);
  const [at, setAt] = useState(0);
  const [top, setTop] = useState(0);
  const [height, setHeight] = useState(400);
  const box = useRef<HTMLDivElement>(null);
  const serato = useMemo(() => (library ? crates(library.lists) : []), [library]);
  const places = useMemo(() => (library ? folders(library.songs, library.root ?? "") : []), [library]);
  const mine = useMemo(() => {
    const made = library ? lists(own, library.songs, Date.now() / 1000) : [];
    return grow(own.map((c, i) => ({ path: parts(c.name), kind: c.rule ? "smart" as const : "own" as const, songs: made[i]?.songs ?? [] })), "own");
  }, [library, own]);
  // A crate or folder that is gone leaves the whole collection on screen.
  const node = useMemo(() => (list ? find([...mine, ...serato, ...places], list) : null), [list, mine, serato, places]);
  const songs = useMemo(() => (library ? pick(library.songs, node?.songs ?? null, search, by, down) : []), [library, node, search, by, down]);
  const open = (id: string) => { setList(id); localStorage.setItem("tornamesa.list", id); };
  const crate = node?.kind === "own" ? node.id.slice(4) : null;

  useEffect(() => { setAt(0); setPicked(new Set()); box.current?.scrollTo(0, 0); }, [library, list, search, by, down]);
  useEffect(() => {
    if (!box.current) return;
    const size = new ResizeObserver(([e]) => setHeight(e.contentRect.height));
    size.observe(box.current);
    return () => size.disconnect();
  }, []);

  const click = (i: number, e: { ctrlKey: boolean; metaKey: boolean; shiftKey: boolean }) => {
    const more = e.ctrlKey || e.metaKey;
    if (e.shiftKey) setPicked(new Set(songs.slice(Math.min(at, i), Math.max(at, i) + 1).map((s) => s.path)));
    else if (more) setPicked((p) => { const x = new Set(p.size ? p : songs[at] ? [songs[at].path] : []); if (!x.delete(songs[i].path)) x.add(songs[i].path); return x; });
    else setPicked(new Set());
    if (!e.shiftKey) setAt(i);
  };
  /** The picked songs in list order, or just this one. */
  const taken = (path?: string) => (path && !picked.has(path)) || !picked.size ? (path ? [path] : []) : songs.filter((s) => picked.has(s.path)).map((s) => s.path);
  const takeOut = (paths: string[]) => { if (crate) { setOwn(dropFrom(own, crate, paths)); setPicked(new Set()); } };

  const go = (to: number) => {
    setPicked(new Set());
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
      <Explorer total={library?.songs.length ?? 0} mine={mine} serato={serato} places={places} list={node ? list : ""} open={open} own={own} setOwn={setOwn} pathsOf={(n) => n.songs.map((k) => library!.songs[k].path)} />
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
            else if (e.key === "Delete" && crate && song) takeOut(taken(song.path));
            else if ((e.ctrlKey || e.metaKey) && e.key === "a") setPicked(new Set(songs.map((x) => x.path)));
            else if (e.key === "Enter" && song) load(song);
            else if (e.shiftKey && e.key === "ArrowLeft" && song) load(song, 0);
            else if (e.shiftKey && e.key === "ArrowRight" && song) load(song, 1);
            else return;
            e.preventDefault();
          }}>
          {!songs.length && <p className="empty">{reading || (library ? crate && !search ? "This crate is empty. Drag songs onto it." : "No songs match." : "Choose your music folder above to see your songs and crates.")}</p>}
          <div style={{ height: songs.length * ROW, position: "relative" }}>
            {shown.map((s, k) => {
              const i = first + k;
              const mixes = mixesWith(s.key, playingKey);
              const deck = loaded.indexOf(s.path);
              return (
                <div key={s.path} draggable className={`song ${(picked.size ? picked.has(s.path) : i === at) ? "on" : ""} ${i % 2 ? "odd" : ""} ${deck >= 0 ? "used" : ""}`} style={{ top: i * ROW }} onDragStart={(e) => { e.dataTransfer.setData(DRAG, JSON.stringify(taken(s.path))); e.dataTransfer.effectAllowed = "copy"; }} onClick={(e) => click(i, e)} onDoubleClick={() => load(s)}>
                  <Cover path={s.path} />
                  <span title={s.path}>{deck >= 0 && <i className="deck-n">{deck + 1}</i>}{s.title}</span><span>{s.artist}</span>
                  <span className="num">{s.bpm?.toFixed(1)}</span>
                  <span className={mixes ? "mixes" : ""} style={{ color: keyColour(s.key) }} title={mixes ? "Mixes well with the song playing" : undefined}>{wheel(s.key)}</span>
                  <span className="num">{s.length ? clock(s.length) : ""}</span>
                  <span className="to">{crate && <button tabIndex={-1} title={`Take out of ${crate.split(JOIN).pop()} (Delete). The file stays.`} aria-label={`Take ${s.title} out of the crate`} onClick={(e) => { e.stopPropagation(); takeOut(taken(s.path)); }}>−</button>}<button tabIndex={-1} aria-label={`Load ${s.title} on deck 1`} onClick={() => load(s, 0)}>1</button><button tabIndex={-1} aria-label={`Load ${s.title} on deck 2`} onClick={() => load(s, 1)}>2</button></span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </section>
  );
}
