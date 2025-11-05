# ArchiveMe

ArchiveMe is a simple Windows backup application that creates compressed ZIP archives of important folders and application data. It provides an easy-to-use graphical interface with support for dark mode and preset folder selections.

## Features

- Select from common folders and application data presets (Documents, Desktop, VSCode, browser profiles, Git config, etc.)
- Add custom folders to include in the backup
- Estimate total backup size and required disk space before compression
- Monitor backup progress with detailed status updates
- Lightweight and fast ZIP compression via 7-Zip
- Supports dark mode for better usability in low light

## Usage

1. Launch the application.
2. Choose the folders you want to back up by selecting presets or adding custom paths.
3. (Optional) Change the backup archive name or use the default timestamped one.
4. Select the compression level based on your preference for size vs. speed.
5. Click the backup button to start creating the ZIP archive.
6. The progress bar and status will update during the backup process.
7. When completed successfully, the backup archive will be saved to the selected destination folder.

## Important Notes

- The backup archive created by ArchiveMe is **not encrypted**. If you need to secure your backups with encryption, please use additional tools or methods.
- The application ensures folder paths are safe and warns against adding system or restricted locations.
- Ensure you have enough free disk space for the estimated backup size.

## Requirements

- Windows operating system
- 7-Zip must be installed and available at the default path for compression commands to work

## Disclaimer

ArchiveMe is designed for ease of use and efficiency but does not provide encryption or advanced backup features. Use it as a convenient tool for compressing important data, and consider other solutions for encrypted or incremental backups.
