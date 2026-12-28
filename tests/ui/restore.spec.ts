import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import type { ApplicationData, Review } from "../../src/api";
import { archives, calls, contents, expect, progress, restoreFolder, restoreReport, review, test } from "./backend";

const tab = (page: Page, name: string) => page.getByRole("tab", { name });
const openFirst = async (page: Page) => {
  await tab(page, "Restaurer").click();
  await page.getByRole("button", { name: /^Noël 2026\.zip/ }).click();
  await expect(page.getByRole("heading", { name: "Que voulez-vous restaurer ?" })).toBeFocused();
};

test("each tab keeps its state while the other is shown", async ({ page, open }) => {
  await open();
  await expect(tab(page, "Sauvegarder")).toHaveAttribute("aria-selected", "true");
  await expect(page.locator("#restore-panel")).toBeHidden();
  await page.getByRole("checkbox", { name: /^Documents/ }).check();
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await openFirst(page);
  await expect(page.locator("#backup-panel")).toBeHidden();
  await page.getByRole("checkbox", { name: /^Photos/ }).check();

  await tab(page, "Sauvegarder").click();
  await expect(page.getByRole("checkbox", { name: /^Documents/ })).toBeChecked();
  await expect(page.getByLabel("Nom", { exact: true })).toHaveValue("Noël");
  await tab(page, "Restaurer").click();
  await expect(page.getByRole("checkbox", { name: /^Photos/ })).toBeChecked();
});

test("a backup goes on while the other tab is shown", async ({ page, open }) => {
  await open({ outcome: "untilCancelled" });
  await page.getByRole("checkbox", { name: /^Documents/ }).check();
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Compression en cours" }).waitFor();
  await tab(page, "Restaurer").click();
  await tab(page, "Sauvegarder").click();
  await expect(page.locator("#running-percent")).toHaveText("42");
  expect(await calls(page, "cancel_job")).toHaveLength(0);
});

test("tabs and archives work from the keyboard", async ({ page, open }) => {
  await open();
  await tab(page, "Sauvegarder").focus();
  await page.keyboard.press("ArrowRight");
  await expect(tab(page, "Restaurer")).toBeFocused();
  await expect(page.locator("#restore-panel")).toBeVisible();
  await page.keyboard.press("ArrowRight");
  await expect(tab(page, "Sauvegarder")).toBeFocused();
  await page.keyboard.press("End");
  // Only the selected tab is a tab stop.
  await expect(tab(page, "Sauvegarder")).toHaveAttribute("tabindex", "-1");

  await page.getByRole("button", { name: /^Noël/ }).focus();
  await page.keyboard.press("Enter");
  await expect(page.locator("#items-title")).toBeFocused();
  await page.keyboard.press("Tab");
  await page.keyboard.press("Tab");
  await page.keyboard.press("Space");
  await expect(page.locator("#items input").first()).toBeChecked();

  await page.getByRole("button", { name: "Choisir une autre archive" }).press("Enter");
  await expect(page.getByRole("button", { name: /^Noël/ })).toBeFocused();
});

test("archives of the destination are listed with their date and size", async ({ page, open }) => {
  await open();
  await tab(page, "Restaurer").click();
  await expect(page.locator("#archives-title")).toHaveText("Dans C:\\Users\\zoe\\Desktop");
  const rows = page.locator("#archives .row");
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("Noël 2026.zip");
  await expect(rows.first()).toContainText("25 décembre 2026 à 10:15");
  await expect(rows.first()).toContainText("1,9 Go");
  expect(await calls(page, "list_archives")).toEqual([{ folder: "C:\\Users\\zoe\\Desktop" }]);
});

test("without any archive, says so and offers to open another", async ({ page, open }) => {
  await open({ archives: [], archivePicks: [null, contents.path] });
  await tab(page, "Restaurer").click();
  await expect(page.locator("#no-archive")).toContainText("Aucune archive ArchiveMe dans ce dossier");
  const other = page.getByRole("button", { name: "Ouvrir une autre archive" });
  await other.click(); // the dialog is dismissed
  await expect(page.locator("#choose")).toBeVisible();
  await expect(page.locator("#open-failure")).toBeHidden();
  await other.click();
  await expect(page.locator("#opened-name")).toHaveText("Noël 2026.zip");
});

test("a missing destination is not mistaken for an empty one", async ({ page, open }) => {
  await open({ archives: { kind: "notAFolder", detail: "" } });
  await tab(page, "Restaurer").click();
  await expect(page.locator("#archives-error")).toHaveText("Ce dossier est introuvable.");
  await expect(page.locator("#no-archive")).toBeHidden();
});

test("an open archive shows its items as they were backed up", async ({ page, open }) => {
  await open();
  await openFirst(page);
  await expect(page.locator("#items h3")).toHaveText([
    "Vos dossiers", "Dossiers personnels", "Navigateurs", "Éléments de l’archive",
  ]);
  const documents = page.locator("#items .row", { hasText: "Documents" });
  await expect(documents).toContainText(/1.204.fichiers/);
  await expect(documents).toContainText("2,4 Go");
  await expect(documents).toContainText("C:\\Users\\zoé\\Documents");
  await expect(documents.locator(".row-warning")).toHaveCount(0);
  await expect(page.locator("#items .row", { hasText: "Vivaldi" })).toContainText(/1.fichier(?!s)/);
  await expect(page.locator("#items .row", { hasText: "Chrome" }).locator(".row-warning")).toHaveText(
    /^3.éléments n’avaient pas pu être sauvegardés$/,
  );
  await expect(page.locator("#opened-notice")).toContainText("Cette archive est incomplète");
  await expect(page.locator("#opened-date")).toHaveText("25 décembre 2026 à 10:15");
  await page.getByRole("button", { name: "Afficher l’archive dans l’Explorateur" }).click();
  expect(await calls(page, "reveal")).toEqual([{ path: contents.path }]);
});

test("items are ticked one by one or all at once", async ({ page, open }) => {
  await open();
  await openFirst(page);
  await expect(page.locator("#items input:checked")).toHaveCount(0);
  await expect(page.locator("#chosen-items")).toHaveText("0 / 4");
  await page.getByRole("checkbox", { name: /^Documents/ }).check();
  await page.getByRole("checkbox", { name: /^Chrome/ }).check();
  await expect(page.locator("#chosen-items")).toHaveText("2 / 4");
  await expect(page.locator("#chosen-files")).toHaveText(/1.284/);
  await expect(page.locator("#chosen-size")).toHaveText("3,6 Go");
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await expect(page.locator("#items input:checked")).toHaveCount(4);
  await page.getByRole("button", { name: "Tout désélectionner" }).click();
  await expect(page.locator("#items input:checked")).toHaveCount(0);
});

test("a complete archive carries no warning, and another starts afresh", async ({ page, open }) => {
  const other = archives[1]!.path;
  await open({ opened: { [contents.path]: contents, [other]: { path: other, created: null, sameAccount: true, items: [contents.items[0]!] } } });
  await openFirst(page);
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await page.getByRole("button", { name: "Choisir une autre archive" }).click();
  await page.getByRole("button", { name: /^backup_2025/ }).click();
  await expect(page.locator("#opened-date")).toHaveText("inconnue");
  await expect(page.locator("#opened-notice")).toBeHidden();
  await expect(page.locator("#chosen-items")).toHaveText("0 / 1");
});

