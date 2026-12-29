import { chromium, expect, test as base, type Browser, type Page } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { copyFileSync, existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, relative, resolve } from "node:path";
import { randomBytes } from "node:crypto";

const target = process.env["CARGO_TARGET_DIR"] ?? resolve("target");
const exe = join(target, "debug", "archiveme.exe");

/** Every file below a folder, with its content. */
const files = (folder: string) =>
  Object.fromEntries(
    readdirSync(folder, { recursive: true, withFileTypes: true })
      .filter((entry) => entry.isFile())
      .map((entry) => join(entry.parentPath, entry.name))
      .map((file) => [relative(folder, file), readFileSync(file).toString("base64")]),
  );

class App {
  readonly root = mkdtempSync(join(tmpdir(), "archiveme-"));
  readonly home = join(this.root, "home");
  readonly out = join(this.root, "out");
  private process: ChildProcess | undefined;
  private browser: Browser | undefined;
  private readonly helpers: ChildProcess[] = [];

  constructor() {
    mkdirSync(this.out);
    this.configure({});
  }

  write(path: string, content: string | Buffer) {
    const file = join(this.home, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, content);
    return file;
  }

  /** Native folder dialogs cannot be automated: saved settings stand in for them. */
  configure(selection: { presets?: string[]; folders?: string[]; exclusions?: string[] }) {
    this.write("config/settings.json", JSON.stringify({ destination: this.out, selection }));
  }

  async launch(port: number): Promise<Page> {
    this.process = spawn(exe, {
      env: {
        ...process.env,
        ARCHIVEME_HOME: this.home,
        WEBVIEW2_USER_DATA_FOLDER: join(this.root, "webview"),
        WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS: `--remote-debugging-port=${port}`,
      },
      stdio: "ignore",
    });
    let page: Page | undefined;
    await expect(async () => {
      this.browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
      page = this.browser.contexts()[0]?.pages()[0];
      expect(page).toBeDefined();
    }).toPass({ timeout: 30_000 });
    await page!.locator("#total-size").waitFor();
    return page!;
  }

  /** Holds a file open exclusively, as a running application would. */
  async lock(path: string) {
    const script = `$f=[IO.File]::Open('${path}','Open','Read','None');'locked';Start-Sleep 60`;
    const helper = spawn("powershell", ["-NoProfile", "-Command", script]);
    this.helpers.push(helper);
    await new Promise((done) => helper.stdout!.once("data", done));
  }

  /** Lets go of what `lock` holds. */
  async unlock() {
    for (const helper of this.helpers.splice(0)) {
      const gone = new Promise((done) => helper.once("exit", done));
      helper.kill();
      await gone;
    }
  }

  /** As its close button does. */
  askToClose() {
    const command = `(Get-Process -Id ${this.process!.pid}).CloseMainWindow()`;
    execFileSync("powershell", ["-NoProfile", "-Command", command]);
  }

  async exited() {
    if (this.process!.exitCode !== null) return;
    await new Promise((done) => this.process!.once("exit", done));
  }

  /** Unpacks with Windows' own tar, so the archive is not judged by its author. */
  extract(name: string) {
    const into = join(this.root, "extracted");
    mkdirSync(into);
    execFileSync(join(process.env["SystemRoot"]!, "System32", "tar.exe"), ["-xf", join(this.out, name), "-C", into]);
    return (path: string) => readFileSync(join(into, path));
  }

  async close() {
    for (const helper of this.helpers) helper.kill();
    await this.browser?.close();
    if (this.process && this.process.exitCode === null && this.process.signalCode === null) {
      this.process.kill();
      await this.exited();
    }
    rmSync(this.root, { recursive: true, force: true, maxRetries: 20, retryDelay: 250 });
  }
}

const test = base.extend<{ app: App; port: number }>({
  port: async ({}, use, info) => use(9333 + info.workerIndex),
  app: async ({}, use) => {
    const app = new App();
    await use(app);
    await app.close();
  },
});

test.beforeAll(() => {
  if (!existsSync(exe)) throw new Error(`${exe} is missing: run "npx tauri build --debug --no-bundle"`);
});

