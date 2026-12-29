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
export interface ArchiveFile {
  path: string;
  name: string;
  bytes: number;
  modified: number;
}
export interface DestinationInfo {
  exists: boolean;
  freeBytes: number | null;
  lastBackup: ArchiveFile | null;
}
export interface Progress {
  phase: "compressing" | "verifying" | "restoring";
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
  issues: { item: number; path: string; reason: Reason; detail: string }[];
  excluded: number;
  previousBackups: number;
}
export type Elsewhere = "systemFile" | "unknown";
export type Unplaced = "missing" | "protected";
export interface ArchivedItem {
  identity: { kind: "preset"; id: string } | { kind: "folder" } | { kind: "unknown" };
  label: string;
  category: Category | null;
  originalPath: string;
  /** Where it belongs here, or else one of the two next fields. */
  home: string | null;
  /** Why it can only go to a separate folder. */
  elsewhere: Elsewhere | null;
  /** Why a place has to be chosen for it. */
  unplaced: Unplaced | null;
  files: number;
  bytes: number;
  unsaved: number;
  /** Files and folders the person had chosen to leave out. */
  excluded: number;
}
export interface Contents {
  path: string;
  created: number | null;
  /** Whether this Windows account made it, as far as is known. */
  sameAccount: boolean;
  items: ArchivedItem[];
}
export interface SeparateFolder {
  folder: string;
  freeBytes: number | null;
}
export type ProblemReason =
  | "damaged" | "unsafeName" | "protected" | "taken" | "changed" | "link" | "locked" | "accessDenied" | "notRecycled"
  | "inBin" | "open" | "aside" | "oldAside" | "write";
export interface Problem {
  /** Its path in the archive. */
  path: string;
  reason: ProblemReason;
  detail: string;
}
export interface ReviewedItem {
  /** Index in `Contents.items`. */
  item: number;
  place: string;
  /** Why it does not go to its home location, although that was asked. */
  elsewhere: Elsewhere | null;
  absent: number;
  identical: number;
  different: number;
  problems: number;
}
/** Files that are all replaced or all left alone; one for each version of an application. */
export interface ApplicationData {
  /** Index in `Contents.items`. */
  item: number;
  place: string;
  state: "absent" | "identical" | "different";
  /** What the archive can restore, and the files of it that are lost. */
  files: number;
  bytes: number;
  damaged: number;
  currentFiles: number;
  currentBytes: number;
  /** If not, replacing is final. */
  recyclable: boolean;
}
export interface Review {
  items: ReviewedItem[];
  absent: number;
  absentBytes: number;
  folders: number;
  identical: number;
  different: string[];
  /** Those that the Recycle Bin would not take. */
  unrecyclable: string[];
  replaceBytes: number;
  copyBytes: number;
  /** Different files of which the archive's version is already next to them. */
  copied: number;
  applications: ApplicationData[];
  problems: Problem[];
}
export type Conflicts = "keep" | "replace" | "keepBoth";
export interface Choices {
  conflicts: Conflicts;
  /** Application data to replace, by index in `Review.applications`. */
  replace: number[];
}
export type Outcome = "restored" | "replaced" | "erased" | "setAside" | "kept" | "identical" | "failed" | "notReached";
export interface RestoreReport {
  end: "completed" | "cancelled" | "diskFull" | "archiveLost";
  restored: number;
  restoredBytes: number;
  identical: number;
  different: number;
  replaced: number;
  /** Those of them that did not go to the Recycle Bin. */
  erased: number;
  keptTwice: number;
  /** In the order of `Review.applications`. */
  applications: Outcome[];
  remaining: number;
  problems: Problem[];
  seconds: number;
}
export interface Failure {
  kind: string;
  detail: string;
  /** The items it is about, by index in `Contents.items`. */
  items?: number[];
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
export const listArchives = (folder: string) => invoke<ArchiveFile[]>("list_archives", { folder });
export const pickArchive = (folder: string) => invoke<string | null>("pick_archive", { folder });
export const openArchive = (path: string) => invoke<Contents>("open_archive", { path });
export const cleanName = (name: string) => invoke<string>("clean_name", { name });
export const defaultName = () => invoke<string>("default_name");
export const separateFolder = (archive: string, parent: string | null) =>
  invoke<SeparateFolder>("separate_folder", { archive, parent });
/** Where the custom folder called `name` goes when `folder` is chosen for it. */
export const placeFolder = (name: string, folder: string) => invoke<string>("place_folder", { name, folder });
export const discardAnalysis = () => invoke<void>("discard_analysis");
export const cancelJob = () => invoke<void>("cancel_job");
export const reveal = (path: string) => invoke<void>("reveal", { path });
export const quit = () => invoke<void>("quit");
export const onCloseRequested = (handler: () => void) => listen("close-requested", handler);

function progressChannel(onProgress: (p: Progress) => void) {
  const channel = new Channel<Progress>();
  channel.onmessage = onProgress;
  return channel;
}

export const startBackup = (request: BackupRequest, onProgress: (p: Progress) => void) =>
  invoke<Report>("start_backup", { ...request, onProgress: progressChannel(onProgress) });

/** `places` are those chosen for custom folders, by index of the item. */
export const analyseRestore = (
  request: { archive: string; items: number[]; inPlace: boolean; places: Record<number, string>; folder: string },
  onProgress: (p: Progress) => void,
) => invoke<Review>("analyse_restore", { ...request, onProgress: progressChannel(onProgress) });

/**
 * Carries out the last analysis. While an application keeps its data from being replaced, `onOpen` gets its index
 * in `Review.applications`, and the restore waits for `answerOpen` or `cancelJob`.
 */
export function startRestore(choices: Choices, onProgress: (p: Progress) => void, onOpen: (application: number) => void) {
  const open = new Channel<number>();
  open.onmessage = onOpen;
  return invoke<RestoreReport>("start_restore", { ...choices, onProgress: progressChannel(onProgress), onOpen: open });
}
export const answerOpen = (answer: "retry" | "skip") => invoke<void>("answer_open", { answer });

export function asFailure(error: unknown): Failure {
  if (typeof error === "object" && error !== null && "kind" in error) return error as Failure;
  return { kind: "internal", detail: String(error) };
}
