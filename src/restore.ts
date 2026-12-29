/** The "Restaurer" tab: which archive, what it holds, and putting it back. */
import * as api from "./api";
import type { ApplicationData, ArchivedItem, Choices, Conflicts, Contents, Elsewhere, Review, ReviewedItem, SeparateFolder } from "./api";
import { destinationFolder } from "./backup";
import { $, create, showMessage, showPath, wrapping } from "./dom";
import * as format from "./format";
import { icon, presetIcon } from "./icons";
import { ProgressPanel, showOutcome, showProblems } from "./job";
import { CATEGORIES, group, row, showSizes } from "./items";

let contents: Contents | null = null;
const chosen = new Set<ArchivedItem>();
const boxes = new Map<ArchivedItem, HTMLInputElement>();
let target: SeparateFolder | null = null;
/** Why there is none, which only matters when something goes there. */
let targetError: string | null = null;
/** Null until the user chooses where; then kept from one archive to the next. */
let parent: string | null = null;
/** Whether items go to their home location when they can. */
let inPlace = true;
/** Where the user chose to put custom folders, instead of the proposed place. */
const places = new Map<ArchivedItem, string>();
const placeOf = (item: ArchivedItem) => places.get(item) ?? item.home;
/** The user can say where it goes. */
const isPlaceable = (item: ArchivedItem) => item.identity.kind === "folder" && !item.elsewhere;
const progress = new ProgressPanel($("restore-running"));

const fileName = (path: string) => path.split("\\").at(-1) ?? path;

// ------------------------------------------------------ Choosing an archive

let listRun = 0;
export async function refreshArchives() {
  const run = ++listRun;
  const folder = destinationFolder();
  $("archives-title").textContent = `Dans ${folder}`;
  try {
    const found = await api.listArchives(folder);
    if (run !== listRun) return;
    showMessage("archives-error", null);
    $("no-archive").hidden = found.length > 0;
    $("archives").replaceChildren(...found.map(archiveRow));
  } catch (error) {
    if (run !== listRun) return;
    $("archives").replaceChildren();
    $("no-archive").hidden = true;
    showMessage("archives-error", format.failure(api.asFailure(error)));
  }
}

function archiveRow(archive: api.ArchiveFile) {
  const button = create(
    "button",
    { type: "button", className: "row" },
    icon("file-archive"),
    create(
      "span",
      { className: "row-text" },
      create("span", { className: "row-label", textContent: archive.name }),
      create("span", { className: "row-detail muted", textContent: format.date(archive.modified) }),
    ),
    create("span", { className: "row-size", textContent: format.size(archive.bytes) }),
  );
  button.dataset["archive"] = archive.path;
  button.addEventListener("click", () => open(archive.path));
  return create("li", {}, button);
}

async function pick() {
  try {
    const path = await api.pickArchive(destinationFolder());
    if (path) await open(path);
  } catch (error) {
    showFailure(null, error);
  }
}

let openRun = 0;
async function open(path: string) {
  const run = ++openRun;
  $("open-failure").hidden = true;
  $("opening").textContent = `Ouverture de ${fileName(path)}…`;
  try {
    const found = await api.openArchive(path);
    if (run !== openRun) return;
    contents = found;
    renderContents(found);
    show("setup");
    $("choose").hidden = true;
    $("opened").hidden = false;
    void refreshTarget();
    $("items-title").focus();
  } catch (error) {
    if (run === openRun) showFailure(path, error);
  } finally {
    if (run === openRun) $("opening").textContent = "";
  }
}

function showFailure(path: string | null, error: unknown) {
  const failure = api.asFailure(error);
  const name = path ? `${fileName(path)} : ` : "";
  $("open-failure").querySelector("p")!.textContent = name + format.failure(failure);
  const button = $("reveal-refused");
  // There is nothing to show when the file itself cannot be reached.
  button.hidden = !path || failure.kind === "unreadable";
  button.onclick = () => api.reveal(path!).catch((e) => showFailure(null, e));
  $("open-failure").hidden = false;
}

