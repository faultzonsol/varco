//! All Telegram calls run serially off GPUI's main thread. Never send raw RPC
//! errors, login tokens or serialized requests to the UI or to a logger.
use std::{sync::Arc, time::Duration};

use async_channel::{Receiver, Sender};
use grammers_client::{
    Client, SenderPool, SignInError,
    client::{LoginToken, PasswordToken},
    message::Message,
    peer::Peer,
    sender::ConnectionParams,
    tl,
};
use grammers_session::{
    storages::SqliteSession,
    types::{PeerId, PeerRef},
};
use tokio::time::timeout;

use crate::storage::Profile;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Page {
    Setup,
    Phone,
    Code,
    Password,
    Inbox,
}

pub struct Chat {
    pub peer: PeerRef,
    pub name: String,
    pub preview: String,
    pub unread: i32,
    pub writable: bool,
}

impl varco_chat_core::Conversation for Chat {
    type Id = PeerId;

    fn id(&self) -> PeerId {
        self.peer.id
    }

    fn name(&self) -> &str {
        &self.name
    }

    fn set_preview(&mut self, text: String) {
        self.preview = text;
    }

    fn set_read(&mut self) {
        self.unread = 0;
    }
}

pub struct Line {
    pub id: i32,
    pub mine: bool,
    pub author: String,
    pub text: String,
    pub date: String,
}

impl varco_chat_core::Line for Line {
    fn text(&self) -> &str {
        &self.text
    }
}

fn name(peer: &Peer) -> String {
    match peer {
        Peer::User(u) if u.is_self() => "Messaggi salvati".into(),
        Peer::User(u) if !u.full_name().is_empty() => u.full_name(),
        _ => peer.name().filter(|s| !s.is_empty()).unwrap_or("Chat").to_owned(),
    }
}

fn body(message: &Message) -> &str {
    if message.text().is_empty() {
        "Media o evento di servizio"
    } else {
        message.text()
    }
}

impl From<Message> for Line {
    fn from(m: Message) -> Self {
        Self {
            id: m.id(),
            mine: m.outgoing(),
            author: m.sender().map(name).unwrap_or_default(),
            text: body(&m).to_owned(),
            date: m
                .date()
                .to_zoned(jiff::tz::TimeZone::system())
                .strftime("%d/%m · %H:%M")
                .to_string(),
        }
    }
}

pub enum Request {
    Connect(i32),
    Phone(String, String),
    Code(String),
    Password(String),
    Refresh,
    Open(PeerRef),
    Send(PeerRef, String),
    Logout,
    Reset,
}

