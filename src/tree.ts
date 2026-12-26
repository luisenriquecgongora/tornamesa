// Crates and folders as a tree, like a file explorer. Pure, so it is tested.
import type { Song, SongList } from "./live.ts";

/** `own` crates are made in Tornamesa and take songs, `smart` ones follow a rule, `crate` is Serato's, read only. */
export type Kind = "own" | "smart" | "crate" | "folder";
/** `songs` holds everything inside, subfolders included, each song once. */
export interface Node { id: string; name: string; kind: Kind; songs: number[]; children: Node[] }
export interface Row { node: Node; depth: number; open: boolean; parent: string | null }

export const JOIN = " / ";
export const parts = (name: string) => name.split(JOIN).map((p) => p.trim()).filter(Boolean);
const order = (a: Node, b: Node) => a.name.localeCompare(b.name, undefined, { numeric: true, sensitivity: "base" });

/** Puts lists with paths under each other. A parent that has no list of its own still gets a row. */
export function grow(lists: { path: string[]; kind: Kind; songs: number[] }[], prefix: string): Node[] {
  const top: Node[] = [];
  const all = new Map<string, Node>();
  for (const { path, kind, songs } of lists) {
    let level = top;
    path.forEach((name, i) => {
      const id = `${prefix}:${path.slice(0, i + 1).join(JOIN)}`;
      let node = all.get(id);
      if (!node) {
        node = { id, name, kind: kind === "smart" ? "own" : kind, songs: [], children: [] };
        all.set(id, node);
        level.push(node);
      }
      if (i === path.length - 1) { node.songs = [...node.songs, ...songs]; node.kind = kind; }
      level = node.children;
    });
  }
  const finish = (nodes: Node[]) => {
    nodes.sort(order);
    for (const n of nodes) {
      finish(n.children);
      n.songs = [...new Set([...n.songs, ...n.children.flatMap((c) => c.songs)])];
    }
  };
  finish(top);
  return top;
}

export const crates = (lists: SongList[]): Node[] => grow(lists.filter((l) => l.kind !== "folder").map((l) => ({ path: parts(l.name), kind: "crate", songs: l.songs })), "crate");

/** The real folders under the music folder, from where the songs are. */
export function folders(songs: Song[], root: string): Node[] {
  const flat = (p: string) => p.replace(/\\/g, "/").replace(/\/+$/, "");
  const base = flat(root);
  const name = base.split("/").pop() || base;
  const inside = new Map<string, number[]>();
  songs.forEach((s, i) => {
    const p = flat(s.path);
    const rel = p.toLowerCase().startsWith(`${base.toLowerCase()}/`) ? p.slice(base.length + 1) : p;
    const dir = rel.split("/").slice(0, -1).join("/");
    inside.set(dir, [...(inside.get(dir) ?? []), i]);
  });
  return grow([...inside].map(([dir, list]) => ({ path: [name, ...dir.split("/").filter(Boolean)], kind: "folder", songs: list })), "folder");
}

/** The rows on screen: open ones, or with `search` every match and what it is inside of. */
export function rows(nodes: Node[], open: Set<string>, search = ""): Row[] {
  const words = search.toLowerCase().split(/\s+/).filter(Boolean);
  const fits = (n: Node) => words.every((w) => n.name.toLowerCase().includes(w));
  const any = (n: Node): boolean => fits(n) || n.children.some(any);
  const out: Row[] = [];
  const walk = (list: Node[], depth: number, parent: string | null) => {
    for (const node of list) {
      if (words.length && !any(node)) continue;
      const shown = words.length ? node.children.some(any) : open.has(node.id);
      out.push({ node, depth, open: shown && !!node.children.length, parent });
      if (shown) walk(node.children, depth + 1, node.id);
    }
  };
  walk(nodes, 0, null);
  return out;
}

export function find(nodes: Node[], id: string): Node | null {
  for (const n of nodes) {
    const hit = n.id === id ? n : find(n.children, id);
    if (hit) return hit;
  }
  return null;
}
