# ArchiveMe

Windows backup app: Rust core, Tauri 2 shell, framework-free TypeScript UI in French.

- `crates/core`: all backup logic, no UI dependency. Behaviour changes start here, with a test in `crates/core/tests/backup.rs`.
- `src-tauri`: thin commands over the core. `src/api.ts` mirrors `src-tauri/src/commands.rs`; change both together.
- `src`: the interface. Colours are tokens in `src/style.css`, defined for both themes.
- `hta/`: version 1, kept for reference. Do not modify.

A backup must never look more successful than it was: anything not saved goes in `Report::issues` and is shown.

## Commands

- `npm run tauri dev`: run the app
- `npm run test:core`, `npm run test:ui`, `npm run test:app`: Rust tests, interface in Edge with a scripted backend, real executable on a throwaway profile

## Agent skills

### Issue tracker

Issues live in GitHub Issues on `6quo/ArchiveMe`, through the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default labels, unchanged. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