async function close() {
  const path = contents?.path;
  $("opened").hidden = true;
  $("choose").hidden = false;
  $("choose-title").focus();
  await refreshArchives();
  if (document.activeElement !== $("choose-title")) return;
  const rows = [...document.querySelectorAll<HTMLElement>("[data-archive]")];
  rows.find((r) => r.dataset["archive"] === path)?.focus();
}

// ------------------------------------------------------------ Its contents

function renderContents({ path, created, items }: Contents) {
  const canGoHome = (item: ArchivedItem) => item.home !== null || isPlaceable(item);
  inPlace = items.some(canGoHome);
  places.clear();
  $("where").querySelector<HTMLInputElement>('[value="home"]')!.disabled = !inPlace;
  chosen.clear();
  boxes.clear();
  const rows = new Map<string, HTMLElement>();
  const sizes = new Map<string, number>();
  const itemRow = (item: ArchivedItem) => {
    const checkbox = create("input", { type: "checkbox" });
    checkbox.addEventListener("change", () => {
      if (checkbox.checked) chosen.add(item);
      else chosen.delete(item);
      renderChoice();
    });
    boxes.set(item, checkbox);
    const body = row({
      label: item.label,
      path: item.originalPath,
      detail: format.plural(item.files, "fichier"),
      warning: item.unsaved > 0 ? notSaved(item.unsaved) : null,
      icon: item.identity.kind === "preset" ? presetIcon(item.identity.id) : icon("folder"),
      control: checkbox,
    });
    const key = String(items.indexOf(item));
    rows.set(key, body);
    sizes.set(key, item.bytes);
    return body;
  };
  const isFolder = (item: ArchivedItem) => item.identity.kind === "folder";
  const groups: [string, string, ArchivedItem[]][] = [
    ["folders", "Vos dossiers", items.filter(isFolder)],
    ...CATEGORIES.map(([category, title]): [string, string, ArchivedItem[]] => [
      category, title, items.filter((i) => i.category === category),
    ]),
    ["others", "Éléments de l’archive", items.filter((i) => !isFolder(i) && !i.category)],
  ];
  $("items").replaceChildren(
    ...groups
      .filter(([, , members]) => members.length > 0)
      .map(([id, title, members]) => group(`archived-${id}`, title, members.map(itemRow))),
  );
  showSizes(rows, sizes);

  $("opened-name").textContent = fileName(path);
  $("opened-date").textContent = created === null ? "inconnue" : format.date(created);
  const unsaved = items.reduce((sum, item) => sum + item.unsaved, 0);
  showMessage("opened-notice", unsaved > 0 ? `Cette archive est incomplète : ${notSaved(unsaved)}.` : null);
  showMessage("opened-error", null);
  renderChoice();
}

const notSaved = (n: number) =>
  format.plural(n, "élément n’avait pas pu être sauvegardé", "éléments n’avaient pas pu être sauvegardés");

function renderChoice() {
  for (const [item, box] of boxes) box.checked = chosen.has(item);
  const sum = (of: (item: ArchivedItem) => number) => [...chosen].reduce((total, item) => total + of(item), 0);
  $("select-items").textContent = allChosen() ? "Tout désélectionner" : "Tout sélectionner";
  $("chosen-items").textContent = `${format.count(chosen.size)} / ${format.count(boxes.size)}`;
  $("chosen-files").textContent = format.count(sum((i) => i.files));
  const bytes = sum((i) => i.bytes);
  $("chosen-size").textContent = format.size(bytes);

  $("where").querySelector<HTMLInputElement>(`[value="${inPlace ? "home" : "separate"}"]`)!.checked = true;
  // When nothing can go home, that is said without waiting for a choice.
  const stuck = [...boxes.keys()].every((item) => item.elsewhere);
  const away = [...(stuck ? boxes.keys() : inPlace ? chosen : [])].filter((item) => item.elsewhere);
  explainElsewhere(away);
  const undecided = renderPlaces();
  const separate = !inPlace || away.length > 0;
  $("separate").hidden = !separate;
  showMessage("separate-error", targetError);

  const free = target?.freeBytes ?? null;
  showPath("restore-folder", target?.folder ?? "–");
  $("restore-free").textContent = free === null ? "inconnu" : format.size(free);
  showMessage(
    "restore-notice",
    !inPlace && free !== null && bytes > free ? "Cette sélection ne tiendra sans doute pas sur ce disque." : null,
  );
  const check = $<HTMLButtonElement>("check-restore");
  check.disabled = chosen.size === 0 || undecided > 0 || (separate && !target);
  check.textContent =
    chosen.size === 0
      ? "Sélectionnez au moins un élément"
      : undecided > 0
        ? `Choisissez ${undecided > 1 ? "les emplacements manquants" : "l’emplacement manquant"}`
        : "Vérifier avant de restaurer";
}