for (const [kind, explanation, canShow] of [
  ["version1", "vient d’ArchiveMe 1", true],
  ["foreign", "n’a pas été créée par ArchiveMe", true],
  ["damaged", "endommagé", true],
  ["tooRecent", "Mettez ArchiveMe à jour", true],
  ["unreadable", "Impossible de lire ce fichier", false],
] as const) {
  test(`explains why an archive cannot be opened: ${kind}`, async ({ page, open }) => {
    const { path } = archives[1]!;
    await open({ opened: { [path]: { kind, detail: "" } } });
    await tab(page, "Restaurer").click();
    await page.getByRole("button", { name: /^backup_2025/ }).click();
    const alert = page.locator("#open-failure");
    await expect(alert).toContainText("backup_20250102_030405.zip : ");
    await expect(alert).toContainText(explanation);
    await expect(page.locator("#choose")).toBeVisible();
    const show = alert.getByRole("button", { name: "Afficher dans l’Explorateur" });
    await expect(show).toBeVisible({ visible: canShow });
    if (!canShow) return;
    await show.click();
    expect(await calls(page, "reveal")).toEqual([{ path }]);
  });
}

test("a slow archive says it is opening, and never replaces a newer choice", async ({ page, open }) => {
  const slow = archives[1]!.path;
  await open({ opened: { [contents.path]: contents, [slow]: { kind: "damaged", detail: "" } }, openDelays: [600, 0] });
  await tab(page, "Restaurer").click();
  await page.getByRole("button", { name: /^backup_2025/ }).click();
  await expect(page.getByRole("status").filter({ hasText: "Ouverture" })).toHaveText("Ouverture de backup_20250102_030405.zip…");
  await page.getByRole("button", { name: /^Noël/ }).click();
  await expect(page.locator("#opened-name")).toHaveText("Noël 2026.zip");
  await page.waitForTimeout(700);
  await expect(page.locator("#opened")).toBeVisible();
});

const tick = (page: Page, name: RegExp) => page.getByRole("checkbox", { name }).check();
const check = (page: Page) => page.locator("#check-restore");
const startRestore = (page: Page) => page.locator("#start-restore");
const separately = (page: Page) => page.getByRole("radio", { name: "Dans un dossier à part" }).check();
const [documents] = review.items as [typeof review.items[number]];
const heading = (page: Page, name: string) => page.getByRole("heading", { name, exact: true });

test("ticked items go back to where they belong, once reviewed", async ({ page, open }) => {
  const photos = { ...documents, item: 3, place: "D:\\Photos", absent: 0, identical: 310 };
  await open({
    review: { report: { ...review, items: [{ ...documents, absent: 1200, different: 4 }, photos], absent: 1200, identical: 310, different: ["Documents/a", "Documents/b", "Documents/c", "Documents/lettre.txt"] } },
    restoreOutcome: { report: { ...restoreReport, restored: 1200, identical: 310, different: 4 } },
  });
  await openFirst(page);
  await expect(check(page)).toBeDisabled();
  await expect(check(page)).toHaveText("Sélectionnez au moins un élément");
  await expect(page.getByRole("radio", { name: "À leur emplacement d’origine" })).toBeChecked();
  await tick(page, /^Photos/);
  await tick(page, /^Documents/);
  await expect(page.locator("#separate")).toBeHidden();
  await expect(page.locator("#elsewhere")).toBeHidden();
  await check(page).click();

  await expect(heading(page, "Vérifiez avant de restaurer")).toBeFocused();
  expect((await calls(page, "analyse_restore"))[0]).toMatchObject({ archive: contents.path, items: [0, 3], inPlace: true, folder: restoreFolder });
  expect(await calls(page, "start_restore")).toHaveLength(0);
  const rows = page.locator("#review-items li");
  await expect(rows).toHaveCount(2);
  await expect(rows.first()).toContainText("C:\\Users\\zoe\\OneDrive\\Documents");
  await expect(rows.first()).toContainText(/1.200.absents, 4.différents/);
  await expect(rows.last()).toContainText(/D:\\Photos/);
  await expect(rows.last()).toContainText(/310.identiques/);
  await expect(page.locator("#review-text")).toContainText("Rien n’a encore été écrit");
  await expect(page.locator("#different-files")).toContainText("Documents/lettre.txt");
  await expect(page.locator("#refused-files")).toBeHidden();
  await expect(page.locator("#restore-review")).toContainText("archives en qui vous avez confiance");
  // The choice cannot change under the review.
  await expect(page.locator("#archived")).toHaveAttribute("inert", "");

  await expect(startRestore(page)).toHaveText(/^Restaurer 1.200.fichiers$/);
  await startRestore(page).click();
  await expect(heading(page, "Fichiers restaurés")).toBeFocused();
  await expect(page.locator("#restore-done-text")).toHaveText(/4.fichiers différents ont été laissés tels quels\.$/);
  await expect(page.locator("#restored-files")).toHaveText(/1.200/);
  await expect(page.locator("#identical-files")).toHaveText("310");
  await expect(page.locator("#kept-files")).toHaveText("4");
  await expect(page.locator("#unrestored-files")).toHaveText("0");
  await expect(page.locator("#restore-problems")).toBeHidden();
  await expect(page.locator("#restore-done-notes")).toBeHidden();
  await expect(page.locator("#reveal-restored")).toBeHidden();
  await page.getByRole("button", { name: "Afficher Photos dans l’Explorateur" }).click();
  expect(await calls(page, "reveal")).toEqual([{ path: "D:\\Photos" }]);
  await page.getByRole("button", { name: "Revenir à l’archive" }).click();
  await expect(page.getByRole("checkbox", { name: /^Documents/ })).toBeChecked();
});

test("everything can go to a folder of its own", async ({ page, open }) => {
  await open();
  await openFirst(page);
  await tick(page, /^Documents/);
  await separately(page);
  await expect(page.locator("#restore-folder")).toHaveText(restoreFolder);
  await expect(page.locator("#restore-free")).toHaveText("118 Go");
  await check(page).click();
  await startRestore(page).click();
  await heading(page, "Fichiers restaurés").waitFor();
  expect((await calls(page, "analyse_restore"))[0]).toMatchObject({ inPlace: false, folder: restoreFolder });
  await expect(page.locator("#restored-places li")).toHaveCount(0);
  await page.locator("#reveal-restored").click();
  expect(await calls(page, "reveal")).toEqual([{ path: restoreFolder }]);
});

