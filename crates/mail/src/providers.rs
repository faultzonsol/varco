//! Mail servers from an address, so that most people type an address and a password and nothing else.
//! Known providers come from this table. For the others the usual names on their own domain are proposed, and
//! nothing is asked of a third party.
use crate::Submission;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Servers {
    pub imap: String,
    pub port: u16,
    pub smtp: String,
    pub submission: Submission,
    /// What the provider wants in place of the usual password.
    pub hint: Option<&'static str>,
    /// Whether these are the provider's published servers, or a guess from the domain.
    pub known: bool,
}

const APP_PASSWORD: Option<&str> = Some("This provider needs an app password. Create one in your account's security settings.");

type Row = (&'static [&'static str], &'static str, &'static str, Submission, Option<&'static str>);

const KNOWN: &[Row] = &[
    (&["gmail.com", "googlemail.com"], "imap.gmail.com", "smtp.gmail.com", Submission::Tls465, APP_PASSWORD),
    (&["icloud.com", "me.com", "mac.com"], "imap.mail.me.com", "smtp.mail.me.com", Submission::StartTls587, APP_PASSWORD),
    (&["yahoo.com", "yahoo.it", "yahoo.co.uk", "yahoo.fr", "yahoo.de", "yahoo.es", "ymail.com"], "imap.mail.yahoo.com", "smtp.mail.yahoo.com", Submission::Tls465, APP_PASSWORD),
    (&["aol.com"], "imap.aol.com", "smtp.aol.com", Submission::Tls465, APP_PASSWORD),
    (&["fastmail.com", "fastmail.fm"], "imap.fastmail.com", "smtp.fastmail.com", Submission::Tls465, APP_PASSWORD),
    (&["zoho.com"], "imap.zoho.com", "smtp.zoho.com", Submission::Tls465, None),
    (&["gmx.com"], "imap.gmx.com", "mail.gmx.com", Submission::StartTls587, None),
    (&["gmx.de", "gmx.net", "gmx.at", "gmx.ch"], "imap.gmx.net", "mail.gmx.net", Submission::StartTls587, None),
    (&["web.de"], "imap.web.de", "smtp.web.de", Submission::StartTls587, None),
    (&["posteo.de", "posteo.net"], "posteo.de", "posteo.de", Submission::Tls465, None),
    (&["mailbox.org"], "imap.mailbox.org", "smtp.mailbox.org", Submission::Tls465, None),
    (&["libero.it", "iol.it", "inwind.it", "blu.it"], "imapmail.libero.it", "smtp.libero.it", Submission::Tls465, None),
    (&["virgilio.it"], "in.virgilio.it", "out.virgilio.it", Submission::Tls465, None),
    (&["orange.fr", "wanadoo.fr"], "imap.orange.fr", "smtp.orange.fr", Submission::Tls465, None),
];

/// Providers that accept only their own sign-in page, which Mail cannot show.
const BROWSER_ONLY: &[&str] = &["outlook.com", "hotmail.com", "hotmail.it", "live.com", "live.it", "msn.com"];

fn domain(address: &str) -> Option<String> {
    let (name, domain) = address.trim().rsplit_once('@')?;
    let domain = domain.to_lowercase();
    (!name.is_empty() && domain.contains('.') && !domain.starts_with('.') && !domain.ends_with('.')).then_some(domain)
}

pub fn servers(address: &str) -> Option<Servers> {
    let domain = domain(address)?;
    if let Some((_, imap, smtp, submission, hint)) = KNOWN.iter().find(|row| row.0.contains(&domain.as_str())) {
        return Some(Servers { imap: (*imap).into(), port: 993, smtp: (*smtp).into(), submission: *submission, hint: *hint, known: true });
    }
    Some(Servers {
        imap: format!("imap.{domain}"),
        port: 993,
        smtp: format!("smtp.{domain}"),
        submission: Submission::StartTls587,
        hint: None,
        known: false,
    })
}

/// Why an address cannot be used here, before a password is typed.
pub fn refused(address: &str) -> Option<&'static str> {
    BROWSER_ONLY.contains(&domain(address)?.as_str()).then_some("This provider only allows sign-in through its own web page, which Mail does not support yet.")
}

/// Whether the provider files a copy of what is sent by itself: a second one would show twice.
pub(crate) fn files_sent_mail(smtp: &str) -> bool {
    smtp.eq_ignore_ascii_case("smtp.gmail.com")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_providers_guesses_and_refusals() {
        let known = servers(" Ada@GMAIL.com ").unwrap();
        assert_eq!((known.imap.as_str(), known.known), ("imap.gmail.com", true));
        assert!(known.hint.is_some() && files_sent_mail(&known.smtp));
        let guess = servers("ada@example.org").unwrap();
        assert_eq!((guess.imap.as_str(), guess.smtp.as_str(), guess.known), ("imap.example.org", "smtp.example.org", false));
        for bad in ["", "ada", "@example.org", "ada@", "ada@localhost", "ada@example."] {
            assert!(servers(bad).is_none(), "{bad}");
        }
        assert!(refused("ada@outlook.com").is_some() && refused("ada@example.org").is_none());
    }
}