/** Shows where the chosen custom folders go. Returns how many wait for a place. */
function renderPlaces(): number {
  const folders = inPlace ? [...boxes.keys()].filter((item) => chosen.has(item) && isPlaceable(item)) : [];
  const undecided = folders.filter((item) => placeOf(item) === null).length;
  $("placement").hidden = folders.length === 0;
  showMessage(
    "placement-notice",
    undecided === 0
      ? null
      : `${format.plural(undecided, "dossier n’a pas", "dossiers n’ont pas")} de place sur cet ordinateur. Choisissez où ${undecided > 1 ? "les" : "le"} mettre, ou ne ${undecided > 1 ? "les" : "le"} restaurez pas.`,
  );
  $("folder-places").replaceChildren(...folders.map(folderRow));
  return undecided;
}

function folderRow(item: ArchivedItem) {
  const place = placeOf(item);
  const name = create("strong", { textContent: item.label });
  if (place !== null) {
    return create("li", {}, name, create("span", { className: "place" }, ...wrapping(place)), changeButton(item, choosePlace));
  }
  const choose = create("button", { type: "button", textContent: "Choisir un dossier" });
  choose.setAttribute("aria-label", `Choisir un dossier pour ${item.label}`);
  choose.dataset["place"] = String(contents!.items.indexOf(item));
  choose.addEventListener("click", () => choosePlace(item));
  const leave = create("button", { type: "button", className: "quiet", textContent: "Ne pas restaurer" });
  leave.setAttribute("aria-label", `Ne pas restaurer ${item.label}`);
  leave.addEventListener("click", () => {
    chosen.delete(item);
    renderChoice();
    // The button is gone: go on with the next folder, or with the restore.
    const next = $("folder-places").querySelector<HTMLElement>(".choices button");
    const check = $<HTMLButtonElement>("check-restore");
    (next ?? (check.disabled ? $("items-title") : check)).focus();
  });
  return create(
    "li",
    {},
    name,
    create("span", { className: "why", textContent: format.UNPLACED[item.unplaced!] }),
    create("div", { className: "choices" }, choose, leave),
  );
}

function changeButton(item: ArchivedItem, change: (item: ArchivedItem) => void) {
  const button = create("button", { type: "button", className: "quiet", textContent: "Changer" });
  button.setAttribute("aria-label", `Changer l’emplacement de ${item.label}`);
  button.dataset["place"] = String(contents!.items.indexOf(item));
  button.addEventListener("click", () => change(item));
  return button;
}

const focusPlace = (list: string, item: ArchivedItem) =>
  $(list).querySelector<HTMLElement>(`[data-place="${contents!.items.indexOf(item)}"]`)?.focus();

/** Asks where a custom folder goes. Null when the user gives up. */
async function pickPlace(item: ArchivedItem): Promise<string | null> {
  // The dialog does not block the window: nothing may start under it.
  $("restore-slip").inert = true;
  try {
    const folder = await api.pickFolder(`Dans quel dossier remettre « ${item.label} » ?`);
    return folder && (await api.placeFolder(item.label, folder));
  } finally {
    $("restore-slip").inert = false;
  }
}

async function choosePlace(item: ArchivedItem) {
  showMessage("opened-error", null);
  try {
    const place = await pickPlace(item);
    if (place) places.set(item, place);
    renderChoice();
  } catch (error) {
    fail(error);
  }
  focusPlace("folder-places", item);
}

