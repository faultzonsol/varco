//! A small IMAP and SMTP server with invented mail, on this computer alone: for the tests, and to try the window
//! without an account.
use rustls::{
    ServerConfig, ServerConnection, StreamOwned,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
};

pub const PASSWORD: &str = "only for the stand-in";

#[derive(Clone)]
pub struct Stored {
    pub uid: u32,
    pub flags: Vec<String>,
    pub raw: Vec<u8>,
}

pub struct Mailbox {
    pub name: String,
    pub attributes: &'static str,
    pub messages: Vec<Stored>,
    next: u32,
}

#[derive(Default)]
pub struct State {
    pub boxes: Vec<Mailbox>,
    /// What SMTP took: the recipients and the message.
    pub outbox: Vec<(Vec<String>, String)>,
    /// Every IMAP command but the sign-in.
    pub commands: Vec<String>,
    pub capabilities: String,
    pub refuse_append: bool,
}

impl State {
    pub fn folder(&mut self, name: &str) -> Option<&mut Mailbox> {
        self.boxes.iter_mut().find(|b| b.name == name)
    }

    pub fn create(&mut self, name: &str, attributes: &'static str) {
        self.boxes.push(Mailbox { name: name.into(), attributes, messages: Vec::new(), next: 1 });
    }

    pub fn add(&mut self, folder: &str, raw: impl Into<Vec<u8>>, flags: &[&str]) -> u32 {
        let folder = self.folder(folder).expect("a folder of the stand-in");
        let uid = folder.next;
        folder.next += 1;
        folder.messages.push(Stored { uid, flags: flags.iter().map(|f| (*f).into()).collect(), raw: raw.into() });
        uid
    }
}

pub struct Server {
    pub state: Arc<Mutex<State>>,
    pub certificate: CertificateDer<'static>,
    /// The same as text, for a program that reads its authorities from a file.
    #[allow(dead_code)]
    pub pem: String,
    pub imap: u16,
    /// Encrypted from the first byte, as port 465.
    pub smtp: u16,
    /// Encrypted once the client asks, as port 587 and every port but 465.
    pub submission: u16,
}

type Stream = BufReader<StreamOwned<ServerConnection, TcpStream>>;

fn listen(config: Arc<ServerConfig>, asked: bool, serve: impl Fn(Stream) -> std::io::Result<()> + Send + Sync + Clone + 'static) -> u16 {
    let socket = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    thread::spawn(move || {
        for tcp in socket.incoming().flatten() {
            let (config, serve) = (config.clone(), serve.clone());
            thread::spawn(move || {
                if !asked || starttls(&tcp).is_ok() {
                    let _ = serve(BufReader::new(StreamOwned::new(ServerConnection::new(config).unwrap(), tcp)));
                }
            });
        }
    });
    port
}

/// What is said in the clear, until the client asks for encryption.
fn starttls(mut tcp: &TcpStream) -> std::io::Result<()> {
    tcp.write_all(b"220 stand-in ready\r\n")?;
    for line in BufReader::new(tcp).lines() {
        let verb = line?.split(' ').next().unwrap_or_default().to_uppercase();
        let answer: &[u8] = match verb.as_str() {
            "EHLO" => b"250-stand-in\r\n250 STARTTLS\r\n",
            "STARTTLS" => return tcp.write_all(b"220 go on\r\n"),
            _ => b"530 encrypt first\r\n",
        };
        tcp.write_all(answer)?;
    }
    Err(std::io::ErrorKind::UnexpectedEof.into())
}

