import { test as base, type Page } from "@playwright/test";
import type {
  ArchiveFile, Contents, DestinationInfo, Failure, Progress, Report, RestoreReport, Review,
  SeparateFolder, Settings, Startup,
} from "../../src/api";

const GB = 1024 ** 3;
const MB = 1024 ** 2;

export interface Scenario {
  settings: Settings;
  destinationInfo: DestinationInfo;
  /** What each folder dialog returns, in order. */
  picks: (string | null)[];
  folderFailure: Failure | null;
  progress: Progress[];
  outcome: { report: Report } | { failure: Failure } | "untilCancelled";
  summaryDelays: number[];
  archives: ArchiveFile[] | Failure;
  /** What opening each path gives, after an optional delay. */
  opened: Record<string, Contents | Failure>;
  openDelays: number[];
  archivePicks: (string | null)[];
  /** What the restore folder inside each parent is; "" is the desktop. */
  separateFolders: Record<string, SeparateFolder | Failure>;
  /** Why a folder cannot be chosen as the place of an item. */
  placeFailures: Record<string, Failure>;
  /** What the analysis of a restore gives. */
  review: { report: Review } | { failure: Failure } | "untilCancelled";
  /** What the first analyses give, before `review`. */
  firstReviews: Scenario["review"][];
  restoreProgress: Progress[];
  /** The applications that a restore finds open, one after the other. */
  openApplications: number[];
  /** How long the restore goes on before it finds them. */
  openDelay: number;
  restoreOutcome: { report: RestoreReport } | { failure: Failure } | "untilCancelled";
}

const archive = (name: string, bytes: number, modified: string): ArchiveFile => ({
  path: `C:\\Users\\zoe\\Desktop\\${name}`, name, bytes, modified: Date.parse(modified),
});

export const archives = [
  archive("Noël 2026.zip", 1.9 * GB, "2026-12-25T10:15:00"),
  archive("backup_20250102_030405.zip", 640 * MB, "2025-01-02T03:04:05"),
];

const item = (
  identity: Contents["items"][number]["identity"], label: string, category: Contents["items"][number]["category"],
  originalPath: string, files: number, bytes: number, where: string | Contents["items"][number]["elsewhere"], unsaved = 0,
) => ({
  identity, label, category, originalPath, files, bytes, unsaved, excluded: 0, unplaced: null,
  home: where!.includes("\\") ? where : null,
  elsewhere: where!.includes("\\") ? null : (where as Contents["items"][number]["elsewhere"]),
});

export const contents: Contents = {
  path: archives[0]!.path,
  created: Date.parse("2026-12-25T10:15:00"),
  sameAccount: true,
  items: [
    item({ kind: "preset", id: "documents" }, "Documents", "personal", "C:\\Users\\zoé\\Documents", 1204, 2.4 * GB, "C:\\Users\\zoe\\OneDrive\\Documents"),
    item({ kind: "preset", id: "chrome" }, "Chrome", "browsers", "C:\\Users\\zoé\\AppData\\Local\\Google\\Chrome\\User Data", 80, 1.2 * GB, "C:\\Users\\zoe\\AppData\\Local\\Google\\Chrome\\User Data", 3),
    item({ kind: "preset", id: "vivaldi" }, "Vivaldi", null, "C:\\Users\\zoé\\AppData\\Local\\Vivaldi", 1, 512, "unknown"),
    item({ kind: "folder" }, "Photos", null, "D:\\Photos", 310, 900 * MB, "D:\\Photos"),
  ],
};

export const report: Report = {
  path: "C:\\Users\\zoe\\Desktop\\backup_20261225_101500.zip",
  files: 1284,
  sourceBytes: 3.2 * GB,
  archiveBytes: 1.9 * GB,
  seconds: 74,
  issues: [],
  excluded: 0,
  previousBackups: 0,
};

export const progress: Progress = {
  phase: "compressing",
  doneBytes: 1.36 * GB,
  totalBytes: 3.2 * GB,
  doneFiles: 540,
  totalFiles: 1284,
  current: "Documents/Projets/Maison/plans/rez-de-chaussée/variante définitive.dwg",
};

export const restoreFolder = "C:\\Users\\zoe\\Desktop\\Restauration Noël 2026";

