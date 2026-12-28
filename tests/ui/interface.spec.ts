import AxeBuilder from "@axe-core/playwright";
import type { Page } from "@playwright/test";
import { calls, expect, progress, report, test } from "./backend";

const documents = (page: Page) => page.getByRole("checkbox", { name: /^Documents/ });
const start = (page: Page) => page.locator("#start");
const lastCall = async (page: Page, command: string): Promise<any> => (await calls(page, command)).at(-1);

test("presets are grouped, measured, and the missing ones set aside", async ({ page, open }) => {
  await open();
  await expect(page.getByRole("region", { name: "Navigateurs" }).getByRole("checkbox")).toHaveCount(2);
  await expect(page.locator(".row", { hasText: "Téléchargements" })).toContainText("5,1 Go");
  await expect(page.getByRole("region", { name: "Bureautique et notes" })).toHaveCount(0);
  await page.getByText("2 emplacements absents de cet ordinateur").click();
  await expect(page.locator(".missing-list")).toContainText("OneNote");
  await expect(page.locator("#last-backup")).toContainText("Dernière sauvegarde hier à");
});

test("nothing selected, nothing to start", async ({ page, open }) => {
  await open();
  await expect(start(page)).toBeDisabled();
  await documents(page).check();
  await expect(start(page)).toBeEnabled();
  await expect(page.locator("#total-size")).toHaveText("2,4 Go");
  await expect(page.locator("#total-archive")).toHaveText("≈ 1,44 Go");
  await expect(page.locator("#total-time")).toHaveText("≈ 1 min");
  await documents(page).uncheck();
  await expect(start(page)).toBeDisabled();
  await expect(page.locator("#total-size")).toHaveText("–");
});

test("select all only takes what exists, and toggles back", async ({ page, open }) => {
  await open();
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  expect((await lastCall(page, "summarize")).selection.presets).not.toContain("onenote");
  await expect(page.locator("[data-preset]:checked")).toHaveCount(8);
  await page.getByRole("button", { name: "Tout désélectionner" }).click();
  await expect(page.locator("[data-preset]:checked")).toHaveCount(0);
});

test("a slow answer never replaces a newer one", async ({ page, open }) => {
  await open({ summaryDelays: [400, 0] });
  await documents(page).check();
  await page.getByRole("checkbox", { name: /^Bureau/ }).check();
  await expect(page.locator("#total-size")).toHaveText("2,7 Go");
  await page.waitForTimeout(500);
  await expect(page.locator("#total-size")).toHaveText("2,7 Go");
});

test("custom folders can be added once and removed", async ({ page, open }) => {
  const path = "D:\\Photos & <b>vidéos</b>";
  await open({ picks: [path, path.toLowerCase(), null] });
  const add = page.getByRole("button", { name: "Ajouter un dossier" });
  await add.click();
  const row = page.locator("#folders .row");
  await expect(row).toContainText("Photos & <b>vidéos</b>");
  await expect(row).toContainText("238 Mo");
  await expect(start(page)).toBeEnabled();
  await add.click();
  await expect(page.locator("#folder-error")).toHaveText("Ce dossier est déjà dans la liste.");
  await add.click(); // the dialog is dismissed
  await expect(row).toHaveCount(1);
  await page.getByRole("button", { name: /^Retirer/ }).click();
  await expect(row).toHaveCount(0);
  await expect(start(page)).toBeDisabled();
});

test("Windows folders are refused with an explanation", async ({ page, open }) => {
  await open({ picks: ["C:\\Windows"], folderFailure: { kind: "systemFolder", detail: "" } });
  await page.getByRole("button", { name: "Ajouter un dossier" }).click();
  await expect(page.locator("#folder-error")).toContainText("contient Windows");
  await expect(page.locator("#folders .row")).toHaveCount(0);
});

test("choices are remembered", async ({ page, open }) => {
  await open({ picks: ["E:\\Sauvegardes"] });
  await documents(page).check();
  await page.getByRole("radio", { name: "Maximale" }).check();
  await page.getByRole("radio", { name: "Sombre" }).check();
  await page.getByRole("button", { name: "Changer" }).click();
  await expect(page.locator("#destination")).toHaveText("E:\\Sauvegardes");
  await page.getByText("Exclusions", { exact: true }).click();
  await page.getByLabel(/Noms de fichiers/).fill("node_modules\n\n  *.tmp ");
  await page.getByLabel(/Noms de fichiers/).blur();
  await expect.poll(async () => (await lastCall(page, "save_settings")).settings).toEqual({
    theme: "dark",
    level: "max",
    destination: "E:\\Sauvegardes",
    selection: { presets: ["documents"], folders: [], exclusions: ["node_modules", "*.tmp"] },
  });
});

