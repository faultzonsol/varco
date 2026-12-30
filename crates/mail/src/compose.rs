use crate::{Account, Attachment, MAX_ATTACHED, Outcome, Outgoing, Result, TIMEOUT, providers};
use imap::types::Flag;
use lettre::{
    Message, SmtpTransport, Transport,
    address::Envelope,
    message::{Attachment as Part, Mailbox, Mailboxes, MultiPart, SinglePart, header::{self, ContentType}},
    transport::smtp::{
        authentication::Credentials,
        client::{Certificate, Tls, TlsParameters},
    },
};

fn people(list: &str) -> Result<Vec<Mailbox>> {
    let list = list.trim().trim_end_matches([',', ';', ' ']);
    if list.is_empty() {
        return Ok(Vec::new());
    }
    if list.contains(['\n', '\r', '\0']) {
        return Err("Check the recipient addresses.");
    }
    let list: Mailboxes = list.replace(';', ",").parse().map_err(|_| "Check the recipient addresses. Separate them with commas.")?;
    Ok(list.into_iter().collect())
}

/// The addresses of a draft that are whole.
fn whole(list: &str) -> Vec<Mailbox> {
    let mut quoted = false;
    let pieces = list.split(|c| {
        quoted ^= c == '"';
        !quoted && matches!(c, ',' | ';')
    });
    pieces.filter_map(|piece| people(piece).ok()).flatten().collect()
}

/// Whether every address in the field can be written to. An empty field is fine.
pub fn valid_people(list: &str) -> bool {
    people(list).is_ok()
}

fn part(file: &Attachment) -> SinglePart {
    let kind = ContentType::parse(&file.kind).unwrap_or_else(|_| ContentType::parse("application/octet-stream").unwrap());
    Part::new(crate::file_name(&file.name)).body(file.bytes.to_vec(), kind)
}

impl Account {
    pub(crate) fn message(&self, mail: &Outgoing, draft: bool) -> Result<Message> {
        if mail.subject.contains(['\n', '\r', '\0']) {
            return Err("Write the subject on one line.");
        }
        if mail.attachments.iter().map(|a| a.bytes.len()).sum::<usize>() > MAX_ATTACHED {
            return Err("The attachments are too large to send. The limit is 18 MB in all.");
        }
        let name = (!self.settings.name.is_empty()).then(|| self.settings.name.clone());
        let mut builder = Message::builder().from(Mailbox::new(name, self.address.clone())).date_now().message_id(None);
        // A draft may still hold half an address: it is saved without it, and nothing else is lost.
        let list = |list: &str| if draft { Ok(whole(list)) } else { people(list) };
        let (to, cc, bcc) = (list(&mail.to)?, list(&mail.cc)?, list(&mail.bcc)?);
        if !draft && to.is_empty() && cc.is_empty() && bcc.is_empty() {
            return Err("Add at least one recipient.");
        }
        for mailbox in to {
            builder = builder.to(mailbox);
        }
        for mailbox in cc {
            builder = builder.cc(mailbox);
        }
        for mailbox in bcc {
            builder = builder.bcc(mailbox);
        }
        if draft {
            let own = self.address.clone();
            builder = builder.keep_bcc().envelope(Envelope::new(Some(own.clone()), vec![own]).map_err(|_| "Cannot prepare this draft.")?);
        }
        let clean = |id: &str| !id.is_empty() && !id.contains(|c: char| c.is_control() || c.is_whitespace() || matches!(c, '<' | '>'));
        if let Some(id) = mail.in_reply_to.as_ref().filter(|id| clean(id)) {
            builder = builder.in_reply_to(format!("<{id}>"));
        }
        let references: Vec<String> = mail.references.iter().filter(|id| clean(id)).map(|id| format!("<{id}>")).collect();
        if !references.is_empty() {
            builder = builder.references(references.join(" "));
        }
        builder = builder.subject(&*mail.subject).header(header::MIME_VERSION_1_0);
        let body = SinglePart::plain(mail.body.clone());
        if mail.attachments.is_empty() {
            builder.singlepart(body)
        } else {
            builder.multipart(mail.attachments.iter().fold(MultiPart::mixed().singlepart(body), |mail, file| mail.singlepart(part(file))))
        }
        .map_err(|_| "Cannot prepare this message.")
    }

    pub(crate) fn tls(&self) -> Result<TlsParameters> {
        self.certificates
            .iter()
            .filter_map(|c| Certificate::from_der(c.to_vec()).ok())
            .fold(TlsParameters::builder(self.settings.smtp.clone()), |tls, certificate| tls.add_root_certificate(certificate))
            .build()
            .map_err(|_| "Cannot set up encryption for outgoing mail.")
    }

    fn transport(&self) -> Result<SmtpTransport> {
        let tls = match self.settings.submission {
            crate::Submission::Tls465 => Tls::Wrapper(self.tls()?),
            crate::Submission::StartTls587 => Tls::Required(self.tls()?),
        };
        Ok(SmtpTransport::relay(&self.settings.smtp)
            .map_err(|_| "Check the outgoing mail server.")?
            .port(self.settings.smtp_port)
            .tls(tls)
            .timeout(Some(TIMEOUT))
            .credentials(Credentials::new(self.settings.username.clone(), self.settings.password.clone()))
            .build())
    }

    /// Signs in to the outgoing server and leaves.
    pub(crate) fn greet(&self) -> Result<()> {
        match self.transport()?.test_connection() {
            Ok(true) => Ok(()),
            Err(e) if e.is_permanent() => Err("The outgoing mail server did not accept the sign-in. Check its settings."),
            _ => Err("Receiving works, but the outgoing mail server did not answer. Check its name and port."),
        }
    }

    pub(crate) fn submit(&self, message: &Message) -> Result<()> {
        self.transport()?.send(message).map(|_| ()).map_err(|e| {
            if e.is_permanent() {
                "The server refused the message. Check the recipients."
            } else {
                "The server did not confirm the message. Look in Sent before sending it again."
            }
        })
    }

    pub(crate) fn deliver(&self, mail: Outgoing) -> Result<Outcome> {
        let message = self.message(&mail, false)?;
        self.submit(&message)?;
        // It has left: from here nothing may look like a failure to send.
        let copy = mail.sent.filter(|_| !providers::files_sent_mail(&self.settings.smtp));
        let filed = copy.is_none_or(|folder| self.with(|live| live.append(&folder, &message.formatted(), &[Flag::Seen])).is_ok());
        if let Some((folder, id)) = mail.draft {
            let _ = self.with(|live| live.delete(&folder, &[id]));
        }
        Ok(Outcome::Sent { filed })
    }
}