test("backs up real files, and Windows can unpack them intact", async ({ app, port }) => {
  const large = randomBytes(6_000_000);
  app.write("Documents/Été/lettre à Zoé.txt", "Chère Zoé");
  app.write("Documents/large.bin", large);
  app.write("Documents/coffre.kdbx", "secret");
  app.write("Documents/web/node_modules/x.js", "no");
  app.write(".gitconfig", "[user]");
  app.write("Projet/main.rs", "fn main() {}");
  app.configure({ folders: [join(app.home, "Projet")], exclusions: ["node_modules"] });
  const page = await app.launch(port);

  // The three written above, and the hosts file every Windows has.
  await expect(page.locator("#presets").getByRole("checkbox")).toHaveCount(4);
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await page.getByRole("checkbox", { name: /^Fichier hosts/ }).uncheck();
  // coffre.kdbx belongs to two presets and still counts once.
  await expect(page.locator("#total-files")).toHaveText("5");
  await expect(page.locator("#total-size")).toHaveText("5,72 Mo");

  await page.getByLabel("Nom", { exact: true }).fill("Noël: 2026?");
  await page.locator("#start").click();
  await expect(page.getByRole("heading", { name: "Archive créée et vérifiée" })).toBeVisible();
  await expect(page.locator("#done-files")).toHaveText("5");
  await expect(page.locator("#done-notes")).toHaveText("1 élément ignoré par vos exclusions.");
  await expect(page.locator("#last-backup")).toContainText("Dernière sauvegarde aujourd’hui");
  await page.screenshot({ path: "test-results/shots/app-report.png" });

  expect(readdirSync(app.out)).toEqual(["Noël 2026.zip"]);
  const read = app.extract("Noël 2026.zip");
  expect(read("Documents/Été/lettre à Zoé.txt").toString()).toBe("Chère Zoé");
  expect(read("Documents/large.bin").equals(large)).toBe(true);
  expect(read("Documents/coffre.kdbx").toString()).toBe("secret");
  expect(read("Configuration Git/.gitconfig").toString()).toBe("[user]");
  expect(read("Projet/main.rs").toString()).toBe("fn main() {}");
  expect(JSON.parse(read("archiveme.json").toString())).toMatchObject({
    format: 1,
    files: 5,
    // The KeePass database is part of Documents, so it is not an item of its own.
    items: [
      { preset: "documents", files: 3, unsaved: 0 },
      { preset: "git", files: 1, bytes: 6, unsaved: 0 },
      { folder: { path: join(app.home, "Projet"), inProfile: "Projet" }, files: 1, bytes: 12, unsaved: 0 },
    ],
    notSaved: [],
  });
});

test("names the file another program keeps open", async ({ app, port }) => {
  app.write("Documents/ok.txt", "ok");
  await app.lock(app.write("Documents/ouvert.pst", "mail"));
  app.configure({ presets: ["documents"] });
  const page = await app.launch(port);
  await page.locator("#start").click();
  await expect(page.getByRole("heading", { name: "Archive créée, mais incomplète" })).toBeVisible();
  await expect(page.locator("#issues")).toContainText("ouvert.pst");
  await expect(page.locator("#issues")).toContainText("ouvert par un autre programme");
});

test("refuses to replace an archive, and remembers choices across launches", async ({ app, port }) => {
  app.write("Documents/a.txt", "a");
  writeFileSync(join(app.out, "mine.zip"), "precious");
  const page = await app.launch(port);
  await page.getByRole("checkbox", { name: /^Documents/ }).check();
  await page.getByRole("radio", { name: "Sombre" }).check();
  await page.getByLabel("Nom", { exact: true }).fill("mine");
  await page.locator("#start").click();
  await expect(page.locator("#setup-error")).toContainText("porte déjà ce nom");
  expect(readFileSync(join(app.out, "mine.zip"), "utf8")).toBe("precious");

  const settings = () => JSON.parse(readFileSync(join(app.home, "config/settings.json"), "utf8"));
  await expect.poll(settings).toMatchObject({ theme: "dark", selection: { presets: ["documents"] } });
});