test("what cannot go home is named with the reason, before and after the check", async ({ page, open }) => {
  const hosts = {
    ...contents.items[2]!, identity: { kind: "preset" as const, id: "hosts" }, label: "Fichier hosts", elsewhere: "systemFile" as const,
  };
  const items = [contents.items[0]!, hosts, contents.items[2]!];
  await open({
    opened: { [contents.path]: { ...contents, items } },
    review: { report: { ...review, items: [documents, { ...documents, item: 1, place: `${restoreFolder}\\Fichier hosts`, elsewhere: "systemFile", absent: 1 }] } },
  });
  await openFirst(page);
  await tick(page, /^Documents/);
  await tick(page, /^Fichier hosts/);
  await expect(page.locator("#elsewhere")).toContainText("Fichier hosts (fichier de Windows");
  await expect(page.locator("#elsewhere")).not.toContainText("Vivaldi");
  await expect(page.locator("#restore-folder")).toHaveText(restoreFolder);
  await tick(page, /^Vivaldi/);
  await expect(page.locator("#elsewhere")).toContainText("Vivaldi (l’archive ne permet pas");
  await check(page).click();
  const row = page.locator("#review-items li", { hasText: "hosts" });
  await expect(row).toContainText(`${restoreFolder}\\Fichier hosts`);
  await expect(row).toContainText("Dossier à part : fichier de Windows");
});

test("an archive that does not say what it holds only goes to a separate folder", async ({ page, open }) => {
  const items = [{ ...contents.items[0]!, identity: { kind: "unknown" as const }, category: null, home: null, elsewhere: "unknown" as const }];
  await open({ opened: { [contents.path]: { ...contents, items } } });
  await openFirst(page);
  await expect(page.getByRole("radio", { name: "À leur emplacement d’origine" })).toBeDisabled();
  await expect(page.getByRole("radio", { name: "Dans un dossier à part" })).toBeChecked();
  await expect(page.locator("#elsewhere")).toContainText("l’archive ne permet pas de savoir où il va");
  await expect(page.locator("#restore-folder")).toBeVisible();
});

test("when nothing is missing, there is nothing to start", async ({ page, open }) => {
  await open({ review: { report: { ...review, items: [{ ...documents, absent: 0, identical: 1204 }], absent: 0, absentBytes: 0, identical: 1204 } } });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await expect(page.locator("#review-text")).toHaveText("Tout est déjà en place, à l’identique.");
  await expect(startRestore(page)).toBeDisabled();
  await expect(startRestore(page)).toHaveText("Rien à restaurer");
  await page.getByRole("button", { name: "Modifier mes choix" }).click();
  await expect(check(page)).toBeFocused();
  await expect(page.locator("#archived")).not.toHaveAttribute("inert", "");
  // The archive is no longer kept open.
  expect(await calls(page, "discard_analysis")).toHaveLength(1);
});

const conflicting: Review = {
  ...review,
  items: [{ ...documents, absent: 10, different: 3 }], absent: 10, absentBytes: 1000,
  different: ["Documents/a.txt", "Documents/b.txt", "Documents/c.txt"], replaceBytes: 5000, copyBytes: 3000, copied: 1,
};
const choice = (page: Page, name: string) => page.getByRole("group", { name: /Que faire/ }).getByRole("radio", { name });

test("without conflicts, nothing is asked", async ({ page, open }) => {
  await open();
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  await expect(page.locator("#conflicts")).toBeHidden();
  await startRestore(page).click();
  await heading(page, "Fichiers restaurés").waitFor();
  expect((await calls(page, "start_restore"))[0]).toMatchObject({ conflicts: "keep" });
  await expect(page.locator("#replaced-files")).toBeHidden();
  await expect(page.locator("#twice-files")).toBeHidden();
});

test("one choice settles every conflict, and mine are kept unless asked", async ({ page, open }) => {
  await open({ review: { report: conflicting } });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await expect(page.getByRole("group", { name: /^3.fichiers diffèrent des vôtres\. Que faire \?$/ })).toBeVisible();
  await expect(choice(page, "Garder les miens")).toBeChecked();
  await expect(page.locator("#conflicts-help")).toHaveText("Vos versions restent telles quelles.");
  await expect(startRestore(page)).toHaveText(/^Restaurer 10.fichiers$/);

  await choice(page, "Remplacer par ceux de l’archive").check();
  await expect(page.locator("#conflicts-help")).toHaveText("Vos versions iront dans la Corbeille.");
  await expect(page.locator("#conflicts-final")).toBeHidden();
  await expect(startRestore(page)).toHaveText(/^Restaurer 13.fichiers$/);
  await expect(page.locator("#review-bytes")).toHaveText(/^5,86.Ko$/);

  await choice(page, "Garder les deux").check();
  await expect(page.locator("#conflicts-help")).toHaveText(/avec la date de l’archive dans leur nom\. 1.y est déjà\.$/);
  await expect(startRestore(page)).toHaveText(/^Restaurer 12.fichiers$/);

  // Changing one's mind about the items starts again from the harmless choice.
  await page.getByRole("button", { name: "Modifier mes choix" }).click();
  await check(page).click();
  await expect(choice(page, "Garder les miens")).toBeChecked();
});

for (const [name, conflicts, outcome, text, row] of [
  ["Remplacer par ceux de l’archive", "replace", { replaced: 3 }, /3.fichiers ont été remplacés, les anciens sont dans la Corbeille\.$/, "#replaced-files"],
  ["Remplacer par ceux de l’archive", "replace", { replaced: 3, erased: 2 }, /1.fichier a été remplacé, l’ancien est dans la Corbeille\. 2.fichiers ont été remplacés définitivement\.$/, "#replaced-files"],
  ["Garder les deux", "keepBoth", { keptTwice: 3 }, /3.fichiers sont gardés en double\.$/, "#twice-files"],
] as const) {
  test(`the report counts what was done: ${JSON.stringify(outcome)}`, async ({ page, open }) => {
    await open({ review: { report: conflicting }, restoreOutcome: { report: { ...restoreReport, ...outcome } } });
    await openFirst(page);
    await tick(page, /^Documents/);
    await check(page).click();
    await choice(page, name).check();
    await startRestore(page).click();
    await expect(heading(page, "Fichiers restaurés")).toBeVisible();
    expect((await calls(page, "start_restore"))[0]).toMatchObject({ conflicts });
    await expect(page.locator("#restore-done-text")).toHaveText(text);
    await expect(page.locator(row)).toHaveText("3");
    await expect(page.locator("#kept-files")).toBeHidden();
  });
}

test("replacing for good is announced, and another choice is one click away", async ({ page, open }) => {
  await open({ review: { report: { ...conflicting, absent: 0, unrecyclable: ["Documents/a.txt", "Documents/b.txt"] } } });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await expect(startRestore(page)).toBeDisabled();
  await expect(page.locator("#conflicts-final")).toBeHidden();
  await choice(page, "Remplacer par ceux de l’archive").check();
  await expect(startRestore(page)).toBeEnabled();
  await expect(page.locator("#conflicts-final")).toHaveText(/^2.de vos fichiers seront supprimés définitivement/);
  await expect(page.locator("#conflicts-final")).toBeInViewport({ ratio: 1 });
  await expect(page.locator("#final-files")).toContainText("Documents/b.txt");
  await expect(page.locator("#final-files")).not.toContainText("Documents/c.txt");
  await choice(page, "Garder les deux").check();
  await expect(page.locator("#conflicts-final")).toBeHidden();
  await expect(page.locator("#final-files")).toBeHidden();
});

