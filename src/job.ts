/** The backup or restore that runs: its progress, and closing the window meanwhile. */
import * as api from "./api";
import { $, create } from "./dom";
import * as format from "./format";
import { icon } from "./icons";

const JOBS = {
  backup: {
    starting: "Analyse des fichiers…",
    title: "Une sauvegarde est en cours",
    text: "Si vous quittez maintenant, elle sera annulée et l’archive incomplète supprimée.",
    quit: "Annuler la sauvegarde et quitter",
    stay: "Continuer la sauvegarde",
  },
  analysis: {
    starting: "Ouverture de l’archive…",
    title: "Une vérification est en cours",
    text: "Rien n’a encore été écrit. Si vous quittez maintenant, rien ne sera restauré.",
    quit: "Arrêter la vérification et quitter",
    stay: "Continuer la vérification",
  },
  restore: {
    starting: "Restauration en cours",
    title: "Une restauration est en cours",
    text: "Si vous quittez maintenant, elle s’arrêtera là. Les fichiers déjà restaurés resteront en place.",
    quit: "Arrêter la restauration et quitter",
    stay: "Continuer la restauration",
  },
};
type Job = keyof typeof JOBS;

const PHASES: Record<api.Progress["phase"], string> = {
  compressing: "Compression en cours",
  verifying: "Vérification de l’archive",
  restoring: "Restauration en cours",
};

let running: Job | null = null;

/** Fills a panel with what every job shows while it runs. */
export class ProgressPanel {
  readonly title = create("h2", { tabIndex: -1 });
  private readonly percent = create("span", { textContent: "0" });
  private readonly bar = create("progress", { max: 100 });
  private readonly current = create("bdi");
  private readonly cancel = create("button", { type: "button" });
  private readonly question = create("div", { className: "question", role: "group", tabIndex: -1, hidden: true });
  /** When the job started to wait for an answer. */
  private paused: number | null = null;
  private phaseStarted = 0;
  private readonly values = {
    files: create("dd"), bytes: create("dd"), elapsed: create("dd"), left: create("dd"),
  };

  constructor(panel: HTMLElement) {
    this.title.id = `${panel.id}-title`;
    panel.setAttribute("aria-labelledby", this.title.id);
    this.percent.id = `${panel.id}-percent`;
    this.values.files.id = `${panel.id}-files`;
    this.bar.setAttribute("aria-labelledby", this.title.id);
    const percent = create("p", { className: "percent" }, this.percent, "\u00a0%");
    percent.setAttribute("aria-hidden", "true");
    const line = (label: string, value: HTMLElement) => create("div", {}, create("dt", { textContent: label }), value);
    panel.append(
      this.title,
      this.question,
      percent,
      this.bar,
      create("p", { className: "current path muted", dir: "rtl" }, this.current),
      create(
        "dl",
        {},
        line("Fichiers", this.values.files),
        line("Données", this.values.bytes),
        line("Écoulé", this.values.elapsed),
        line("Reste environ", this.values.left),
      ),
      this.cancel,
    );
    this.cancel.addEventListener("click", () => this.stop());
  }

  /** Shows that the job waits for the user. The answers are given in order of preference. */
  ask(title: string, text: string, answers: { label: string; choose: () => void }[]) {
    const id = `${this.title.id}-question`;
    const heading = create("h3", { id, textContent: title });
    const message = create("p", { id: `${id}-text`, textContent: text });
    this.question.setAttribute("aria-labelledby", heading.id);
    this.question.setAttribute("aria-describedby", message.id);
    const buttons = answers.map(({ label, choose }, index) => {
      const button = create("button", { type: "button", className: index === 0 ? "primary" : "", textContent: label });
      button.addEventListener("click", () => {
        this.resume();
        this.title.focus();
        choose();
      });
      return button;
    });
    this.question.replaceChildren(heading, message, ...buttons);
    this.question.hidden = false;
    this.paused ??= performance.now();
    this.title.textContent = "Restauration en pause";
    this.values.left.textContent = "–";
    this.focusQuestion();
  }

  /** Nothing goes on until the question is answered, so it must not be missed. */
  focusQuestion() {
    if (!this.question.hidden) this.question.focus();
  }

  private resume() {
    if (this.paused === null) return;
    // Waiting says nothing about the speed.
    this.phaseStarted += performance.now() - this.paused;
    this.paused = null;
    this.question.hidden = true;
    this.title.textContent = PHASES.restoring;
  }

  stop() {
    if (this.question.contains(document.activeElement)) this.title.focus();
    this.resume();
    this.cancel.disabled = true;
    this.cancel.textContent = "Annulation…";
    return api.cancelJob();
  }

