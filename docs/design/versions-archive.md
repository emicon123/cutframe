# Design: project versions and collecting a project's files

- **Status:** Implemented (task 0800). The code decides where it differs.
- **Features:** F3.59, F3.60
- **Builds on:** ADR-0002, `project-lifecycle.md`, `autosave-recovery.md`, `media-import.md` §6.6,
  `performance.md` §3 (jobs)

## 1. Goal and non-goals

The user can go back to an earlier state of a project, and can put a finished project with all its
files into one folder that opens on another computer.

Not in scope: comparing or merging versions, versions inside the archive, a compressed archive,
leaving out unused media, transcoding or trimming the media.

## 2. User flow

| Action | Behaviour | Undo |
|---|---|---|
| File → Project versions… | dialog: keep the project as it is now under a name; list of versions, newest first, with Restore and Delete | — |
| Restore | the project becomes that version, the dialog closes, a toast says that Undo goes back | one step (`restoreVersion`) |
| Delete | asks once in the row, then deletes for good | no |
| File → Collect project files… | folder picker → background job with progress and Cancel in the tasks menu → toast with *Show in folder* | not an edit |

## 3. Versions

### 3.1 Where they live

`<app data>/versions/<project id>/<version id>.json`: an envelope
`{ envelopeVersion: 1, version: { id, kind, name, createdAtMs, duration }, project }`, where
`project` is exactly what a save writes. It is read with the normal load pipeline, so older versions
are migrated and validated like files.

| Alternative | Why not |
|---|---|
| inside the `.cutframe` file | every save and autosave would write all versions; a schema change |
| a folder next to the project | clutter in the user's folders, lost on rename or Save As |
| one file per project with all versions | rewriting megabytes for each new version |

The key is the project id: versions survive renaming and moving the file and exist for a project that
was never saved. Copies made with Save As share them; *Duplicate* on the home screen gives a new id
and starts empty. Versions stay on the computer they were made on.

### 3.2 Which are kept

| Kind | Made by | Kept |
|---|---|---|
| `manual` | the user, with a name (1 to 100 characters) | until deleted |
| `auto` | a save, when the newest version is at least 10 minutes old and the project differs from it | newest 20 of `auto` and `beforeRestore` together |
| `beforeRestore` | a restore, for the state it replaces, unless a version with that state exists | as above |

Autosave (`autosave-recovery.md`) is separate: it protects unsaved work after a crash, one file per
session, deleted by a save. It never makes a version. A version that cannot be written after a save is
only logged, since the save itself succeeded. When the state before a restore cannot be kept, the
restore does not happen.

### 3.3 Restoring

`RestoreVersion` is an ordinary command on the whole project: it swaps the project for the version
and back. So a restore keeps the history, needs no question about unsaved changes, and leaves the file
alone until the next save. Media (same id and content) and LUTs (same id) keep the path they have now:
files relinked since the version was made are not lost again. Afterwards the media check and the
preview job run, as after opening. LUTs of the version are added to the LUT store, never replaced, so
undo finds the old ones.

If the restored project does not have the compound that is open, its parent opens (as with undo).

## 4. Collecting files

```text
<chosen folder>/<project name>/        " (2)", " (3)" when taken; never writes into an existing one
    <project name>.cutframe
    media/   every media file of the project, once each; same names get " (2)"
    luts/    imported LUTs
    fonts/   imported fonts the titles use
```

- `start_archive(folder)` takes the committed project of that moment, unsaved edits included.
- `JobKind::Archive`, stage `copyingFiles`, own below-normal thread, one at a time (`busy`). Copies
  in 4 MiB pieces, checks for a cancel after each, and keeps the modification time (the media check
  compares it before it reads a file).
- Free space is checked first (`diskFull`).
- The project file is written last. Cancel or failure deletes the new folder, so a folder with a
  project file is complete.
- A file that is not there does not stop the job: its asset keeps the old path and its name is in
  `archive-report.missing`.
- Paths: the archived project gets absolute paths into the archive and, as with every save, relative
  ones; opening tries the relative ones first (ADR-0002 §7). That is all it takes to open elsewhere,
  also from Windows on macOS.
- The archived project keeps its id, so on the same computer it shares the versions.
- `revealExportedFile` accepts the archived project file.

### 4.3 Fonts

Fonts belong to the app, not to the project (ADR-0009 §6), and a missing one changes how titles look.
So `open_project` looks for `fonts/` beside the project file: when a family that a title uses is not
in the library, the fonts there are imported as if the user had picked them. System fonts are not
collected: their licences do not allow it in general. A title that uses one shows the missing-font
badge on a computer without it.

## 5. IPC

Commands: `list_project_versions`, `create_project_version(name)`, `restore_project_version(id)`,
`delete_project_version(id)`, `start_archive(folder)`. Event: `archive-report { jobId, path, missing }`
before `job-finished`. New keys: `HistoryLabel::restoreVersion`, `JobKind::archive`,
`JobStage::copyingFiles`. No project schema change.

```mermaid
sequenceDiagram
  participant UI
  participant C as commands
  participant J as archive job
  participant D as new folder
  UI->>C: start_archive(folder)
  C-->>UI: job id
  J->>D: create, check free space
  loop every file
    J->>D: copy in pieces
    J-->>UI: job-progress
  end
  J->>D: write the project file (last)
  J-->>UI: archive-report, job-finished
  Note over J,D: cancel or failure deletes the folder
```

## 6. Tests

- **app-core:** restore, undo, redo; another project's version is refused; relinked media keeps its
  path.
- **src-tauri:** versions: round trip, names, the 10-minute rule, the cap, broken files. Archive: opens
  from another folder after the originals are gone, equal names, a file used twice, missing files,
  busy, failure and cancel, fonts.
- **Vitest:** the dialog and the archive toasts. **E2E:** `27-versions-archive`.
