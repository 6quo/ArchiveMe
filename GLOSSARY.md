# ArchiveMe

Backs up a person's folders and application data to a ZIP archive, and puts them back. The interface is in French; its wording is given in parentheses.

## Language

### Backing up

**Item** (élément):
One thing a person ticks or adds: a **Preset** or a **Custom folder**. Backups and restores are chosen item by item.
_Avoid_: Source, entry

**Preset** (préréglage):
An **Item** ArchiveMe knows by itself, identified by what it is (Documents, Firefox) rather than by where it is.

**Custom folder** (vos dossiers):
An **Item** the person added by choosing a folder. It is identified only by its path.

**Documents item**:
An **Item** whose files stand alone, so each can be restored independently of the others.

**Application data item** (données d'application):
An **Item** whose files only make sense together, such as a browser profile. It is always replaced or kept as a whole.

**Archive** (archive):
A ZIP file produced by one backup, which says which **Items** it holds and where they came from.
_Avoid_: Backup file, zip

**Unsaved file** (élément non sauvegardé):
A file that belonged to a selected **Item** but could not be read. An **Archive** with unsaved files is incomplete.

### Restoring

**Restore** (restauration):
Putting chosen **Items** of an **Archive** back, either in their **Home location** or in a **Separate folder**.
_Avoid_: Extract, import

**Home location** (emplacement d'origine):
Where an **Item** belongs on the current computer, for the current person. It can differ from the path it was backed up from.
_Avoid_: Original path

**Separate folder** (dossier à part):
A folder chosen for one **Restore**, away from every **Home location**, where nothing existing can be affected.

**Conflict** (fichier différent):
A file present both in the **Archive** and on the computer with different contents. Identical files are not conflicts.

**Protected location** (emplacement protégé):
A place a **Restore** never writes to, whatever the **Archive** asks: Windows, installed programs and automatic startup.
