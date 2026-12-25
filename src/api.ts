/** Typed access to the Rust commands. Mirrors `src-tauri/src/commands.rs`. */
import { Channel, invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";

export type Category = "personal" | "browsers" | "development" | "office" | "security";
export type Level = "store" | "fast" | "normal" | "max";
export type Theme = "system" | "light" | "dark";

export interface Preset {
  id: string;
  label: string;
  category: Category;
  path: string;
  available: boolean;
}
export interface Selection {
  presets: string[];
  folders: string[];
  exclusions: string[];
}
export interface Settings {
  theme: Theme;
  level: Level;
  destination: string | null;
  selection: Selection;
}
export interface Startup {
  presets: Preset[];
  settings: Settings;
  destination: string;
  name: string;
}
export interface Summary {
  files: number;
  bytes: number;
  estimate: { bytes: number; seconds: number };
  unreadable: number;
  previousBackups: number;
}
export interface DestinationInfo {
  exists: boolean;
  freeBytes: number | null;
  lastBackup: { name: string; bytes: number; modified: number } | null;
}
export interface Progress {
  phase: "compressing" | "verifying";
  doneBytes: number;
  totalBytes: number;
  doneFiles: number;
  totalFiles: number;
  current: string;
}
export type Reason = "locked" | "accessDenied" | "vanished" | "cloudUnavailable" | "other";
export interface Report {
  path: string;
  files: number;
  sourceBytes: number;
  archiveBytes: number;
  seconds: number;
  issues: { path: string; reason: Reason; detail: string }[];
  excluded: number;
  previousBackups: number;
}
export interface Failure {
  kind: string;
  detail: string;
}

export interface BackupRequest {
  selection: Selection;
  destination: string;
  name: string;
  level: Level;
}

export const load = () => invoke<Startup>("load");
export const saveSettings = (settings: Settings) => invoke<void>("save_settings", { settings });
export const measure = (selection: Selection, destination: string) =>
  invoke<number>("measure", { selection, destination });
export const summarize = (selection: Selection, destination: string, level: Level) =>
  invoke<Summary>("summarize", { selection, destination, level });
export const pickFolder = (title: string) => invoke<string | null>("pick_folder", { title });
export const checkFolder = (path: string) => invoke<void>("check_folder", { path });
export const inspectDestination = (path: string) =>
  invoke<DestinationInfo>("inspect_destination", { path });
export const cleanName = (name: string) => invoke<string>("clean_name", { name });
export const defaultName = () => invoke<string>("default_name");
export const cancelBackup = () => invoke<void>("cancel_backup");
export const reveal = (path: string) => invoke<void>("reveal", { path });
export const quit = () => invoke<void>("quit");
export const onCloseRequested = (handler: () => void) => listen("close-requested", handler);

export function startBackup(request: BackupRequest, onProgress: (p: Progress) => void) {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return invoke<Report>("start_backup", { ...request, onProgress: channel });
}

export function asFailure(error: unknown): Failure {
  if (typeof error === "object" && error !== null && "kind" in error) return error as Failure;
  return { kind: "internal", detail: String(error) };
}