/** Names the items that cannot go home, once for each reason. */
function explainElsewhere(items: ArchivedItem[]) {
  const reasons = new Map<Elsewhere, string[]>();
  for (const { elsewhere, label } of items) {
    reasons.set(elsewhere!, [...(reasons.get(elsewhere!) ?? []), label]);
  }
  $("elsewhere").hidden = items.length === 0;
  $("elsewhere").replaceChildren(
    create("p", { textContent: "Iront seulement dans le dossier à part :" }),
    ...[...reasons].map(([reason, labels]) =>
      create("p", {}, create("strong", { textContent: labels.join(", ") }), ` (${format.ELSEWHERE[reason]})`),
    ),
  );
}

const allChosen = () => boxes.size > 0 && chosen.size === boxes.size;

// --------------------------------------------------------------- Restoring

type Panel = "setup" | "running" | "review" | "done";
function show(panel: Panel) {
  for (const id of ["setup", "running", "review", "done"] as const) $(`restore-${id}`).hidden = id !== panel;
  const title = {
    setup: "opened-title", running: progress.title.id, review: "restore-review-title", done: "restore-done-title",
  }[panel];
  $("restore-slip").setAttribute("aria-labelledby", title);
  // The review stands for the choice it was made from.
  $("archived").inert = panel === "running" || panel === "review";
  if (panel !== "setup") $(title).focus();
}

/** Words a failure, naming the items it is about. */
function explain(error: unknown): string {
  const failure = api.asFailure(error);
  const labels = (failure.items ?? []).map((item) => `« ${contents!.items[item]!.label} »`);
  return `${labels.length > 0 ? `${labels.join(" et ")} : ` : ""}${format.failure(failure)}`;
}

const fail = (error: unknown) => showMessage("opened-error", explain(error));

let targetRun = 0;
async function refreshTarget() {
  const run = ++targetRun;
  target = targetError = null;
  renderChoice();
  try {
    const found = await api.separateFolder(contents!.path, parent);
    if (run === targetRun) target = found;
  } catch (error) {
    if (run === targetRun) targetError = explain(error);
  }
  renderChoice();
}

async function changeFolder() {
  try {
    const path = await api.pickFolder("Où créer le dossier de restauration ?");
    if (!path) return;
    showMessage("opened-error", null);
    // Asked first: a refused folder leaves the current one in place.
    const found = await api.separateFolder(contents!.path, path);
    targetRun++;
    parent = path;
    target = found;
    targetError = null;
    renderChoice();
  } catch (error) {
    fail(error);
  }
}

/** Compares the choice with the computer, then shows what restoring would do. */
async function analyse() {
  const { path, items } = contents!;
  const folder = target?.folder ?? "";
  const request = {
    archive: path,
    items: [...chosen].map((item) => items.indexOf(item)).sort((a, b) => a - b),
    inPlace,
    places: Object.fromEntries([...places].map(([item, place]) => [items.indexOf(item), place])),
    folder,
  };
  const review = await progress.run("analysis", (onProgress) => {
    show("running");
    return api.analyseRestore(request, onProgress);
  });
  renderReview(review, folder);
  show("review");
}

async function checkRestore() {
  if (!contents) return;
  showMessage("opened-error", null);
  try {
    await analyse();
  } catch (error) {
    backToChoice(error);
  }
}

/** Changes a place from the review, which is then made again. */
async function changePlace(item: ArchivedItem) {
  showMessage("review-error", null);
  const before = places.get(item);
  try {
    const place = await pickPlace(item);
    if (place) {
      places.set(item, place);
      await analyse();
      renderChoice();
      return;
    }
  } catch (error) {
    // The previous review still holds, and so does the place it shows.
    if (before === undefined) places.delete(item);
    else places.set(item, before);
    show("review");
    if (api.asFailure(error).kind !== "cancelled") showMessage("review-error", explain(error));
  }
  focusPlace("review-items", item);
}

function backToChoice(error?: unknown) {
  show("setup");
  if (error !== undefined && api.asFailure(error).kind !== "cancelled") fail(error);
  $("check-restore").focus();
}

