import "@fontsource-variable/inter";
import "./style.css";
import * as api from "./api";
import type { Category, DestinationInfo, Level, Preset, Selection, Summary, Theme } from "./api";
import * as format from "./format";
import { icon, presetIcon } from "./icons";

const CATEGORIES: [Category, string][] = [
  ["personal", "Dossiers personnels"],
  ["browsers", "Navigateurs"],
  ["development", "Développement"],
  ["office", "Bureautique et notes"],
  ["security", "Mots de passe et système"],
];

function $<T extends HTMLElement = HTMLElement>(id: string): T {
  const element = document.getElementById(id);
  if (!element) throw new Error(`#${id} is missing`);
  return element as T;
}

function create<K extends keyof HTMLElementTagNameMap>(
  tag: K,
  props: Partial<Omit<HTMLElementTagNameMap[K], "style">> = {},
  ...children: (Node | string)[]
): HTMLElementTagNameMap[K] {
  const element = Object.assign(document.createElement(tag), props);
  element.append(...children);
  return element;
}

function showMessage(id: string, text: string | null) {
  $(id).textContent = text ?? "";
  $(id).hidden = !text;
}

// ---------------------------------------------------------------- State

let presets: Preset[] = [];
const selected = new Set<string>();
let folders: string[] = [];
let exclusions: string[] = [];
let destination = "";
/** Null while the user has not chosen one, so that a moved desktop is followed. */
let chosenDestination: string | null = null;
let level: Level = "normal";
let theme: Theme = "system";
let info: DestinationInfo | null = null;
let summary: Summary | null = null;
let running = false;

/** Measured sizes by preset id or folder path. */
const sizes = new Map<string, number>();
const rows = new Map<string, HTMLElement>();

const selection = (): Selection => ({ presets: [...selected], folders, exclusions });

/** Saves are chained: two at once would race for the same file. */
let saving: Promise<void> = Promise.resolve();
function save() {
  const settings = { theme, level, destination: chosenDestination, selection: selection() };
  saving = saving
    .then(() => api.saveSettings(settings))
    .catch((error) => showMessage("setup-error", format.failure(api.asFailure(error))));
}

// -------------------------------------------------------------- Sources

function row(key: string, label: string, path: string, symbol: SVGElement, control: HTMLElement) {
  const text = create(
    "span",
    { className: "row-text" },
    create("span", { className: "row-label", textContent: label }),
    create("span", { className: "path muted", title: path, dir: "rtl" }, create("bdi", { textContent: path })),
  );
  const share = create("span", { className: "share" });
  share.setAttribute("aria-hidden", "true");
  const amount = create("span", { className: "row-size", textContent: "…" });
  const isCheckbox = control instanceof HTMLInputElement;
  const body = create(isCheckbox ? "label" : "div", { className: "row" });
  if (isCheckbox) body.append(control, symbol, text, share, amount);
  else body.append(symbol, text, share, amount, control);
  rows.set(key, body);
  return create("li", {}, body);
}

function renderPresets() {
  const container = $("presets");
  container.replaceChildren();
  for (const [category, title] of CATEGORIES) {
    const available = presets.filter((p) => p.category === category && p.available);
    if (available.length === 0) continue;
    const list = create("ul", { className: "rows" });
    for (const preset of available) {
      const checkbox = create("input", { type: "checkbox", checked: selected.has(preset.id) });
      checkbox.dataset["preset"] = preset.id;
      checkbox.addEventListener("change", () => {
        if (checkbox.checked) selected.add(preset.id);
        else selected.delete(preset.id);
        selectionChanged();
      });
      list.append(row(preset.id, preset.label, preset.path, presetIcon(preset.id), checkbox));
    }
    const group = create(
      "section",
      { className: "group" },
      create("div", { className: "group-title" }, create("h3", { textContent: title, id: `group-${category}` })),
      list,
    );
    group.setAttribute("aria-labelledby", `group-${category}`);
    container.append(group);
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
      return row(path, name, path, icon("folder"), remove);
    }),
  );
  renderSizes();
}

function renderSizes() {
  const largest = Math.max(1, ...sizes.values());
  for (const [key, element] of rows) {
    const bytes = sizes.get(key);
    if (bytes === undefined) continue;
    element.querySelector(".row-size")!.textContent = format.size(bytes);
    element.style.setProperty("--share", String(bytes / largest));
  }
}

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
  $("destination").textContent = destination;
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

function applyTheme() {
  if (theme === "system") delete document.documentElement.dataset["theme"];
  else document.documentElement.dataset["theme"] = theme;
}

