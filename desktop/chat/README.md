# Varco Chat

An independent Linux Telegram client preview built with Rust, GPUI and
[Grammers](https://docs.rs/grammers-client/0.12.0/grammers_client/).
The UI is in Italian. The client connects directly to Telegram using its API.
There is no embedded browser or TDLib installation.

## Run

Install the [native desktop dependencies](../../README.md#build), plus CMake and
libclang development files for the local SQLite backend. From the repository root run

```sh
cargo run --locked -p varco-chat
```

1. [Register your own application with Telegram](https://core.telegram.org/api/obtaining_api_id).
   Follow the [API terms](https://core.telegram.org/api/terms). Use a test account.
2. Enter the numeric API ID and press **Connetti a Telegram**. This starts the connection.
   An authorized session reopens here. Otherwise enter your international phone number
   and API hash. Enter the code, then your two-step password if prompted.
3. Filter the latest 100 conversations by name. Enter opens the first match.
   Opening a conversation fetches its last 50 messages and marks the chat read.
   Use Enter or **Invia** to send text to a user or group. Channels are read-only.
4. Refresh the list or chat with the circular arrows. With the window active and
   the composer empty, the app polls the list every 20 seconds. At the bottom of
   the open conversation it fetches unread messages. Drafts are held in memory.

Media playback, file transfers, notifications, calls, secret chats, creating
conversations and multiple accounts are outside this preview. A network timeout
during sending can leave delivery uncertain. Refresh before sending again.

## Session privacy

The app creates a private directory under `$XDG_DATA_HOME/varco-chat`
(default `~/.local/share/varco-chat`) with mode 0700. Its `session.sqlite` database
has mode 0600 and **is not encrypted**. It contains active session credentials
and peer metadata. Use a private, encrypted home directory and exclude the profile
from unprotected backups. The app does not intentionally log messages or credentials.
Do not paste personal details into bug reports.

Closing the window keeps the session. Choose **Esci** and confirm to revoke
the session on Telegram and then remove its local database. If the device is lost
or inaccessible, review active sessions in Telegram Settings → Devices.

## Checks

`cargo test --locked -p varco-chat` checks input handling, drafts, read state,
profile permissions, exclusive access, SQLite persistence and cleanup offline.
Live sign-in and delivery require a separate test account. The optional
[desktop image](../../os/ROADMAP.md) includes the launcher entry when staged with
`os/prepare target/release/varco-shell --with-chat`.
