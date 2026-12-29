/** The list of items, as both tabs show it. */
import type { Category } from "./api";
import { create } from "./dom";
import * as format from "./format";

export const CATEGORIES: [Category, string][] = [
  ["personal", "Dossiers personnels"],
  ["browsers", "Navigateurs"],
  ["development", "Développement"],
  ["office", "Bureautique et notes"],
  ["security", "Mots de passe et système"],
];

export interface Row {
  label: string;
  path: string;
  /** Said next to the label. */
  detail?: string;
  /** Said below the path. */
  warning?: string | null;
  icon: SVGElement;
  /** A checkbox makes the whole row clickable; anything else goes last. */
  control: HTMLElement;
}

export function row({ label, path, detail, warning, icon, control }: Row): HTMLElement {
  const text = create(
    "span",
    { className: "row-text" },
    create("span", { className: "row-label", textContent: label }),
    create("span", { className: "path muted", title: path, dir: "rtl" }, create("bdi", { textContent: path })),
  );
  if (detail) text.firstElementChild!.append(" ", create("span", { className: "row-detail muted", textContent: detail }));
  if (warning) text.append(create("span", { className: "row-warning", textContent: warning }));
  const share = create("span", { className: "share" });
  share.setAttribute("aria-hidden", "true");
  const amount = create("span", { className: "row-size", textContent: "…" });
  const isCheckbox = control instanceof HTMLInputElement;
  const body = create(isCheckbox ? "label" : "div", { className: "row" });
  if (isCheckbox) body.append(control, icon, text, share, amount);
  else body.append(icon, text, share, amount, control);
  return body;
}

/** Shows each size, and how it compares with the largest. */
export function showSizes(rows: Map<string, HTMLElement>, sizes: Map<string, number>) {
  const largest = Math.max(1, ...sizes.values());
  for (const [key, element] of rows) {
    const bytes = sizes.get(key);
    if (bytes === undefined) continue;
    element.querySelector(".row-size")!.textContent = format.size(bytes);
    element.style.setProperty("--share", String(bytes / largest));
  }
}

export function group(id: string, title: string, rows: HTMLElement[]): HTMLElement {
  const section = create(
    "section",
    { className: "group" },
    create("div", { className: "group-title" }, create("h3", { textContent: title, id })),
    create("ul", { className: "rows" }, ...rows.map((body) => create("li", {}, body))),
  );
  section.setAttribute("aria-labelledby", id);
  return section;
}
