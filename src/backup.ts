/** The "Sauvegarder" tab: what to save, where, progress and report. */
import * as api from "./api";
import type { DestinationInfo, Level, Preset, Selection, Startup, Summary } from "./api";
import { $, create, showMessage, showPath } from "./dom";
import * as format from "./format";
import { icon, presetIcon } from "./icons";
import { ProgressPanel, showOutcome, showProblems } from "./job";
import { CATEGORIES, group, row, showSizes } from "./items";
import { saveSettings } from "./settings";

// ---------------------------------------------------------------- State

let presets: Preset[] = [];
const selected = new Set<string>();
let folders: string[] = [];
let exclusions: string[] = [];
let destination = "";
/** Null while the user has not chosen one, so that a moved desktop is followed. */
let chosenDestination: string | null = null;
let level: Level = "normal";
let info: DestinationInfo | null = null;
let summary: Summary | null = null;

/** Measured sizes by preset id or folder path. */
const sizes = new Map<string, number>();
const rows = new Map<string, HTMLElement>();

/** Where archives go, and so where to look for them. */
export const destinationFolder = () => destination;

const selection = (): Selection => ({ presets: [...selected], folders, exclusions });

const save = () => saveSettings({ level, destination: chosenDestination, selection: selection() });

// -------------------------------------------------------------- Sources

function renderPresets() {
  const container = $("presets");
  container.replaceChildren();
  for (const [category, title] of CATEGORIES) {
    const available = presets.filter((p) => p.category === category && p.available);
    if (available.length === 0) continue;
    const bodies = available.map((preset) => {
      const checkbox = create("input", { type: "checkbox", checked: selected.has(preset.id) });
      checkbox.dataset["preset"] = preset.id;
      checkbox.addEventListener("change", () => {
        if (checkbox.checked) selected.add(preset.id);
        else selected.delete(preset.id);
        selectionChanged();
      });
      const body = row({ label: preset.label, path: preset.path, icon: presetIcon(preset.id), control: checkbox });
      rows.set(preset.id, body);
      return body;
    });
    container.append(group(`group-${category}`, title, bodies));
  }

  const missing = presets.filter((p) => !p.available);
  $("missing").hidden = missing.length === 0;
  $("missing").querySelector("summary")!.textContent =
    `${format.plural(missing.length, "emplacement absent", "emplacements absents")} de cet ordinateur`;
  $("missing").querySelector("ul")!.replaceChildren(
    ...missing.map((p) =>
      create("li", {}, `${p.label} `, create("code", { className: "muted", textContent: p.path })),
    ),
  );
}

function renderFolders() {
  $("no-folder").hidden = folders.length > 0;
  $("folders").replaceChildren(
    ...folders.map((path) => {
      const name = path.split("\\").filter(Boolean).at(-1) ?? path;
      const remove = create("button", { type: "button", className: "quiet icon-only", title: "Retirer" }, icon("x"));
      remove.setAttribute("aria-label", `Retirer ${name}`);
      remove.addEventListener("click", () => {
        folders = folders.filter((f) => f !== path);
        rows.delete(path);
        sizes.delete(path);
        renderFolders();
        selectionChanged();
        $("add-folder").focus();
      });
      const body = row({ label: name, path, icon: icon("folder"), control: remove });
      rows.set(path, body);
      return create("li", {}, body);
    }),
  );
  renderSizes();
}

const renderSizes = () => showSizes(rows, sizes);

function renderSelectAll() {
  const available = presets.filter((p) => p.available);
  const all = available.length > 0 && available.every((p) => selected.has(p.id));
  $("select-all").textContent = all ? "Tout désélectionner" : "Tout sélectionner";
  for (const box of document.querySelectorAll<HTMLInputElement>("[data-preset]")) {
    box.checked = selected.has(box.dataset["preset"]!);
  }
}

/** Measures a few sources at a time so that the disk stays responsive. */
let measuring = 0;
async function measure(keys: string[]) {
  const run = ++measuring;
  const queue = [...keys];
  const worker = async () => {
    for (let key = queue.shift(); key !== undefined && run === measuring; key = queue.shift()) {
      const isFolder = folders.includes(key);
      const one = { presets: isFolder ? [] : [key], folders: isFolder ? [key] : [], exclusions };
      const bytes = await api.measure(one, destination).catch(() => 0);
      if (run !== measuring) return;
      sizes.set(key, bytes);
      renderSizes();
    }
  };
  await Promise.all([worker(), worker(), worker()]);
}

