# ArchiveMe

ArchiveMe is a Windows backup application. Tick the folders and application data you care about, and it writes them to a standard ZIP archive, then reads the whole archive back to check it.

The interface is in French, with light and dark themes.

## Features

- Presets for common folders and application data: Documents, Desktop, browsers, VS Code, PyCharm, Git, Outlook, KeePass and more. Only those present on the computer are offered, each with its size.
- Any other folder you add
- Exclusions by name, with `*` and `?`
- Archive size and duration estimated by compressing a sample of your files
- Compression on all processor cores; photos, videos and other already compressed files are stored as they are
- Real progress, and cancellation at any time without leftovers
- A report that names every file that could not be saved, and why
- Choices remembered between launches

## What is in the archive

One folder per selected item, plus `archiveme.json`, which records where each one came from and what could not be saved. To restore, extract the archive with Windows and copy the folders back.

Earlier ArchiveMe backups found in the destination folder are left out, so backups do not contain each other.

## Important notes

- The archive is **not encrypted**. It may contain browser profiles and password databases: keep it somewhere safe.
- Files held open by another program cannot be read. Close browsers and Outlook first for a complete backup.
- Chrome ties saved passwords to the Windows account, so they may not be readable after a restore on another computer.
- This is not an incremental backup: each archive is complete.

## Requirements

Windows 11, or Windows 10 with the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/). 7-Zip is no longer needed.

## Development

Needs [Rust](https://rustup.rs), Node.js and the Visual Studio C++ build tools.

```powershell
npm install
npm run tauri dev      # run
npm run tauri build    # installer in target/release/bundle/nsis
npm run test:core      # Rust tests
npm run test:ui        # Playwright: interface, scripted backend
npm run test:app       # Playwright: real application, throwaway profile
```

The Playwright tests use the Edge already installed with Windows. Architecture decisions are in [docs/adr](docs/adr), and version 1 is kept in [hta](hta).
