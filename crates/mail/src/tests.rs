use super::*;
use lettre::transport::smtp::client::Certificate;
use rustls::{
    ServerConfig, ServerConnection,
    pki_types::{CertificateDer, PrivatePkcs8KeyDer},
};
use std::{
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::Arc,
    thread,
};

struct Server {
    socket: TcpListener,
    config: Arc<ServerConfig>,
    cert: CertificateDer<'static>,
}

impl Server {
    fn new() -> Self {
        let cert = rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()]).unwrap();
        let key = PrivatePkcs8KeyDer::from(cert.signing_key.serialize_der());
        let cert = cert.cert.der().clone();
        let config = ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.clone()], key.into())
            .unwrap();
        Self {
            socket: TcpListener::bind("127.0.0.1:0").unwrap(),
            config: config.into(),
            cert,
        }
    }
    fn port(&self) -> u16 {
        self.socket.local_addr().unwrap().port()
    }
    fn accept(&self) -> TcpStream {
        self.socket.set_nonblocking(true).unwrap();
        for _ in 0..500 {
            if let Ok((tcp, _)) = self.socket.accept() {
                tcp.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
                return tcp;
            }
            thread::sleep(Duration::from_millis(10));
        }
        panic!("mail client did not connect")
    }
    fn secure(&self, tcp: TcpStream) -> StreamOwned<ServerConnection, TcpStream> {
        StreamOwned::new(ServerConnection::new(self.config.clone()).unwrap(), tcp)
    }
}
fn account(port: u16, mode: Submission) -> Account {
    Account::new(
        "a@example.com",
        "",
        "test-only".into(),
        "127.0.0.1",
        &port.to_string(),
        "127.0.0.1",
        mode,
    )
    .unwrap()
}
fn line(r: &mut impl BufRead) -> String {
    let mut s = String::new();
    assert!(r.read_line(&mut s).unwrap() > 0);
    s
}
#[test]
fn rejects_bad_settings_and_multiline_headers() {
    assert!(
        Account::new(
            "a@example.com",
            "",
            "abc".into(),
            "http://a",
            "993",
            "b",
            Submission::Tls465
        )
        .is_err()
    );
    let a = account(993, Submission::Tls465);
    assert!(
        a.compose(
            "b@example.com",
            "hello\r\nBcc: other@example.com",
            "body".into()
        )
        .is_err()
    );
    assert!(a.compose("invalid", "hi", "body".into()).is_err());
}

#[test]
fn tls_imap_headers_body_and_flags() {
    let server = Server::new();
    let mut roots = RootCertStore::empty();
    roots.add(server.cert.clone()).unwrap();
    let a = account(server.port(), Submission::Tls465);
    let handle = thread::spawn(move || {
        for _ in 0..4 {
            let mut r = BufReader::new(server.secure(server.accept()));
            let header = "From: Ada <ada@example.org>\r\nReply-To: team@example.org\r\nSubject: =?utf-8?Q?Caff=C3=A8?=\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\n";
            let body = format!("{header}Buongiorno =C3=A8 luned=C3=AC");
            write!(r.get_mut(), "* OK mail ready\r\n").unwrap();
            loop {
                r.get_mut().flush().unwrap();
                let cmd = line(&mut r);
                let (tag, q) = cmd.split_once(' ').unwrap();
                let out = r.get_mut();
                if q.starts_with("LOGIN ") {
                    assert!(q.contains("a@example.com"));
                } else if q.starts_with("SELECT ") {
                    write!(out, "* 1 EXISTS\r\n* OK [UIDVALIDITY 12] stable\r\n").unwrap();
                } else if q.starts_with("FETCH 1:1 ") {
                    assert!(q.contains("BODY.PEEK"));
                    write!(out,"* 1 FETCH (UID 93 FLAGS () RFC822.SIZE {} BODY[HEADER]<0> {{{}}}\r\n{header})\r\n",body.len(),header.len()).unwrap();
                } else if q.starts_with("UID FETCH 93 ") {
                    write!(
                        out,
                        "* 1 FETCH (UID 93 BODY[]<0> {{{}}}\r\n{body})\r\n",
                        body.len()
                    )
                    .unwrap();
                } else if q.starts_with("UID STORE 93 ") {
                    assert!(q.contains("+FLAGS (\\Flagged)") || q.contains("-FLAGS (\\Seen)"));
                    write!(out, "* 1 FETCH (UID 93 FLAGS (\\Flagged))\r\n").unwrap();
                } else if q.starts_with("LOGOUT") {
                    write!(out, "* BYE done\r\n{tag} OK LOGOUT\r\n").unwrap();
                    out.flush().unwrap();
                    break;
                } else {
                    panic!("unexpected {q}")
                }
                write!(out, "{tag} OK complete\r\n").unwrap();
            }
        }
    });
    let Outcome::Loaded(list) = a.receive(Action::List(0), roots.clone()).unwrap() else {
        panic!()
    };
    let msg = &list.rows[0];
    assert_eq!(msg.subject, "Caffè");
    assert_eq!(msg.reply_to, "team@example.org");
    assert!(!msg.seen);
    let Outcome::Body(body) = a.receive(msg.read(), roots.clone()).unwrap() else {
        panic!()
    };
    assert_eq!(body, "Buongiorno è lunedì");
    assert!(matches!(
        a.receive(Action::Star(msg.id, true), roots.clone()),
        Ok(Outcome::Star(true))
    ));
    assert!(matches!(
        a.receive(Action::Seen(msg.id, false), roots),
        Ok(Outcome::Seen(false))
    ));
    handle.join().unwrap();
}

