/** Lucide icons, inlined so they follow the text colour. Always decorative. */
const files = import.meta.glob<string>(
  "/node_modules/lucide-static/icons/{folder,monitor,download,star,history,globe,code-xml,git-branch,file-pen,terminal,square-terminal,notebook-pen,book-open,sticky-note,mail,file-spreadsheet,file-text,key-round,network,plus,x,refresh-cw,circle-check,triangle-alert,circle-alert,sun,moon,sun-moon,archive,archive-restore,file-archive,folder-open}.svg",
  { eager: true, query: "?raw", import: "default" },
);

const PRESETS: Record<string, string> = {
  desktop: "monitor",
  downloads: "download",
  favorites: "star",
  recent: "history",
  firefox: "globe",
  chrome: "globe",
  vscode: "code-xml",
  "pycharm-config": "code-xml",
  "pycharm-local": "code-xml",
  git: "git-branch",
  notepadpp: "file-pen",
  putty: "terminal",
  "powershell-history": "square-terminal",
  obsidian: "notebook-pen",
  onenote: "book-open",
  "sticky-notes": "sticky-note",
  "outlook-documents": "mail",
  "outlook-local": "mail",
  "excel-recovery": "file-spreadsheet",
  "word-recovery": "file-text",
  "keepass-documents": "key-round",
  "keepass-desktop": "key-round",
  hosts: "network",
};

export function icon(name: string): SVGElement {
  const source = files[`/node_modules/lucide-static/icons/${name}.svg`];
  if (!source) throw new Error(`unknown icon: ${name}`);
  const parsed = new DOMParser().parseFromString(source, "image/svg+xml");
  const svg = document.importNode(parsed.documentElement, true) as unknown as SVGElement;
  svg.setAttribute("class", "icon");
  svg.setAttribute("aria-hidden", "true");
  return svg;
}

export const presetIcon = (id: string) => icon(PRESETS[id] ?? "folder");
