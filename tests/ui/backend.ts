import { test as base, type Page } from "@playwright/test";
import type { DestinationInfo, Failure, Progress, Report, Settings, Startup } from "../../src/api";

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
}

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

const preset = (id: string, label: string, category: string, path: string, available = true) => ({
  id, label, category, path: `C:\\Users\\zoe\\${path}`, available,
});

const startup = {
  presets: [
    preset("documents", "Documents", "personal", "OneDrive\\Documents"),
    preset("desktop", "Bureau", "personal", "Desktop"),
    preset("downloads", "Téléchargements", "personal", "Downloads"),
    preset("firefox", "Firefox", "browsers", "AppData\\Roaming\\Mozilla\\Firefox\\Profiles"),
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
      lastBackup: { name: "backup.zip", bytes: 1.7 * GB, modified: Date.now() - 86_400_000 },
    },
    picks: [], folderFailure: null, progress: [progress], outcome: { report }, summaryDelays: [],
    ...overrides,
  };
  await page.addInitScript(
    ({ scenario, startup, sizes }) => {
      const callbacks = new Map<number, (value: unknown) => void>();
      const listeners = new Map<string, number>();
      let nextId = 1;
      let cancel = () => {};
      window.calls = [];
      window.emitTauri = (event) => callbacks.get(listeners.get(event)!)!({ event, payload: null });

      const total = (s: { presets: string[]; folders: string[] }) =>
        s.presets.reduce((sum, id) => sum + (sizes[id] ?? 0), 0) + s.folders.length * 250e6;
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
        clean_name: ({ name }) => name.replace(/[<>:"/\\|?*]/g, ""),
        default_name: () => "backup_20261225_110000",
        cancel_backup: () => cancel(),
        start_backup: async ({ onProgress }) => {
          scenario.progress.forEach((message, index) => callbacks.get(onProgress.id)!({ message, index }));
          await new Promise((r) => setTimeout(r, 30));
          if (scenario.outcome === "untilCancelled") {
            await new Promise<void>((resolve) => { cancel = resolve; });
            throw { kind: "cancelled", detail: "" };
          }
          if ("failure" in scenario.outcome) throw scenario.outcome.failure;
          return scenario.outcome.report;
        },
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
