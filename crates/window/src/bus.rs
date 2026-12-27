//! Notifications on Linux, where GPUI can neither replace nor take one back, nor says that one is gone: the
//! desktop's own service (<https://specifications.freedesktop.org/notification-spec/latest/>).

use std::collections::HashMap;

use async_channel::{Receiver, Sender};
use futures::StreamExt as _;
use futures::stream::select;
use zbus::zvariant::Value;

use crate::brand;

/// The widest and highest picture sent along.
const ICON_MOST: u32 = 512;

pub enum Ask {
    /// In the place of the one with the same key.
    Show { key: String, title: String, text: String, icon: Option<(u32, u32, Vec<u8>)>, silent: bool, sticky: bool },
    Close(String),
}

pub enum Said {
    Shown(String),
    Clicked(String),
    /// A click on it may still come.
    Gone(String),
    Failed(String),
}

#[zbus::proxy(
    interface = "org.freedesktop.Notifications",
    default_service = "org.freedesktop.Notifications",
    default_path = "/org/freedesktop/Notifications",
    gen_blocking = false
)]
trait Notifications {
    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app: &str,
        replaces: u32,
        icon: &str,
        title: &str,
        text: &str,
        actions: &[&str],
        hints: HashMap<&str, Value<'_>>,
        timeout: i32,
    ) -> zbus::Result<u32>;
    fn close_notification(&self, id: u32) -> zbus::Result<()>;
    #[zbus(signal)]
    fn notification_closed(&self, id: u32, reason: u32) -> zbus::Result<()>;
    #[zbus(signal)]
    fn action_invoked(&self, id: u32, action: &str) -> zbus::Result<()>;
}

enum Heard {
    Ask(Ask),
    Clicked(u32),
    Closed(u32),
}

/// Until nobody asks any more. The first one asked connects.
pub async fn run(asks: Receiver<Ask>, says: Sender<Said>) {
    while let Ok(first) = asks.recv().await {
        let Err(why) = serve(first, &asks, &says).await else { return };
        eprintln!("a notification could not be shown: {why}");
    }
}

async fn serve(first: Ask, asks: &Receiver<Ask>, says: &Sender<Said>) -> zbus::Result<()> {
    let failed = match &first {
        Ask::Show { key, .. } => Some(key.clone()),
        Ask::Close(_) => None,
    };
    let connected = async {
        let service = NotificationsProxy::new(&zbus::Connection::session().await?).await?;
        let (closed, clicked) = (service.receive_notification_closed().await?, service.receive_action_invoked().await?);
        zbus::Result::Ok((service, closed, clicked))
    };
    let (service, closed, clicked) = match connected.await {
        Ok(all) => all,
        Err(why) => {
            if let Some(key) = failed {
                let _ = says.send(Said::Failed(key)).await;
            }
            return Err(why);
        }
    };
    let closed = closed.filter_map(async |signal| Some(Heard::Closed(signal.args().ok()?.id)));
    let clicked = clicked.filter_map(async |signal| {
        let args = signal.args().ok()?;
        (args.action == "default").then_some(Heard::Clicked(args.id))
    });
    let asked = futures::stream::iter([first]).chain(asks.clone()).map(Heard::Ask);
    let mut heard = std::pin::pin!(select(asked, select(clicked, closed)));
    let mut shown: HashMap<u32, String> = HashMap::new();
    // A click also closes it, and the desktop can say so first.
    let mut last_closed = None;
    let id_of = |shown: &HashMap<u32, String>, key: &str| shown.iter().find(|(_, k)| *k == key).map(|(id, _)| *id);
    while let Some(heard) = heard.next().await {
        let said = match heard {
            Heard::Ask(Ask::Show { key, title, text, icon, silent, sticky }) => {
                let mut hints = HashMap::from([("desktop-entry", Value::from(brand::ID)), ("suppress-sound", Value::from(silent))]);
                if let Some((width, height, rgba)) = icon.filter(|(w, h, rgba)| *w <= ICON_MOST && *h <= ICON_MOST && rgba.len() == (w * h * 4) as usize) {
                    hints.insert("image-data", Value::from((width as i32, height as i32, width as i32 * 4, true, 8, 4, rgba)));
                }
                let before = id_of(&shown, &key);
                // Forever, or as long as the desktop likes.
                let timeout = if sticky { 0 } else { -1 };
                match service.notify(brand::NAME, before.unwrap_or(0), brand::ID, &title, &text, &["default", "Open"], hints, timeout).await {
                    Ok(id) => {
                        before.map(|before| shown.remove(&before));
                        shown.insert(id, key.clone());
                        Said::Shown(key)
                    }
                    Err(why) => {
                        eprintln!("a notification could not be shown: {why}");
                        Said::Failed(key)
                    }
                }
            }
            Heard::Ask(Ask::Close(key)) => {
                if let Some(id) = id_of(&shown, &key) {
                    shown.remove(&id);
                    let _ = service.close_notification(id).await;
                }
                continue;
            }
            Heard::Clicked(id) => match shown.get(&id).cloned().or_else(|| last_closed.take_if(|(closed, _)| *closed == id).map(|(_, key)| key)) {
                Some(key) => Said::Clicked(key),
                None => continue,
            },
            Heard::Closed(id) => match shown.remove(&id) {
                Some(key) => {
                    last_closed = Some((id, key.clone()));
                    Said::Gone(key)
                }
                None => continue,
            },
        };
        if says.send(said).await.is_err() {
            break;
        }
    }
    Ok(())
}