function placeRow(reviewed: ReviewedItem, ...last: HTMLElement[]) {
  const why = reviewed.elsewhere && create("span", { className: "why", textContent: `Dossier à part : ${format.ELSEWHERE[reviewed.elsewhere]}` });
  return create(
    "li",
    {},
    create("strong", { textContent: contents!.items[reviewed.item]!.label }),
    create("span", { className: "place" }, ...wrapping(reviewed.place)),
    ...last,
    ...(why ? [why] : []),
  );
}

function tally({ item, absent, identical, different, problems }: ReviewedItem, applications: ApplicationData[]) {
  const parts = [
    applications.some((data) => data.item === item && data.state === "different") && "données déjà présentes",
    absent > 0 && format.plural(absent, "absent"),
    identical > 0 && format.plural(identical, "identique"),
    different > 0 && format.plural(different, "différent"),
    problems > 0 && format.plural(problems, "impossible"),
  ].filter((part) => part !== false);
  return create("span", { className: "tally", textContent: parts.join(", ") || "aucun fichier" });
}

const describe = (problems: api.Problem[]) =>
  problems.map(({ path, reason, detail }) => ({
    path,
    // Where the data is must not be left to a tooltip.
    text: `${format.PROBLEMS[reason]}${reason === "aside" || reason === "oldAside" ? ` ${detail}` : ""}`,
    detail,
  }));

/** Names application data: a version by its folder, when there are several. */
function dataName({ item, place }: ApplicationData, { applications }: Review) {
  const { label } = contents!.items[item]!;
  return applications.filter((data) => data.item === item).length > 1 ? `${label}, ${fileName(place)}` : label;
}

/** What these choices would write. */
function writes(review: Review, { conflicts, replace }: Choices) {
  const { absent, absentBytes, different, replaceBytes, copied, copyBytes, applications } = review;
  const [files, bytes] = {
    keep: [0, 0], replace: [different.length, replaceBytes], keepBoth: [different.length - copied, copyBytes],
  }[conflicts] as [number, number];
  const replaced = replace.map((index) => applications[index]!);
  return {
    files: replaced.reduce((sum, data) => sum + data.files, absent + files),
    bytes: replaced.reduce((sum, data) => sum + data.bytes, absentBytes + bytes),
  };
}

const names = (paths: string[]) => paths.map((path) => ({ path, text: "", detail: "" }));

function renderReview(review: Review, folder: string) {
  const { identical, different, problems, applications } = review;
  const choices: Choices = { conflicts: "keep", replace: [] };
  const decide = () => renderDecision(review, folder, choices);
  showMessage("review-error", null);
  $("review-items").replaceChildren(
    ...review.items.map((reviewed) => {
      const item = contents!.items[reviewed.item]!;
      const change = inPlace && isPlaceable(item) ? [changeButton(item, changePlace)] : [];
      return placeRow(reviewed, tally(reviewed, applications), ...change);
    }),
  );
  $("review-identical").textContent = format.count(identical);
  $("review-different").textContent = format.count(different.length);
  $("review-refused").textContent = format.count(problems.length);
  showProblems("different-files", "Fichiers différents", names(different));
  showProblems("refused-files", "Impossibles à restaurer", describe(problems));

  $("conflicts").hidden = different.length === 0;
  $("conflicts-title").textContent = `${format.plural(different.length, "fichier diffère du vôtre", "fichiers diffèrent des vôtres")}. Que faire ?`;
  for (const radio of $("conflicts").querySelectorAll<HTMLInputElement>("input")) {
    // Going too fast must cost nothing.
    radio.checked = radio.value === "keep";
    radio.onchange = () => {
      showMessage("review-error", null);
      choices.conflicts = radio.value as Conflicts;
      decide();
    };
  }
  $("passwords").hidden =
    contents!.sameAccount ||
    !applications.some(({ item, state, files }) => {
      const { identity } = contents!.items[item]!;
      return identity.kind === "preset" && identity.id === "chrome" && state !== "identical" && files > 0;
    });
  $("applications").replaceChildren(
    ...applications.flatMap((data, index) => {
      // Nothing never takes the place of something.
      if (data.state !== "different" || data.files === 0) return [];
      return applicationChoice(data, dataName(data, review), index, (replaced) => {
        showMessage("review-error", null);
        choices.replace = choices.replace.filter((other) => other !== index).concat(replaced ? index : []);
        decide();
      });
    }),
  );
  decide();
}

