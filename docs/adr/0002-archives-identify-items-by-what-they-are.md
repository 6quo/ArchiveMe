# Archives identify items by what they are

An archive is often restored on another computer, or after Windows was reinstalled: the user name, the drive or the place of Documents (which OneDrive moves) may have changed. The paths recorded at backup time then lead nowhere, or to someone else's profile.

The manifest therefore records the identity of each item next to its original path: the identifier of a preset, or for a custom folder its path and its path inside the person's profile. A restore looks up where that item belongs on the current computer, and asks when a custom folder has no place there.

- **Rewriting the user name in paths** was rejected: it misses moved folders, and cannot tell a preset from a folder that happened to have the same path.
- **Recording labels** was rejected: labels are French text shown to people, and may be reworded.

Consequences:

- Preset identifiers are part of the archive format. They are never renamed or reused, even when a preset is removed.
- What a preset covers may still change: Firefox was first saved without the file that names its profile. The end of the original path tells what was saved, and an archive whose preset covered something else goes to a separate folder.
- Changes to the manifest are additive. Its `format` number is raised only when an older ArchiveMe could misread it.
- Archives made before this decision carry no `format` and no identities. They can only be restored to a separate folder.
