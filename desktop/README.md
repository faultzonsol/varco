# Varco desktop applications

Use Start in a staged [Varco session](../os/ROADMAP.md#run-and-verify). To run on a Linux development desktop, install the [native dependencies](../README.md#build), then build the apps together. The programs use PATH to launch one another.

```sh
cargo build --locked -p varco-files -p varco-notepad -p varco-viewer -p varco-monitor -p varco-mail
export PATH="$PWD/target/debug:$PATH"
varco-notepad
```

| Application | Getting started |
| --- | --- |
| Notepad | Super+N shows the quick notes and puts them away. Ctrl+N opens a new text, Ctrl+O a file. See [Notepad](#notepad). |
| Files | Super+E opens the home folder. Right-click for what can be done with an item. See [Files](#files). |
| Viewer | Open a picture, a PDF, a sound or a video from Files, or run `varco-viewer FILE`. See [Viewer](#viewer). |
| Monitor | Ctrl+Shift+Escape shows processor, memory, disk and network over the last minutes, and the programs using them. Switch between programs and single processes, search by name or PID, sort by any column, pause, and end one: it is asked to close first and forced only if it does not. |
| Mail | Open Mail from Start or run `varco-mail`. Enter the incoming IMAP and outgoing SMTP settings from your provider. |
| Terminal | Super+Enter. Tabs, search in what scrolled away, links with Ctrl+click, and a context menu. `varco-terminal --directory FOLDER` starts in a folder and `-e COMMAND` runs a program. |

## The session

`varco-panel` is the desktop: one process with the panel and the background of every display, Start, quick settings,
notifications and the calendar. A second one in the same session refuses to start. Applications and the lock screen are
programs of their own.

| To | Mouse | Keys |
| --- | --- | --- |
| Find an app, a file, a page of Settings, a sum | Start | Super+Space |
| Keep an app in the panel, take it away | right click on it | Ctrl+P in Start, then Super+1 to 9 |
| Sound, network, Bluetooth, brightness, dark mode | the icons beside the clock | Super+A |
| Read what arrived, answer it, see the month | the clock | Super+V |
| Lock, log out, suspend, restart, shut down | the last button of quick settings or Start | Super+Shift+E |

A notification shows for some seconds with the buttons its app gave it, then waits in the list until it is read. **Do not disturb**
sends it to the list at once; urgent ones still show. The list lasts as long as the session.

The panel answers `org.freedesktop.Notifications`, and the light or dark choice through `org.freedesktop.portal.Settings`,
so that open windows follow it. Sound, network, Bluetooth and power come from [`varco-system`](system). A control
whose service is not there is not shown.

The lock screen uses the compositor's session lock: if it fails, the screen stays locked. Its password is
not the one of the account and is kept as an Argon2 hash in `lock.json`, beside the preferences. Without one any key opens
the screen, and it does not lock by itself.

## Files

The side has the home, the folders that `user-dirs.dirs` names (or Desktop, Documents, Downloads, Pictures, Music and
Videos) as far as they exist, the folders you pin, the disks and the trash. The path at the top is made of folders to
click. Click beside them, or press Ctrl+L, to type a path. The list follows changes made by other programs.

| To | Keys |
| --- | --- |
| Open, look inside without opening | Enter, Space |
| Find a name by its first letters, search here and below | type it, Ctrl+F |
| Select more | Ctrl+click, Shift+click, Shift+arrows, Ctrl+A, or draw a rectangle from an empty place |
| Copy, cut, paste, duplicate | Ctrl+C, Ctrl+X, Ctrl+V, Ctrl+D |
| Rename, new folder, new text file | F2, Ctrl+Shift+N, Ctrl+Alt+N |
| Move to the trash, delete for good | Delete, Shift+Delete |
| Extract an archive here, compress what is selected | Ctrl+Shift+E, Ctrl+Shift+A |
| Undo the last change | Ctrl+Z |
| Back, forward, the folder above, home | Alt+Left, Alt+Right, Alt+Up or Backspace, Alt+Home |
| List, grid with small pictures, hidden files | Ctrl+1, Ctrl+2, Ctrl+H |
| Edit in Notepad, open Terminal here, copy the path | Ctrl+E, Ctrl+T, Ctrl+Shift+C |
| Menu | right click, Shift+F10 |

Drag items onto a folder, a place at the side or the path to move them. Between two disks they are copied, and so is what
comes from another window. Ctrl copies and Shift moves in every case. Files on the clipboard are the text of their
paths, so they can be pasted in a terminal too.

What the operations promise, tested in [`crates/documents/tests/files.rs`](../crates/documents/tests/files.rs):

- Nothing is overwritten. When a name is taken, Files asks. What you replace goes to the trash.
- Two folders with one name can be merged, at every depth. What was only in one of them stays, and Undo parts them again.
- A copy is made under a hidden name beside its destination and gets its own name in one step, once it is whole. One that
  fails or is stopped leaves nothing behind.
- Between two disks the original is removed last, file by file, and only while it is still what was copied.
- Links are copied, moved and deleted as links. What they point to is not touched.
- The trash is the one [Linux desktops share](https://specifications.freedesktop.org/trash-spec/latest/), one on each disk.
  A disk where it cannot be made says so, and deletes only with Shift+Delete.

Copies keep permissions, times and `user.` attributes. They do not keep owners, access lists or holes in sparse files.
Files does not search inside files, or connect to other computers.

Enter on an archive shows what is in it, and Enter again takes it out beside it. It reads zip, tar and single files, plain or
compressed with gzip, bzip2, xz or zstd, and it makes zip files. An archive is not trusted, as tested in
[`crates/documents/tests/archive.rs`](../crates/documents/tests/archive.rs): nothing lands outside the new folder, through a
path or a link, nothing that is there is replaced, and one that is damaged, too large for the disk or stopped leaves nothing
behind. What was not safe to create is left out, and Files says how many. It does not open archives with a password.

Another program can ask for a file with a window of Files, as Notepad does:
`varco-files --choose-file | --choose-files | --choose-folder | --choose-save NAME [-- FOLDER]` writes the paths on its
standard output, each followed by a NUL, or nothing if the person cancels. `varco_documents::choose` wraps it.

## Notepad

Quick notes save themselves while you write, in `$XDG_DATA_HOME/varco/floating-notes.md` (normally
`~/.local/share/varco/floating-notes.md`).

Files open in tabs. Ctrl+S saves, Ctrl+Shift+S saves elsewhere, Ctrl+W closes, Ctrl+Tab goes to the next tab, Ctrl+F finds,
Ctrl+H replaces and Ctrl+G goes to a line. Ctrl+Plus, Ctrl+Minus and Ctrl+0 change the size of the text. Markdown, tables and Jupyter
notebooks can be read formatted (Ctrl+P), also beside the text (Ctrl+Shift+P). Notebook cells are never run.
Ctrl+Shift+D shows what changed since the last save.

What is not saved yet is kept as a draft in `~/.local/share/varco/drafts` and offered again after a crash. One you do not
want goes to the trash. If another
program changes an open file, Notepad shows the new text, or asks when there is unsaved text of yours. If you save yours,
the other version goes to the trash.

A file must be UTF-8, up to 2 MiB and 50,000 lines, with one kind of line ending. Others are refused rather than changed.
Quick notes may be longer.

## Viewer

The arrows go to the other pictures of the folder. Use the wheel, + and - to zoom, drag to move, 0 to fit the window, 1 for
the actual size, R to turn (only on the screen, the file stays as it is). F11 is full screen. Delete moves the file to the
trash and shows the next one, with Undo.

A PDF scrolls from page to page. Ctrl+wheel zooms and Ctrl+G goes to a page. Drag over its text to
select it, or double-click a word, and Ctrl+C copies it. Ctrl+F finds words, Enter and Shift+Enter go to the next and to the
one before. A scanned page has text only if the file has it.

For sound and video, Space plays and pauses, Left and Right go ten seconds back and on, Up and Down change the volume and M
mutes. Music goes on with the next file of the folder. Both need FFmpeg. Ctrl+Left and Ctrl+Right change file in every case.

## Mail

Enter your email address and mailbox password (or an app password issued by your provider).
Use your provider’s IMAP host with implicit TLS, normally port 993. For SMTP, choose
port 465 for implicit TLS or 587 for required STARTTLS. Mail uses your address as
the username unless you enter another one. Settings and passwords last for this session only.

Refresh loads the newest messages from INBOX. Search filters the current page by sender or subject.
Open a message to read its text, reply, change read status or star it. Compose sends plain text through SMTP.
Providers that require an OAuth sign-in without an app password are unsupported.

## Sharing code with Brains

The Rust workspace in `brainscodes/apps` pins the shared Varco packages to one Git revision.
To test local changes use Cargo path overrides in that workspace. UI bindings stay in the host toolkit.
Run `cargo test --locked --workspace` in the Brains workspace after updating the pin and lockfile.

| Varco package | Responsibility |
| --- | --- |
| [varco-engine](../crates/engine) | Embedded browser, tab events and rendered frames |
| [varco-player](../crates/player) | FFmpeg decoding and playback timing for web and native media |
| [varco-documents](../crates/documents) | Note storage, file types, table and notebook parsing, comparisons and optional PDF pages |
| [varco-metrics](../crates/metrics) | Process monitor history and display units |
| [varco-chat-core](../crates/chat) | Conversation list, open conversation, unread state and drafts for chat windows |
| [varco-mail-core](../crates/mail) | IMAP inbox, MIME decoding and SMTP submission |

The OS apps other than the browser build without Servo. The Brains desktop always embeds Varco.
