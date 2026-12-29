/** Preferences, saved as soon as they change. */
import * as api from "./api";

let settings: api.Settings;
/** Saves are chained: two at once would race for the same file. */
let saving: Promise<void> = Promise.resolve();
let onFailure: (error: unknown) => void = () => {};

export function initialiseSettings(loaded: api.Settings, failed: typeof onFailure) {
  settings = loaded;
  onFailure = failed;
}

export function saveSettings(change: Partial<api.Settings>) {
  settings = { ...settings, ...change };
  const snapshot = settings;
  saving = saving.then(() => api.saveSettings(snapshot)).catch((error) => onFailure(error));
}