test("cancels cleanly, and quits only once the partial archive is gone", async ({ app, port }) => {
  const block = randomBytes(1_000_000);
  // Compressible enough to be deflated, big enough to leave time to react.
  for (let i = 0; i < 4; i++) app.write(`Documents/${i}.dat`, Buffer.concat(Array(150).fill(block)));
  app.configure({ presets: ["documents"] });
  const page = await app.launch(port);

  await page.locator("#start").click();
  await expect(page.getByRole("heading", { name: "Compression en cours" })).toBeVisible();
  expect(readdirSync(app.out)[0]).toMatch(/\.zip\.partial$/);
  await page.getByRole("button", { name: "Annuler", exact: true }).click();
  await expect(page.locator("#start")).toBeVisible();
  expect(readdirSync(app.out)).toEqual([]);

  await page.locator("#start").click();
  await expect(page.getByRole("heading", { name: "Compression en cours" })).toBeVisible();
  // Same path as the title bar's close button.
  execFileSync("powershell", ["-NoProfile", "-Command", `(Get-Process -Id ${app["process"]!.pid}).CloseMainWindow()`]);
  await page.getByRole("button", { name: "Annuler la sauvegarde et quitter" }).click();
  await app.exited();
  expect(readdirSync(app.out)).toEqual([]);
});

test("opens the archives of the destination, and explains the ones it cannot", async ({ app, port }) => {
  app.write("Documents/lettre.txt", "Chère Zoé");
  await app.lock(app.write("Projet/ouvert.db", "busy"));
  writeFileSync(join(app.out, "backup_20250102_030405.zip"), "cut short");
  app.configure({ presets: ["documents"], folders: [join(app.home, "Projet")] });
  const page = await app.launch(port);
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await page.locator("#start").click();
  await expect(page.getByRole("heading", { name: "Archive créée, mais incomplète" })).toBeVisible();

  await page.getByRole("tab", { name: "Restaurer" }).click();
  await expect(page.locator("#archives .row .row-label")).toHaveText(["Noël.zip", "backup_20250102_030405.zip"]);
  await page.getByRole("button", { name: /^backup_2025/ }).click();
  await expect(page.locator("#open-failure")).toContainText("endommagé");

  await page.getByRole("button", { name: /^Noël/ }).click();
  await expect(page.locator("#items h3")).toHaveText(["Vos dossiers", "Dossiers personnels"]);
  const documents = page.locator("#items .row", { hasText: "Documents" });
  await expect(documents).toContainText(join(app.home, "Documents"));
  await expect(documents).toContainText(/1.fichier/);
  await expect(page.locator("#items .row", { hasText: "Projet" })).toContainText(/1.élément n’avait pas pu être sauvegardé/);
  await page.screenshot({ path: "test-results/shots/app-restore.png" });
});