test("a choice that lacks room can be changed", async ({ page, open }) => {
  await open({ review: { report: conflicting }, restoreOutcome: { failure: { kind: "noSpace", detail: "D:\\" } } });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await choice(page, "Garder les deux").check();
  await startRestore(page).click();
  await expect(page.locator("#review-error")).toContainText("pas assez de place sur le disque D:\\");
  await expect(choice(page, "Garder les deux")).toBeChecked();
  await choice(page, "Garder les miens").check();
  await expect(page.locator("#review-error")).toBeHidden();
});

const chromeData: ApplicationData = {
  item: 1, place: contents.items[1]!.home!, state: "different", files: 80, bytes: 1000, damaged: 0,
  currentFiles: 95, currentBytes: 2000, recyclable: true,
};
const chromeItem = { ...documents, item: 1, place: chromeData.place, absent: 0 };
const withChrome = (data: Partial<ApplicationData> = {}, more: Partial<Review> = {}): Review => ({
  ...review, items: [chromeItem], absent: 0, absentBytes: 0, applications: [{ ...chromeData, ...data }], ...more,
});
const groupOf = (page: Page, name: string) => page.getByRole("group", { name: `${name} a déjà des données. Que faire ?` });
const REPLACE = "Remplacer entièrement par celles de l’archive";

test("the data of an application is kept unless replacing it is asked", async ({ page, open }) => {
  await open({
    review: { report: withChrome() },
    restoreOutcome: { report: { ...restoreReport, restored: 80, applications: ["replaced"] } },
  });
  await openFirst(page);
  await tick(page, /^Chrome/);
  await expect(page.locator("#elsewhere")).toBeHidden();
  await check(page).click();
  const chrome = groupOf(page, "Chrome");
  await expect(chrome).toContainText(chromeData.place);
  await expect(chrome).toContainText(/Les vôtres : 95.fichiers, 1,95.Ko\. Dans l’archive : 80.fichiers, 0,98.Ko\./);
  await expect(chrome.getByRole("radio", { name: "Garder les miennes" })).toBeChecked();
  // The archive lacks some of it: said before any choice.
  await expect(chrome.locator(".notice").first()).toContainText("incomplète : 3 éléments n’avaient pas pu être sauvegardés");
  await expect(chrome.getByRole("status")).toHaveText("Vos données restent telles quelles.");
  await expect(startRestore(page)).toBeDisabled();
  await expect(page.locator("#review-text")).not.toContainText("à l’identique");

  await chrome.getByRole("radio", { name: REPLACE }).check();
  await expect(chrome.getByRole("status")).toContainText("Vos données actuelles iront dans la Corbeille.");
  await expect(chrome.getByRole("status")).not.toContainText("définitivement");
  await expect(startRestore(page)).toHaveText(/^Restaurer 80.fichiers$/);
  await startRestore(page).click();
  await heading(page, "Fichiers restaurés").waitFor();
  expect((await calls(page, "start_restore"))[0]).toMatchObject({ conflicts: "keep", replace: [0] });
  await expect(page.locator("#restore-done-text")).toContainText("les anciennes sont dans la Corbeille : Chrome.");
});

test("what had been excluded is said before application data is replaced", async ({ page, open }) => {
  const items = contents.items.map((item, index) => (index === 1 ? { ...item, unsaved: 0, excluded: 2 } : item));
  await open({ opened: { [contents.path]: { ...contents, items } }, review: { report: withChrome() } });
  await openFirst(page);
  await tick(page, /^Chrome/);
  await check(page).click();
  await expect(groupOf(page, "Chrome").locator(".notice").first()).toHaveText(
    /incomplète : 2.éléments avaient été exclus de la sauvegarde\. Si vous remplacez/,
  );
});

test("each version of an application is decided on its own", async ({ page, open }) => {
  const version = (name: string, more: Partial<ApplicationData> = {}) => ({ ...chromeData, place: `C:\\JetBrains\\${name}`, files: 5, ...more });
  await open({
    review: {
      report: withChrome({}, {
        applications: [version("PyCharm1"), version("PyCharm2", { recyclable: false }), version("PyCharm3", { state: "absent" }), version("PyCharm4", { state: "identical" })],
      }),
    },
    restoreOutcome: { report: { ...restoreReport, applications: ["kept", "erased", "restored", "identical"] } },
  });
  await openFirst(page);
  await tick(page, /^Chrome/);
  await check(page).click();
  await expect(page.locator("#applications fieldset")).toHaveCount(2);
  const second = groupOf(page, "Chrome, PyCharm2");
  await expect(second.locator(".severe")).toBeHidden();
  await second.getByRole("radio", { name: REPLACE }).check();
  await expect(second.locator(".severe")).toHaveText(/supprimées définitivement/);
  await expect(second.getByRole("status")).not.toContainText("iront dans la Corbeille");
  await expect(groupOf(page, "Chrome, PyCharm1").getByRole("radio", { name: "Garder les miennes" })).toBeChecked();
  // Changing one's mind twice counts once.
  await second.getByRole("radio", { name: "Garder les miennes" }).check();
  await expect(second.locator(".severe")).toBeHidden();
  await second.getByRole("radio", { name: REPLACE }).check();
  await expect(startRestore(page)).toHaveText(/^Restaurer 5.fichiers$/);
  await startRestore(page).click();
  await heading(page, "Fichiers restaurés").waitFor();
  expect((await calls(page, "start_restore"))[0]).toMatchObject({ replace: [1] });
  await expect(page.locator("#restore-done-text")).toContainText("Données remplacées définitivement : Chrome, PyCharm2. Données gardées telles quelles : Chrome, PyCharm1.");
});

test("Chrome passwords are warned about unless this account made the archive", async ({ page, open }) => {
  const passwords = page.locator("#passwords");
  const other = { ...contents, path: archives[1]!.path, sameAccount: false };
  await open({ opened: { [contents.path]: contents, [other.path]: other }, review: { report: withChrome({ state: "absent" }) } });
  await openFirst(page);
  await tick(page, /^Chrome/);
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  await expect(passwords).toBeHidden();
  await page.getByRole("button", { name: "Modifier mes choix" }).click();
  await page.getByRole("button", { name: "Choisir une autre archive" }).click();
  await page.getByRole("button", { name: /^backup_2025/ }).click();
  await tick(page, /^Chrome/);
  await check(page).click();
  await expect(passwords).toContainText("les mots de passe enregistrés dans Chrome seront sans doute illisibles");
});

test("an archive with nothing left of an application offers no replacement", async ({ page, open }) => {
  await open({ review: { report: withChrome({ files: 0, damaged: 80 }) } });
  await openFirst(page);
  await tick(page, /^Chrome/);
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  await expect(page.locator("#applications fieldset")).toHaveCount(0);
  await expect(startRestore(page)).toBeDisabled();
});

for (const [name, reason, outcome, title, text] of [
  ["open", "open", "failed", "Restauration incomplète", "application ouverte, donc passée"],
  ["aside", "aside", "failed", "Restauration incomplète", "Elles sont entières dans C:\\ici"],
  ["set aside", "oldAside", "setAside", "Restauration à terminer", "Elles sont restées dans C:\\ici"],
] as const) {
  test(`the report says where application data is: ${name}`, async ({ page, open }) => {
    const problems = [{ path: "Chrome", reason, detail: "C:\\ici" }];
    await open({
      review: { report: withChrome() },
      restoreOutcome: { report: { ...restoreReport, problems, applications: [outcome] } },
    });
    await openFirst(page);
    await tick(page, /^Chrome/);
    await check(page).click();
    await groupOf(page, "Chrome").getByRole("radio", { name: REPLACE }).check();
    await startRestore(page).click();
    await expect(heading(page, title)).toBeVisible();
    await expect(page.locator("#restore-problems")).toContainText(text);
    await expect(page.locator("#restore-done")).toHaveClass(/partial/);
    await expect(page.locator("#restore-done-text")).not.toContainText("Corbeille");
    await expect(page.locator("#unrestored-files")).toHaveText(outcome === "failed" ? "1" : "0");
  });
}

