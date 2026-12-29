//! Blocking mail operations for use on a background executor. No disk storage.
use imap::types::Flag;
use lettre::{
    Address, Message, SmtpTransport, Transport,
    message::header::ContentType,
    transport::smtp::{
        authentication::Credentials,
        client::{Tls, TlsParameters},
    },
};
use mail_parser::MessageParser;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned, pki_types::ServerName};
use std::{
    net::{TcpStream, ToSocketAddrs},
    time::Duration,
};

const TIMEOUT: Duration = Duration::from_secs(20);
const PAGE: u32 = 40;
const MAX_MESSAGE: u32 = 16 * 1024 * 1024;
type Result<T> = std::result::Result<T, &'static str>;

pub struct Account {
    address: Address,
    username: String,
    password: String,
    imap: String,
    port: u16,
    smtp: String,
    submission: Submission,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Submission {
    Tls465,
    StartTls587,
}

#[derive(Clone, Copy)]
pub struct Id {
    validity: u32,
    uid: u32,
}

pub struct Header {
    pub id: Id,
    pub sender: String,
    pub reply_to: String,
    pub subject: String,
    pub date: String,
    pub seen: bool,
    pub starred: bool,
    size: u32,
}

pub struct Inbox {
    pub rows: Vec<Header>,
    pub offset: u32,
    pub total: u32,
}

impl Inbox {
    pub fn older(&self) -> Option<u32> {
        (self.total.saturating_sub(self.offset) > PAGE).then(|| self.offset + PAGE)
    }
    pub fn newer(&self) -> Option<u32> {
        (self.offset > 0).then(|| self.offset.saturating_sub(PAGE))
    }
}

pub enum Action {
    List(u32),
    Read(Id, u32),
    Seen(Id, bool),
    Star(Id, bool),
    Send {
        to: String,
        subject: String,
        body: String,
    },
}

impl Header {
    pub fn read(&self) -> Action {
        Action::Read(self.id, self.size)
    }
}

pub enum Outcome {
    Loaded(Inbox),
    Body(String),
    Seen(bool),
    Star(bool),
    Sent,
}

type Session = imap::Session<StreamOwned<ClientConnection, TcpStream>>;

impl Account {
    pub fn new(
        address: &str,
        username: &str,
        password: String,
        imap: &str,
        port: &str,
        smtp: &str,
        submission: Submission,
    ) -> Result<Self> {
        let address = address.trim();
        let username = username.trim();
        for host in [imap.trim(), smtp.trim()] {
            ServerName::try_from(host).map_err(|_| "Enter a server name without a URL or port.")?;
        }
        if password.is_empty()
            || password.contains(['\n', '\r', '\0'])
            || username.contains(['\n', '\r', '\0'])
        {
            return Err("Check the username and password.");
        }
        Ok(Self {
            address: address
                .parse()
                .map_err(|_| "Enter a valid email address.")?,
            username: if username.is_empty() {
                address
            } else {
                username
            }
            .into(),
            password,
            imap: imap.trim().into(),
            port: port
                .trim()
                .parse()
                .ok()
                .filter(|n| *n != 0)
                .ok_or("Enter an IMAP port between 1 and 65535.")?,
            smtp: smtp.trim().into(),
            submission,
        })
    }

    pub fn run(&self, action: Action) -> Result<Outcome> {
        if let Action::Send { to, subject, body } = action {
            let message = self.compose(&to, &subject, body)?;
            let tls = TlsParameters::new(self.smtp.clone())
                .map_err(|_| "Cannot configure SMTP encryption.")?;
            let port = match self.submission {
                Submission::Tls465 => 465,
                Submission::StartTls587 => 587,
            };
            return self.send(message, tls, port);
        }
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        self.receive(action, roots)
    }

    fn receive(&self, action: Action, roots: RootCertStore) -> Result<Outcome> {
        let host = ServerName::try_from(self.imap.clone()).map_err(|_| "Invalid IMAP host.")?;
        let config = ClientConfig::builder()
            .with_root_certificates(roots)
            .with_no_client_auth();
        let connection =
            ClientConnection::new(config.into(), host).map_err(|_| "Cannot start IMAP TLS.")?;
        let tcp = (self.imap.as_str(), self.port)
            .to_socket_addrs()
            .map_err(|_| "Cannot resolve the IMAP host.")?
            .find_map(|addr| TcpStream::connect_timeout(&addr, TIMEOUT).ok())
            .ok_or("Cannot reach the IMAP server.")?;
        tcp.set_read_timeout(Some(TIMEOUT))
            .and_then(|_| tcp.set_write_timeout(Some(TIMEOUT)))
            .map_err(|_| "Cannot set IMAP timeouts.")?;
        let mut client = imap::Client::new(StreamOwned::new(connection, tcp));
        client
            .read_greeting()
            .map_err(|_| "IMAP connection failed. Check the TLS port and certificate.")?;
        let mut session = client
            .login(&self.username, &self.password)
            .map_err(|_| "IMAP sign-in failed. Check the username and app password.")?;
        let result = inbox(&mut session, action);
        let _ = session.logout();
        result
    }