test("restores to a separate folder what was deleted, and finishes what is missing", async ({ app, port }) => {
  const photo = randomBytes(6_000_000);
  const letter = app.write("Documents/Été/lettre à Zoé.txt", "Chère Zoé");
  app.write("Documents/photo.jpg", photo);
  app.write("Projet/main.rs", "fn main() {}");
  mkdirSync(join(app.home, "Desktop"), { recursive: true });
  app.configure({ presets: ["documents"], folders: [join(app.home, "Projet")] });
  const page = await app.launch(port);
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Archive créée et vérifiée" }).waitFor();
  rmSync(join(app.home, "Documents"), { recursive: true });

  await page.getByRole("tab", { name: "Restaurer" }).click();
  await page.getByRole("button", { name: /^Noël/ }).click();
  const folder = join(app.home, "Desktop", "Restauration Noël");
  await page.getByRole("radio", { name: "Dans un dossier à part" }).check();
  await expect(page.locator("#restore-folder")).toHaveText(folder);
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await page.locator("#check-restore").click();
  await expect(page.locator("#start-restore")).toHaveText(/^Restaurer 3.fichiers$/);
  expect(existsSync(folder)).toBe(false);
  await page.locator("#start-restore").click();
  await expect(page.getByRole("heading", { name: "Fichiers restaurés", exact: true })).toBeVisible();
  await expect(page.locator("#restored-files")).toHaveText("3");
  await page.screenshot({ path: "test-results/shots/app-restored.png" });
  const read = (path: string) => readFileSync(join(folder, path));
  expect(read("Documents/Été/lettre à Zoé.txt").toString()).toBe("Chère Zoé");
  expect(read("Documents/photo.jpg").equals(photo)).toBe(true);
  expect(read("Projet/main.rs").toString()).toBe("fn main() {}");
  // Away from everything: nothing is put back where it was.
  expect(existsSync(letter)).toBe(false);

  writeFileSync(join(folder, "Projet/main.rs"), "edited since");
  rmSync(join(folder, "Documents/photo.jpg"));
  await page.getByRole("button", { name: "Revenir à l’archive" }).click();
  await page.locator("#check-restore").click();
  await expect(page.locator("#different-files")).toContainText("Projet/main.rs");
  await page.locator("#start-restore").click();
  await expect(page.locator("#restore-done-text")).toContainText(/1.fichier différent a été laissé tel quel/);
  await expect(page.locator("#restored-files")).toHaveText("1");
  await expect(page.locator("#identical-files")).toHaveText("1");
  expect(read("Projet/main.rs").toString()).toBe("edited since");
  expect(read("Documents/photo.jpg").equals(photo)).toBe(true);
});

test("puts documents back where they were, and on another person's computer", async ({ app, port }) => {
  const photo = randomBytes(3_000_000);
  app.write("Documents/Été/lettre à Zoé.txt", "Chère Zoé");
  app.write("Documents/photo.jpg", photo);
  app.write("Documents/gardé.txt", "version de l’archive");
  app.write(".gitconfig", "[user]");
  app.write("AppData/Roaming/PuTTY/clé", "k");
  mkdirSync(join(app.home, "Desktop"), { recursive: true });
  app.configure({ presets: ["documents", "git", "putty"] });
  let page = await app.launch(port);
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Archive créée et vérifiée" }).waitFor();
  rmSync(join(app.home, "Documents/Été"), { recursive: true });
  rmSync(join(app.home, "Documents/photo.jpg"));
  rmSync(join(app.home, ".gitconfig"));
  rmSync(join(app.home, "AppData/Roaming/PuTTY"), { recursive: true });
  app.write("Documents/gardé.txt", "version actuelle");
  app.write("Documents/à moi.txt", "pas dans l’archive");

  const restoreAll = async () => {
    await page.getByRole("tab", { name: "Restaurer" }).click();
    await page.getByRole("button", { name: /^Noël/ }).click();
    await page.getByRole("button", { name: "Tout sélectionner" }).click();
    await page.locator("#check-restore").click();
    await page.getByRole("heading", { name: "Vérifiez avant de restaurer" }).waitFor();
  };
  await restoreAll();
  await expect(page.locator("#review-items li", { hasText: "Documents" })).toContainText(join(app.home, "Documents"));
  await expect(page.locator("#review-items li", { hasText: "PuTTY" })).toContainText(join(app.home, "AppData\\Roaming\\PuTTY"));
  await expect(page.locator("#different-files")).toContainText("Documents/gardé.txt");
  await page.screenshot({ path: "test-results/shots/app-review.png", fullPage: true });
  expect(existsSync(join(app.home, "Documents/photo.jpg"))).toBe(false);
  await page.locator("#start-restore").click();
  await expect(page.getByRole("heading", { name: "Fichiers restaurés", exact: true })).toBeVisible();
  const read = (home: string, path: string) => readFileSync(join(home, path));
  expect(read(app.home, "Documents/Été/lettre à Zoé.txt").toString()).toBe("Chère Zoé");
  expect(read(app.home, "Documents/photo.jpg").equals(photo)).toBe(true);
  expect(read(app.home, ".gitconfig").toString()).toBe("[user]");
  expect(read(app.home, "Documents/gardé.txt").toString()).toBe("version actuelle");
  expect(read(app.home, "Documents/à moi.txt").toString()).toBe("pas dans l’archive");
  expect(read(app.home, "AppData/Roaming/PuTTY/clé").toString()).toBe("k");

  // Nothing of the first profile is left when the second opens the archive.
  const other = new App();
  try {
    copyFileSync(join(app.out, "Noël.zip"), join(other.out, "Noël.zip"));
    await app.close();
    mkdirSync(join(other.home, "Desktop"), { recursive: true });
    page = await other.launch(port);
    await restoreAll();
    await page.locator("#start-restore").click();
    await expect(page.locator("#restored-files")).toHaveText("5");
    expect(read(other.home, "Documents/photo.jpg").equals(photo)).toBe(true);
    expect(read(other.home, "Documents/gardé.txt").toString()).toBe("version de l’archive");
    expect(read(other.home, ".gitconfig").toString()).toBe("[user]");
    expect(existsSync(app.home)).toBe(false);
  } finally {
    await other.close();
  }
});

