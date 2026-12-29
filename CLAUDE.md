# ArchiveMe

Windows backup app: Rust core, Tauri 2 shell, framework-free TypeScript UI in French.

- `crates/core`: all backup logic, no UI dependency. Behaviour changes start here, with a test in `crates/core/tests`.
- `src-tauri`: thin commands over the core. `src/api.ts` mirrors `src-tauri/src/commands.rs`; change both together.
- `src`: the interface. `backup.ts` and `restore.ts` are the two tabs; what they share is in `items.ts`, `job.ts` (progress, reports, closing), `dom.ts` and `format.ts`. Colours are tokens in `src/style.css`, defined for both themes.
- `hta/`: version 1, kept for reference. Do not modify.

A backup must never look more successful than it was: anything not saved goes in `Report::issues` and is shown. The same goes for a restore and `restore::Report`, which never replaces a file unless asked to. Replaced files go through `recycle::RecycleBin`; deleting one for good must be announced in the review first. The files of an application data item are never restored one by one: `exchange.rs` replaces them as a whole.
Names read from an archive are untrusted: only `extract.rs` turns them into paths.

## Commands

- `npm run tauri dev`: run the app
- `npm run test:core`, `npm run test:ui`, `npm run test:app`: Rust tests, interface in Edge with a scripted backend, real executable on a throwaway profile
- `cargo test -p archiveme-core -- --ignored`: moves a file and a folder to the real Recycle Bin and back; run it only when asked to

## Agent skills

### Issue tracker

Issues live in GitHub Issues on `6quo/ArchiveMe`, through the `gh` CLI. See `docs/agents/issue-tracker.md`.

### Triage labels

The five default labels, unchanged. See `docs/agents/triage-labels.md`.

### Domain docs

Single-context: `GLOSSARY.md` and `docs/adr/` at the repo root. See `docs/agents/domain.md`.
