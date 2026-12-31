//! A mailbox of invented people on this computer, to try the window without an account:
//! `cargo run -p varco-mail-core --example mailbox`, then what it prints.
// The tests of the crate look at the rest of it.
#[allow(dead_code)]
mod server;

use mail_parser::DateTime;
use server::{PASSWORD, Server, State};

const HOUR: i64 = 3600;

struct Letter {
    folder: &'static str,
    from: &'static str,
    to: &'static str,
    subject: &'static str,
    hours: i64,
    flags: &'static [&'static str],
    body: &'static str,
    file: Option<(&'static str, &'static str, usize)>,
}

const ME: &str = "Robin Vale <robin@example.org>";
const SEEN: &[&str] = &["\\Seen"];
const HTML: &str = "<html><body><h2>Winter at the library</h2><p>Dear reader,</p><p>the <b>new reading room</b> opens on Monday. It has forty seats, a long table for groups, and a window over the canal.</p><ul><li>Open from eight to eight</li><li>Quiet hours from two</li><li>Tea in the hall on Fridays</li></ul><p>See the <a href=\"https://example.org/library/winter\">winter calendar</a> or <a href=\"https://example.net/seat\">keep a seat</a>.</p><img src=\"https://example.net/pixel.gif\" width=1 height=1><p>The City Library</p></body></html>";

const LETTERS: &[Letter] = &[
    Letter { folder: "INBOX", from: "Marta Lindqvist <marta@example.com>", to: ME, subject: "Ridge walk on Saturday", hours: 1, flags: &[], body: "Hi Robin,\n\nthe forecast is clear until four, so I would start early: seven at the station, up by the hut, and lunch on the ridge.\n\nThe way up is here: https://example.org/ridge\n\nCan you bring the big thermos? Tomas has the stove.\n\nMarta\n\nOn 12 December 2026, Robin Vale wrote:\n> Saturday works for me. Who else is coming?\n> I can drive from the station if we are more than four.\n", file: Some(("Ridge map.pdf", "application/pdf", 214_000)) },
    Letter { folder: "INBOX", from: "City Library <news@library.example.org>", to: ME, subject: "The new reading room opens on Monday", hours: 3, flags: &[], body: HTML, file: None },
    Letter { folder: "INBOX", from: "June Okafor <june@example.com>", to: "Robin Vale <robin@example.org>, Paolo Conti <paolo@example.net>", subject: "Photos from the workshop", hours: 6, flags: &["\\Seen", "\\Flagged"], body: "Two of the best ones. The second is my favourite: you can see the light coming in from the yard.\n\nTell me which one should go on the wall.\n\nJune", file: Some(("Workshop.jpg", "image/jpeg", 1_840_000)) },
    Letter { folder: "INBOX", from: "Tomas Reyes <tomas@example.com>", to: ME, subject: "Re: Bike repair", hours: 22, flags: &["\\Seen", "\\Answered"], body: "The part came in this morning. Bring the bike any day after three and it takes half an hour.\n\nTomas", file: None },
    Letter { folder: "INBOX", from: "Harbour Cooperative <members@harbour.example.net>", to: ME, subject: "Your membership for 2027", hours: 27, flags: SEEN, body: "Dear member,\n\nyour membership renews on the first of January. There is nothing you need to do.\n\nThe cooperative", file: Some(("Membership 2027.pdf", "application/pdf", 61_000)) },
    Letter { folder: "INBOX", from: "Ines Moreau <ines@example.com>", to: ME, subject: "Dinner next week?", hours: 50, flags: SEEN, body: "We are back on Tuesday. Wednesday or Thursday at ours, whatever is easier for you.\n\nInes", file: None },
    Letter { folder: "INBOX", from: "Leo Marsh <leo@example.net>", to: ME, subject: "Keys of the workshop", hours: 74, flags: SEEN, body: "I left them in the blue box next to the door. The code has not changed.\n\nLeo", file: None },
    Letter { folder: "INBOX", from: "Nadia Brandt <nadia@example.com>", to: ME, subject: "The book you lent me", hours: 120, flags: &["\\Seen", "\\Flagged"], body: "I finished it on the train and missed my stop. Do you have the next one?\n\nNadia", file: None },
    Letter { folder: "INBOX", from: "Choir <choir@example.org>", to: ME, subject: "Rehearsal moves to Thursday", hours: 170, flags: SEEN, body: "The hall is taken on Wednesday. Same time, one day later.", file: None },
    Letter { folder: "INBOX", from: "Paolo Conti <paolo@example.net>", to: ME, subject: "Parcel received", hours: 240, flags: SEEN, body: "It came this morning and everything is whole. Thank you!\n\nPaolo", file: None },
    Letter { folder: "Sent", from: ME, to: "Tomas Reyes <tomas@example.com>", subject: "Bike repair", hours: 30, flags: SEEN, body: "Hi Tomas,\n\nthe back brake is stuck again. Do you have the part?\n\nRobin", file: None },
    Letter { folder: "Drafts", from: ME, to: "Ines Moreau <ines@example.com>", subject: "Re: Dinner next week?", hours: 20, flags: &["\\Seen", "\\Draft"], body: "Thursday is perfect. Shall I bring", file: None },
    Letter { folder: "Junk", from: "Prize office <win@prizes.example.net>", to: ME, subject: "You have been chosen!!", hours: 40, flags: &[], body: "Claim now.", file: None },
    Letter { folder: "Home", from: "Marta Lindqvist <marta@example.com>", to: ME, subject: "Paint colors", hours: 400, flags: SEEN, body: "The green one, then.", file: None },
];