/** Asks whether to keep or to replace the data an application already has. */
function applicationChoice(data: ApplicationData, name: string, index: number, choose: (replaced: boolean) => void) {
  const { unsaved, excluded } = contents!.items[data.item]!;
  const lacks = [
    unsaved > 0 && notSaved(unsaved),
    excluded > 0 && format.plural(excluded, "élément avait été exclu de la sauvegarde", "éléments avaient été exclus de la sauvegarde"),
    data.damaged > 0 && format.plural(data.damaged, "fichier ne peut pas être restauré", "fichiers ne peuvent pas être restaurés"),
  ].filter((part) => part !== false);
  const amount = (files: number, bytes: number) => `${format.plural(files, "fichier")}, ${format.size(bytes)}`;
  const help = create("p", { className: "help" });
  const final = create("p", { className: "notice severe" });
  const option = (replaced: boolean, text: string) => {
    const radio = create("input", { type: "radio", name: `application-${index}`, checked: !replaced });
    const update = () => {
      help.textContent = replaced
        ? `Fermez l’application avant de commencer.${data.recyclable ? " Vos données actuelles iront dans la Corbeille." : ""}`
        : "Vos données restent telles quelles.";
      final.hidden = !replaced || data.recyclable;
      final.textContent = final.hidden
        ? ""
        : "Vos données actuelles seront supprimées définitivement : la Corbeille ne peut pas les prendre.";
    };
    if (!replaced) update();
    radio.addEventListener("change", () => {
      update();
      choose(replaced);
    });
    return create("label", {}, radio, text);
  };
  return create(
    "fieldset",
    { className: "field options" },
    create("legend", { textContent: `${name} a déjà des données. Que faire ?` }),
    create("p", { className: "path" }, ...wrapping(data.place)),
    create("p", {
      className: "help",
      textContent: `Les vôtres : ${amount(data.currentFiles, data.currentBytes)}. Dans l’archive : ${amount(data.files, data.bytes)}.`,
    }),
    ...(lacks.length > 0
      ? [create("p", {
          className: "notice",
          textContent: `La sauvegarde de cette application est incomplète : ${lacks.join(", ")}. Si vous remplacez vos données, elle pourrait mal fonctionner.`,
        })]
      : []),
    option(false, "Garder les miennes"),
    option(true, "Remplacer entièrement par celles de l’archive"),
    // Its content changes with the choice just above.
    create("div", { role: "status" }, help, final),
  );
}

/** What follows from the choices made so far. */
function renderDecision(review: Review, folder: string, choices: Choices) {
  const { folders, different, unrecyclable, copied, problems, applications } = review;
  const { conflicts, replace } = choices;
  const { files, bytes } = writes(review, choices);
  $("review-absent").textContent = format.plural(files, "fichier");
  $("review-bytes").textContent = format.size(bytes);

  const final = conflicts === "replace" ? unrecyclable : [];
  $("conflicts-help").textContent = {
    keep: "Vos versions restent telles quelles.",
    replace:
      final.length === 0
        ? "Vos versions iront dans la Corbeille."
        : final.length < different.length
          ? "Vos autres versions iront dans la Corbeille."
          : "",
    keepBoth: `Les versions de l’archive sont ajoutées à côté des vôtres, avec la date de l’archive dans leur nom.${
      copied === 0 ? "" : ` ${format.plural(copied, "y est déjà", "y sont déjà")}.`
    }`,
  }[conflicts];
  showMessage(
    "conflicts-final",
    final.length === 0
      ? null
      : `${format.plural(final.length, "de vos fichiers sera supprimé", "de vos fichiers seront supprimés")} définitivement : la Corbeille ne peut pas ${final.length > 1 ? "les" : "le"} prendre. Pour ne rien perdre, gardez les deux.`,
  );
  showProblems("final-files", "Supprimés définitivement", names(final));

  const nothing = files + folders === 0;
  $("review-text").textContent = !nothing
    ? `Rien n’a encore été écrit.${conflicts === "keep" && replace.length === 0 ? " Seul ce qui manque sera ajouté." : ""}`
    : different.length + problems.length === 0 && applications.every((data) => data.state !== "different")
      ? "Tout est déjà en place, à l’identique."
      : "Il ne manque aucun fichier que l’archive puisse rendre.";
  const start = $<HTMLButtonElement>("start-restore");
  start.disabled = nothing;
  start.textContent = nothing
    ? "Rien à restaurer"
    : files === 0
      ? "Créer les dossiers manquants"
      : `Restaurer ${format.plural(files, "fichier")}`;
  start.onclick = () => startRestore(review, folder, choices);
}