const measureAll = () =>
  measure([...folders, ...presets.filter((p) => p.available).map((p) => p.id)]);

async function addFolder() {
  showMessage("folder-error", null);
  try {
    const path = await api.pickFolder("Dossier à sauvegarder");
    if (!path) return;
    if (folders.some((f) => f.toLowerCase() === path.toLowerCase())) {
      showMessage("folder-error", "Ce dossier est déjà dans la liste.");
      return;
    }
    await api.checkFolder(path);
    folders = [...folders, path];
    renderFolders();
    selectionChanged();
    void measure([...folders, ...presets.map((p) => p.id)].filter((k) => rows.has(k) && !sizes.has(k)));
  } catch (error) {
    showMessage("folder-error", format.failure(api.asFailure(error)));
  }
}

function selectionChanged() {
  renderSelectAll();
  save();
  void updateSummary();
}

// ---------------------------------------------------------------- Setup

let summaryRun = 0;
async function updateSummary() {
  const run = ++summaryRun;
  summary = null;
  showMessage("setup-error", null);
  const empty = selected.size === 0 && folders.length === 0;
  $("totals").classList.toggle("pending", !empty);
  renderSetup();
  if (empty) return;
  try {
    const result = await api.summarize(selection(), destination, level);
    if (run !== summaryRun) return;
    summary = result;
  } catch (error) {
    const failure = api.asFailure(error);
    if (run !== summaryRun || failure.kind === "cancelled") return;
    showMessage("setup-error", format.failure(failure));
  }
  $("totals").classList.remove("pending");
  renderSetup();
}

function renderSetup() {
  $("total-size").textContent = summary ? format.size(summary.bytes) : "–";
  $("total-files").textContent = summary ? format.count(summary.files) : "–";
  $("total-archive").textContent = summary ? `≈ ${format.size(summary.estimate.bytes)}` : "–";
  $("total-time").textContent = summary ? `≈ ${format.roughDuration(summary.estimate.seconds)}` : "–";
  const free = info?.freeBytes ?? null;
  $("free-space").textContent = free === null ? "inconnu" : format.size(free);

  let notice: string | null = null;
  let severe = false;
  if (info && !info.exists) {
    notice = "Le dossier de destination est introuvable. Le disque est-il branché ?";
    severe = true;
  } else if (summary && free !== null && summary.estimate.bytes > free) {
    notice = "L’archive ne tiendra sans doute pas sur ce disque.";
    severe = true;
  } else if (summary && free !== null && summary.bytes > free) {
    notice = "L’espace libre est juste : tout dépendra de la compression.";
  } else if (summary && summary.unreadable > 0) {
    notice = `${format.plural(summary.unreadable, "élément illisible", "éléments illisibles")} : la liste figurera dans le bilan.`;
  }
  showMessage("notice", notice);
  $("notice").classList.toggle("severe", severe);

  const start = $<HTMLButtonElement>("start");
  const nothing = selected.size === 0 && folders.length === 0;
  start.disabled = nothing || info?.exists === false;
  start.textContent = nothing ? "Sélectionnez au moins un élément" : "Créer l’archive";
}

async function refreshDestination() {
  showPath("destination", destination);
  $("destination").title = destination;
  info = await api.inspectDestination(destination).catch(() => null);
  const last = info?.lastBackup;
  $("last-backup").textContent = last
    ? `Dernière sauvegarde ${format.when(last.modified)}, ${format.size(last.bytes)}`
    : "Aucune sauvegarde dans ce dossier";
  renderSetup();
}

async function changeDestination() {
  try {
    const path = await api.pickFolder("Où enregistrer l’archive ?");
    if (!path) return;
    destination = chosenDestination = path;
    save();
    await refreshDestination();
    void updateSummary();
  } catch (error) {
    showMessage("setup-error", format.failure(api.asFailure(error)));
  }
}

// --------------------------------------------------------------- Backup

const progress = new ProgressPanel($("running"));

type Panel = "setup" | "running" | "done";
function show(panel: Panel) {
  for (const id of ["setup", "running", "done"] as const) $(id).hidden = id !== panel;
  $("slip").setAttribute(
    "aria-labelledby",
    { setup: "slip-title", running: "running-title", done: "done-title" }[panel],
  );
  $("sources").inert = panel === "running";
  if (panel !== "setup") $(`${panel}-title`).focus();
}