fn raw(letter: &Letter, number: usize, now: i64) -> String {
    let date = DateTime::from_timestamp(now - letter.hours * HOUR).to_rfc822();
    let kind = if letter.body.starts_with("<html") { "text/html" } else { "text/plain" };
    let body = letter.body.replace('\n', "\r\n");
    let head = format!("From: {}\r\nTo: {}\r\nSubject: {}\r\nDate: {date}\r\nMessage-ID: <{number}@example.org>\r\nMIME-Version: 1.0\r\n", letter.from, letter.to, letter.subject);
    match letter.file {
        None => format!("{head}Content-Type: {kind}; charset=utf-8\r\n\r\n{body}"),
        Some((name, mime, size)) => {
            let filler = format!("{}\r\n", "A".repeat(76)).repeat(size * 4 / 3 / 76);
            format!("{head}Content-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: {kind}; charset=utf-8\r\n\r\n{body}\r\n--b\r\nContent-Type: {mime}\r\nContent-Disposition: attachment; filename=\"{name}\"\r\nContent-Transfer-Encoding: base64\r\n\r\n{filler}--b--\r\n")
        }
    }
}

fn main() -> std::io::Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut state = State { capabilities: "MOVE UIDPLUS LITERAL+".into(), ..Default::default() };
    for (name, attributes) in [("INBOX", ""), ("Drafts", "\\Drafts"), ("Sent", "\\Sent"), ("Archive", "\\Archive"), ("Junk", "\\Junk"), ("Trash", "\\Trash"), ("Home", ""), ("Travel", "")] {
        state.create(name, attributes);
    }
    // The newest has the highest number, as on a real server.
    let mut letters: Vec<_> = LETTERS.iter().enumerate().collect();
    letters.sort_by_key(|(_, l)| -l.hours);
    for (number, letter) in letters {
        state.add(letter.folder, raw(letter, number, now), letter.flags);
    }
    let server = Server::start(state);
    let file = std::env::temp_dir().join("varco-mailbox.pem");
    std::fs::write(&file, &server.pem)?;
    println!("Address   robin@example.org\nPassword  {PASSWORD}\nIncoming  127.0.0.1 port {}\nOutgoing  127.0.0.1 port {}\n\nSSL_CERT_FILE={} cargo run -p varco-mail", server.imap, server.submission, file.display());
    loop {
        std::thread::park();
    }
}
