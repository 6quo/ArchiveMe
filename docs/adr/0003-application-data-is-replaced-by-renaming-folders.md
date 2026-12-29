# Application data is replaced by renaming whole folders

A browser profile or an editor's settings are only valid as a set. Replacing them file by file leaves a mixture whenever a restore is cancelled, fails or meets an open file.

A restore therefore writes the archive's data to a temporary folder next to its target, renames the current folder to `<name> (avant restauration)`, renames the new one into place, and only then sends the old one to the Recycle Bin.

- **Recycling the current data first** was rejected: the bin can be slow or refuse, and the application would have no data in the meantime.
- **Merging, or replacing only what differs,** was rejected: it is the mixture this avoids.

Consequences:

- The disk needs room for both versions at once. The space check counts it.
- An application counts as open when one of its files is in use or its folder cannot be renamed. The restore then waits for the person, who closes it or skips it; ArchiveMe never closes a program, which could lose unsaved work. It asks before copying anything, and again before the exchange if the application was opened meanwhile, without copying twice.
- If ArchiveMe is killed between the two renames, the target is missing and the old data waits, whole, in `<name> (avant restauration)`. ArchiveMe does not look for it by itself.
- If the old data can no longer go to the bin nor come back whole, it stays in that folder and the report says where.
- The manifest records `origin`, a digest of the Windows account and installation, because Chrome's passwords cannot be read elsewhere. Archives without it are treated as coming from elsewhere.