async function startBackup() {
  showMessage("setup-error", null);
  const name = $<HTMLInputElement>("name").value;
  try {
    const report = await progress.run("backup", (onProgress) => {
      show("running");
      return api.startBackup({ selection: selection(), destination, name, level }, onProgress);
    });
    renderReport(report);
    show("done");
  } catch (error) {
    const failure = api.asFailure(error);
    show("setup");
    if (failure.kind !== "cancelled") showMessage("setup-error", format.failure(failure));
    if (failure.kind === "alreadyExists") $("name").focus();
    else $("start").focus();
  } finally {
    void refreshDestination();
  }
}

function renderReport(report: api.Report) {
  const complete = report.issues.length === 0;
  showOutcome(
    "done",
    complete,
    complete ? "Archive créée et vérifiée" : "Archive créée, mais incomplète",
    complete
      ? "Tous les fichiers ont été relus sans erreur."
      : `${format.plural(report.issues.length, "élément n’a pas pu être copié", "éléments n’ont pas pu être copiés")}. Fermez les programmes concernés, puis recommencez.`,
  );
  $("done-size").textContent = format.size(report.archiveBytes);
  $("done-content").textContent = format.size(report.sourceBytes);
  $("done-files").textContent = format.count(report.files);
  $("done-time").textContent = format.duration(report.seconds);

  showProblems(
    "issues",
    "Éléments non sauvegardés",
    report.issues.map(({ path, reason, detail }) => ({ path, text: format.REASONS[reason], detail })),
  );

  const notes: string[] = [];
  if (report.excluded > 0) notes.push(`${format.plural(report.excluded, "élément ignoré", "éléments ignorés")} par vos exclusions.`);
  if (report.previousBackups > 0) {
    notes.push(`${format.plural(report.previousBackups, "ancienne sauvegarde laissée", "anciennes sauvegardes laissées")} de côté.`);
  }
  $("done-notes").textContent = notes.join(" ");
  showMessage("done-error", null);
  $("reveal").onclick = () =>
    api.reveal(report.path).catch((e) => showMessage("done-error", format.failure(api.asFailure(e))));
}

async function newName() {
  $<HTMLInputElement>("name").value = await api.defaultName();
  showMessage("setup-error", null);
}

// -------------------------------------------------------------- Startup

function bind() {
  $("add-folder").addEventListener("click", addFolder);
  $("change-destination").addEventListener("click", changeDestination);
  $("new-name").addEventListener("click", newName);
  $("again").addEventListener("click", async () => {
    await newName();
    show("setup");
    $("name").focus();
    void updateSummary();
  });
  $("refresh").addEventListener("click", () => {
    void measureAll();
    void refreshDestination();
    void updateSummary();
  });
  $("select-all").addEventListener("click", () => {
    const available = presets.filter((p) => p.available).map((p) => p.id);
    const all = available.every((id) => selected.has(id));
    selected.clear();
    if (!all) for (const id of available) selected.add(id);
    selectionChanged();
  });
  $("name").addEventListener("change", async (event) => {
    const input = event.target as HTMLInputElement;
    showMessage("setup-error", null);
    input.value = await api.cleanName(input.value);
  });
  $("exclusions").addEventListener("change", (event) => {
    const lines = (event.target as HTMLTextAreaElement).value.split("\n");
    exclusions = lines.map((line) => line.trim()).filter(Boolean);
    void measureAll();
    selectionChanged();
  });
  $("level").addEventListener("change", (event) => {
    level = (event.target as HTMLInputElement).value as Level;
    save();
    void updateSummary();
  });
  $("setup").addEventListener("submit", (event) => {
    event.preventDefault();
    void startBackup();
  });
}

export async function startBackupTab(startup: Startup) {
  bind();
  presets = startup.presets;
  ({ level } = startup.settings);
  chosenDestination = startup.settings.destination;
  destination = startup.destination;
  folders = startup.settings.selection.folders;
  exclusions = startup.settings.selection.exclusions;
  const available = new Set(presets.filter((p) => p.available).map((p) => p.id));
  for (const id of startup.settings.selection.presets) if (available.has(id)) selected.add(id);

  $<HTMLInputElement>("name").value = startup.name;
  $<HTMLTextAreaElement>("exclusions").value = exclusions.join("\n");
  document.querySelector<HTMLInputElement>(`[name=level][value=${level}]`)!.checked = true;
  renderPresets();
  renderFolders();
  renderSelectAll();
  await refreshDestination();
  void updateSummary();
  void measureAll();
}