export const review: Review = {
  items: [
    { item: 0, place: "C:\\Users\\zoe\\OneDrive\\Documents", elsewhere: null, absent: 1204, identical: 0, different: 0, problems: 0 },
  ],
  absent: 1204,
  absentBytes: 2.4 * GB,
  folders: 0,
  identical: 0,
  different: [],
  unrecyclable: [],
  replaceBytes: 0,
  copyBytes: 0,
  copied: 0,
  applications: [],
  problems: [],
};

export const restoreReport: RestoreReport = {
  end: "completed",
  restored: 1204,
  restoredBytes: 2.4 * GB,
  identical: 0,
  different: 0,
  replaced: 0,
  erased: 0,
  keptTwice: 0,
  applications: [],
  remaining: 0,
  problems: [],
  seconds: 48,
};

const preset = (id: string, label: string, category: string, path: string, available = true) => ({
  id, label, category, path: `C:\\Users\\zoe\\${path}`, available,
});

const startup = {
  presets: [
    preset("documents", "Documents", "personal", "OneDrive\\Documents"),
    preset("desktop", "Bureau", "personal", "Desktop"),
    preset("downloads", "Téléchargements", "personal", "Downloads"),
    preset("firefox", "Firefox", "browsers", "AppData\\Roaming\\Mozilla\\Firefox"),
    preset("chrome", "Chrome", "browsers", "AppData\\Local\\Google\\Chrome\\User Data"),
    preset("vscode", "VS Code", "development", "AppData\\Roaming\\Code"),
    preset("git", "Configuration Git", "development", ".gitconfig"),
    preset("onenote", "OneNote", "office", "Documents\\OneNote Notebooks", false),
    preset("keepass-documents", "KeePass (Documents)", "security", "Documents\\*.kdbx"),
    preset("putty", "PuTTY", "development", "AppData\\Roaming\\PuTTY", false),
  ],
  destination: "C:\\Users\\zoe\\Desktop",
  name: "backup_20261225_101500",
} as Omit<Startup, "settings">;

const sizes: Record<string, number> = {
  documents: 2.4 * GB, desktop: 310 * MB, downloads: 5.1 * GB, firefox: 420 * MB, chrome: 1.8 * GB,
  vscode: 640 * MB, git: 312, "keepass-documents": 48 * 1024,
};

type Call = { command: string; args: Record<string, unknown> };
declare global {
  interface Window {
    calls: Call[];
    emitTauri: (event: string) => void;
  }
}