test("replaces the data of an application as a whole", async ({ app, port }) => {
  const profile = "AppData/Local/Google/Chrome/User Data";
  app.write(`${profile}/Default/Bookmarks`, "archivés");
  app.write(`${profile}/Default/Cache/été.bin`, randomBytes(2_000_000));
  mkdirSync(join(app.home, "Desktop"), { recursive: true });
  app.configure({ presets: ["chrome"] });
  let page = await app.launch(port);
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Archive créée et vérifiée" }).waitFor();
  const archived = files(join(app.home, profile));
  rmSync(join(app.home, profile, "Default/Cache"), { recursive: true });
  const bookmarks = app.write(`${profile}/Default/Bookmarks`, "actuels");
  app.write(`${profile}/Profile 2/Bookmarks`, "deuxième profil");
  const current = files(join(app.home, profile));

  const review = async () => {
    await page.getByRole("tab", { name: "Restaurer" }).click();
    await page.getByRole("button", { name: /^Noël/ }).click();
    await page.getByRole("button", { name: "Tout sélectionner" }).click();
    await page.locator("#check-restore").click();
    await page.getByRole("heading", { name: "Vérifiez avant de restaurer" }).waitFor();
  };
  const replace = page.getByRole("radio", { name: "Remplacer entièrement" });
  await review();
  await expect(page.locator("#passwords")).toBeHidden();
  await expect(page.locator("#start-restore")).toBeDisabled();
  await replace.check();
  await page.screenshot({ path: "test-results/shots/app-application.png", fullPage: true });

  // Chrome is open: nothing moves, however often one tries.
  await app.lock(bookmarks);
  await page.locator("#start-restore").click();
  const question = page.getByRole("group", { name: "Fermez Chrome pour continuer" });
  await expect(question).toBeFocused();
  await page.screenshot({ path: "test-results/shots/app-waiting.png", fullPage: true });
  await page.getByRole("button", { name: "Réessayer" }).click();
  await expect(question).toContainText("toujours utilisées");
  await page.getByRole("button", { name: "Passer cet élément" }).click();
  await expect(page.getByRole("heading", { name: "Restauration incomplète" })).toBeVisible();
  await expect(page.locator("#restore-problems")).toContainText("application ouverte");
  await app.unlock();
  expect(files(join(app.home, profile))).toEqual(current);

  // Cancelling works while it waits.
  await page.getByRole("button", { name: "Revenir à l’archive" }).click();
  await page.locator("#check-restore").click();
  await replace.check();
  await app.lock(bookmarks);
  await page.locator("#start-restore").click();
  await question.waitFor();
  await page.getByRole("button", { name: "Annuler", exact: true }).click();
  await expect(page.getByRole("heading", { name: "Restauration interrompue" })).toBeVisible();

  await page.getByRole("button", { name: "Revenir à l’archive" }).click();
  await page.locator("#check-restore").click();
  await replace.check();
  await page.locator("#start-restore").click();
  await question.waitFor();
  await app.unlock();
  expect(files(join(app.home, profile))).toEqual(current);
  await page.getByRole("button", { name: "Réessayer" }).click();
  await expect(page.getByRole("heading", { name: "Fichiers restaurés", exact: true })).toBeVisible();
  expect(files(join(app.home, profile))).toEqual(archived);
  expect(readdirSync(join(app.home, profile, ".."))).toEqual(["User Data"]);
  expect(files(join(app.home, "Recycled", "User Data (avant restauration)"))).toEqual(current);

  const other = new App();
  try {
    copyFileSync(join(app.out, "Noël.zip"), join(other.out, "Noël.zip"));
    await app.close();
    mkdirSync(join(other.home, "Desktop"), { recursive: true });
    page = await other.launch(port);
    await review();
    await expect(page.locator("#passwords")).toBeVisible();
    await page.locator("#start-restore").click();
    await expect(page.getByRole("heading", { name: "Fichiers restaurés", exact: true })).toBeVisible();
    expect(files(join(other.home, profile))).toEqual(archived);
  } finally {
    await other.close();
  }
});