test("remembered choices are restored, minus what has disappeared", async ({ page, open }) => {
  await open({
    settings: {
      theme: "dark", level: "fast", destination: null,
      selection: { presets: ["git", "onenote"], folders: ["D:\\Photos"], exclusions: [] },
    },
  });
  await expect(page.getByRole("checkbox", { name: /Configuration Git/ })).toBeChecked();
  await expect(page.getByRole("radio", { name: "Rapide" })).toBeChecked();
  await expect(page.locator("html")).toHaveAttribute("data-theme", "dark");
  expect((await lastCall(page, "summarize")).selection).toEqual({ presets: ["git"], folders: ["D:\\Photos"], exclusions: [] });
});

test("warns about space and missing disks", async ({ page, open }) => {
  await open({ destinationInfo: { exists: true, freeBytes: 2e9, lastBackup: null } });
  await documents(page).check();
  await expect(page.locator("#notice")).toHaveText(/L’espace libre est juste/);
  await page.getByRole("checkbox", { name: /Téléchargements/ }).check();
  await expect(page.locator("#notice")).toHaveText(/ne tiendra sans doute pas/);
  await expect(page.locator("#last-backup")).toHaveText("Aucune sauvegarde dans ce dossier");
});

test("a missing destination blocks the start", async ({ page, open }) => {
  await open({ destinationInfo: { exists: false, freeBytes: null, lastBackup: null } });
  await documents(page).check();
  await expect(page.locator("#notice")).toHaveText(/disque est-il branché/);
  await expect(start(page)).toBeDisabled();
});

test("progress, then a verified archive", async ({ page, open }) => {
  await open({ outcome: "untilCancelled" });
  await documents(page).check();
  await page.getByLabel("Nom", { exact: true }).fill("Noël 2026");
  await start(page).click();
  await expect(page.getByRole("heading", { name: "Compression en cours" })).toBeFocused();
  await expect(page.locator("#running-percent")).toHaveText("42");
  await expect(page.locator("#running-files")).toHaveText(/540 \/ 1.284/);
  await expect(page.locator("#sources")).toHaveAttribute("inert", "");
  expect(await lastCall(page, "start_backup")).toMatchObject({ name: "Noël 2026", level: "normal", destination: "C:\\Users\\zoe\\Desktop" });

  await page.getByRole("button", { name: "Annuler", exact: true }).click();
  await expect(start(page)).toBeFocused();
  await expect(page.locator("#setup-error")).toBeHidden();
});

test("a complete backup says so and can be shown", async ({ page, open }) => {
  await open();
  await documents(page).check();
  await start(page).click();
  await expect(page.getByRole("heading", { name: "Archive créée et vérifiée" })).toBeFocused();
  await expect(page.locator("#done-size")).toHaveText("1,9 Go");
  await expect(page.locator("#issues")).toBeHidden();
  await page.getByRole("button", { name: "Afficher dans l’Explorateur" }).click();
  expect(await lastCall(page, "reveal")).toEqual({ path: report.path });
  await page.getByRole("button", { name: "Préparer une autre archive" }).click();
  await expect(page.getByLabel("Nom", { exact: true })).toHaveValue("backup_20261225_110000");
});

test("an incomplete backup is never presented as a success", async ({ page, open }) => {
  await open({
    outcome: {
      report: {
        ...report,
        issues: [
          { item: 0, path: "C:\\Users\\zoe\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Network\\Cookies", reason: "locked", detail: "os error 32" },
          { item: 0, path: "C:\\Users\\zoe\\Documents\\privé.docx", reason: "accessDenied", detail: "os error 5" },
        ],
        excluded: 1,
        previousBackups: 3,
      },
    },
  });
  await documents(page).check();
  await start(page).click();
  await expect(page.getByRole("heading", { name: "Archive créée, mais incomplète" })).toBeVisible();
  await expect(page.locator("#done-text")).toContainText("2 éléments n’ont pas pu être copiés");
  await expect(page.locator("#issues")).toContainText("ouvert par un autre programme");
  await expect(page.locator("#done-notes")).toHaveText("1 élément ignoré par vos exclusions. 3 anciennes sauvegardes laissées de côté.");
});