impl Server {
    pub fn start(state: State) -> Self {
        let made = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into(), "localhost".into()]).unwrap();
        let certificate = made.cert.der().clone();
        let key = PrivatePkcs8KeyDer::from(made.signing_key.serialize_der());
        let config = Arc::new(ServerConfig::builder().with_no_client_auth().with_single_cert(vec![certificate.clone()], key.into()).unwrap());
        let state = Arc::new(Mutex::new(state));
        let (a, b, c) = (state.clone(), state.clone(), state.clone());
        let imap = listen(config.clone(), false, move |stream| imap(stream, &a));
        let submission = listen(config.clone(), true, move |stream| smtp(stream, &c));
        let smtp = listen(config, false, move |mut stream| {
            say(&mut stream, "220 stand-in ready")?;
            smtp(stream, &b)
        });
        Self { state, certificate, pem: made.cert.pem(), imap, smtp, submission }
    }
}

fn line(stream: &mut Stream) -> std::io::Result<String> {
    let mut bytes = Vec::new();
    if stream.read_until(b'\n', &mut bytes)? == 0 {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    Ok(String::from_utf8_lossy(&bytes).trim_end().to_owned())
}

fn say(stream: &mut Stream, text: impl AsRef<[u8]>) -> std::io::Result<()> {
    let out = stream.get_mut();
    out.write_all(text.as_ref())?;
    out.write_all(b"\r\n")?;
    out.flush()
}

fn unquote(text: &str) -> String {
    text.trim().trim_matches('"').replace("\\\"", "\"").replace("\\\\", "\\")
}

/// The first word of the arguments, between quotes or not, and the rest.
fn argument(text: &str) -> (String, &str) {
    let text = text.trim_start();
    if !text.starts_with('"') {
        let (word, rest) = text.split_once(' ').unwrap_or((text, ""));
        return (word.into(), rest);
    }
    let bytes = text.as_bytes();
    let mut end = 1;
    while end < bytes.len() && bytes[end] != b'"' {
        end += if bytes[end] == b'\\' { 2 } else { 1 };
    }
    (unquote(&text[..=end]), text[end + 1..].trim_start())
}

fn within(set: &str, number: u32) -> bool {
    set.split(',').any(|part| match part.split_once(':') {
        Some((a, "*")) => a.parse::<u32>().is_ok_and(|a| number >= a),
        Some((a, b)) => a.parse::<u32>().is_ok_and(|a| number >= a) && b.parse::<u32>().is_ok_and(|b| number <= b),
        None => part.parse() == Ok(number),
    })
}

fn split(raw: &[u8]) -> (&[u8], &[u8]) {
    let at = raw.windows(4).position(|w| w == b"\r\n\r\n").map_or(raw.len(), |i| i + 4);
    raw.split_at(at)
}

fn found(message: &Stored, query: &str) -> bool {
    let text = String::from_utf8_lossy(&message.raw).to_lowercase();
    let mut rest = query.trim();
    while !rest.is_empty() {
        let (key, tail) = argument(rest);
        rest = tail;
        let ok = match key.as_str() {
            "ALL" => true,
            "UNSEEN" => !message.flags.iter().any(|f| f == "\\Seen"),
            "FLAGGED" => message.flags.iter().any(|f| f == "\\Flagged"),
            "CHARSET" => {
                rest = argument(rest).1;
                true
            }
            "TEXT" => {
                let (word, tail) = argument(rest);
                rest = tail;
                text.contains(&word.to_lowercase())
            }
            "HEADER" => {
                let (_, tail) = argument(rest);
                let (word, tail) = argument(tail);
                rest = tail;
                text.contains(&word.to_lowercase())
            }
            _ => false,
        };
        if !ok {
            return false;
        }
    }
    true
}

fn imap(mut stream: Stream, state: &Mutex<State>) -> std::io::Result<()> {
    say(&mut stream, "* OK stand-in ready")?;
    let mut open = String::new();
    loop {
        let mut command = line(&mut stream)?;
        // A word sent apart, without waiting: {5+}
        while command.ends_with("+}") {
            let size: usize = command[command.rfind('{').unwrap() + 1..command.len() - 2].parse().unwrap();
            let mut word = vec![0; size];
            stream.read_exact(&mut word)?;
            command.truncate(command.rfind('{').unwrap());
            command += &format!("\"{}\"{}", String::from_utf8_lossy(&word), line(&mut stream)?);
        }
        let (tag, rest) = command.split_once(' ').unwrap_or((&command, ""));
        let tag = tag.to_owned();
        let (mut verb, mut rest) = rest.split_once(' ').unwrap_or((rest, ""));
        let by_uid = verb == "UID";
        if by_uid {
            (verb, rest) = rest.split_once(' ').unwrap_or((rest, ""));
        }
        if verb != "LOGIN" {
            state.lock().unwrap().commands.push(command[tag.len() + 1..].to_owned());
        }
        let mut out: Vec<Vec<u8>> = Vec::new();
        let mut answer = "OK done".to_owned();
        match verb {
            "LOGIN" => {
                if !rest.ends_with(&format!("\"{PASSWORD}\"")) {
                    answer = "NO [AUTHENTICATIONFAILED] wrong password".into();
                }
            }
            "CAPABILITY" => out.push(format!("* CAPABILITY IMAP4rev1 {}", state.lock().unwrap().capabilities).into()),
            "NOOP" => {}
            "LIST" => {
                for folder in &state.lock().unwrap().boxes {
                    out.push(format!("* LIST ({}) \"/\" \"{}\"", folder.attributes, folder.name).into());
                }
            }
            "CREATE" => state.lock().unwrap().create(&argument(rest).0, ""),
            "STATUS" => {
                let (name, _) = argument(rest);
                match state.lock().unwrap().folder(&name) {
                    Some(folder) => {
                        let unseen = folder.messages.iter().filter(|m| !m.flags.iter().any(|f| f == "\\Seen")).count();
                        let next = if rest.contains("UIDNEXT") { format!("UIDNEXT {} ", folder.next) } else { String::new() };
                        out.push(format!("* STATUS \"{name}\" ({next}UNSEEN {unseen})").into());
                    }
                    None => answer = "NO no such folder".into(),
                }
            }
            "SELECT" => {
                let (name, _) = argument(rest);
                match state.lock().unwrap().folder(&name) {
                    Some(folder) => {
                        out.push(format!("* {} EXISTS", folder.messages.len()).into());
                        out.push("* OK [UIDVALIDITY 12] stable".into());
                        open = name;
                    }
                    None => answer = "NO no such folder".into(),
                }
            }
            "FETCH" => {
                let (set, parts) = rest.split_once(' ').unwrap();
                let mut state = state.lock().unwrap();
                for (i, message) in state.folder(&open).unwrap().messages.iter_mut().enumerate() {
                    if !within(set, if by_uid { message.uid } else { i as u32 + 1 }) {
                        continue;
                    }
                    let mut row = format!("* {} FETCH (UID {} FLAGS ({}) RFC822.SIZE {}", i + 1, message.uid, message.flags.join(" "), message.raw.len()).into_bytes();
                    let (head, text) = split(&message.raw);
                    let mut part = |name: &str, bytes: &[u8]| {
                        row.extend(format!(" {name} {{{}}}\r\n", bytes.len()).bytes());
                        row.extend(bytes);
                    };
                    if parts.contains("BODY.PEEK[HEADER]") {
                        part("BODY[HEADER]<0>", head);
                    }
                    if parts.contains("BODY.PEEK[TEXT]") {
                        part("BODY[TEXT]<0>", &text[..text.len().min(3072)]);
                    }
                    if parts.contains("BODY[]") {
                        part("BODY[]", &message.raw);
                        if !message.flags.iter().any(|f| f == "\\Seen") {
                            message.flags.push("\\Seen".into());
                        }
                    }
                    row.push(b')');
                    out.push(row);
                }
            }
            "STORE" => {
                let (set, change) = rest.split_once(' ').unwrap();
                let flag = change[change.find('(').unwrap() + 1..change.len() - 1].to_owned();
                for message in &mut state.lock().unwrap().folder(&open).unwrap().messages {
                    if within(set, message.uid) {
                        message.flags.retain(|f| *f != flag);
                        if change.starts_with('+') {
                            message.flags.push(flag.clone());
                        }
                    }
                }
            }
            "MOVE" | "COPY" => {
                let (set, to) = rest.split_once(' ').unwrap();
                let to = argument(to).0;
                let mut state = state.lock().unwrap();
                if state.folder(&to).is_none() {
                    answer = "NO [TRYCREATE] no such folder".into();
                } else {
                    let from = state.folder(&open).unwrap();
                    let taken: Vec<Stored> = from.messages.iter().filter(|m| within(set, m.uid)).cloned().collect();
                    if verb == "MOVE" {
                        from.messages.retain(|m| !within(set, m.uid));
                    }
                    for message in taken {
                        let flags: Vec<&str> = message.flags.iter().map(String::as_str).collect();
                        state.add(&to, message.raw, &flags);
                    }
                }
            }
            "EXPUNGE" => {
                state.lock().unwrap().folder(&open).unwrap().messages.retain(|m| !(m.flags.iter().any(|f| f == "\\Deleted") && within(rest, m.uid)));
            }
            "SEARCH" => {
                let mut state = state.lock().unwrap();
                let uids: Vec<String> = state.folder(&open).unwrap().messages.iter().filter(|m| found(m, rest)).map(|m| m.uid.to_string()).collect();
                out.push(format!("* SEARCH {}", uids.join(" ")).trim_end().into());
            }
            "APPEND" => {
                let (name, rest) = argument(rest);
                let refused = {
                    let mut state = state.lock().unwrap();
                    state.refuse_append || state.folder(&name).is_none()
                };
                if refused {
                    answer = "NO [TRYCREATE] no such folder".into();
                } else {
                    let flags = rest[1..rest.find(')').unwrap()].to_owned();
                    let size: usize = rest[rest.rfind('{').unwrap() + 1..rest.len() - 1].parse().unwrap();
                    say(&mut stream, "+ go on")?;
                    let mut raw = vec![0; size];
                    stream.read_exact(&mut raw)?;
                    line(&mut stream)?;
                    state.lock().unwrap().add(&name, raw, &flags.split(' ').collect::<Vec<_>>());
                }
            }
            "LOGOUT" => {
                say(&mut stream, "* BYE")?;
                return say(&mut stream, format!("{tag} OK done"));
            }
            _ => answer = "BAD unknown command".into(),
        }
        for row in out {
            say(&mut stream, row)?;
        }
        say(&mut stream, format!("{tag} {answer}"))?;
    }
}

fn smtp(mut stream: Stream, state: &Mutex<State>) -> std::io::Result<()> {
    let mut to = Vec::new();
    loop {
        let command = line(&mut stream)?;
        let verb = command.split([' ', ':']).next().unwrap_or_default().to_uppercase();
        match verb.as_str() {
            "EHLO" => say(&mut stream, "250-stand-in\r\n250 AUTH PLAIN")?,
            "AUTH" => say(&mut stream, "235 welcome")?,
            "RCPT" => {
                let address = command[command.find('<').unwrap() + 1..command.find('>').unwrap()].to_owned();
                let refused = address.starts_with("nobody@");
                to.push(address);
                say(&mut stream, if refused { "550 no such person" } else { "250 fine" })?;
            }
            "DATA" => {
                say(&mut stream, "354 go on")?;
                let mut message = String::new();
                loop {
                    let line = line(&mut stream)?;
                    if line == "." {
                        break;
                    }
                    message += &line;
                    message += "\r\n";
                }
                state.lock().unwrap().outbox.push((std::mem::take(&mut to), message));
                say(&mut stream, "250 taken")?;
            }
            "QUIT" => return say(&mut stream, "221 bye"),
            _ => say(&mut stream, "250 fine")?,
        }
    }
}