const question = (page: Page, name: string) => page.getByRole("group", { name: `Fermez ${name} pour continuer` });
const replaceChrome = async (page: Page) => {
  await openFirst(page);
  await tick(page, /^Chrome/);
  await check(page).click();
  await groupOf(page, "Chrome").getByRole("radio", { name: REPLACE }).check();
  await startRestore(page).click();
};

test("an open application pauses the restore until it is closed", async ({ page, open }) => {
  await open({
    review: { report: withChrome() }, openApplications: [0, 0],
    restoreOutcome: { report: { ...restoreReport, applications: ["replaced"] } },
  });
  await replaceChrome(page);
  const chrome = question(page, "Chrome");
  await expect(chrome).toBeFocused();
  await expect(chrome).toHaveAccessibleDescription(/rien n’y a été touché.*Enregistrez votre travail/);
  await expect(heading(page, "Restauration en pause")).toBeVisible();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Réessayer" })).toBeFocused();
  await page.keyboard.press("Enter");
  // Still open: said again, in other words.
  await expect(chrome).toBeFocused();
  await expect(chrome).toHaveAccessibleDescription(/toujours utilisées.*près de l’horloge/);
  await page.getByRole("button", { name: "Réessayer" }).click();
  await expect(heading(page, "Fichiers restaurés")).toBeVisible();
  await expect(chrome).toBeHidden();
  expect(await calls(page, "answer_open")).toEqual([{ answer: "retry" }, { answer: "retry" }]);
});

test("an open application can be skipped, and the report says so", async ({ page, open }) => {
  await open({
    review: { report: withChrome() }, openApplications: [0], restoreProgress: [],
    restoreOutcome: {
      report: { ...restoreReport, applications: ["failed"], problems: [{ path: "Chrome", reason: "open", detail: "" }] },
    },
  });
  await replaceChrome(page);
  await page.getByRole("button", { name: "Passer cet élément" }).click();
  await expect(heading(page, "Restauration incomplète")).toBeVisible();
  await expect(page.locator("#restore-problems")).toContainText("application ouverte, donc passée");
  expect(await calls(page, "answer_open")).toEqual([{ answer: "skip" }]);
});

test("the application to close is named as people know it, one version at a time", async ({ page, open }) => {
  const pycharm = { ...contents.items[1]!, identity: { kind: "preset" as const, id: "pycharm-config" }, label: "PyCharm (réglages)" };
  const version = (name: string) => ({ ...chromeData, item: 0, place: `C:\\JetBrains\\${name}` });
  await open({
    opened: { [contents.path]: { ...contents, items: [pycharm] } },
    review: { report: withChrome({}, { items: [{ ...chromeItem, item: 0 }], applications: [version("PyCharm2025.3"), version("PyCharm2026.1")] }) },
    openApplications: [0, 1], restoreOutcome: "untilCancelled",
  });
  await openFirst(page);
  await tick(page, /^PyCharm/);
  await check(page).click();
  await groupOf(page, "PyCharm (réglages), PyCharm2026.1").getByRole("radio", { name: REPLACE }).check();
  await startRestore(page).click();
  await expect(question(page, "PyCharm (PyCharm2025.3)")).toBeFocused();
  await page.getByRole("button", { name: "Passer cet élément" }).click();
  // Another one: not said to be open "still".
  await expect(question(page, "PyCharm (PyCharm2026.1)")).toHaveAccessibleDescription(/L’application est ouverte/);
  await page.getByRole("button", { name: "Réessayer" }).click();
  await expect(heading(page, "Restauration en cours")).toBeVisible();
});

test("a restore can be cancelled while it waits for an application", async ({ page, open }) => {
  await open({
    review: { report: withChrome() }, openApplications: [0, 0],
    restoreOutcome: { report: { ...restoreReport, end: "cancelled", applications: ["notReached"], remaining: 80 } },
  });
  await replaceChrome(page);
  await question(page, "Chrome").waitFor();
  await page.getByRole("button", { name: "Annuler", exact: true }).click();
  await expect(heading(page, "Restauration interrompue")).toBeFocused();
  expect(await calls(page, "cancel_job")).toHaveLength(1);
  expect(await calls(page, "answer_open")).toHaveLength(0);
});

test("the window can be closed while a restore waits, and staying returns to the question", async ({ page, open }) => {
  await open({ review: { report: withChrome() }, openApplications: [0] });
  await replaceChrome(page);
  await question(page, "Chrome").waitFor();
  const close = () => page.evaluate(() => window.emitTauri("close-requested"));
  await close();
  await page.getByRole("button", { name: "Continuer la restauration" }).click();
  await expect(question(page, "Chrome")).toBeFocused();
  await close();
  await page.getByRole("button", { name: "Arrêter la restauration et quitter" }).click();
  await expect.poll(async () => (await calls(page, "quit")).length).toBe(1);
  expect(await calls(page, "cancel_job")).toHaveLength(1);
});

test("a restore never waits out of sight", async ({ page, open }) => {
  await open({ review: { report: withChrome() }, openApplications: [0], openDelay: 400 });
  await replaceChrome(page);
  await tab(page, "Sauvegarder").click();
  await expect(question(page, "Chrome")).toBeFocused();
  await expect(tab(page, "Restaurer")).toHaveAttribute("aria-selected", "true");
});

test("a check can be cancelled, and closing during one says nothing was written", async ({ page, open }) => {
  await open({ review: "untilCancelled" });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await expect(heading(page, "Vérification de l’archive")).toBeFocused();
  await page.evaluate(() => window.emitTauri("close-requested"));
  await expect(page.getByRole("dialog", { name: "Une vérification est en cours" })).toContainText("Rien n’a encore été écrit");
  await page.getByRole("button", { name: "Continuer la vérification" }).click();
  await page.locator("#restore-running").getByRole("button", { name: "Annuler" }).click();
  await expect(check(page)).toBeFocused();
  await expect(page.locator("#opened-error")).toBeHidden();
  expect(await calls(page, "cancel_job")).toHaveLength(1);
});