test("failures explain themselves next to the form", async ({ page, open }) => {
  await open({ outcome: { failure: { kind: "alreadyExists", detail: "" } } });
  await documents(page).check();
  await start(page).click();
  await expect(page.locator("#setup-error")).toContainText("porte déjà ce nom");
  await expect(page.getByLabel("Nom", { exact: true })).toBeFocused();
});

test("closing during a backup asks first", async ({ page, open }) => {
  await open({ outcome: "untilCancelled" });
  await documents(page).check();
  await start(page).click();
  await page.getByRole("heading", { name: "Compression en cours" }).waitFor();
  await page.evaluate(() => window.emitTauri("close-requested"));
  await expect(page.getByRole("button", { name: "Continuer la sauvegarde" })).toBeFocused();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("dialog")).toBeHidden();
  expect(await calls(page, "cancel_job")).toHaveLength(0);

  await page.evaluate(() => window.emitTauri("close-requested"));
  await page.getByRole("button", { name: "Annuler la sauvegarde et quitter" }).click();
  await expect.poll(async () => (await calls(page, "quit")).length).toBe(1);
  expect(await calls(page, "cancel_job")).toHaveLength(1);
});

test("the whole flow works from the keyboard", async ({ page, open }) => {
  await open();
  await documents(page).focus();
  await page.keyboard.press("Space");
  await page.getByLabel("Nom", { exact: true }).focus();
  await page.keyboard.press("Enter");
  await expect(page.getByRole("heading", { name: "Archive créée et vérifiée" })).toBeFocused();
  await page.keyboard.press("Tab");
  await expect(page.getByRole("button", { name: "Afficher dans l’Explorateur" })).toBeFocused();
});

for (const theme of ["light", "dark"] as const) {
  test(`accessible in every state, ${theme}`, async ({ page, open }) => {
    const audit = async (state: string) => {
      await page.screenshot({ path: `test-results/shots/${theme}-${state}.png`, fullPage: true });
      const { violations } = await new AxeBuilder({ page }).analyze();
      expect(violations.map((v) => `${state}: ${v.id} ${v.nodes.map((n) => n.target).join(", ")}`)).toEqual([]);
    };
    await page.emulateMedia({ reducedMotion: "reduce" });
    await open({
      settings: {
        theme, level: "normal", destination: null,
        selection: { presets: ["documents", "firefox", "git"], folders: ["D:\\Photos"], exclusions: ["node_modules"] },
      },
      destinationInfo: { exists: true, freeBytes: 2.6e9, lastBackup: null },
      progress: [progress],
      outcome: "untilCancelled",
    });
    await page.getByText("emplacements absents").click();
    await page.getByText("Exclusions", { exact: true }).click();
    await expect(page.locator("#notice")).toBeVisible();
    await audit("setup");
    await start(page).click();
    await expect(page.locator("#running-percent")).toHaveText("42");
    await audit("running");
    await page.evaluate(() => window.emitTauri("close-requested"));
    await audit("dialog");
  });

  test(`accessible report, ${theme}`, async ({ page, open }) => {
    await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
    await open({
      settings: { theme: "system", level: "normal", destination: null, selection: { presets: ["chrome"], folders: [], exclusions: [] } },
      outcome: { report: { ...report, excluded: 2, issues: [{ item: 0, path: "C:\\Users\\zoe\\AppData\\Local\\Google\\Chrome\\User Data\\Default\\Network\\Cookies", reason: "locked", detail: "" }] } },
    });
    await start(page).click();
    await page.getByRole("heading", { name: /incomplète/ }).waitFor();
    await page.screenshot({ path: `test-results/shots/${theme}-report.png`, fullPage: true });
    const { violations } = await new AxeBuilder({ page }).analyze();
    expect(violations.map((v) => `${v.id} ${v.nodes.map((n) => n.target).join(", ")}`)).toEqual([]);
  });
}

test("nothing overflows in a narrow window", async ({ page, open }) => {
  await page.setViewportSize({ width: 480, height: 800 });
  await open();
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await page.screenshot({ path: "test-results/shots/narrow.png", fullPage: true });
  expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(480);
});
