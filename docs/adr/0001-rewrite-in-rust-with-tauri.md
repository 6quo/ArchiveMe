# Rewrite in Rust with Tauri 2

Version 1 was an HTML Application: VBScript and the Internet Explorer engine driving 7-Zip. Microsoft has deprecated VBScript and is removing it from Windows, HTA files are widely blocked as a malware vector, and running 7-Zip synchronously froze the window and hid its errors.

Version 2 is a Rust core that writes ZIP files itself, behind a Tauri 2 window.

- **Rust over Python**: backups are bound by disk and compression, which Rust runs on every core, and the result is one small executable with no runtime or 7-Zip to install.
- **Tauri over a native toolkit**: WebView2 ships with Windows 11, and Playwright can drive both the interface and the real application.
- **ZIP stays the format**: Windows opens it without ArchiveMe. A backup that needs its own tool to be restored is a weaker backup.

Consequence: the core must stay free of Tauri types, so that backup behaviour is testable without a window.
