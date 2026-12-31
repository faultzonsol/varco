use super::*;
#[path = "../examples/mailbox/server.rs"]
mod server;
use server::{PASSWORD, Server, State};

fn state() -> State {
    let mut state = State { capabilities: "MOVE UIDPLUS LITERAL+".into(), ..Default::default() };
    for (name, attributes) in [("INBOX", ""), ("Sent", "\\Sent"), ("Drafts", "\\Drafts"), ("Trash", "\\Trash"), ("Work/Caff&AOg-", "")] {
        state.create(name, attributes);
    }
    state
}

const LETTER: &str = "From: Ada <ada@example.org>\r\nReply-To: team@example.org\r\nTo: me@example.com, Bob <bob@example.org>\r\nSubject: =?utf-8?Q?Caff=C3=A8?=\r\nMessage-ID: <one@example.org>\r\nReferences: <zero@example.org>\r\nDate: Mon, 02 Nov 2026 10:00:00 +0000\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: quoted-printable\r\n\r\nBuongiorno =C3=A8 luned=C3=AC";

fn settings(server: &Server) -> Settings {
    Settings {
        address: "me@example.com".into(),
        name: "Me, Myself".into(),
        username: String::new(),
        password: PASSWORD.into(),
        imap: "127.0.0.1".into(),
        port: server.imap,
        smtp: "127.0.0.1".into(),
        smtp_port: server.smtp,
        submission: Submission::Tls465,
        signature: String::new(),
    }
}

fn account(server: &Server) -> Account {
    let mut account = Account::new(settings(server)).unwrap();
    account.certificates = vec![server.certificate.clone()];
    account
}

fn list(account: &Account, folder: &str, find: Find, loaded: u32) -> Listing {
    match account.run(Action::List { folder: folder.into(), find, loaded }).unwrap() {
        Outcome::Listed(listing) => listing,
        _ => panic!("not a list"),
    }
}

#[test]
fn settings_are_checked_and_never_printed() {
    let server = Server::start(state());
    let good = settings(&server);
    assert!(!format!("{good:?}").contains(PASSWORD) && !format!("{good:?}").contains("me@example.com"));
    for bad in [
        Settings { address: "me".into(), ..good.clone() },
        Settings { imap: "http://a".into(), ..good.clone() },
        Settings { smtp: "a:25".into(), ..good.clone() },
        Settings { port: 0, ..good.clone() },
        Settings { password: "a\r\nb".into(), ..good.clone() },
        Settings { password: String::new(), ..good.clone() },
    ] {
        assert!(Account::new(bad).is_err());
    }
    let kept: Settings = serde_json::from_str(&serde_json::to_string(&good).unwrap()).unwrap();
    assert!(kept == good);
    let mut wrong = account(&server);
    wrong.settings.password = "wrong".into();
    assert!(wrong.run(Action::Folders).err().unwrap().starts_with("Sign-in failed"));
    // A server nobody vouches for gets no password.
    let mut stranger = account(&server);
    stranger.certificates.clear();
    assert!(stranger.run(Action::Folders).is_err());
}

