//! Blocking mail operations for use on a background thread. Nothing here is written to disk or to a log.
mod compose;
mod mailbox;
pub mod providers;
pub mod text;

pub use compose::valid_people;
use imap::types::Flag;
use lettre::Address;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::{CertificateDer, ServerName}};
use serde::{Deserialize, Serialize};
use std::{
    fmt,
    net::{TcpStream, ToSocketAddrs},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

const TIMEOUT: Duration = Duration::from_secs(20);
/// A connection unused for longer is asked whether it still stands before the next request.
const STALE: Duration = Duration::from_secs(25);
pub const PAGE: u32 = 40;
const MAX_MESSAGE: u32 = 48 * 1024 * 1024;
/// What most providers take in one message, before the encoding adds a third.
pub const MAX_ATTACHED: usize = 18 * 1024 * 1024;
const NO_SERVER: &str = "Cannot find the incoming mail server. Check its name and your connection.";
pub type Result<T> = std::result::Result<T, &'static str>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Submission {
    /// Encrypted from the first byte, usually on port 465.
    Tls465,
    /// Encrypted before anything private is said, usually on port 587.
    StartTls587,
}

impl Submission {
    pub fn port(self) -> u16 {
        match self {
            Submission::Tls465 => 465,
            Submission::StartTls587 => 587,
        }
    }
}

/// An account as it is kept in the system's secret storage.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Settings {
    pub address: String,
    /// The name others see.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub username: String,
    pub password: String,
    pub imap: String,
    pub port: u16,
    pub smtp: String,
    pub smtp_port: u16,
    pub submission: Submission,
    #[serde(default)]
    pub signature: String,
}

impl fmt::Debug for Settings {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Settings").field("imap", &self.imap).field("smtp", &self.smtp).finish_non_exhaustive()
    }
}

/// Names a message in its folder until the server renumbers the folder.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Id {
    validity: u32,
    pub uid: u32,
}