  /** Runs a job, one at a time, showing its progress here. */
  async run<T>(job: Job, work: (onProgress: (p: api.Progress) => void) => Promise<T>): Promise<T> {
    if (running) throw { kind: "busy", detail: "" } satisfies api.Failure;
    running = job;
    active = this;
    this.title.textContent = JOBS[job].starting;
    this.percent.textContent = "0";
    this.current.textContent = "";
    for (const value of Object.values(this.values)) value.textContent = "–";
    this.bar.removeAttribute("value");
    this.cancel.disabled = false;
    this.cancel.textContent = "Annuler";

    const started = performance.now();
    const clock = setInterval(() => {
      this.values.elapsed.textContent = format.duration((performance.now() - started) / 1000);
    }, 1000);
    let phase: api.Progress["phase"] | null = null;
    this.phaseStarted = started;
    try {
      return await work((p) => {
        if (p.phase !== phase) {
          phase = p.phase;
          this.phaseStarted = performance.now();
          this.title.textContent = PHASES[phase];
          this.values.left.textContent = "–";
        }
        this.show(p, (performance.now() - this.phaseStarted) / 1000);
      });
    } finally {
      this.resume();
      clearInterval(clock);
      running = active = null;
      $<HTMLDialogElement>("confirm-close").close();
    }
  }

  private show(p: api.Progress, elapsed: number) {
    const done = p.totalBytes > 0 ? p.doneBytes / p.totalBytes : p.doneFiles / Math.max(1, p.totalFiles);
    const percent = Math.floor(done * 100);
    this.bar.value = percent;
    this.percent.textContent = String(percent);
    this.current.textContent = p.current;
    this.values.files.textContent = `${format.count(p.doneFiles)} / ${format.count(p.totalFiles)}`;
    this.values.bytes.textContent = `${format.size(p.doneBytes)} / ${format.size(p.totalBytes)}`;
    // Too early, the rate means nothing.
    if (elapsed > 2 && done > 0.01) {
      this.values.left.textContent = format.roughDuration((elapsed * (1 - done)) / done);
    }
  }
}

let active: ProgressPanel | null = null;

export function bindCloseDialog() {
  // F5 would leave the job without anyone to follow it: the browser asks first.
  window.addEventListener("beforeunload", (event) => {
    if (running) event.preventDefault();
  });
  const dialog = $<HTMLDialogElement>("confirm-close");
  $("confirm-stay").addEventListener("click", () => dialog.close());
  // A question may have come behind the dialog.
  dialog.addEventListener("close", () => active?.focusQuestion());
  $("confirm-quit").addEventListener("click", async () => {
    await active?.stop();
    // Leave only once nothing unfinished is left on disk.
    const wait = setInterval(() => {
      if (running) return;
      clearInterval(wait);
      void api.quit();
    }, 50);
  });
  void api.onCloseRequested(() => {
    if (!running || dialog.open) return;
    const { title, text, quit, stay } = JOBS[running];
    $("confirm-title").textContent = title;
    $("confirm-text").textContent = text;
    $("confirm-quit").textContent = quit;
    $("confirm-stay").textContent = stay;
    dialog.showModal();
  });
}

/** Everything that went wrong, a screenful at a time so that thousands stay readable. */
export function showProblems(id: string, title: string, problems: { path: string; text: string; detail: string }[]) {
  const SHOWN = 200;
  const details = $<HTMLDetailsElement>(id);
  const list = create("ul");
  const more = create("button", { type: "button", className: "quiet" });
  let shown = 0;
  const showMore = () => {
    list.append(
      ...problems.slice(shown, shown + SHOWN).map(({ path, text, detail }) =>
        create("li", { title: detail }, create("code", { textContent: path }), text),
      ),
    );
    shown = Math.min(shown + SHOWN, problems.length);
    more.hidden = shown === problems.length;
    more.textContent = `Afficher la suite (${format.count(problems.length - shown)})`;
  };
  more.addEventListener("click", showMore);
  showMore();
  details.hidden = problems.length === 0;
  details.open = problems.length <= 5;
  details.replaceChildren(create("summary", { textContent: title }), list, more);
}

/** The heading of a report: did it all go well? */
export function showOutcome(prefix: string, good: boolean, title: string, text: string) {
  $(prefix).classList.toggle("partial", !good);
  $(`${prefix}-icon`).replaceChildren(icon(good ? "circle-check" : "triangle-alert"));
  $(`${prefix}-title`).textContent = title;
  $(`${prefix}-text`).textContent = text;
}
