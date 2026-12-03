# Installing Cutframe on a Mac

Cutframe for macOS is a free download from the
[Releases](https://github.com/emicon123/cutframe/releases/latest) page. It is not notarized by
Apple (the project has no paid Apple Developer account, ADR-0010), so macOS asks you to allow it
once, on the first launch. After that it starts like any other app and updates itself.

## Requirements

- **A Mac with Apple Silicon** (M1 or later). Intel Macs are not supported: the download does not
  run on them. To check, open  → *About This Mac*: the *Chip* line must say *Apple M…*.
- **macOS 13 (Ventura) or later, with updates installed** (*System Settings → General → Software
  Update*). The editor's interface needs the Safari/WebKit version that macOS 13 receives through
  updates; an un-updated macOS 13.0 shows the interface wrongly.

## Install

1. Download `Cutframe_<version>_aarch64.dmg` from the
   [latest release](https://github.com/emicon123/cutframe/releases/latest) (under *Assets*).
   The other files there are the Windows installer and the files the automatic update uses.
2. Open the `.dmg` and **drag Cutframe to the Applications folder** in that window.
3. Eject the disk image (the ⏏ button next to *Cutframe* in the Finder sidebar).

**Never start Cutframe from the disk image or from Downloads.** macOS then runs it from a hidden,
read-only copy ("App Translocation"), and that copy can never update itself: the update prompt
reports that Cutframe cannot replace itself. Start it from Applications.

Where to install:

- `/Applications` (the *Applications* folder in the Finder sidebar), as a user who is an
  administrator of the Mac: the usual place.
- `~/Applications` (an *Applications* folder inside your home folder; create it if it is missing)
  if you are not an administrator. Updates then never ask for a password.

## First launch: allow the app once

Open Cutframe from Applications. macOS says that it cannot check the app for malicious software
("Apple could not verify …") and offers only *Done* or *Move to Trash*. Choose **Done**, then:

1. Open **System Settings → Privacy & Security**.
2. Scroll down to the *Security* section. It shows *"Cutframe" was blocked to protect your Mac*.
   Click **Open Anyway** (this button stays there for about an hour after the blocked launch).
3. Confirm with your password or Touch ID, then click **Open Anyway** again in the dialog.

From macOS 15 (Sequoia) on, Control-click → *Open* no longer skips this check; use the steps above.

**Alternative (Terminal):** remove the download's quarantine flag, then open the app normally:

```sh
xattr -dr com.apple.quarantine /Applications/Cutframe.app
```

(Use `~/Applications/Cutframe.app` if you installed it there.)

If macOS says Cutframe **"is damaged and can't be opened"**, the download is incomplete or was
changed. Delete it, download the `.dmg` again and repeat the steps; do not try to work around this
message.

## Updates

Cutframe checks for a new version when it starts. When one exists, it shows the release notes and
downloads the update in the background. **Restart to update** then replaces the app in its folder
and starts the new version; your projects, settings and recent files stay where they are (in your
user Library, not inside the app).

- Every update is verified with the project's update signature before it is installed. A file that
  does not match is rejected and nothing changes.
- Updates do not need *Open Anyway* again: the updated app is not quarantined.
- If Cutframe is in a folder you cannot change (for example `/Applications` on a Mac where you are
  not an administrator), macOS asks for an administrator's password during the update. To avoid
  that, install into `~/Applications`.
- If the update prompt says that Cutframe cannot replace itself, it was started from the disk
  image or from Downloads: quit it, drag it to Applications, start it from there and update again.

## Uninstall

Drag `Cutframe.app` from Applications to the Trash. Settings and caches stay in
`~/Library/Application Support/app.cutframe.editor` and `~/Library/Caches/app.cutframe.editor`;
delete those folders too to remove everything.
