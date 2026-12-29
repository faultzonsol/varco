# Varco desktop applications

Use Start in a staged [Varco session](../os/ROADMAP.md#run-and-verify). To run on a Linux development desktop, install the [native dependencies](../README.md#build), then build the apps together. The programs use PATH to launch one another.

```sh
cargo build --locked -p varco-files -p varco-notepad -p varco-viewer -p varco-monitor -p varco-desk
export PATH="$PWD/target/debug:$PATH"
varco-notepad
```

| Application | Getting started |
| --- | --- |
| Notepad | Super+N toggles quick notes. Ctrl+N opens an untitled document. Ctrl+O opens a path. Ctrl+S saves and Ctrl+Shift+S saves a new copy. Ctrl+P toggles preview. Ctrl+Shift+D compares the buffer with the last save. Esc returns to editing. |
| Files | Enter opens a folder, a text preview or Viewer for supported binary media. Ctrl+E opens the previewed text in Notepad. Use the toolbar to open an HTML file in Varco. The browser button and web links require the `varco` executable. |
| Viewer | Run `varco-viewer FILE` for an image, PDF, audio or video. Left and Right change pages or seek by ten seconds. Space toggles fit or playback. Audio and video require FFmpeg. |
| Monitor | Ctrl+Shift+Escape shows a local read-only process list with CPU and memory history. Search by process name or PID, sort by CPU or memory, or pause updates. |
| Desk | Run `varco-desk`, `varco-desk --tasks` or `varco-desk --mail`. Start also finds these by their service names. |

## Notes and files

Quick notes save after 500 ms of inactivity and flush on window close. The file lives in
`$XDG_DATA_HOME/varco/floating-notes.md` (normally `~/.local/share/varco/floating-notes.md`).
Brains keeps its own existing `floating-notes.md` in the Brains data folder.
The applications share the document implementation. Neither imports the other’s private data.

Open a UTF-8 file of up to 2 MiB and 50,000 lines for manual saving. Files with mixed line endings are refused. Quick notes support larger existing journals.
Saving compares the file with the snapshot from the last open or save. Use Save As to preserve a copy on conflict.
Markdown, CSV, TSV and Jupyter previews are read-only. Notebook cells are never run.

## Connecting Desk to hq

Use a matching `HQ_URL` and `HQ_TOKEN` pair, or the hq CLI file
`$XDG_CONFIG_HOME/hq/config.json` (normally `~/.config/hq/config.json`).
Without a complete configuration, enter the URL and token for this session. Desk accepts HTTPS and allows HTTP on loopback for local testing.
**Switch account** clears the current view and asks for a new sign-in. It leaves the CLI file alone.

Select a project and choose **Open tasks** to create tasks, read details and change status.
**New project** checks for an existing slug before using hq’s project save endpoint.
Mail shows thread contents and supports read status, starring, archiving, composing and undo while hq holds the message.
Available sections follow hq plugins and permissions. Board, questions, servers, automations, commits, pinned chats and security findings currently provide searchable read-only views. Refresh retrieves new data.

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
| [varco-hq](../crates/hq) | Typed hq requests, models, events and live streams for desktop and mobile clients |

The OS apps other than the browser build without Servo. The Brains desktop always embeds Varco.