#[test]
fn folders_lists_search_and_reading_share_one_connection() {
    let mut mail = state();
    for i in 0..PAGE + 5 {
        mail.add("INBOX", format!("From: a@example.org\r\nSubject: number {i}\r\n\r\nbody"), &["\\Seen"]);
    }
    mail.add("INBOX", LETTER, &[]);
    mail.add("INBOX", "Subject: gone\r\n\r\n", &["\\Deleted"]);
    let server = Server::start(mail);
    let account = account(&server);
    let Outcome::Folders(folders) = account.run(Action::Folders).unwrap() else { panic!() };
    assert_eq!(folders.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["Inbox", "Drafts", "Sent", "Trash", "Caffè"]);
    assert_eq!((folders[4].role, folders[4].depth), (Role::Other, 1));
    let Outcome::Unread(unread) = account.run(Action::Unread(vec!["INBOX".into(), "Missing".into()])).unwrap() else { panic!() };
    assert_eq!(unread, [("INBOX".to_owned(), 2)]);

    let next = PAGE + 8;
    assert!(matches!(account.run(Action::Peek("INBOX".into())).unwrap(), Outcome::Peek { next: n, unread: 2 } if n == next));

    let first = list(&account, "INBOX", Find::default(), 0);
    assert!(first.more);
    let row = &first.rows[0];
    assert_eq!((row.subject.as_str(), row.preview.as_str(), row.from.label()), ("Caffè", "Buongiorno è lunedì", "Ada"));
    assert_eq!((row.date, row.seen, row.to.len()), (1_793_613_600, false, 2));
    let rest = list(&account, "INBOX", Find::default(), PAGE);
    assert!(!rest.more && rest.rows.last().unwrap().subject == "number 0");

    let found = list(&account, "INBOX", Find { words: "caff=C3=A8 ada".into(), unread: true, ..Default::default() }, 0);
    assert_eq!((found.total, found.rows.len()), (1, 1));
    list(&account, "INBOX", Find { words: "caffè \"\\ x".into(), ..Default::default() }, 0);
    assert_eq!(server.state.lock().unwrap().commands.last().unwrap(), "UID SEARCH CHARSET UTF-8 TEXT \"caffè\" TEXT \"\\\"\\\\\" TEXT \"x\"");

    let Outcome::Message(message) = account.run(Action::Read { folder: "INBOX".into(), id: row.id, size: row.size }).unwrap() else { panic!() };
    assert_eq!((message.plain.as_str(), message.reply_to[0].address.as_str()), ("Buongiorno è lunedì", "team@example.org"));
    assert_eq!((message.message_id.as_str(), message.references.as_slice()), ("one@example.org", &["zero@example.org".to_owned()][..]));
    let commands = server.state.lock().unwrap().commands.clone();
    assert_eq!(commands.iter().filter(|c| *c == "CAPABILITY").count(), 1);
}

#[test]
fn marks_moves_undo_and_deletion() {
    for capabilities in ["MOVE UIDPLUS", ""] {
        let mut mail = state();
        mail.capabilities = capabilities.into();
        mail.add("INBOX", LETTER, &[]);
        mail.add("INBOX", LETTER.replace("one@", "two@"), &[]);
        let server = Server::start(mail);
        let account = account(&server);
        let rows = list(&account, "INBOX", Find::default(), 0).rows;
        let (two, one) = (rows[0].id, rows[1].id);
        let folder = || "INBOX".to_owned();
        account.run(Action::Mark { folder: folder(), ids: vec![one, two], mark: Mark::Seen, on: true }).unwrap();
        account.run(Action::Mark { folder: folder(), ids: vec![one], mark: Mark::Starred, on: true }).unwrap();
        let rows = list(&account, "INBOX", Find::default(), 0).rows;
        assert!(rows.iter().all(|r| r.seen) && rows[1].starred && !rows[0].starred);

        // Archive does not exist yet.
        account.run(Action::Move { folder: folder(), ids: vec![one], to: "Archive".into() }).unwrap();
        assert_eq!(list(&account, "INBOX", Find::default(), 0).rows.len(), 1);
        assert_eq!(list(&account, "Archive", Find::default(), 0).rows[0].message_id, "one@example.org");
        account.run(Action::Restore { from: "Archive".into(), message_ids: vec!["one@example.org".into()], to: folder() }).unwrap();
        assert!(list(&account, "Archive", Find::default(), 0).rows.is_empty());
        let rows = list(&account, "INBOX", Find::default(), 0).rows;
        assert_eq!(rows[0].message_id, "one@example.org");

        account.run(Action::Delete { folder: folder(), ids: vec![rows[0].id] }).unwrap();
        assert_eq!(list(&account, "INBOX", Find::default(), 0).rows.len(), 1);
        let old = Id { validity: 99, uid: two.uid };
        assert!(account.run(Action::Delete { folder: folder(), ids: vec![old] }).is_err());
        assert_eq!(list(&account, "INBOX", Find::default(), 0).rows.len(), 1);
    }
}

fn outgoing() -> Outgoing {
    Outgoing {
        to: "Ada <ada@example.org>; bob@example.org,".into(),
        bcc: "carl@example.org".into(),
        subject: "Greetings".into(),
        body: "Hello from Varco\n.\nBye".into(),
        attachments: vec![Attachment { name: "../note.txt".into(), kind: "text/plain".into(), bytes: (*b"attached").into() }],
        in_reply_to: Some("one@example.org".into()),
        references: vec!["zero@example.org".into(), "one@example.org".into()],
        sent: Some("Sent".into()),
        ..Default::default()
    }
}

