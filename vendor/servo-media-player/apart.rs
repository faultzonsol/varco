/* This Source Code Form is subject to the terms of the Mozilla Public
 * License, v. 2.0. If a copy of the MPL was not distributed with this
 * file, You can obtain one at https://mozilla.org/MPL/2.0/. */

//! local patch: a player in another process than its page's. The page's is closed: it has no
//! files, no speakers, no graphics card and starts no decoders. What plays is in the app's
//! process, and so are the pictures, which go from there to the screen. Between the two go these.

use std::sync::OnceLock;

use media_source::Change;
use serde::{Deserialize, Serialize};
use servo_base::generic_channel::{
    GenericCallback, GenericReceiver, GenericSender, GenericSharedMemory,
};
use servo_base::id::WebViewId;

use crate::PlayerEvent;

/// A page wants a player. It is there until the page has let go of `orders`' other end.
#[derive(Debug, Deserialize, Serialize)]
pub struct NewPlayer {
    /// Whose sound it is.
    pub webview: Option<WebViewId>,
    /// Whether the page shows pictures: an `<audio>` does not.
    pub pictures: bool,
    pub news: GenericCallback<News>,
    pub orders: GenericReceiver<Order>,
}

static PLAY: OnceLock<fn(NewPlayer)> = OnceLock::new();

/// What plays in the app's process.
pub fn play_with(play: fn(NewPlayer)) {
    let _ = PLAY.set(play);
}

/// The app's process heard a page that wants one.
pub fn play(new: NewPlayer) {
    if let Some(play) = PLAY.get() {
        play(new);
    }
}

/// What the page tells it: [`crate::Player`]'s methods, by their names.
#[derive(Debug, Deserialize, Serialize)]
pub enum Order {
    /// The how manieth it is, for [`News::Paused`].
    Play(u64),
    Pause,
    Seek(f64),
    SetMute(bool),
    SetVolume(f64),
    SetPlaybackRate(f64),
    SetSeekable,
    PushData(#[serde(with = "serde_bytes")] Vec<u8>),
    EndOfStream,
    /// It plays a source, which begins empty.
    SetMediaSource,
    /// What the page does to that source.
    Change(Change),
    /// The page wants the pixels of the picture up under this number, or of the last there: BGRA.
    Pixels(u64, GenericSender<Option<GenericSharedMemory>>),
    /// It plays no more. Its last picture stays, for as long as the page holds it.
    Stop,
}

/// What the player tells the page, all in one channel: they come in their order.
#[derive(Debug, Deserialize, Serialize)]
pub enum News {
    Event(PlayerEvent),
    /// Another picture is up.
    Picture(Picture),
    /// It has paused by itself, some time after the end; the page had asked it to play so many
    /// times.
    Paused(u64),
}

/// A picture of the player, which stays where it is.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct Picture {
    /// WebRender knows it by this number.
    pub id: u64,
    pub width: i32,
    pub height: i32,
    /// It is a texture of the graphics card, else bytes.
    pub on_card: bool,
}