test("another folder can be chosen, and a refused one changes nothing", async ({ page, open }) => {
  await open({
    picks: ["C:\\Windows", "E:\\", null],
    separateFolders: {
      "": { folder: restoreFolder, freeBytes: 118e9 },
      "C:\\Windows": { kind: "protectedFolder", detail: "" },
      "E:\\": { folder: "E:\\Restauration Noël 2026", freeBytes: 1e9 },
    },
  });
  await openFirst(page);
  await tick(page, /^Documents/);
  await separately(page);
  const change = page.getByRole("button", { name: "Changer le dossier de restauration" });
  await change.click();
  await expect(page.locator("#opened-error")).toContainText("réservé à Windows");
  await expect(page.locator("#restore-folder")).toHaveText(restoreFolder);
  await change.click();
  await expect(page.locator("#opened-error")).toBeHidden();
  await expect(page.locator("#restore-folder")).toHaveText("E:\\Restauration Noël 2026");
  await expect(page.locator("#restore-notice")).toContainText("ne tiendra sans doute pas");
  await change.click(); // the dialog is dismissed
  await check(page).click();
  await startRestore(page).click();
  await heading(page, "Fichiers restaurés").waitFor();
  expect((await calls(page, "analyse_restore"))[0]).toMatchObject({ folder: "E:\\Restauration Noël 2026" });
});

test("a desktop that is not there only matters for what goes to it", async ({ page, open }) => {
  await open({
    picks: ["E:\\"],
    separateFolders: {
      "": { kind: "notAFolder", detail: "" },
      "E:\\": { folder: "E:\\Restauration Noël 2026", freeBytes: 1e12 },
    },
  });
  await openFirst(page);
  await tick(page, /^Documents/);
  await expect(page.getByText("Ce dossier est introuvable.")).toBeHidden();
  await expect(check(page)).toBeEnabled();
  // Vivaldi can only go there.
  await tick(page, /^Vivaldi/);
  await expect(page.locator("#separate-error")).toHaveText("Ce dossier est introuvable.");
  await expect(check(page)).toBeDisabled();
  await page.getByRole("button", { name: "Changer le dossier de restauration" }).click();
  await expect(page.locator("#separate-error")).toBeHidden();
  await expect(check(page)).toBeEnabled();
  await page.getByRole("checkbox", { name: /^Vivaldi/ }).uncheck();
  await check(page).click();
  await startRestore(page).waitFor();
});

test("reloading the page asks first while something runs, and only then", async ({ page, open }) => {
  await open({ restoreOutcome: "untilCancelled" });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await startRestore(page).click();
  await heading(page, "Restauration en cours").waitFor();
  const asked = page.waitForEvent("dialog");
  void page.evaluate(() => location.reload()).catch(() => {});
  const dialog = await asked;
  expect(dialog.type()).toBe("beforeunload");
  await dialog.dismiss();
  await page.locator("#restore-running").getByRole("button", { name: "Annuler" }).click();
  await expect(check(page)).toBeFocused();
  page.on("dialog", () => { throw new Error("nothing runs any more"); });
  await page.reload();
  await expect(tab(page, "Sauvegarder")).toHaveAttribute("aria-selected", "true");
});

test("a restore shows its progress and can be cancelled", async ({ page, open }) => {
  await open({ restoreOutcome: "untilCancelled" });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await startRestore(page).click();
  await expect(heading(page, "Restauration en cours")).toBeFocused();
  await expect(page.locator("#restore-running-percent")).toHaveText("42");
  await expect(page.locator("#restore-running")).toContainText(progress.current);
  await expect(page.locator("#archived")).toHaveAttribute("inert", "");
  await page.locator("#restore-running").getByRole("button", { name: "Annuler" }).click();
  await expect(check(page)).toBeFocused();
  await expect(page.locator("#opened-error")).toBeHidden();
  expect(await calls(page, "cancel_job")).toHaveLength(1);
});

test("files that were not restored are named, and it never looks complete", async ({ page, open }) => {
  const problems = [
    { path: "Documents/abîmé.txt", reason: "damaged", detail: "Invalid checksum" },
    { path: "Documents/../../x", reason: "unsafeName", detail: "" },
    { path: "Documents/lettre.txt", reason: "changed", detail: "" },
    { path: "Documents/Démarrage/x.lnk", reason: "protected", detail: "" },
    { path: "Documents/dossier", reason: "taken", detail: "" },
    { path: "Documents/lien/a", reason: "link", detail: "" },
    ...Array.from({ length: 300 }, (_, i) => ({ path: `Documents/${i}`, reason: "accessDenied", detail: "" })),
  ] as typeof restoreReport.problems;
  await open({ review: { report: { ...review, items: [{ ...documents, item: 1 }] } }, restoreOutcome: { report: { ...restoreReport, problems } } });
  await openFirst(page);
  await tick(page, /^Chrome/);
  await check(page).click();
  await startRestore(page).click();
  await expect(heading(page, "Restauration incomplète")).toBeFocused();
  await expect(page.locator("#restore-done")).toHaveClass(/partial/);
  await expect(page.locator("#restore-done-text")).toHaveText(/^306.éléments n’ont pas été restaurés\.$/);
  await expect(page.locator("#unrestored-files")).toHaveText("306");
  await expect(page.locator("#restore-done-notes")).toHaveText(/^3.éléments n’avaient pas pu être sauvegardés : l’archive/);
  const list = page.locator("#restore-problems");
  await list.getByText("Éléments non restaurés").click();
  await expect(list).toContainText("endommagé dans l’archive");
  await expect(list).toContainText("nom refusé par sécurité");
  await expect(list).toContainText("depuis la vérification, donc laissé tel quel");
  await expect(list.locator("li")).toHaveCount(200);
  await list.getByRole("button", { name: /^Afficher la suite/ }).click();
  await expect(list.locator("li")).toHaveCount(306);
  await expect(list.getByRole("button")).toBeHidden();
});

for (const [name, change, title, text] of [
  ["cancelled", { end: "cancelled", restored: 10, remaining: 1194 }, "Restauration interrompue", "Ce qui est restauré est gardé"],
  ["full disk", { end: "diskFull", remaining: 3 }, "Disque plein, restauration interrompue", "Libérez de la place"],
  ["lost archive", { end: "archiveLost", remaining: 3 }, "Archive inaccessible, restauration interrompue", "bien branché"],
  ["nothing kept", {}, "Fichiers restaurés", "Tous les fichiers qui manquaient sont en place."],
] as const) {
  test(`the report tells how it ended: ${name}`, async ({ page, open }) => {
    await open({ restoreOutcome: { report: { ...restoreReport, ...change } } });
    await openFirst(page);
    await tick(page, /^Documents/);
    await check(page).click();
    await startRestore(page).click();
    await expect(heading(page, title)).toBeFocused();
    await expect(page.locator("#restore-done-text")).toContainText(text);
    const partial = "end" in change;
    await expect(page.locator("#restore-done.partial")).toHaveCount(partial ? 1 : 0);
  });
}

for (const [kind, text] of [
  ["noSpace", "pas assez de place sur le disque D:\\"],
  ["nothingToRestore", "aucun fichier à restaurer"],
  ["unreadable", "Impossible de lire ce fichier"],
] as const) {
  test(`a check that fails says why: ${kind}`, async ({ page, open }) => {
    await open({ review: { failure: { kind, detail: "D:\\" } } });
    await openFirst(page);
    await tick(page, /^Documents/);
    await check(page).click();
    await expect(page.locator("#opened-error")).toContainText(text);
    await expect(check(page)).toBeFocused();
  });
}