/** Makes what asks to close an application that keeps its data from being replaced. */
function askToClose(review: Review) {
  let last: number | null = null;
  return (index: number) => {
    const data = review.applications[index]!;
    // "PyCharm (réglages)" is only called that here.
    const application = contents!.items[data.item]!.label.replace(/ \(.*\)$/, "");
    const versions = review.applications.filter(({ item }) => item === data.item).length;
    const name = versions > 1 ? `${application} (${fileName(data.place)})` : application;
    const again = last === index;
    last = index;
    // The restore cannot go on without an answer: it must not wait out of sight.
    if ($("restore-panel").hidden) $("tab-restore").click();
    progress.ask(
      `Fermez ${name} pour continuer`,
      `${
        again
          ? "Ses données sont toujours utilisées. L’application tourne peut-être encore en arrière-plan : regardez près de l’horloge."
          : "L’application est ouverte et utilise ses données, donc rien n’y a été touché. Enregistrez votre travail, fermez-la, puis réessayez."
      } Si vous passez cet élément, vos données actuelles restent telles quelles.`,
      [
        { label: "Réessayer", choose: () => void api.answerOpen("retry") },
        { label: "Passer cet élément", choose: () => void api.answerOpen("skip") },
      ],
    );
  };
}

async function startRestore(review: Review, folder: string, choices: Choices) {
  try {
    const report = await progress.run("restore", (onProgress) => {
      show("running");
      return api.startRestore(choices, onProgress, askToClose(review));
    });
    renderReport(report, review, folder);
    show("done");
  } catch (error) {
    const failure = api.asFailure(error);
    if (failure.kind === "busy" || failure.kind === "noSpace") {
      // The review still holds: it can start later, or with another choice.
      show("review");
      showMessage("review-error", format.failure(failure));
    } else {
      backToChoice(error);
    }
  }
}

/** What became of what differed. */
function settled({ different, replaced, erased, keptTwice, applications }: api.RestoreReport, review: Review) {
  const data = (outcome: api.Outcome, one: string) => {
    const names = review.applications.filter((_, index) => applications[index] === outcome).map((d) => dataName(d, review));
    return names.length > 0 && `${one} : ${names.join(" ; ")}`;
  };
  const parts = [
    different > 0 && format.plural(different, "fichier différent a été laissé tel quel", "fichiers différents ont été laissés tels quels"),
    replaced > erased && format.plural(replaced - erased, "fichier a été remplacé, l’ancien est dans la Corbeille", "fichiers ont été remplacés, les anciens sont dans la Corbeille"),
    erased > 0 && format.plural(erased, "fichier a été remplacé définitivement", "fichiers ont été remplacés définitivement"),
    keptTwice > 0 && format.plural(keptTwice, "fichier est gardé en double", "fichiers sont gardés en double"),
    data("replaced", "Données remplacées, les anciennes sont dans la Corbeille"),
    data("erased", "Données remplacées définitivement"),
    data("kept", "Données gardées telles quelles"),
  ].filter((part) => part !== false);
  return parts.map((part) => ` ${part}.`).join("");
}

