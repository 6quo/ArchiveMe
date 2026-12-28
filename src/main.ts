import "@fontsource-variable/inter";
import "./style.css";
import * as api from "./api";
import type { Theme } from "./api";
import { startBackupTab } from "./backup";
import { $, showMessage } from "./dom";
import * as format from "./format";
import { icon } from "./icons";
import { bindCloseDialog } from "./job";
import { refreshArchives, startRestoreTab } from "./restore";
import { initialiseSettings, saveSettings } from "./settings";

function applyTheme(theme: Theme) {
  if (theme === "system") delete document.documentElement.dataset["theme"];
  else document.documentElement.dataset["theme"] = theme;
}

/** Both tabs stay in the page: leaving one loses nothing. */
function bindTabs() {
  const tabs = [...document.querySelectorAll<HTMLElement>("[role=tab]")];
  const select = (chosen: HTMLElement) => {
    for (const tab of tabs) {
      tab.setAttribute("aria-selected", String(tab === chosen));
      tab.tabIndex = tab === chosen ? 0 : -1;
      $(tab.getAttribute("aria-controls")!).hidden = tab !== chosen;
    }
    if (chosen.id === "tab-restore") void refreshArchives();
  };
  for (const [index, tab] of tabs.entries()) {
    tab.addEventListener("click", () => select(tab));
    tab.addEventListener("keydown", ({ key }) => {
      const to = { ArrowRight: index + 1, ArrowLeft: index - 1 + tabs.length, Home: 0, End: tabs.length - 1 }[key];
      if (to === undefined) return;
      const next = tabs[to % tabs.length]!;
      select(next);
      next.focus();
    });
  }
}

const fail = (error: unknown) => showMessage("setup-error", format.failure(api.asFailure(error)));

async function main() {
  for (const slot of document.querySelectorAll<HTMLElement>("[data-icon]")) {
    slot.replaceWith(icon(slot.dataset["icon"]!));
  }
  bindTabs();
  bindCloseDialog();
  startRestoreTab();
  $("theme").addEventListener("change", (event) => {
    const theme = (event.target as HTMLInputElement).value as Theme;
    applyTheme(theme);
    saveSettings({ theme });
  });

  const startup = await api.load();
  const { theme } = startup.settings;
  initialiseSettings(startup.settings, fail);
  applyTheme(theme);
  document.querySelector<HTMLInputElement>(`[name=theme][value=${theme}]`)!.checked = true;
  await startBackupTab(startup);
}

main().catch(fail);