pub enum Reply {
    Page(Page),
    Chats(Vec<Chat>),
    History(PeerRef, Vec<Line>, bool),
    Sent(PeerRef, Line),
    Error(&'static str),
    Reset(&'static str),
}

const NETWORK: &str = "Telegram non risponde. Controlla la rete e riprova.";
const RESTART: &str = "Accesso interrotto. Riconnettiti per riprovare.";
type Outcome = Result<Reply, &'static str>;

struct Connection {
    client: Client,
    runner: tokio::task::JoinHandle<()>,
    profile: Profile,
    login: Option<LoginToken>,
    password: Option<PasswordToken>,
}

impl Connection {
    async fn connect(id: i32) -> Result<Self, &'static str> {
        let profile =
            Profile::open().map_err(|_| "Profilo non disponibile. Chiudi altre istanze e verifica i permessi.")?;
        let session = SqliteSession::open(&profile.database)
            .await
            .map_err(|_| "Impossibile aprire la sessione.")?;
        let params = ConnectionParams {
            app_version: format!("Varco/{}", env!("CARGO_PKG_VERSION")),
            ..Default::default()
        };
        let SenderPool { runner, handle, .. } = SenderPool::with_configuration(Arc::new(session), id, params);
        let client = Client::new(handle);
        let runner = tokio::spawn(async move {
            runner.run().await;
        });
        Ok(Self {
            client,
            runner,
            profile,
            login: None,
            password: None,
        })
    }

    async fn close(self, remove: bool) -> std::io::Result<()> {
        self.client.disconnect();
        drop(self.client);
        self.runner.abort();
        let _ = self.runner.await;
        if remove {
            self.profile.remove()?;
        }
        Ok(())
    }

    async fn perform(&mut self, req: Request) -> Outcome {
        let client = &self.client;
        let result = match req {
            Request::Connect(_) => {
                return Ok(Reply::Page(if client.is_authorized().await.map_err(|_| NETWORK)? {
                    Page::Inbox
                } else {
                    Page::Phone
                }));
            }
            Request::Phone(phone, hash) => {
                self.login = Some(client.request_login_code(&phone, &hash).await.map_err(
                    |_| "Codice non inviato. Verifica numero, API ID e hash. Attendi prima di riprovare.",
                )?);
                return Ok(Reply::Page(Page::Code));
            }
            Request::Code(code) => client.sign_in(self.login.as_ref().ok_or(RESTART)?, &code).await,
            Request::Password(password) => {
                client
                    .check_password(self.password.take().ok_or(RESTART)?, password)
                    .await
            }
            Request::Refresh => {
                let mut dialogs = client.iter_dialogs().limit(100);
                let mut chats = Vec::new();
                while let Some(d) = dialogs.next().await.map_err(|_| NETWORK)? {
                    let unread = match &d.raw {
                        tl::enums::Dialog::Dialog(d) => d.unread_count,
                        _ => continue,
                    };
                    chats.push(Chat {
                        peer: d.peer_ref(),
                        name: name(d.peer()),
                        unread,
                        writable: matches!(d.peer(), Peer::Group(_) | Peer::User(_)),
                        preview: d
                            .last_message
                            .as_ref()
                            .map(|m| body(m).chars().take(100).collect::<String>().replace(['\r', '\n'], " "))
                            .unwrap_or_default(),
                    });
                }
                return Ok(Reply::Chats(chats));
            }
            Request::Open(peer) => {
                let mut messages = client.iter_messages(peer).limit(50);
                let mut lines = Vec::new();
                while let Some(m) = messages.next().await.map_err(|_| NETWORK)? {
                    lines.push(Line::from(m));
                }
                lines.reverse();
                let read = client.mark_as_read(peer).await.is_ok();
                return Ok(Reply::History(peer, lines, read));
            }
            Request::Send(peer, text) => {
                let sent = client
                    .send_message(peer, text.as_str())
                    .await
                    .map_err(|_| "Invio non confermato. Aggiorna la chat prima di riprovare.")?;
                return Ok(Reply::Sent(peer, sent.into()));
            }
            Request::Logout => {
                client
                    .sign_out()
                    .await
                    .map_err(|_| "Uscita non confermata da Telegram. Riprova.")?;
                return Ok(Reply::Page(Page::Setup));
            }
            Request::Reset => unreachable!(),
        };
        match result {
            Ok(_) => {
                self.login = None;
                Ok(Reply::Page(Page::Inbox))
            }
            Err(SignInError::PasswordRequired(token)) => {
                self.password = Some(token);
                Ok(Reply::Page(Page::Password))
            }
            Err(SignInError::InvalidPassword(token)) => {
                self.password = Some(token);
                Err("Password errata. Riprova.")
            }
            Err(SignInError::InvalidCode) => Err("Codice non valido. Riprova."),
            Err(SignInError::SignUpRequired) => Err("Crea prima un account con l’app ufficiale."),
            Err(SignInError::Other(_)) => Ok(Reply::Reset(RESTART)),
        }
    }
}

async fn run(requests: Receiver<Request>, replies: Sender<Reply>) {
    let mut connection: Option<Connection> = None;
    while let Ok(req) = requests.recv().await {
        let logout = matches!(req, Request::Logout);
        let sending = matches!(req, Request::Send(..));
        let password = matches!(req, Request::Password(_));
        let mut reply = if matches!(req, Request::Reset) {
            Reply::Page(Page::Setup)
        } else {
            let work = async {
                if let Request::Connect(id) = req {
                    if let Some(old) = connection.take() {
                        let _ = old.close(false).await;
                    }
                    connection = Some(Connection::connect(id).await?);
                }
                connection.as_mut().ok_or(RESTART)?.perform(req).await
            };
            match timeout(Duration::from_secs(35), work).await {
                Ok(Ok(reply)) => reply,
                Ok(Err(message)) => Reply::Error(message),
                Err(_) if password => Reply::Reset(RESTART),
                Err(_) if sending => Reply::Error("Invio non confermato. Aggiorna la chat prima di riprovare."),
                Err(_) => Reply::Error(NETWORK),
            }
        };
        if matches!(reply, Reply::Page(Page::Setup) | Reply::Reset(_))
            && let Some(old) = connection.take()
            && old.close(logout).await.is_err()
        {
            reply = Reply::Reset("Sessione revocata. Impossibile rimuovere il database locale.");
        }
        if replies.send(reply).await.is_err() {
            break;
        }
    }
}

pub fn start() -> (Sender<Request>, Receiver<Reply>) {
    let (tx, requests) = async_channel::bounded(1);
    let (replies, rx) = async_channel::bounded(1);
    std::thread::spawn(move || {
        if let Ok(rt) = tokio::runtime::Builder::new_current_thread().enable_all().build() {
            rt.block_on(run(requests, replies));
        }
    });
    (tx, rx)
}
