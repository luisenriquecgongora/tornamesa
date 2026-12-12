// Typed wrappers over the Tauri commands in src-tauri/src/main.rs.
import { invoke } from "@tauri-apps/api/core";
import { type Drive } from "./drives";

export const listDrives = () => invoke<Drive[]>("drives");