impl Id {
    #[doc(hidden)]
    pub fn new(validity: u32, uid: u32) -> Self {
        Self { validity, uid }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Person {
    pub name: String,
    pub address: String,
}

impl Person {
    /// The name, or the address of who gives none.
    pub fn label(&self) -> &str {
        if self.name.is_empty() { &self.address } else { &self.name }
    }
}

impl fmt::Display for Person {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.name.is_empty() {
            return f.write_str(&self.address);
        }
        if self.name.chars().all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '\'')) {
            write!(f, "{} <{}>", self.name, self.address)
        } else {
            let name: String = self.name.chars().filter(|c| !c.is_control() && !matches!(c, '"' | '\\')).collect();
            write!(f, "\"{name}\" <{}>", self.address)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Role {
    Inbox,
    Drafts,
    Sent,
    Archive,
    All,
    Junk,
    Trash,
    Other,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Folder {
    /// As the server spells it.
    pub path: String,
    /// As people read it.
    pub name: String,
    pub depth: usize,
    pub role: Role,
    pub unread: u32,
}

#[derive(Clone, Debug)]
pub struct Header {
    pub id: Id,
    pub from: Person,
    pub to: Vec<Person>,
    pub subject: String,
    pub preview: String,
    /// Seconds since 1970, 0 when the message does not say.
    pub date: i64,
    pub seen: bool,
    pub starred: bool,
    pub answered: bool,
    pub attachments: bool,
    pub message_id: String,
    pub size: u32,
}

/// What a list shows. The words are looked for by the server, in the whole folder.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Find {
    pub words: String,
    pub unread: bool,
    pub starred: bool,
}

impl Find {
    pub fn is_all(&self) -> bool {
        self.words.trim().is_empty() && !self.unread && !self.starred
    }
}

pub struct Listing {
    pub rows: Vec<Header>,
    /// How many there are in all.
    pub total: u32,
    pub more: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub name: String,
    pub kind: String,
    pub bytes: Arc<[u8]>,
}

#[derive(Clone, Debug, Default)]
pub struct Message {
    pub from: Person,
    pub reply_to: Vec<Person>,
    pub to: Vec<Person>,
    pub cc: Vec<Person>,
    pub bcc: Vec<Person>,
    pub subject: String,
    pub date: i64,
    pub message_id: String,
    pub references: Vec<String>,
    /// To show.
    pub text: text::Rendered,
    /// To quote in an answer, or to go on writing when it is a draft.
    pub plain: String,
    /// Its HTML says more than `plain` does: going on writing it as plain text loses something.
    pub formatted: bool,
    pub attachments: Vec<Attachment>,
}

#[derive(Clone, Debug, Default)]
pub struct Outgoing {
    /// Addresses separated by commas, with or without names.
    pub to: String,
    pub cc: String,
    pub bcc: String,
    pub subject: String,
    pub body: String,
    pub attachments: Vec<Attachment>,
    pub in_reply_to: Option<String>,
    pub references: Vec<String>,
    /// Where a copy is filed.
    pub sent: Option<String>,
    /// The saved draft this one takes the place of.
    pub draft: Option<(String, Id)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    Seen,
    Starred,
}

pub enum Action {
    Folders,
    /// Whether anything arrived: the number the next message will take, and how many are unread.
    Peek(String),
    /// The unread messages of these folders.
    Unread(Vec<String>),
    /// `loaded` messages of the list are here already.
    List { folder: String, find: Find, loaded: u32 },
    Read { folder: String, id: Id, size: u32 },
    Mark { folder: String, ids: Vec<Id>, mark: Mark, on: bool },
    /// Makes the folder if it is not there.
    Move { folder: String, ids: Vec<Id>, to: String },
    /// Takes messages just moved back, by their message ids.
    Restore { from: String, message_ids: Vec<String>, to: String },
    /// For good.
    Delete { folder: String, ids: Vec<Id> },
    Send(Box<Outgoing>),
    SaveDraft { folder: String, draft: Box<Outgoing> },
}

pub enum Outcome {
    Folders(Vec<Folder>),
    Peek { next: u32, unread: u32 },
    Unread(Vec<(String, u32)>),
    Listed(Listing),
    Message(Box<Message>),
    Done,
    /// Whether the copy was filed.
    Sent { filed: bool },
}

type Session = imap::Session<StreamOwned<ClientConnection, TcpStream>>;

struct Live {
    session: Session,
    /// The open folder and its number.
    folder: Option<(String, u32)>,
    used: Instant,
    moves: bool,
    expunges: bool,
    literals: bool,
}

pub struct Account {
    settings: Settings,
    address: Address,
    certificates: Vec<CertificateDer<'static>>,
    live: Mutex<Option<Live>>,
}

impl Account {
    /// Checks the settings, without connecting.
    pub fn new(mut settings: Settings) -> Result<Self> {
        for value in [&mut settings.address, &mut settings.name, &mut settings.username, &mut settings.imap, &mut settings.smtp] {
            *value = value.trim().to_owned();
        }
        let address: Address = settings.address.parse().map_err(|_| "Enter a valid email address.")?;
        for host in [&settings.imap, &settings.smtp] {
            ServerName::try_from(host.as_str()).map_err(|_| "Enter a server name without a URL or port.")?;
        }
        if settings.port == 0 || settings.smtp_port == 0 {
            return Err("Enter a port between 1 and 65535.");
        }
        if settings.password.is_empty() || [&settings.password, &settings.username, &settings.name].iter().any(|s| s.contains(['\n', '\r', '\0'])) {
            return Err("Check the username and password.");
        }
        if settings.username.is_empty() {
            settings.username = settings.address.clone();
        }
        // The ones the system trusts beside the usual ones, for a company's own mail server.
        let certificates = rustls_native_certs::load_native_certs().certs;
        Ok(Self { settings, address, certificates, live: Mutex::new(None) })
    }

    /// Signs in to both servers. With `guessed` servers the usual names are tried in turn, and `settings` then says
    /// which ones answered.
    pub fn sign_in(settings: Settings, guessed: bool) -> Result<Self> {
        let mut account = Self::new(settings)?;
        let domain = account.settings.address.rsplit('@').next().unwrap_or_default().to_owned();
        let mut incoming = account.with(|_| Ok(()));
        if guessed && incoming == Err(NO_SERVER) {
            account.settings.imap = format!("mail.{domain}");
            incoming = account.with(|_| Ok(()));
        }
        incoming?;
        let mut outgoing = account.greet();
        if guessed && outgoing.is_err() {
            let before = (account.settings.smtp.clone(), account.settings.submission);
            for host in ["smtp", "mail"] {
                for submission in [Submission::StartTls587, Submission::Tls465] {
                    let host = format!("{host}.{domain}");
                    if outgoing.is_err() && (&host, submission) != (&before.0, before.1) {
                        (account.settings.smtp, account.settings.smtp_port, account.settings.submission) = (host, submission.port(), submission);
                        outgoing = account.greet();
                    }
                }
            }
        }
        outgoing.map(|_| account)
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    /// One at a time: a second request waits for the first.
    pub fn run(&self, action: Action) -> Result<Outcome> {
        match action {
            Action::Send(mail) => self.deliver(*mail),
            Action::SaveDraft { folder, draft } => {
                let bytes = self.message(&draft, true)?.formatted();
                self.with(|live| {
                    live.append(&folder, &bytes, &[Flag::Draft, Flag::Seen])?;
                    if let Some((folder, id)) = &draft.draft {
                        live.delete(folder, &[*id])?;
                    }
                    Ok(Outcome::Done)
                })
            }
            action => self.with(|live| live.perform(action)),
        }
    }

    /// Runs on the open connection, or on a new one when that has ended.
    fn with<T>(&self, work: impl FnOnce(&mut Live) -> Result<T>) -> Result<T> {
        let mut slot = self.live.lock().map_err(|_| "Mail stopped working. Close and open it again.")?;
        if let Some(live) = &mut *slot
            && live.used.elapsed() > STALE
            && live.session.noop().is_err()
        {
            *slot = None;
        }
        if slot.is_none() {
            *slot = Some(self.connect()?);
        }
        let live = slot.as_mut().unwrap();
        let result = work(live);
        live.used = Instant::now();
        for _ in live.session.take_all_unsolicited() {}
        // After an error the connection may be half way through an answer.
        if result.is_err() {
            *slot = None;
        }
        result
    }

    fn connect(&self) -> Result<Live> {
        let mut roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        roots.add_parsable_certificates(self.certificates.iter().cloned());
        let host = ServerName::try_from(self.settings.imap.clone()).map_err(|_| "Invalid IMAP host.")?;
        let config = ClientConfig::builder().with_root_certificates(roots).with_no_client_auth();
        let connection = ClientConnection::new(config.into(), host).map_err(|_| "Cannot start IMAP TLS.")?;
        let tcp = (self.settings.imap.as_str(), self.settings.port)
            .to_socket_addrs()
            .map_err(|_| NO_SERVER)?
            .find_map(|addr| TcpStream::connect_timeout(&addr, TIMEOUT).ok())
            .ok_or("Cannot reach the incoming mail server.")?;
        tcp.set_read_timeout(Some(TIMEOUT))
            .and_then(|_| tcp.set_write_timeout(Some(TIMEOUT)))
            .map_err(|_| "Cannot set IMAP timeouts.")?;
        let mut client = imap::Client::new(StreamOwned::new(connection, tcp));
        client.read_greeting().map_err(|_| "The incoming mail server did not answer securely. Check its name and port.")?;
        let mut session = client
            .login(&self.settings.username, &self.settings.password)
            .map_err(|_| "Sign-in failed. Check the address and password. Many providers want an app password.")?;
        let (moves, expunges, literals) = session
            .capabilities()
            .map(|c| (c.has_str("MOVE"), c.has_str("UIDPLUS"), c.has_str("LITERAL+") || c.has_str("LITERAL-")))
            .unwrap_or_default();
        Ok(Live { session, folder: None, used: Instant::now(), moves, expunges, literals })
    }
}

impl Drop for Account {
    fn drop(&mut self) {
        if let Ok(Some(live)) = self.live.get_mut().map(Option::as_mut) {
            let _ = live.session.logout();
        }
    }
}

/// A name for a file from what a message says: no folder, nothing hidden.
pub fn file_name(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default();
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim().trim_start_matches('.').trim();
    if name.is_empty() {
        return "attachment".into();
    }
    // 255 bytes is the most a file name holds: the end, which says what it is, stays.
    if name.len() <= 200 {
        return name.into();
    }
    let extension = name.rsplit_once('.').map(|(_, e)| e).filter(|e| e.len() <= 12).map(|e| format!(".{e}")).unwrap_or_default();
    let mut cut = 200 - extension.len();
    while !name.is_char_boundary(cut) {
        cut -= 1;
    }
    format!("{}{extension}", &name[..cut])
}

#[cfg(test)]
mod tests;