#[test]
fn a_draft_is_saved_sent_filed_and_removed() {
    let server = Server::start(state());
    let account = account(&server);
    let half = Outgoing { to: "\"Winter, Ada\" <ada@example.org>, bob@".into(), sent: None, ..outgoing() };
    account.run(Action::SaveDraft { folder: "Drafts".into(), draft: Box::new(half) }).unwrap();
    let saved = list(&account, "Drafts", Find::default(), 0).rows.remove(0);
    assert_eq!((saved.to.len(), saved.to[0].address.as_str()), (1, "ada@example.org"));
    let id = saved.id;
    let again = Outgoing { draft: Some(("Drafts".into(), id)), ..outgoing() };
    account.run(Action::SaveDraft { folder: "Drafts".into(), draft: Box::new(again) }).unwrap();
    let rows = list(&account, "Drafts", Find::default(), 0).rows;
    assert_eq!(rows.len(), 1);
    let Outcome::Message(draft) = account.run(Action::Read { folder: "Drafts".into(), id: rows[0].id, size: rows[0].size }).unwrap() else { panic!() };
    assert_eq!((draft.to.len(), draft.bcc[0].address.as_str(), draft.attachments[0].name.as_str()), (2, "carl@example.org", "note.txt"));
    assert_eq!((&draft.attachments[0].bytes[..], draft.plain.trim_end()), (&b"attached"[..], "Hello from Varco\n.\nBye"));

    let mail = Outgoing { draft: Some(("Drafts".into(), rows[0].id)), ..outgoing() };
    assert!(matches!(account.run(Action::Send(Box::new(mail))), Ok(Outcome::Sent { filed: true })));
    assert!(list(&account, "Drafts", Find::default(), 0).rows.is_empty());
    assert_eq!(list(&account, "Sent", Find::default(), 0).rows[0].subject, "Greetings");
    let state = server.state.lock().unwrap();
    let (to, message) = &state.outbox[0];
    assert_eq!(to, &["ada@example.org", "bob@example.org", "carl@example.org"]);
    // A name with a comma goes encoded, so that no server takes it for two people.
    assert!(message.contains("From: =?utf-8?b?TWUsIE15c2VsZg==?= <me@example.com>"), "{message}");
    assert!(message.contains("In-Reply-To: <one@example.org>"), "{message}");
    assert!(message.contains("References: <zero@example.org> <one@example.org>") && !message.contains("carl@"));
}

#[test]
fn sending_says_what_happened() {
    let mut mail = state();
    mail.refuse_append = true;
    let server = Server::start(mail);
    let account = account(&server);
    assert!(matches!(account.run(Action::Send(Box::new(outgoing()))), Ok(Outcome::Sent { filed: false })));
    let refused = account.run(Action::Send(Box::new(Outgoing { to: "nobody@example.org".into(), ..outgoing() })));
    assert_eq!(refused.err(), Some("The server refused the message. Check the recipients."));
    for bad in [
        Outgoing { to: "invalid".into(), ..outgoing() },
        Outgoing { to: String::new(), bcc: String::new(), ..outgoing() },
        Outgoing { subject: "hello\r\nBcc: other@example.com".into(), ..outgoing() },
        Outgoing { attachments: vec![Attachment { name: "a".into(), kind: "a/b".into(), bytes: vec![0; MAX_ATTACHED + 1].into() }], ..outgoing() },
    ] {
        assert!(account.run(Action::Send(Box::new(bad))).is_err());
    }
    assert_eq!(server.state.lock().unwrap().outbox.len(), 1);
}