function renderReport(report: api.RestoreReport, review: Review, folder: string) {
  const { end, restored, identical, different, replaced, keptTwice, remaining, problems } = report;
  // Old data that could not leave does not stop the new from being in place.
  const missing = problems.filter(({ reason }) => reason !== "oldAside").length;
  const left = missing + remaining;
  const resume = "Ce qui est restauré est gardé. Relancez la restauration pour continuer : les fichiers déjà en place seront passés.";
  const conflicts = settled(report, review);
  const [title, text] = {
    completed:
      missing > 0
        ? ["Restauration incomplète", `${format.plural(missing, "élément n’a pas été restauré", "éléments n’ont pas été restaurés")}.${conflicts}`]
        : problems.length > 0
          ? ["Restauration à terminer", `Tout est en place, mais d’anciennes données n’ont pas pu partir.${conflicts}`]
          : ["Fichiers restaurés", `Tous les fichiers qui manquaient sont en place.${conflicts}`],
    cancelled: ["Restauration interrompue", `${resume}${conflicts}`],
    diskFull: ["Disque plein, restauration interrompue", `Libérez de la place. ${resume}${conflicts}`],
    archiveLost: ["Archive inaccessible, restauration interrompue", `Vérifiez que son disque est bien branché. ${resume}${conflicts}`],
  }[end] as [string, string];
  showOutcome("restore-done", problems.length + remaining === 0 && end === "completed", title, text);
  $("restored-files").textContent = format.count(restored);
  $("restored-bytes").textContent = format.size(report.restoredBytes);
  $("identical-files").textContent = format.count(identical);
  for (const [id, files] of [["kept-files", different], ["replaced-files", replaced], ["twice-files", keptTwice]] as const) {
    $(id).textContent = format.count(files);
    $(id).parentElement!.hidden = files === 0;
  }
  $("unrestored-files").textContent = format.count(left);
  $("restore-time").textContent = format.duration(report.seconds);
  showProblems("restore-problems", "Éléments non restaurés", describe(problems));
  const unsaved = review.items.reduce((sum, { item }) => sum + contents!.items[item]!.unsaved, 0);
  showMessage("restore-done-notes", unsaved > 0 ? `${notSaved(unsaved)} : l’archive ne les contient pas.` : null);
  showMessage("restore-done-error", null);
  showPlaces(review.items, folder);
}

/** Offers to open the one place everything went to, or each of them. */
function showPlaces(items: ReviewedItem[], folder: string) {
  const reveal = (path: string) =>
    api.reveal(path).catch((e) => showMessage("restore-done-error", format.failure(api.asFailure(e))));
  const only = !inPlace || items.every((item) => item.elsewhere) ? folder : items.length === 1 ? items[0]!.place : null;
  $("reveal-restored").hidden = only === null;
  $("reveal-restored").onclick = () => reveal(only!);
  $("restored-places").replaceChildren(
    ...(only === null ? items : []).map((item) => {
      const button = create("button", { type: "button", className: "quiet", textContent: "Afficher" });
      button.setAttribute("aria-label", `Afficher ${contents!.items[item.item]!.label} dans l’Explorateur`);
      button.addEventListener("click", () => reveal(item.place));
      return placeRow(item, button);
    }),
  );
}

export function startRestoreTab() {
  $("refresh-archives").addEventListener("click", refreshArchives);
  $("other-archive").addEventListener("click", pick);
  $("close-archive").addEventListener("click", close);
  $("reveal-opened").addEventListener("click", () => {
    showMessage("opened-error", null);
    api.reveal(contents!.path).catch(fail);
  });
  $("change-restore-folder").addEventListener("click", changeFolder);
  $("restore-setup").addEventListener("submit", (event) => {
    event.preventDefault();
    void checkRestore();
  });
  $("where").addEventListener("change", (event) => {
    inPlace = (event.target as HTMLInputElement).value === "home";
    renderChoice();
  });
  $("back-to-choice").addEventListener("click", () => {
    void api.discardAnalysis();
    backToChoice();
  });
  $("restore-again").addEventListener("click", () => {
    show("setup");
    $("items-title").focus();
    void refreshTarget();
  });
  $("select-items").addEventListener("click", () => {
    const all = allChosen();
    chosen.clear();
    if (!all) for (const item of boxes.keys()) chosen.add(item);
    renderChoice();
  });
}