test("a reloaded window lets go of a restore that was waiting", async ({ app, port }) => {
  const key = app.write("AppData/Roaming/PuTTY/key", "archived");
  app.configure({ presets: ["putty"] });
  const page = await app.launch(port);
  const save = async (name: string) => {
    await page.locator("#name").fill(name);
    await page.locator("#start").click();
    await page.getByRole("heading", { name: "Archive créée et vérifiée" }).waitFor();
  };
  await save("Noël");
  app.write("AppData/Roaming/PuTTY/key", "current");
  await page.getByRole("tab", { name: "Restaurer" }).click();
  await page.getByRole("button", { name: /^Noël/ }).click();
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  await page.locator("#check-restore").click();
  await page.getByRole("radio", { name: "Remplacer entièrement" }).check();
  await app.lock(key);
  await page.locator("#start-restore").click();
  await page.getByRole("group", { name: "Fermez PuTTY pour continuer" }).waitFor();

  const asked = page.waitForEvent("dialog");
  void page.evaluate(() => location.reload()).catch(() => {});
  const dialog = await asked;
  expect(dialog.type()).toBe("beforeunload");
  await dialog.accept();
  await expect(page.getByRole("tab", { name: "Sauvegarder" })).toHaveAttribute("aria-selected", "true");
  await page.locator("#total-size").waitFor();
  await app.unlock();
  // Nothing is left of it, neither on disk nor in the way of what comes next.
  expect(files(join(app.home, "AppData/Roaming"))).toEqual({ "PuTTY\\key": Buffer.from("current").toString("base64") });
  await save("Autre");
  app.askToClose();
  await app.exited();
});

test("settles a conflict in each of the three ways", async ({ app, port }) => {
  app.write("Documents/lettre.txt", "archivée");
  mkdirSync(join(app.home, "Desktop"), { recursive: true });
  app.configure({ presets: ["documents"] });
  const page = await app.launch(port);
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Archive créée et vérifiée" }).waitFor();
  app.write("Documents/lettre.txt", "modifiée");
  const documents = () =>
    Object.fromEntries(
      readdirSync(join(app.home, "Documents")).map((name) => [name, readFileSync(join(app.home, "Documents", name), "utf8")]),
    );

  await page.getByRole("tab", { name: "Restaurer" }).click();
  await page.getByRole("button", { name: /^Noël/ }).click();
  await page.getByRole("button", { name: "Tout sélectionner" }).click();
  const settle = async (choice: string) => {
    await page.locator("#check-restore").click();
    await page.getByRole("radio", { name: choice }).check();
    await page.locator("#start-restore").click();
    await expect(page.getByRole("heading", { name: "Fichiers restaurés", exact: true })).toBeVisible();
    await expect(page.locator("#unrestored-files")).toHaveText("0");
    await page.getByRole("button", { name: "Revenir à l’archive" }).click();
  };
  // Nothing is missing: keeping mine leaves nothing to do.
  await page.locator("#check-restore").click();
  await expect(page.getByRole("radio", { name: "Garder les miens" })).toBeChecked();
  await expect(page.locator("#start-restore")).toBeDisabled();
  await page.getByRole("button", { name: "Modifier mes choix" }).click();
  expect(documents()).toEqual({ "lettre.txt": "modifiée" });

  await settle("Garder les deux");
  const copy = Object.keys(documents()).find((name) => name !== "lettre.txt");
  expect(copy).toMatch(/^lettre \(archive du \d{4}-\d{2}-\d{2}\)\.txt$/);
  expect(documents()).toEqual({ "lettre.txt": "modifiée", [copy!]: "archivée" });

  await settle("Remplacer par ceux de l’archive");
  expect(documents()).toEqual({ "lettre.txt": "archivée", [copy!]: "archivée" });
  expect(readFileSync(join(app.home, "Recycled", "lettre.txt"), "utf8")).toBe("modifiée");
});