/// 587: nothing is said before the connection is encrypted, and a server that cannot encrypt gets nothing.
#[test]
fn starttls_is_required() {
    use std::io::{BufRead, BufReader, Write};
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let server = Server::start(state());
    let mut account = account(&server);
    account.settings.submission = Submission::StartTls587;
    account.settings.smtp_port = socket.local_addr().unwrap().port();
    let handle = std::thread::spawn(move || {
        let (tcp, _) = socket.accept().unwrap();
        let mut stream = BufReader::new(tcp);
        write!(stream.get_mut(), "220 ready\r\n").unwrap();
        let mut said = Vec::new();
        let mut line = String::new();
        while stream.read_line(&mut line).unwrap_or(0) > 0 {
            said.push(line.split_whitespace().next().unwrap_or_default().to_owned());
            write!(stream.get_mut(), "250-plain\r\n250 AUTH PLAIN\r\n").unwrap();
            line.clear();
        }
        said
    });
    assert!(account.run(Action::Send(Box::new(outgoing()))).is_err());
    let said = handle.join().unwrap();
    assert!(said.iter().all(|verb| ["EHLO", "QUIT"].contains(&verb.as_str())), "{said:?}");
}

#[test]
fn sends_where_encryption_is_asked_for() {
    let server = Server::start(state());
    let mut account = account(&server);
    (account.settings.smtp_port, account.settings.submission) = (server.submission, Submission::StartTls587);
    account.greet().unwrap();
    account.run(Action::Send(Box::new(outgoing()))).unwrap();
    assert_eq!(server.state.lock().unwrap().outbox.len(), 1);
}

#[test]
fn file_names_stay_in_their_folder() {
    assert_eq!(file_name("../../.bashrc"), "bashrc");
    assert_eq!(file_name("C:\\temp\\a b.pdf"), "a b.pdf");
    assert_eq!(file_name("..\u{7}"), "attachment");
    let long = file_name(&format!("{}.pdf", "è".repeat(300)));
    assert!(long.len() <= 200 && long.ends_with(".pdf"));
    assert_eq!(Person { name: "Rossi, Ada".into(), address: "a@b.c".into() }.to_string(), "\"Rossi, Ada\" <a@b.c>");
    assert!(valid_people("Ada <a@b.co>, c@d.eu") && valid_people("") && !valid_people("ada"));
}

/// A page and a small picture beside it.
fn pictured(page: &str, disposition: &str) -> String {
    format!("From: Ada <ada@example.org>\r\nTo: me@example.com\r\nSubject: The receipt\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=b\r\n\r\n--b\r\nContent-Type: text/html\r\n\r\n{page}\r\n--b\r\nContent-Type: image/png; name=receipt.png\r\nContent-Disposition: {disposition}; filename=receipt.png\r\nContent-Transfer-Encoding: base64\r\nContent-ID: <f_1>\r\n\r\niVBORw0KGgo=\r\n--b--\r\n")
}

#[test]
fn a_small_picture_is_left_out_only_when_the_page_draws_it() {
    let shown = |page, disposition| crate::mailbox::read(pictured(page, disposition).as_bytes()).unwrap().attachments.len();
    assert_eq!(shown("<p>Here it is.</p>", "attachment"), 1);
    assert_eq!(shown("<p>Here it is.</p>", "inline"), 1);
    assert_eq!(shown("<p>Here it is.</p><img src=\"cid:f_1\">", "attachment"), 1);
    assert_eq!(shown("<p>Ada</p><img src=\"cid:f_1\">", "inline"), 0);
}

#[test]
fn a_draft_says_when_plain_text_would_lose_its_formatting() {
    let formatted = |html: &str, plain: &str| {
        let raw = format!("From: a@b.co\r\nMIME-Version: 1.0\r\nContent-Type: multipart/alternative; boundary=b\r\n\r\n--b\r\nContent-Type: text/plain\r\n\r\n{plain}\r\n--b\r\nContent-Type: text/html\r\n\r\n{html}\r\n--b--\r\n");
        crate::mailbox::read(raw.as_bytes()).unwrap().formatted
    };
    assert!(!formatted("<div>Hello Ada,</div><div><br></div><div>see you at nine.</div>", "Hello Ada,\r\n\r\nsee you\r\nat nine."));
    assert!(formatted("<p>See you at <b>nine</b>.</p>", "See you at nine."));
    assert!(formatted("<p>The <a href='https://example.org/'>plan</a></p>", "The plan"));
    assert!(!crate::mailbox::read(b"From: a@b.co\r\n\r\nHello").unwrap().formatted);
}
