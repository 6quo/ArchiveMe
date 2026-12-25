import { chromium, expect, test as base, type Browser, type Page } from "@playwright/test";
import { execFileSync, spawn, type ChildProcess } from "node:child_process";
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { randomBytes } from "node:crypto";

const target = process.env["CARGO_TARGET_DIR"] ?? resolve("target");
const exe = join(target, "debug", "archiveme.exe");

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
    if (this.process && this.process.exitCode === null) {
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
  expect(JSON.parse(read("archiveme.json").toString())).toMatchObject({ files: 5, notSaved: [] });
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
