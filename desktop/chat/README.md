# Varco Chat

A person's own Telegram conversations in a native window, built with Rust, GPUI and
[Grammers](https://docs.rs/grammers-client/0.12.0/grammers_client/). It is an independent client that talks to
Telegram directly, with no embedded browser and no TDLib.

## Run

Install the [native desktop dependencies](../../README.md#build), plus CMake and libclang development files, which the
reader of earlier session files needs. From the repository root run

```sh
cargo run --locked -p varco-chat
```

Telegram wants every app to sign in with an API ID and hash of its own. The first window walks through it once: it opens
[my.telegram.org](https://my.telegram.org/apps), and **Paste what I copied** finds both values in the copied page.
Follow the [API terms](https://core.telegram.org/api/terms). After that come the phone number, the code Telegram sends
and the account's password if it has one. From then on Chat opens straight on the conversations.

To look at the window without an account, with invented people:

```sh
cargo run --locked -p varco-chat --features demo
```

## What it does

- Messages arrive as they are sent, with a notification when the window is elsewhere. Read marks, typing and unread
  counts follow the other devices.
- Older messages load while scrolling up. A line marks where the new ones start.
- Reply, edit, delete and copy, from the buttons beside a message, its menu or the keyboard.
- Send files and pictures with the paperclip, by dropping them on the conversation or by pasting them. Pictures show in
  the conversation and open whole. Files are saved in Downloads, or
  where **Save as…** is told to.
- Forward a message to any conversation you can write in, from its menu or with `Ctrl+Shift+F`.
- React to a message with an emoji, from the ones its conversation takes. Everyone's reactions show under the message
  with their count; a click on one adds yours or takes it back.
- Search finds a conversation in the list, and people and groups elsewhere on Telegram. The magnifier in an open
  conversation, or `Ctrl+F`, searches all its messages and goes from one to the next.
- Pin, mute or mark a conversation as read from its menu.
- A message that could not leave stays in the conversation with **Send again**.

`Ctrl+/` lists the keyboard shortcuts.

Channels are read-only unless you write there. Videos and voice messages are saved and open in another app. Messages are
forwarded one at a time. Calls, secret chats, creating groups and several accounts are not there yet.

## What is kept

The API ID and hash and the Telegram session are kept in the system's secret storage (Secret Service on Linux) and
nowhere else. Without one, nothing is kept and Chat asks again the next time it opens. Messages, pictures and drafts are
only in memory: Chat asks before it closes on something you wrote and did not send.

Earlier versions kept the session in `$XDG_DATA_HOME/varco-chat/session.sqlite`, not encrypted. Chat still reads that
file, and deletes it as soon as the secret storage has what it held.

**Sign out** revokes the session on Telegram and removes it from this computer. The API ID stays for the next time. If
the computer is lost, end its session in Telegram under Settings → Devices.

## Checks

`cargo test --locked -p varco-chat` checks what is read from Telegram, the sign-in fields, the session's round trip and
the move from an earlier session file, all offline. Live sign-in and delivery need an account. The optional
[desktop image](../../os/ROADMAP.md) includes the launcher entry when staged with
`os/prepare target/release/varco-shell --with-chat`.