// --------------------------------------------------------------- Backup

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
  if (running) return;
  running = true;
  showMessage("setup-error", null);
  const name = $<HTMLInputElement>("name").value;
  const bar = $<HTMLProgressElement>("progress");
  const cancel = $<HTMLButtonElement>("cancel");
  $("running-title").textContent = "Analyse des fichiers…";
  $("percent").textContent = "0";
  for (const id of ["run-files", "run-bytes", "run-elapsed", "run-left"]) $(id).textContent = "–";
  $("current").firstElementChild!.textContent = "";
  bar.removeAttribute("value");
  cancel.disabled = false;
  cancel.textContent = "Annuler";
  show("running");

  const started = performance.now();
  const clock = setInterval(() => {
    $("run-elapsed").textContent = format.duration((performance.now() - started) / 1000);
  }, 1000);
  let phase: api.Progress["phase"] | null = null;
  let phaseStarted = started;

  const onProgress = (p: api.Progress) => {
    if (p.phase !== phase) {
      phase = p.phase;
      phaseStarted = performance.now();
      $("running-title").textContent =
        phase === "compressing" ? "Compression en cours" : "Vérification de l’archive";
    }
    const done = p.totalBytes > 0 ? p.doneBytes / p.totalBytes : p.doneFiles / Math.max(1, p.totalFiles);
    const percent = Math.floor(done * 100);
    bar.value = percent;
    $("percent").textContent = String(percent);
    $("current").firstElementChild!.textContent = p.current;
    $("run-files").textContent = `${format.count(p.doneFiles)} / ${format.count(p.totalFiles)}`;
    $("run-bytes").textContent = `${format.size(p.doneBytes)} / ${format.size(p.totalBytes)}`;
    const elapsed = (performance.now() - phaseStarted) / 1000;
    // Too early, the rate means nothing.
    if (elapsed > 2 && done > 0.01) {
      $("run-left").textContent = format.roughDuration((elapsed * (1 - done)) / done);
    }
  };

  try {
    const report = await api.startBackup({ selection: selection(), destination, name, level }, onProgress);
    renderReport(report);
    show("done");
  } catch (error) {
    const failure = api.asFailure(error);
    show("setup");
    if (failure.kind !== "cancelled") showMessage("setup-error", format.failure(failure));
    if (failure.kind === "alreadyExists") $("name").focus();
    else $("start").focus();
  } finally {
    clearInterval(clock);
    running = false;
    $<HTMLDialogElement>("confirm-close").close();
    void refreshDestination();
  }
}

function renderReport(report: api.Report) {
  const complete = report.issues.length === 0;
  $("done").classList.toggle("partial", !complete);
  $("done-icon").replaceChildren(icon(complete ? "circle-check" : "triangle-alert"));
  $("done-title").textContent = complete ? "Archive créée et vérifiée" : "Archive créée, mais incomplète";
  $("done-text").textContent = complete
    ? "Tous les fichiers ont été relus sans erreur."
    : `${format.plural(report.issues.length, "élément n’a pas pu être copié", "éléments n’ont pas pu être copiés")}. Fermez les programmes concernés, puis recommencez.`;
  $("done-size").textContent = format.size(report.archiveBytes);
  $("done-content").textContent = format.size(report.sourceBytes);
  $("done-files").textContent = format.count(report.files);
  $("done-time").textContent = format.duration(report.seconds);

  const SHOWN = 200;
  const issues = $<HTMLDetailsElement>("issues");
  issues.hidden = complete;
  issues.open = report.issues.length <= 5;
  issues.querySelector("summary")!.textContent = "Éléments non sauvegardés";
  const items = report.issues.slice(0, SHOWN).map((i) =>
    create("li", { title: i.detail }, create("code", { textContent: i.path }), format.REASONS[i.reason]),
  );
  if (report.issues.length > SHOWN) {
    items.push(
      create("li", {
        textContent: `Et ${format.count(report.issues.length - SHOWN)} autres, listés dans archiveme.json, à la racine de l’archive.`,
      }),
    );
  }
  issues.querySelector("ul")!.replaceChildren(...items);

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

function cancelBackup() {
  const button = $<HTMLButtonElement>("cancel");
  button.disabled = true;
  button.textContent = "Annulation…";
  return api.cancelBackup();
}

async function newName() {
  $<HTMLInputElement>("name").value = await api.defaultName();
  showMessage("setup-error", null);
}

// -------------------------------------------------------------- Startup

function bind() {
  for (const slot of document.querySelectorAll<HTMLElement>("[data-icon]")) {
    slot.replaceWith(icon(slot.dataset["icon"]!));
  }
  $("add-folder").addEventListener("click", addFolder);
  $("change-destination").addEventListener("click", changeDestination);
  $("new-name").addEventListener("click", newName);
  $("cancel").addEventListener("click", cancelBackup);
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
  $("theme").addEventListener("change", (event) => {
    theme = (event.target as HTMLInputElement).value as Theme;
    applyTheme();
    save();
  });
  $("setup").addEventListener("submit", (event) => {
    event.preventDefault();
    void startBackup();
  });

  const dialog = $<HTMLDialogElement>("confirm-close");
  $("confirm-stay").addEventListener("click", () => dialog.close());
  $("confirm-quit").addEventListener("click", async () => {
    await cancelBackup();
    // Leave only once the partial archive is gone.
    const wait = setInterval(() => {
      if (running) return;
      clearInterval(wait);
      void api.quit();
    }, 50);
  });
  void api.onCloseRequested(() => {
    if (running && !dialog.open) dialog.showModal();
  });
}

async function main() {
  bind();
  const startup = await api.load();
  presets = startup.presets;
  ({ theme, level } = startup.settings);
  chosenDestination = startup.settings.destination;
  destination = startup.destination;
  folders = startup.settings.selection.folders;
  exclusions = startup.settings.selection.exclusions;
  const available = new Set(presets.filter((p) => p.available).map((p) => p.id));
  for (const id of startup.settings.selection.presets) if (available.has(id)) selected.add(id);

  applyTheme();
  $<HTMLInputElement>("name").value = startup.name;
  $<HTMLTextAreaElement>("exclusions").value = exclusions.join("\n");
  document.querySelector<HTMLInputElement>(`[name=theme][value=${theme}]`)!.checked = true;
  document.querySelector<HTMLInputElement>(`[name=level][value=${level}]`)!.checked = true;
  renderPresets();
  renderFolders();
  renderSelectAll();
  await refreshDestination();
  void updateSummary();
  void measureAll();
}

main().catch((error) => showMessage("setup-error", format.failure(api.asFailure(error))));
