// Typed wrappers over the Tauri commands in src-tauri/src/main.rs.
import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { type Drive, type Mode } from "./drives";
import type { DriveCheck, PrepareReport } from "./prepare";
import { type Report } from "./scan";

export const listDrives = () => invoke<Drive[]>("drives");
export const scanFolder = (folder: string, mode: Mode, rekordboxXml: string) =>
  invoke<Report>("scan", { folder, mode, rekordboxXml: rekordboxXml || null });
export const onScanProgress = (cb: (done: number, total: number) => void): Promise<UnlistenFn> =>
  listen<{ done: number; total: number }>("scan-progress", (e) => cb(e.payload.done, e.payload.total));
export const checkDrive = (folder: string) => invoke<DriveCheck>("check", { folder });
export const prepareDrive = (folder: string, mode: Mode, rekordboxXml: string, beats: boolean, replace: boolean) =>
  invoke<PrepareReport>("prepare", { folder, mode, rekordboxXml: rekordboxXml || null, beats, replace });
export const stopPreparing = () => invoke<void>("stop");
export const onPrepareProgress = (cb: (done: number, total: number) => void): Promise<UnlistenFn> =>
  listen<{ done: number; total: number }>("prepare-progress", (e) => cb(e.payload.done, e.payload.total));