test("a backup and a restore cannot run together", async ({ page, open }) => {
  await open({ outcome: "untilCancelled" });
  await openFirst(page);
  await page.locator("#items").getByRole("checkbox", { name: /^Documents/ }).check();
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();

  await tab(page, "Sauvegarder").click();
  await page.getByRole("checkbox", { name: /^Documents/ }).check();
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Compression en cours" }).waitFor();
  await tab(page, "Restaurer").click();
  await startRestore(page).click();
  await expect(page.locator("#review-error")).toContainText("déjà en cours");
  expect(await calls(page, "start_restore")).toHaveLength(0);

  // The review was not lost: it starts once the backup is over.
  await tab(page, "Sauvegarder").click();
  await expect(page.locator("#running-percent")).toHaveText("42");
  await page.locator("#running").getByRole("button", { name: "Annuler" }).click();
  await page.locator("#start").waitFor();
  await tab(page, "Restaurer").click();
  await startRestore(page).click();
  await expect(heading(page, "Fichiers restaurés")).toBeVisible();
});

test("closing during a restore asks first, in its own words", async ({ page, open }) => {
  await open({ restoreOutcome: "untilCancelled" });
  await openFirst(page);
  await tick(page, /^Documents/);
  await check(page).click();
  await startRestore(page).click();
  await heading(page, "Restauration en cours").waitFor();
  await page.evaluate(() => window.emitTauri("close-requested"));
  await expect(page.getByRole("dialog", { name: "Une restauration est en cours" })).toContainText("resteront en place");
  await page.getByRole("button", { name: "Arrêter la restauration et quitter" }).click();
  await expect.poll(async () => (await calls(page, "quit")).length).toBe(1);
  expect(await calls(page, "cancel_job")).toHaveLength(1);
});

// ------------------------------------------------------- Placing custom folders

const [, , , photosItem] = contents.items;
/** Two folders without a place here, next to Documents. */
const homeless: typeof contents = {
  ...contents,
  items: [
    contents.items[0]!,
    { ...photosItem!, home: null, unplaced: "missing" },
    { ...photosItem!, label: "Outils", originalPath: "C:\\Program Files\\Outils", home: null, unplaced: "protected" },
  ],
};
const opened = { [contents.path]: homeless };
const placeOf = (page: Page, label: string) => page.locator("#folder-places li", { hasText: label });
const photosAt = (place: string) => ({ ...review, items: [{ ...documents, item: 1, place, absent: 310 }], absent: 310 });

test("the place of a custom folder is shown, and can be changed before the check", async ({ page, open }) => {
  await open({ picks: [null, "E:\\"] });
  await openFirst(page);
  await expect(page.locator("#placement")).toBeHidden();
  await tick(page, /^Documents/);
  await expect(page.locator("#placement")).toBeHidden();
  await tick(page, /^Photos/);
  await expect(placeOf(page, "Photos")).toContainText("D:\\Photos");
  await expect(page.locator("#placement-notice")).toBeHidden();
  const change = page.getByRole("button", { name: "Changer l’emplacement de Photos" });
  await change.click(); // the dialog is dismissed
  await expect(placeOf(page, "Photos")).toContainText("D:\\Photos");
  await change.click();
  await expect(placeOf(page, "Photos")).toContainText("E:\\Photos");
  await expect(change).toBeFocused();
  expect(await calls(page, "pick_folder")).toContainEqual({ title: "Dans quel dossier remettre « Photos » ?" });
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  expect((await calls(page, "analyse_restore"))[0]).toMatchObject({ inPlace: true, items: [0, 3], places: { 3: "E:\\Photos" } });
});

test("a folder that has no place here gets one or is left out before anything starts", async ({ page, open }) => {
  await open({ opened, picks: ["C:\\Windows", "E:\\Images"], placeFailures: { "C:\\Windows": { kind: "protectedFolder", detail: "" } } });
  await openFirst(page);
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await expect(page.locator("#placement-notice")).toContainText(/2.dossiers n’ont pas de place sur cet ordinateur/);
  await expect(placeOf(page, "Photos")).toContainText("Son disque ou son dossier d’origine n’est pas sur cet ordinateur");
  await expect(placeOf(page, "Outils")).toContainText("emplacement protégé");
  await expect(check(page)).toBeDisabled();
  await expect(check(page)).toHaveText("Choisissez les emplacements manquants");
  // It has not silently gone to the separate folder.
  await expect(page.locator("#elsewhere")).toBeHidden();
  await expect(page.locator("#separate")).toBeHidden();

  const choose = page.getByRole("button", { name: "Choisir un dossier pour Photos" });
  await choose.click();
  await expect(page.locator("#opened-error")).toContainText("réservé à Windows");
  await expect(choose).toBeFocused();
  await expect(check(page)).toBeDisabled();
  await choose.click();
  await expect(page.locator("#opened-error")).toBeHidden();
  await expect(placeOf(page, "Photos")).toContainText("E:\\Images\\Photos");
  await expect(page.getByRole("button", { name: "Changer l’emplacement de Photos" })).toBeFocused();
  await expect(check(page)).toHaveText("Choisissez l’emplacement manquant");

  await page.getByRole("button", { name: "Ne pas restaurer Outils" }).click();
  await expect(page.getByRole("checkbox", { name: /^Outils/ })).not.toBeChecked();
  await expect(check(page)).toBeFocused();
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  expect((await calls(page, "analyse_restore"))[0]).toMatchObject({ items: [0, 1], places: { 1: "E:\\Images\\Photos" } });
});

test("a separate folder needs no place, and another archive forgets the chosen ones", async ({ page, open }) => {
  const only = { ...homeless, items: [homeless.items[1]!] };
  await open({ opened: { [contents.path]: only, [archives[1]!.path]: { ...only, path: archives[1]!.path } }, picks: ["E:\\"] });
  await openFirst(page);
  // Asking is better than giving up on its home.
  await expect(page.getByRole("radio", { name: "À leur emplacement d’origine" })).toBeChecked();
  await tick(page, /^Photos/);
  await expect(check(page)).toBeDisabled();
  await separately(page);
  await expect(page.locator("#placement")).toBeHidden();
  await expect(check(page)).toBeEnabled();
  await page.getByRole("radio", { name: "À leur emplacement d’origine" }).check();
  await page.getByRole("button", { name: "Choisir un dossier pour Photos" }).click();
  await expect(check(page)).toBeEnabled();
  await page.getByRole("button", { name: "Choisir une autre archive" }).click();
  await page.getByRole("button", { name: /^backup_2025/ }).click();
  await tick(page, /^Photos/);
  await expect(check(page)).toBeDisabled();
});

