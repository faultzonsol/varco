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
| [My Apps](#my-apps) | Search Flathub and install. Or double-click an AppImage in Files, or drag it to Applications in the sidebar. |
| [Settings](#settings) | Super+I. |
| Viewer | Open a picture, a PDF, a sound or a video from Files, or run `varco-viewer FILE`. See [Viewer](#viewer). |
| Monitor | Ctrl+Shift+Escape shows processor, memory, disk and network over the last minutes, and the programs using them, by the names Start has for them. Switch between programs and single processes, search by name or PID, sort by any column, pause, and end one: it is asked to close first and forced only if it does not. |
| Mail | Open Mail from Start or run `varco-mail`. An address and a password are enough for most providers. |
| Terminal | Super+Enter. Tabs, search in what scrolled away, links with Ctrl+click, and a context menu. `varco-terminal --directory FOLDER` starts in a folder and `-e COMMAND` runs a program. |
| [Chat](chat/README.md) | Telegram conversations. |

Ctrl+W closes the window, or the tab in front, and Ctrl+F searches. In Terminal the shell has those keys, and Varco takes them
with Shift. An application opens again as large as its window was left, unless it was in half of the display or filled it.

## The session

`varco-panel` is the desktop: one process with the panel and the background of every display, Start, quick settings,
notifications and the calendar. A second one in the same session refuses to start. Applications and the lock screen are
programs of their own.

The panel and the background follow a change of the display's resolution, as when the window of a virtual machine is resized. What
is open from the panel closes then.

| To | Mouse | Keys |
| --- | --- | --- |
| Find an app, a file, a page of Settings, a sum, take a screenshot | Start, the arch at the end of the panel | Super+Space |
| Keep an app in the panel, take it away | right click on it | Ctrl+P in Start, then Super+1 to 9 |
| Go to one of several windows of an app | its icon, then the window | Alt+Tab |
| Close a window from the panel | the cross in that list, or the middle button | Delete in that list |
| Sound, brightness, network, Bluetooth, do not disturb, dark mode | the icons beside the clock | Super+A |
| Read what arrived, answer it, see the month | the clock | Super+V |
| Open a file of the desktop | double click | Super+D, then the arrows or a letter, Enter |
| Lock, log out, suspend, restart, shut down | the last button of quick settings or Start | Super+Shift+E or Ctrl+Alt+Delete, then L, O, S, R or D |

An app has one icon in the panel for all its windows. A line under it says that one of them is in front, a dot that it is open, and
a pale icon that its windows are put away. When there are too many for the panel, the last place opens the others.

A notification shows for some seconds with the buttons its app gave it, then waits in the list until it is read. **Do not disturb**
sends it to the list at once; urgent ones still show. The list lasts as long as the session.

The panel answers `org.freedesktop.Notifications`, and the light or dark choice through `org.freedesktop.portal.Settings`,
so that open windows follow it. Sound, network, Bluetooth and power come from [`varco-system`](system). A control
whose service is not there is not shown.

The background of a new session is a picture with a light and a dark version, which goes with the colours of the desktop. Four
other pictures and two plain colours are in Settings. The names of the files on the desktop are dark or white by what is under each.

The lock screen has the same background under a veil, light or dark as the desktop. It uses the compositor's session lock: if it fails, the screen stays locked. Its password is
not the one of the account and is kept as an Argon2 hash in `lock.json`, beside the preferences. Without one any key opens
the screen, and it does not lock by itself. With one it locks after the minutes in Settings without a key or the mouse,
and before the computer sleeps, by the lid or by the menu: logind waits for it, for five seconds at most and only where polkit runs, as in the image.

The files of the Desktop folder take the keyboard when no window is in front, or after a click on the background.
Shift+F10 or the menu key opens the menu of the chosen one.

A Bluetooth device that wants a code says so in Settings: type the code on a keyboard, compare the number on a phone, or
write the code the device has. BlueZ gives the codes, and only the device that is being paired is answered.

## Files

The side has the home, the folders that `user-dirs.dirs` names (or Desktop, Documents, Downloads, Pictures, Music and
Videos) as far as they exist, the folders you pin, the disks and the trash. At its foot are the number of items and the
free space, or what is selected, and the copies in progress, each with its Stop. In a window narrower than 640 the side is
behind the first button of the bar, and its foot is the last line of `…`.

The bar has back, forward, the path, the search, the list or the grid, and `…` with everything else: what to make, the
order, hidden files, Terminal, a new window. The path is made of folders to click. Click beside them, or press Ctrl+L, to
type one. The heads of the columns change the order too. What can be done with an item is in the menu of the right click.
The list follows changes made by other programs.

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
paths, so they can be pasted in a terminal too. Paste moves only what was cut in Files: any other text that names files,
as one from a web page, copies them.

What the operations promise, tested in [`crates/documents/tests/files.rs`](../crates/documents/tests/files.rs):

- Nothing is overwritten. When a name is taken, Files asks. What you replace goes to the trash.
- Two folders with one name can be merged, at every depth. What was only in one of them stays, and Undo parts them again.
- A copy is made under a hidden name beside its destination and gets its own name in one step, once it is whole. One that
  fails or is stopped leaves nothing behind. If the computer goes off halfway, what is left is shown as “Unfinished copy”,
  to be deleted: nothing is only in there.
- Between two disks the original is removed last, file by file, and only while it is still what was copied.
- Links are copied, moved and deleted as links. What they point to is not touched.
- The trash is the one [Linux desktops share](https://specifications.freedesktop.org/trash-spec/latest/), one on each disk.
  A disk where it cannot be made says so, and deletes only with Shift+Delete.

Copies keep permissions, times and `user.` attributes. They do not keep owners, access lists or holes in sparse files.
Files does not search inside files, or connect to other computers.

A USB stick or a disk that is plugged in appears at the side: a click mounts and opens it, and the button beside it writes
what is left and lets it go. A program downloaded as one file, such as an installer, asks before it starts.
What opens a file is chosen in Settings, on the page Default apps.

Enter on an archive shows what is in it, and Enter again takes it out beside it. It reads zip, tar and single files, plain or
compressed with gzip, bzip2, xz or zstd, and it makes zip files. An archive is not trusted, as tested in
[`crates/documents/tests/archive.rs`](../crates/documents/tests/archive.rs): nothing lands outside the new folder, through a
path or a link, nothing that is there is replaced, and one that is damaged, too large for the disk or stopped leaves nothing
behind. What was not safe to create is left out, and Files says how many. It does not open archives with a password.

Another program can ask for a file with a window of Files, as Notepad does:
`varco-files --choose-file | --choose-files | --choose-folder | --choose-save NAME [-- FOLDER]` writes the paths on its
standard output, each followed by a NUL, or nothing if the person cancels. `varco_documents::choose` wraps it.

## My Apps

Open **My Apps** from Start or click **Applications** in Files. Type a name to search
[Flathub](https://flathub.org) and press **Install**: the app is for you alone and asks no
administrator. *Verified* means that who made the app put it there. Removing an app keeps what
you made with it. Flathub's apps run with the permissions that their page there lists.

For a program that is not on Flathub, choose a local
`.AppImage` file or drop it on the window. Double-clicking an AppImage in Files
opens the same review. Check the name, path and size before dragging the package
to the folder or pressing **Install**. Tab and Enter work too.

![My Apps reviewing a sample AppImage in the temporary live session](../docs/varco-my-apps.png)

Installation leaves the download in place. Press **Open** to start the installed
copy or find it by name in Start. To uninstall, choose **Remove…** in My Apps and
confirm. This deletes the copy and its launcher. The original download and any
files created by the app stay in place.

Only open software from a source you trust. My Apps checks the file format and
compares SHA-256 digests when installing and opening the copy. It cannot verify
the publisher. The app runs with normal desktop permissions and can access
your files, session and available network. It does not use `varco-isolate`.

This version accepts standalone Linux x86-64 type 2 AppImages with a runtime that
supports [extract-and-run](https://docs.appimage.org/user-guide/troubleshooting/fuse.html).
Some apps need extra libraries or a display protocol the VM does not provide.
The [installer](programs/src/appimage.rs) stores copies in `$XDG_DATA_HOME/varco/appimages`
and launchers in `$XDG_DATA_HOME/applications`. The default data directory is
`~/.local/share`. Two downloads with identical contents share one installation.
Versions with different contents are separate installations.

Both kinds are updated one by one, with the system left as it is ([varco-programs](programs)).
An AppImage can name in itself where its new versions are; for one that does not, nobody can tell
whether there is a newer one.

After Varco OS took the place of another Linux with the same home folder, My Apps offers once to
**bring your programs**: it installs those it knows from Flathub and copies their accounts and settings to
where they look for them. Steam uses its games where they are. The old folders are not changed.
What was locked with a key of the old desktop's wallet needs a new sign-in, and the list says which.

## Settings

**Displays** has a map: drag each display to where it stands, and it touches the others without having to
line up with them. Each keeps its size, scale, rotation, refresh rate and, over its cable, its light, also after it was
off. After a change the displays go back by themselves in 15 seconds unless you press Keep. The variable refresh rate
works while something fills the display. Minimizing a window takes it back to the same display.

**Date and time** sets the clock from the network and finds the time zone by the name of a city.
**Default apps** chooses what opens links, mail, pictures, video, music, PDF and text, among the apps that can.

## Notepad

Quick notes save themselves while you write, in `$XDG_DATA_HOME/varco/floating-notes.md` (normally
`~/.local/share/varco/floating-notes.md`).

One file is a title in the bar, and several are tabs in its place, with a dot on what is not saved. In a window narrower
than 560 the others are in a menu under the name. The book opens the three
ways of a text that can be read formatted: write, both, read. `…` has the rest: the recent files, find and replace, wrapping,
the numbers of the lines, the size of the text. Prose is written in a column of 640 in the middle of the window, code and
tables across it. In the lower corner are the line, the column and the words: click there, or press Ctrl+G, to go to a line.

Ctrl+S saves, Ctrl+Shift+S saves elsewhere, Ctrl+W closes, Ctrl+Tab goes to the next tab, Ctrl+F finds,
Ctrl+H replaces. Ctrl+Plus, Ctrl+Minus and Ctrl+0 change the size of the text. Markdown, tables and Jupyter
notebooks can be read formatted (Ctrl+P), also beside the text (Ctrl+Shift+P). Notebook cells are never run.
Ctrl+Shift+D shows what changed since the last save.

What is not saved yet is kept as a draft in `~/.local/share/varco/drafts` and offered again after a crash. One you do not
want goes to the trash. If another
program changes an open file, Notepad shows the new text, or asks when there is unsaved text of yours. If you save yours,
the other version goes to the trash.

A file must be UTF-8, up to 2 MiB and 50,000 lines, with one kind of line ending. Others are refused rather than changed.
Quick notes may be longer.

## Viewer

The bar has the file before and after, the name and which one it is, the size, turn and trash for a picture, the search for a
PDF, and `…` with the rest. The size and the weight of a file are in the tooltip of its name.

The arrows go to the other pictures of the folder. Use the wheel, + and - to zoom, drag to move, 0 to fit the window, 1 for
the actual size, R to turn (only on the screen, the file stays as it is). F11 is full screen. Delete moves the file to the
trash and shows the next one, with Undo.

A PDF scrolls from page to page. Ctrl+wheel zooms and Ctrl+G goes to a page. Drag over its text to
select it, or double-click a word, and Ctrl+C copies it. Ctrl+F finds words, Enter and Shift+Enter go to the next and to the
one before. A scanned page has text only if the file has it.

For sound and video, Space plays and pauses, Left and Right go ten seconds back and on, Up and Down change the volume and M
mutes. The controls are over the foot of a video and go when the pointer rests for two seconds. Music goes on with the next
file of the folder. Both need FFmpeg. Ctrl+Left and Ctrl+Right change file in every case.

## Mail

Enter an email address and its password. Mail knows the servers of the common providers and tries the usual names for the
others. The servers can also be written by hand: IMAP with implicit TLS, normally on port 993, and SMTP on port 465 with
implicit TLS or on 587 with required STARTTLS. Several providers want an app password instead of the one of the account,
and Mail says so. Providers that only accept OAuth are unsupported.

Accounts are kept in the system's secret storage (Secret Service on Linux) and nowhere else. Without one, Mail asks again
the next time it opens. Messages are never stored on this computer.

- Every folder of the account, with its unread messages. Search runs on the server, over the whole folder.
- Messages open with their links and lists. Remote pictures and trackers are never loaded, and a link that says it goes
  elsewhere shows where it really goes. A click saves an attachment in Downloads, and
  the folder that shows beside it asks where.
- Reply, reply to all and forward with attachments. Sending can be taken back for six seconds. A message left half
  written goes to Drafts.
- Archive, delete and move, one or several at a time, each with an undo.
- New mail is looked for every minute and notified.

Press `?` or Ctrl+/ for the keyboard shortcuts. To try the window with invented mail, run
`cargo run -p varco-mail-core --example mailbox` and follow what it prints.

## Sharing code with Brains

The Rust workspace of Brains pins the shared Varco packages to one Git revision.
To test local changes use Cargo path overrides in that workspace. UI bindings stay in the host toolkit.
Run `cargo test --locked --workspace` in the Brains workspace after updating the pin and lockfile.

| Varco package | Responsibility |
| --- | --- |
| [varco-engine](../crates/engine) | Embedded browser, tab events and rendered frames |
| [varco-player](../crates/player) | FFmpeg decoding and playback timing for web and native media |
| [varco-documents](../crates/documents) | Note storage, file types, table and notebook parsing, comparisons and optional PDF pages |
| [varco-metrics](../crates/metrics) | Process monitor history and display units |
| [varco-chat-core](../crates/chat) | Conversation list, open conversation, its lines in order, unread state and drafts for chat windows |
| [varco-mail-core](../crates/mail) | IMAP folders, server search, message text, drafts and SMTP submission |

The OS apps other than the browser build without Servo. The Brains desktop always embeds Varco.