#[test]
fn sends_over_implicit_tls_and_required_starttls() {
    for mode in [Submission::Tls465, Submission::StartTls587] {
        let server = Server::new();
        let port = server.port();
        let a = account(993, mode);
        let params = TlsParameters::builder(a.smtp.clone())
            .add_root_certificate(Certificate::from_der(server.cert.to_vec()).unwrap())
            .build()
            .unwrap();
        let handle = thread::spawn(move || {
            let mut tcp = server.accept();
            if mode == Submission::StartTls587 {
                let mut r = BufReader::new(&mut tcp);
                write!(r.get_mut(), "220 smtp.local ready\r\n").unwrap();
                assert!(line(&mut r).starts_with("EHLO "));
                write!(r.get_mut(), "250-smtp.local\r\n250 STARTTLS\r\n").unwrap();
                assert_eq!(line(&mut r), "STARTTLS\r\n");
                write!(r.get_mut(), "220 ready\r\n").unwrap();
            }
            let mut r = BufReader::new(server.secure(tcp));
            if mode == Submission::Tls465 {
                write!(r.get_mut(), "220 smtp.local ready\r\n").unwrap();
            }
            assert!(line(&mut r).starts_with("EHLO "));
            write!(r.get_mut(), "250-smtp.local\r\n250 AUTH PLAIN\r\n").unwrap();
            assert!(line(&mut r).starts_with("AUTH PLAIN "));
            write!(r.get_mut(), "235 OK\r\n").unwrap();
            assert!(line(&mut r).starts_with("MAIL FROM:<a@example.com>"));
            write!(r.get_mut(), "250 OK\r\n").unwrap();
            assert!(line(&mut r).starts_with("RCPT TO:<b@example.com>"));
            write!(r.get_mut(), "250 OK\r\n").unwrap();
            assert_eq!(line(&mut r), "DATA\r\n");
            write!(r.get_mut(), "354 proceed\r\n").unwrap();
            let mut data = String::new();
            while !data.ends_with("\r\n.\r\n") {
                data.push_str(&line(&mut r));
            }
            assert!(data.contains("Subject: Greetings\r\n"));
            assert!(data.contains("Hello from Varco"));
            write!(r.get_mut(), "250 Accepted\r\n").unwrap();
            if line(&mut r).starts_with("QUIT") {
                write!(r.get_mut(), "221 Bye\r\n").unwrap();
            }
        });
        let mail = a
            .compose("b@example.com", "Greetings", "Hello from Varco".into())
            .unwrap();
        assert!(matches!(a.send(mail, params, port), Ok(Outcome::Sent)));
        handle.join().unwrap();
    }
}

#[test]
fn rejects_an_untrusted_imap_server_before_login() {
    let server = Server::new();
    let a = account(server.port(), Submission::Tls465);
    let handle = thread::spawn(move || {
        let mut r = BufReader::new(server.secure(server.accept()));
        let mut command = String::new();
        assert!(r.read_line(&mut command).is_err());
        assert!(command.is_empty());
    });
    assert!(a.run(Action::List(0)).is_err());
    handle.join().unwrap();
}

#[test]
fn refuses_smtp_without_starttls() {
    let server = Server::new();
    let port = server.port();
    let a = account(993, Submission::StartTls587);
    let handle = thread::spawn(move || {
        let mut r = BufReader::new(server.accept());
        write!(r.get_mut(), "220 smtp.local ready\r\n").unwrap();
        assert!(line(&mut r).starts_with("EHLO "));
        write!(r.get_mut(), "250-smtp.local\r\n250 AUTH PLAIN\r\n").unwrap();
        let mut next = String::new();
        let _ = r.read_line(&mut next);
        assert!(next.is_empty() || next.starts_with("QUIT"));
    });
    let mail = a
        .compose("b@example.com", "Greetings", "Hello".into())
        .unwrap();
    let params = TlsParameters::new(a.smtp.clone()).unwrap();
    assert!(a.send(mail, params, port).is_err());
    handle.join().unwrap();
}
