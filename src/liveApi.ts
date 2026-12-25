// Typed wrappers over the DJ commands in src-tauri/src/live.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import type { Card, ConsoleNow, DeckAction, Library, Loaded, Mark, MixerAction, Now, PadAction } from "./live";

export const listCards = () => invoke<Card[]>("live_cards");
export const openCard = (card: string, console: boolean) => invoke<{ rate: number; channels: number }>("live_open", { card, console });
export const closeCard = () => invoke<void>("live_close");
export const readLibrary = (folder: string) => invoke<Library>("live_library", { folder });
export const loadSong = (deck: number, path: string) => invoke<Loaded>("live_load", { deck, path });
export const readCover = (path: string) => invoke<ArrayBuffer>("live_cover", { path });
export const tellDeck = (deck: number, action: DeckAction) => invoke<void>("live_deck", { deck, action });
export const tellMixer = (action: MixerAction) => invoke<void>("live_mixer", { action });
export const readNow = () => invoke<Now>("live_state");
export const onLibraryProgress = (cb: (done: number, total: number) => void): Promise<UnlistenFn> =>
  listen<[number, number]>("live-library", (e) => cb(...e.payload));
export const onGrid = (cb: (deck: number, path: string, marks: Mark[]) => void): Promise<UnlistenFn> =>
  listen<{ deck: number; path: string; marks: Mark[] }>("live-grid", (e) => cb(e.payload.deck, e.payload.path, e.payload.marks));

// DJ consoles: src-tauri/src/console.rs.
export const consolePorts = () => invoke<string[]>("console_ports");
export const consoleOpen = (name: string) => invoke<void>("console_open", { name });
export const consoleState = () => invoke<ConsoleNow | null>("console_state");
export const consoleLearn = (id: string) => invoke<void>("console_learn", { id });
export const consoleHeard = () => invoke<"waiting" | "moving" | "learned">("console_heard");
export const consoleForget = (id: string) => invoke<void>("console_forget", { id });
export const onConsoleBrowse = (cb: (by: number) => void): Promise<UnlistenFn> => listen<number>("console-browse", (e) => cb(e.payload));
export const onConsoleLoad = (cb: (deck: number) => void): Promise<UnlistenFn> => listen<number>("console-load", (e) => cb(e.payload));

export const automix = (songs: string[]) => invoke<void>("automix", { songs });
export const automixNow = () => invoke<void>("automix_now");
/** Automix put a song on a deck. */
export const onLoaded = (cb: (deck: number, song: Loaded) => void): Promise<UnlistenFn> => listen<[number, Loaded]>("live-loaded", (e) => cb(...e.payload));
export const tellPad = (pad: number, action: PadAction) => invoke<void>("live_pad", { pad, action });
export const loadPad = (pad: number, path: string) => invoke<void>("live_pad_load", { pad, path });

// Macros: src-tauri/src/macros.rs. Nothing moves before macroApply.
export type MacroKind = "genre" | "bpm" | "artist" | "year" | "added" | "names";
export interface Preview { moves: { from: string; to: string }[]; stay: number; unknown: number; pioneer: boolean; serato: boolean }
export interface Done { moved: number; failed: string[]; empty: string[]; paths: [string, string][] }
export interface Copies { exact: boolean; files: { path: string; size: number }[] }
export const macroPlan = (folder: string, kind: MacroKind, genres: Record<string, string>) => invoke<Preview>("macro_plan", { folder, kind, genres });
export const macroApply = (without: string[]) => invoke<Done>("macro_apply", { without });
export const macroLast = (folder: string) => invoke<number | null>("macro_last", { folder });
export const macroUndo = (folder: string) => invoke<Done>("macro_undo", { folder });
export const macroRemoveEmpty = (folder: string, folders: string[]) => invoke<number>("macro_remove_empty", { folder, folders });
export const macroCopies = (folder: string) => invoke<Copies[]>("macro_copies", { folder });
export const macroSetAside = (folder: string, paths: string[]) => invoke<Done>("macro_set_aside", { folder, paths });
export interface AnalyzeNow { done: number; total: number; waiting: boolean; finished: boolean }
export const analyzeAll = (folder: string) => invoke<void>("analyze_all", { folder });
export const onAnalyze = (cb: (p: AnalyzeNow) => void): Promise<UnlistenFn> => listen<AnalyzeNow>("analyze", (e) => cb(e.payload));

// The optional AI helper: the model active in SyntheticBrain, on this computer. src-tauri/src/brain.rs.
export interface BrainNow { installed: boolean; running: boolean; model: string; ready: boolean; size: number; loaded: boolean; allowed: boolean }
export const brainState = () => invoke<BrainNow>("brain_state");
export const brainOpen = (window: boolean) => invoke<void>("brain_open", { window });
export const brainAsk = (system: string, prompt: string, schema: unknown) => invoke<string>("brain_ask", { system, prompt, schema });
export const brainDone = () => invoke<void>("brain_done");