test("a place changed in the review is checked anew", async ({ page, open }) => {
  await open({
    opened: { [contents.path]: { ...homeless, items: [contents.items[0]!, photosItem!] } },
    picks: ["E:\\", null, "C:\\Windows", "F:\\", "G:\\"],
    placeFailures: { "C:\\Windows": { kind: "protectedFolder", detail: "" } },
    firstReviews: [
      { report: photosAt("D:\\Photos") },
      { report: { ...photosAt("E:\\Photos"), absent: 12 } },
      { failure: { kind: "overlap", detail: "", items: [0, 1] } },
      "untilCancelled",
    ],
  });
  await openFirst(page);
  await tick(page, /^Documents/);
  await tick(page, /^Photos/);
  await check(page).click();
  const row = page.locator("#review-items li");
  const change = page.getByRole("button", { name: "Changer l’emplacement de Photos" });
  await expect(row).toContainText("D:\\Photos");
  await change.click();
  await expect(row).toContainText("E:\\Photos");
  await expect(heading(page, "Vérifiez avant de restaurer")).toBeFocused();
  await expect(startRestore(page)).toHaveText(/^Restaurer 12.fichiers$/);
  expect((await calls(page, "analyse_restore"))[1]).toMatchObject({ places: { 1: "E:\\Photos" } });

  // Whatever goes wrong, the review that is shown still holds.
  const unchanged = async () => {
    await expect(change).toBeFocused();
    await expect(row).toContainText("E:\\Photos");
    await expect(startRestore(page)).toHaveText(/^Restaurer 12.fichiers$/);
  };
  await change.click(); // the dialog is dismissed
  await unchanged();
  await change.click();
  await expect(page.locator("#review-error")).toContainText("réservé à Windows");
  await unchanged();
  await change.click();
  await expect(page.locator("#review-error")).toContainText("« Documents » et « Photos » : Ils iraient au même endroit");
  await unchanged();
  await change.click();
  await page.locator("#restore-running").getByRole("button", { name: "Annuler" }).click();
  await expect(page.locator("#review-error")).toBeHidden();
  await unchanged();
  expect(await calls(page, "discard_analysis")).toHaveLength(0);

  await page.getByRole("button", { name: "Modifier mes choix" }).click();
  await expect(placeOf(page, "Photos")).toContainText("E:\\Photos");
});

test("only custom folders can be placed from the review", async ({ page, open }) => {
  const reviewed = [documents, { ...documents, item: 3, place: "D:\\Photos" }];
  await open({ review: { report: { ...review, items: reviewed } } });
  await openFirst(page);
  await tick(page, /^Documents/);
  await tick(page, /^Photos/);
  await check(page).click();
  await expect(page.locator("#review-items").getByRole("button")).toHaveCount(1);
  await page.getByRole("button", { name: "Modifier mes choix" }).click();
  await separately(page);
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  await expect(page.locator("#review-items").getByRole("button")).toHaveCount(0);
});

test("items that would mix are named, and the place can be changed", async ({ page, open }) => {
  await open({ review: { failure: { kind: "overlap", detail: "", items: [0, 3] } } });
  await openFirst(page);
  await tick(page, /^Documents/);
  await tick(page, /^Photos/);
  await check(page).click();
  await expect(page.locator("#opened-error")).toContainText("« Documents » et « Photos » : Ils iraient au même endroit, ou l’un dans l’autre");
  await expect(page.getByRole("button", { name: "Changer l’emplacement de Photos" })).toBeVisible();
});

for (const theme of ["light", "dark"] as const) {
  test(`accessible restore tab, ${theme}`, async ({ page, open }) => {
    // Many states to audit.
    test.slow();
    const audit = async (state: string) => {
      await page.screenshot({ path: `test-results/shots/${theme}-restore-${state}.png`, fullPage: true });
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => `${state}: ${v.id} ${v.nodes.map((n) => n.target).join(", ")}`)).toEqual([]);
    };
    await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
    await open({
      settings: { theme: "system", level: "normal", destination: null, selection: { presets: [], folders: [], exclusions: [] } },
      opened: {
        [contents.path]: { ...contents, sameAccount: false, items: [...contents.items, homeless.items[2]!] },
        [archives[1]!.path]: { kind: "version1", detail: "" },
      },
      review: {
        report: {
          ...review,
          items: [
            { ...documents, absent: 1180, identical: 20, different: 3, problems: 1 },
            chromeItem,
            { ...documents, item: 2, place: `${restoreFolder}\\Vivaldi`, elsewhere: "unknown", absent: 1 },
            { ...documents, item: 3, place: "D:\\Photos", absent: 0, identical: 310 },
          ],
          absent: 1260, identical: 20, different: ["Documents/Budget 2026.xlsx", "Documents/lettre.txt", "Documents/Projets/Maison/devis.pdf"],
          unrecyclable: ["Documents/Projets/Maison/devis.pdf"], replaceBytes: 5e6, copyBytes: 5e6,
          applications: [{ ...chromeData, damaged: 2, recyclable: false }],
          problems: [{ path: "Documents/Projets/Maison/plans/rez-de-chaussée.dwg", reason: "damaged", detail: "" }],
        },
      },
      openApplications: [0],
      restoreOutcome: {
        report: {
          ...restoreReport,
          identical: 20,
          different: 3,
          problems: [
            { path: "Documents/Projets/Maison/plans/rez-de-chaussée.dwg", reason: "damaged", detail: "" },
            { path: "Documents/lettre.txt", reason: "changed", detail: "" },
          ],
        },
      },
    });
    await tab(page, "Restaurer").click();
    await page.getByRole("button", { name: /^backup_2025/ }).click();
    await page.locator("#open-failure").waitFor();
    await audit("choose");
    await page.getByRole("button", { name: /^Noël/ }).click();
    await page.getByRole("button", { name: "Tout sélectionner" }).click();
    await page.getByRole("button", { name: "Choisir un dossier pour Outils" }).waitFor();
    await audit("unplaced");
    await page.getByRole("button", { name: "Ne pas restaurer Outils" }).click();
    await expect(check(page)).toBeEnabled();
    await audit("opened");
    await check(page).click();
    await heading(page, "Vérifiez avant de restaurer").waitFor();
    // Long counts must not squeeze the place, which has to be readable.
    const place = await page.locator("#review-items .place").first().boundingBox();
    expect(place!.width).toBeGreaterThan(200);
    await expect(startRestore(page)).toBeInViewport({ ratio: 1 });
    await expect(page.locator("#trust")).toBeInViewport({ ratio: 1 });
    await audit("review");
    await choice(page, "Remplacer par ceux de l’archive").check();
    await groupOf(page, "Chrome").getByRole("radio", { name: REPLACE }).check();
    await audit("final");
    await startRestore(page).click();
    await expect(question(page, "Chrome")).toBeInViewport({ ratio: 1 });
    await audit("waiting");
    await page.getByRole("button", { name: "Passer cet élément" }).click();
    await heading(page, "Restauration incomplète").waitFor();
    await audit("report");
  });
}

test("the restore tab fits a narrow window", async ({ page, open }) => {
  await page.setViewportSize({ width: 480, height: 800 });
  await open({ opened: { [contents.path]: contents, [archives[1]!.path]: { kind: "version1", detail: "" } } });
  await tab(page, "Restaurer").click();
  await page.getByRole("button", { name: /^backup_2025/ }).click();
  await page.locator("#open-failure").waitFor();
  const width = () => page.evaluate(() => document.documentElement.scrollWidth);
  expect(await width()).toBeLessThanOrEqual(480);
  await page.getByRole("button", { name: /^Noël/ }).click();
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  expect(await width()).toBeLessThanOrEqual(480);
  await check(page).click();
  await heading(page, "Vérifiez avant de restaurer").waitFor();
  await page.screenshot({ path: "test-results/shots/narrow-restore.png", fullPage: true });
  expect(await width()).toBeLessThanOrEqual(480);
});