    fn compose(&self, to: &str, subject: &str, body: String) -> Result<Message> {
        if body.trim().is_empty()
            || subject.contains(['\n', '\r', '\0'])
            || to.contains(['\n', '\r', '\0'])
        {
            return Err("Check the recipient, subject and message.");
        }
        Message::builder()
            .from(self.address.clone().into())
            .to(to
                .trim()
                .parse()
                .map_err(|_| "Enter one valid recipient address.")?)
            .subject(subject)
            .header(ContentType::TEXT_PLAIN)
            .body(body)
            .map_err(|_| "Cannot prepare this message.")
    }

    fn send(&self, message: Message, params: TlsParameters, port: u16) -> Result<Outcome> {
        let tls = match self.submission {
            Submission::Tls465 => Tls::Wrapper(params),
            Submission::StartTls587 => Tls::Required(params),
        };
        let transport = SmtpTransport::relay(&self.smtp)
            .map_err(|_| "Invalid SMTP server.")?
            .port(port)
            .tls(tls)
            .timeout(Some(TIMEOUT))
            .credentials(Credentials::new(
                self.username.clone(),
                self.password.clone(),
            ))
            .build();
        transport.send(&message).map_err(|e| {
            if e.is_permanent() {
                "SMTP rejected the message. Check the account and recipient."
            } else {
                "SMTP did not confirm delivery. Check the server and Sent folder before retrying."
            }
        })?;
        Ok(Outcome::Sent)
    }
}

fn inbox(session: &mut Session, action: Action) -> Result<Outcome> {
    let inbox = session
        .select("INBOX")
        .map_err(|_| "Cannot open the inbox.")?;
    let validity = inbox
        .uid_validity
        .ok_or("Missing IMAP mailbox identifier.")?;
    let total = inbox.exists;
    let id = match action {
        Action::List(offset) => {
            let offset = offset.min(total.saturating_sub(1) / PAGE * PAGE);
            let mut rows = Vec::new();
            if total > 0 {
                let end = total - offset;
                let start = end.saturating_sub(PAGE) + 1;
                let messages = session
                    .fetch(
                        format!("{start}:{end}"),
                        "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER]<0.65536>)",
                    )
                    .map_err(|_| "Cannot download message headers.")?;
                for item in messages.iter().rev() {
                    let (Some(uid), Some(bytes)) = (item.uid, item.header()) else {
                        continue;
                    };
                    let parsed = MessageParser::new().parse_headers(bytes);
                    let from = parsed.as_ref().and_then(|m| m.from()?.first());
                    let sender = from.and_then(|m| m.address()).unwrap_or("");
                    let name = from.and_then(|m| m.name()).unwrap_or("");
                    rows.push(Header {
                        id: Id { validity, uid },
                        sender: if name.is_empty() {
                            sender.to_owned()
                        } else {
                            format!("{name} <{sender}>")
                        },
                        reply_to: parsed
                            .as_ref()
                            .and_then(|m| m.reply_to()?.first()?.address())
                            .unwrap_or(sender)
                            .into(),
                        subject: parsed
                            .as_ref()
                            .and_then(|m| m.subject())
                            .unwrap_or("(No subject)")
                            .into(),
                        date: parsed
                            .as_ref()
                            .and_then(|m| m.date())
                            .map(|d| d.to_rfc3339())
                            .unwrap_or_default(),
                        seen: item.flags().contains(&Flag::Seen),
                        starred: item.flags().contains(&Flag::Flagged),
                        size: item.size.unwrap_or(u32::MAX),
                    });
                }
            }
            return Ok(Outcome::Loaded(Inbox {
                rows,
                offset,
                total,
            }));
        }
        Action::Read(id, _) | Action::Star(id, _) | Action::Seen(id, _) => id,
        Action::Send { .. } => unreachable!(),
    };
    if id.validity != validity {
        return Err("The mailbox has changed. Refresh the inbox.");
    }
    let (flag, enabled, outcome) = match action {
        Action::Read(_, size) => {
            if size > MAX_MESSAGE {
                return Err("Message exceeds the 16 MiB reading limit.");
            }
            let data = session
                .uid_fetch(id.uid.to_string(), format!("(UID BODY[]<0.{MAX_MESSAGE}>)"))
                .map_err(|_| "Cannot load the message.")?;
            let raw = data
                .iter()
                .find(|f| f.uid == Some(id.uid))
                .and_then(|f| f.body())
                .ok_or("Message unavailable. Refresh the inbox.")?;
            let mail = MessageParser::new()
                .parse(raw)
                .ok_or("Cannot decode this message.")?;
            return Ok(Outcome::Body(
                mail.text_bodies()
                    .map(|s| s.into_owned())
                    .collect::<Vec<_>>()
                    .join("\n"),
            ));
        }
        Action::Seen(_, v) => ("\\Seen", v, Outcome::Seen(v)),
        Action::Star(_, v) => ("\\Flagged", v, Outcome::Star(v)),
        _ => unreachable!(),
    };
    let sign = if enabled { "+" } else { "-" };
    let changes = session
        .uid_store(id.uid.to_string(), format!("{sign}FLAGS ({flag})"))
        .map_err(|_| "Cannot change message flags.")?;
    if !changes.iter().any(|f| f.uid == Some(id.uid)) {
        return Err("Message unavailable. Refresh the inbox.");
    }
    Ok(outcome)
}

#[cfg(test)]
mod tests;
