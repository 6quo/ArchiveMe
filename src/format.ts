/** French wording of sizes, durations, dates and errors. */
import type { Failure, Reason } from "./api";

const UNITS = ["o", "Ko", "Mo", "Go", "To"];

export function size(bytes: number): string {
  let value = bytes;
  let unit = 0;
  while (value >= 1000 && unit < UNITS.length - 1) {
    value /= 1024;
    unit++;
  }
  const digits = unit === 0 || value >= 100 ? 0 : value >= 10 ? 1 : 2;
  const text = value.toLocaleString("fr-FR", { maximumFractionDigits: digits });
  return `${text}\u00a0${UNITS[unit]}`;
}

export const count = (n: number) => n.toLocaleString("fr-FR");

/** French puts zero in the singular: « 0 fichier », « 2 fichiers ». */
export const plural = (n: number, one: string, many = `${one}s`) =>
  `${count(n)}\u00a0${n < 2 ? one : many}`;

export function duration(seconds: number): string {
  const s = Math.round(seconds);
  if (s < 1) return "moins d’une seconde";
  if (s < 60) return `${s}\u00a0s`;
  if (s < 3600) return `${Math.floor(s / 60)}\u00a0min ${String(s % 60).padStart(2, "0")}\u00a0s`;
  return `${Math.floor(s / 3600)}\u00a0h ${String(Math.floor((s % 3600) / 60)).padStart(2, "0")}\u00a0min`;
}

/** Estimates are not precise to the second, so they are not shown as if they were. */
export function roughDuration(seconds: number): string {
  if (seconds < 5) return "quelques secondes";
  if (seconds < 55) return `${Math.ceil(seconds / 10) * 10}\u00a0s`;
  if (seconds < 3570) return `${Math.round(seconds / 60)}\u00a0min`;
  return duration(Math.round(seconds / 300) * 300);
}

export function when(timestamp: number, now = new Date()): string {
  const date = new Date(timestamp);
  const midnight = (d: Date) => new Date(d.getFullYear(), d.getMonth(), d.getDate()).getTime();
  const days = Math.round((midnight(now) - midnight(date)) / 86_400_000);
  const time = date.toLocaleTimeString("fr-FR", { hour: "2-digit", minute: "2-digit" });
  if (days <= 0) return `aujourd’hui à ${time}`;
  if (days === 1) return `hier à ${time}`;
  return `il y a ${days} jours`;
}

export const REASONS: Record<Reason, string> = {
  locked: "ouvert par un autre programme",
  accessDenied: "accès refusé",
  vanished: "supprimé entre-temps",
  cloudUnavailable: "resté dans le cloud, téléchargement impossible",
  other: "lecture impossible",
};

const FAILURES: Record<string, string> = {
  empty: "Il n’y a aucun fichier à sauvegarder dans cette sélection.",
  alreadyExists: "Une archive porte déjà ce nom dans ce dossier. Choisissez-en un autre.",
  diskFull: "Le disque de destination est plein. L’archive incomplète a été supprimée.",
  write: "Impossible d’écrire dans le dossier de destination.",
  corrupt: "L’archive relue ne correspond pas aux fichiers d’origine. Elle a été supprimée.",
  notAFolder: "Ce dossier est introuvable.",
  systemFolder: "Ce dossier contient Windows ou en fait partie : il ne peut pas être sauvegardé.",
  busy: "Une sauvegarde est déjà en cours.",
  settings: "Vos préférences n’ont pas pu être enregistrées.",
  reveal: "Impossible d’ouvrir l’Explorateur à cet endroit.",
};

export function failure({ kind, detail }: Failure): string {
  const known = FAILURES[kind];
  if (!known) return `Une erreur inattendue est survenue : ${detail}`;
  return kind === "write" ? `${known} (${detail})` : known;
}
