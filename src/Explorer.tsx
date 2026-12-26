import { useRef, useState, type DragEvent, type KeyboardEvent } from "react";
import { addTo, keepAs, kept, removeCrate, renameCrate, type OwnCrate } from "./crates";
import { JOIN, parts, rows, type Node, type Row } from "./tree";

/** What a dragged song or folder carries: a JSON list of file paths. */
export const DRAG = "application/x-tornamesa-songs";
const WHAT = { own: "Your crate. Drag songs onto it", smart: "Smart crate: fills itself", crate: "Serato crate, read only", folder: "Folder" };

interface Props {
  total: number; mine: Node[]; serato: Node[]; places: Node[]; list: string; open: (id: string) => void;
  own: OwnCrate[]; setOwn: (o: OwnCrate[]) => void; pathsOf: (n: Node) => string[];
}

/** Crates and folders, opened and closed like in a file explorer. */
export function Explorer({ total, mine, serato, places, list, open, own, setOwn, pathsOf }: Props) {
  // Until somebody opens or closes something, the music folder itself is open.
  const [opened, setOpened] = useState<Set<string>>(() => new Set(kept<string[]>("open", [])));
  const [closed, setClosed] = useState<Set<string>>(() => new Set(kept<string[]>("closed", [])));
  const [search, setSearch] = useState("");
  const [over, setOver] = useState("");
  const [naming, setNaming] = useState<{ id: string; paths: string[] } | null>(null);
  const [sure, setSure] = useState("");
  const [width, setWidth] = useState(() => kept<number>("tree", 0));
  const box = useRef<HTMLDivElement>(null);

  const shown = new Set([...opened, ...places.map((p) => p.id).filter((id) => !closed.has(id))]);
  const folded = (id: string) => !search && closed.has(id);
  const top = folded("CRATES") ? [] : rows([...mine, ...serato], shown, search);
  const bottom = folded("FOLDERS") ? [] : rows(places, shown, search);
  const all = [...top, ...bottom];

  const toggle = (n: Node, to = !shown.has(n.id)) => {
    const [o, c] = [new Set(opened), new Set(closed)];
    if (to) { o.add(n.id); c.delete(n.id); } else { o.delete(n.id); c.add(n.id); }
    setOpened(o); setClosed(c); keepAs("open", [...o]); keepAs("closed", [...c]);
  };
  const fold = (id: string) => { const c = new Set(closed); if (!c.delete(id)) c.add(id); setClosed(c); keepAs("closed", [...c]); };
  const title = (id: string) => <button className="fold" aria-expanded={!folded(id)} title={folded(id) ? "Show" : "Hide"} onClick={() => fold(id)}><i>{folded(id) ? "▸" : "▾"}</i>{id}</button>;
  const takes = (e: DragEvent) => e.dataTransfer.types.includes(DRAG);
  const target = (id: string, drop: (paths: string[]) => void) => ({
    onDragOver: (e: DragEvent) => { if (takes(e)) { e.preventDefault(); e.dataTransfer.dropEffect = "copy"; setOver(id); } },
    onDragLeave: () => setOver((o) => (o === id ? "" : o)),
    onDrop: (e: DragEvent) => { if (!takes(e)) return; e.preventDefault(); setOver(""); drop(JSON.parse(e.dataTransfer.getData(DRAG)) as string[]); },
  });
  const named = (text: string) => {
    const name = parts(text).join(JOIN);
    if (naming && name) {
      if (naming.id) {
        const from = naming.id.slice(4);
        const to = [...parts(from).slice(0, -1), name].join(JOIN);
        const next = renameCrate(own, from, to);
        setOwn(next);
        if (next !== own && list === naming.id) open(`own:${to}`);
      } else if (!own.some((c) => c.name === name)) { setOwn(addTo(own, name, naming.paths)); open(`own:${name}`); }
      else setOwn(addTo(own, name, naming.paths));
    }
    setNaming(null);
  };
  const field = (value: string, label: string) => (
    <input autoFocus defaultValue={value} aria-label={label} placeholder="Name, then Enter" onFocus={(e) => e.target.select()} onClick={(e) => e.stopPropagation()}
      onBlur={() => setNaming(null)} onKeyDown={(e) => { e.stopPropagation(); if (e.key === "Enter") named(e.currentTarget.value); if (e.key === "Escape") setNaming(null); }} />
  );

  const keys = (e: KeyboardEvent) => {
    if (e.target !== e.currentTarget) return;
    const at = all.findIndex((r) => r.node.id === list);
    const row = all[at];
    const to = (id: string) => { open(id); requestAnimationFrame(() => box.current?.querySelector(".branch.on")?.scrollIntoView({ block: "nearest" })); };
    if (e.key === "ArrowDown") { if (all[at + 1]) to(all[at + 1].node.id); }
    else if (e.key === "ArrowUp") to(at > 0 ? all[at - 1].node.id : "");
    else if (e.key === "ArrowRight" && row) { if (row.node.children.length && !row.open) toggle(row.node, true); else if (row.open) to(row.node.children[0].id); }
    else if (e.key === "ArrowLeft" && row) { if (row.open) toggle(row.node, false); else if (row.parent) to(row.parent); }
    else return;
    e.preventDefault();
  };

  const branch = ({ node, depth, open: isOpen }: Row) => {
    const mineToo = node.id.startsWith("own:");
    const name = node.id.slice(4);
    return (
      <div key={node.id} role="treeitem" aria-level={depth + 1} aria-selected={list === node.id} aria-expanded={node.children.length ? isOpen : undefined} title={`${WHAT[node.kind]}: ${node.name}`}
        className={`branch ${list === node.id ? "on" : ""} ${over === node.id ? "drop" : ""}`} style={{ paddingLeft: depth * 14 }} draggable={!naming}
        onDragStart={(e) => { e.dataTransfer.setData(DRAG, JSON.stringify(pathsOf(node))); e.dataTransfer.effectAllowed = "copy"; }}
        {...(node.kind === "own" ? target(node.id, (paths) => setOwn(addTo(own, name, paths))) : {})}
        onClick={() => { open(node.id); setSure(""); }} onDoubleClick={() => node.children.length && toggle(node)}>
        <i aria-hidden="true" onClick={(e) => { if (node.children.length) { e.stopPropagation(); toggle(node); } }} onDoubleClick={(e) => e.stopPropagation()}>{node.children.length ? (isOpen ? "▾" : "▸") : ""}</i>
        <em className={node.kind} />
        {naming?.id === node.id ? field(node.name, `New name for ${node.name}`) : <span>{node.name}</span>}
        {mineToo && !naming && <button aria-label={`Rename ${node.name}`} title="Rename" onClick={(e) => { e.stopPropagation(); setNaming({ id: node.id, paths: [] }); }}>✎</button>}
        {mineToo && !naming && <button className={sure === node.id ? "sure" : ""} aria-label={`Remove crate ${node.name}`} title="Removes the crate, not the songs" onBlur={() => setSure("")}
          onClick={(e) => { e.stopPropagation(); if (sure === node.id) { setOwn(removeCrate(own, name)); setSure(""); } else setSure(node.id); }}>{sure === node.id ? "Remove?" : "×"}</button>}
        <b>{node.songs.length.toLocaleString("en-US")}</b>
      </div>
    );
  };

  return (
    <nav className="tree" aria-label="Crates and folders" style={width ? { width } : undefined}>
      <input className="tree-find" type="search" placeholder="Find a crate or folder" aria-label="Find a crate or folder" value={search} onChange={(e) => setSearch(e.target.value)} />
      <div className="tree-rows" role="tree" tabIndex={0} ref={box} onKeyDown={keys} aria-label="Crates and folders. Up and down choose, right opens, left closes.">
        <div role="treeitem" aria-selected={!list} className={`branch ${list ? "" : "on"}`} onClick={() => open("")}><i /><em className="folder" /><span>All songs</span><b>{total.toLocaleString("en-US")}</b></div>
        <h4 className={over === "new" ? "drop" : ""} {...target("new", (paths) => setNaming({ id: "", paths }))}>{title("CRATES")}<button title="New crate. You can also drag songs here" onClick={() => setNaming({ id: "", paths: [] })}>+ NEW</button></h4>
        {naming?.id === "" && <div className="tree-new">{field("", naming.paths.length ? `Name of the new crate for ${naming.paths.length} songs` : "Name of the new crate")}</div>}
        {top.map(branch)}
        {!top.length && !search && !folded("CRATES") && <p>No crates yet.</p>}
        <h4>{title("FOLDERS")}</h4>
        {bottom.map(branch)}
        {search && !all.length && <p>Nothing has that name.</p>}
      </div>
      <div className="tree-edge" title="Drag to change the width" onPointerDown={(e) => { e.currentTarget.setPointerCapture(e.pointerId); e.preventDefault(); }}
        onPointerMove={(e) => { if (e.currentTarget.hasPointerCapture(e.pointerId)) setWidth(Math.round(Math.max(150, Math.min(innerWidth * 0.6, e.clientX - e.currentTarget.parentElement!.getBoundingClientRect().left)))); }}
        onPointerUp={() => width && keepAs("tree", width)} onDoubleClick={() => { setWidth(0); keepAs("tree", 0); }} />
    </nav>
  );
}
