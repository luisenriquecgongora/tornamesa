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