test("finds a place for added folders on another person's computer", async ({ app, port }) => {
  app.write("Projets/Été/main.rs", "fn main() {}");
  const disk = join(app.root, "disque");
  mkdirSync(join(disk, "Photos"), { recursive: true });
  writeFileSync(join(disk, "Photos", "a.jpg"), "jpg");
  mkdirSync(join(app.home, "Desktop"), { recursive: true });
  app.configure({ folders: [join(app.home, "Projets/Été"), join(disk, "Photos")] });
  let page = await app.launch(port);
  await page.getByLabel("Nom", { exact: true }).fill("Noël");
  await page.locator("#start").click();
  await page.getByRole("heading", { name: "Archive créée et vérifiée" }).waitFor();

  const other = new App();
  try {
    copyFileSync(join(app.out, "Noël.zip"), join(other.out, "Noël.zip"));
    await app.close();
    const [project, pictures] = [join(other.home, "Projets/Été"), join(other.root, "Images")];
    mkdirSync(join(other.home, "Desktop"), { recursive: true });
    mkdirSync(pictures);
    mkdirSync(join(other.home, "Projets"));
    page = await other.launch(port);
    // Native folder dialogs cannot be automated: only their answer is made up.
    const answers = [process.env["ProgramFiles"]!, join(other.home, "Projets"), pictures];
    await page.evaluate((answers) => {
      const real = window.fetch;
      window.fetch = async (url, init) =>
        String(url).endsWith("/pick_folder")
          ? new Response(JSON.stringify(answers.shift() ?? null), {
              headers: { "Content-Type": "application/json", "Tauri-Response": "ok" },
            })
          : real(url, init);
    }, answers);

    await page.getByRole("tab", { name: "Restaurer" }).click();
    await page.getByRole("button", { name: /^Noël/ }).click();
    await page.getByRole("button", { name: "Tout sélectionner" }).click();
    const places = page.locator("#folder-places li");
    await expect(places.filter({ hasText: "Été" })).toContainText(project);
    await expect(page.locator("#check-restore")).toBeDisabled();
    const choose = page.getByRole("button", { name: "Choisir un dossier pour Photos" });
    await choose.click();
    await expect(page.locator("#opened-error")).toContainText("réservé à Windows");
    await choose.click();
    await expect(places.filter({ hasText: "Photos" })).toContainText(join(other.home, "Projets", "Photos"));
    await page.screenshot({ path: "test-results/shots/app-places.png", fullPage: true });
    await page.locator("#check-restore").click();
    await page.getByRole("button", { name: "Changer l’emplacement de Photos" }).click();
    await expect(page.locator("#review-items li", { hasText: "Photos" })).toContainText(join(pictures, "Photos"));
    expect(existsSync(project)).toBe(false);
    await page.locator("#start-restore").click();
    await expect(page.locator("#restored-files")).toHaveText("2");
    expect(readFileSync(join(project, "main.rs"), "utf8")).toBe("fn main() {}");
    expect(readFileSync(join(pictures, "Photos", "a.jpg"), "utf8")).toBe("jpg");
    expect(readdirSync(join(other.home, "Projets"))).toEqual(["Été"]);
  } finally {
    await other.close();
  }
});
