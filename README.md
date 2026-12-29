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

One folder per selected item, plus `archiveme.json`, which records what each one is, where it came from and what could not be saved.

Earlier ArchiveMe backups found in the destination folder are left out, so backups do not contain each other. So are the unfinished files of a restore that was cut short, and application data that a restore replaced but could not remove.

## Restoring

The Restaurer tab opens an archive, lets you tick items and puts them back:

- **Where they belong**, by default. Documents, the desktop and other personal files go to the folders of the current person, even under another user name or when OneDrive has moved them. A folder you had added goes to the same place in your profile, or back to its drive. If that place cannot exist on this computer, you choose another or leave the folder out. You can change the place of any added folder, before the check or after it.
- **In a separate folder**, on the desktop unless you choose another place. The hosts file can only go there.

Before writing anything, ArchiveMe reads the files back, compares them with yours by content, and shows where each item will go and how many files are missing, identical or different. When some differ, you choose once for all of them:

- **Keep mine**, selected beforehand: your files stay as they are.
- **Replace** with those of the archive: yours go to the Recycle Bin. You are told beforehand which ones it cannot take, because replacing those is final.
- **Keep both**: the archive's version is added next to yours, as `letter (archive du 2026-12-25).txt`.

The data of an application (browser, editor, Outlook...) only makes sense as a whole, so it is never mixed. When the application already has data, you choose for each one, and for each installed version, to keep yours or to replace it entirely:

- The archive's data is fully written next to yours before anything moves. If the restore stops or fails, yours is still there, whole.
- Yours then goes to the Recycle Bin as one folder, such as `User Data (avant restauration)`. If the bin cannot take it, you are told before anything is replaced, because it is final.
- You are warned when the backup of that application is incomplete, because files could not be read or because you had excluded some.
- When the application is open, the restore pauses and names it. Close it and try again, or skip it: its data is then left alone and the report says so. ArchiveMe never closes a program itself.

Apart from application data that you choose to replace, files that are not in the archive are never removed. Nothing is ever restored to Windows, installed programs or automatic startup, and two items can never go to the same place or inside each other.

Restore only archives you trust: a restored file can change how your programs behave. Archives are ordinary ZIP files, so Windows can extract them too.

## Important notes

- The archive is **not encrypted**. It may contain browser profiles and password databases: keep it somewhere safe.
- Files held open by another program cannot be read. Close browsers and Outlook first for a complete backup.
- Chrome ties saved passwords to the Windows account, so they may not be readable after a restore on another computer or account. ArchiveMe warns you when it cannot tell that the archive comes from this one.
- This is not an incremental backup: each archive is complete.

## Requirements

Windows 11, or Windows 10 with the [WebView2 runtime](https://developer.microsoft.com/microsoft-edge/webview2/). 7-Zip is no longer needed.

## Development

Needs [Rust](https://rustup.rs), Node.js and the Visual Studio C++ build tools.

```powershell
npm install
npm run tauri dev      # run
npm run installer      # installer in target/release/bundle/nsis, without your user name
npm run test:core      # Rust tests
npm run test:ui        # Playwright: interface, scripted backend
npm run test:app       # Playwright: real application, throwaway profile
```

The Playwright tests use the Edge already installed with Windows. Architecture decisions are in [docs/adr](docs/adr), and version 1 is kept in [hta](hta).