async function open(page: Page, overrides: Partial<Scenario> = {}) {
  const scenario: Scenario = {
    settings: {
      theme: "light", level: "normal", destination: null,
      selection: { presets: [], folders: [], exclusions: ["*ransomguard*"] },
    },
    destinationInfo: {
      exists: true, freeBytes: 118 * GB,
      lastBackup: { path: "C:\\Users\\zoe\\Desktop\\backup.zip", name: "backup.zip", bytes: 1.7 * GB, modified: Date.now() - 86_400_000 },
    },
    picks: [], folderFailure: null, progress: [progress], outcome: { report }, summaryDelays: [],
    archives, opened: { [contents.path]: contents }, openDelays: [], archivePicks: [],
    separateFolders: { "": { folder: restoreFolder, freeBytes: 118 * GB } },
    placeFailures: {}, review: { report: review }, firstReviews: [],
    restoreProgress: [{ ...progress, phase: "restoring" }], restoreOutcome: { report: restoreReport }, openApplications: [], openDelay: 0,
    ...overrides,
  };
  await page.addInitScript(
    ({ scenario, startup, sizes }) => {
      const callbacks = new Map<number, (value: unknown) => void>();
      const listeners = new Map<string, number>();
      let nextId = 1;
      let cancel = () => {};
      let answer = () => {};
      window.calls = [];
      window.emitTauri = (event) => callbacks.get(listeners.get(event)!)!({ event, payload: null });

      const total = (s: { presets: string[]; folders: string[] }) =>
        s.presets.reduce((sum, id) => sum + (sizes[id] ?? 0), 0) + s.folders.length * 250e6;
      const work = async <R>(
        channel: { id: number },
        messages: Progress[],
        outcome: { report: R } | { failure: Failure } | "untilCancelled",
      ) => {
        messages.forEach((message, index) => callbacks.get(channel.id)!({ message, index }));
        await new Promise((r) => setTimeout(r, 30));
        if (outcome === "untilCancelled") {
          await new Promise<void>((resolve) => { cancel = resolve; });
          throw { kind: "cancelled", detail: "" };
        }
        if ("failure" in outcome) throw outcome.failure;
        return outcome.report;
      };
      const commands: Record<string, (args: any) => unknown> = {
        load: () => ({ ...startup, settings: scenario.settings }),
        save_settings: () => null,
        measure: ({ selection }) => total(selection),
        summarize: async ({ selection }) => {
          const bytes = total(selection);
          await new Promise((r) => setTimeout(r, scenario.summaryDelays.shift() ?? 0));
          return { files: 1284, bytes, estimate: { bytes: bytes * 0.6, seconds: 74 }, unreadable: 0, previousBackups: 0 };
        },
        pick_folder: () => scenario.picks.shift() ?? null,
        check_folder: () => { if (scenario.folderFailure) throw scenario.folderFailure; },
        inspect_destination: () => scenario.destinationInfo,
        list_archives: () => { if ("kind" in scenario.archives) throw scenario.archives; return scenario.archives; },
        pick_archive: () => scenario.archivePicks.shift() ?? null,
        open_archive: async ({ path }) => {
          await new Promise((r) => setTimeout(r, scenario.openDelays.shift() ?? 0));
          const result = scenario.opened[path];
          if (!result) throw { kind: "unreadable", detail: "" };
          if ("kind" in result) throw result;
          return result;
        },
        clean_name: ({ name }) => name.replace(/[<>:"/\\|?*]/g, ""),
        default_name: () => "backup_20261225_110000",
        cancel_job: () => cancel(),
        separate_folder: ({ parent }) => {
          const found = scenario.separateFolders[parent ?? ""]!;
          if ("kind" in found) throw found;
          return found;
        },
        place_folder: ({ name, folder }) => {
          if (scenario.placeFailures[folder]) throw scenario.placeFailures[folder];
          return `${folder.replace(/\\$/, "")}\\${name}`;
        },
        start_backup: ({ onProgress }) => work(onProgress, scenario.progress, scenario.outcome),
        analyse_restore: ({ onProgress }) => work(onProgress, [{ ...scenario.progress[0]!, phase: "verifying" }], scenario.firstReviews.shift() ?? scenario.review),
        discard_analysis: () => null,
        start_restore: async ({ onProgress, onOpen }) => {
          let cancelled = false;
          await new Promise((r) => setTimeout(r, scenario.openDelay));
          for (const [index, message] of scenario.openApplications.entries()) {
            if (cancelled) break;
            callbacks.get(onOpen.id)!({ message, index });
            await new Promise<void>((resolve) => {
              answer = resolve;
              cancel = () => { cancelled = true; resolve(); };
            });
          }
          return work(onProgress, scenario.restoreProgress, scenario.restoreOutcome);
        },
        answer_open: () => answer(),
        reveal: () => null,
        quit: () => null,
        "plugin:event|listen": ({ event, handler }) => { listeners.set(event, handler); return handler; },
      };
      Object.assign(window, {
        __TAURI_INTERNALS__: {
          transformCallback(callback: (value: unknown) => void) {
            callbacks.set(nextId, callback);
            return nextId++;
          },
          unregisterCallback: (id: number) => callbacks.delete(id),
          async invoke(command: string, args: Record<string, unknown> = {}) {
            window.calls.push({ command, args: JSON.parse(JSON.stringify(args)) });
            const handler = commands[command];
            if (!handler) throw new Error(`unexpected command ${command}`);
            return handler(args);
          },
        },
      });
    },
    { scenario, startup, sizes },
  );
  await page.goto("/");
  await page.getByRole("checkbox", { name: /Documents/ }).first().waitFor();
}

export const test = base.extend<{ open: (overrides?: Partial<Scenario>) => Promise<void> }>({
  open: async ({ page }, use) => {
    const errors: Error[] = [];
    page.on("pageerror", (error) => errors.push(error));
    await use((overrides) => open(page, overrides));
    if (errors.length > 0) throw errors[0];
  },
});

export const calls = (page: Page, command: string) =>
  page.evaluate((c) => window.calls.filter((x) => x.command === c).map((x) => x.args), command);

export { expect } from "@playwright/test";
