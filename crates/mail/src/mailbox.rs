use crate::{Action, Attachment, Find, Folder, Header, Id, Listing, Live, MAX_MESSAGE, Mark, Message, Outcome, PAGE, Person, Result, Role, text};
use imap::types::Flag;
use imap_proto::NameAttribute;
use mail_parser::{AddressList, MessageParser};

/// Folder names travel in a form of UTF-7 (RFC 3501, 5.1.3).
fn decode(name: &str) -> String {
    const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";
    let mut out = String::new();
    let mut rest = name;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        let tail = &rest[at + 1..];
        let Some(end) = tail.find('-') else {
            out.push_str(&rest[at..]);
            return out;
        };
        if end == 0 {
            out.push('&');
        } else {
            let (mut bits, mut held, mut units) = (0u32, 0, Vec::new());
            for byte in tail[..end].bytes() {
                let Some(digit) = DIGITS.iter().position(|d| *d == byte) else { continue };
                bits = bits << 6 | digit as u32;
                held += 6;
                if held >= 16 {
                    held -= 16;
                    units.push((bits >> held) as u16);
                    bits &= (1 << held) - 1;
                }
            }
            out.push_str(&String::from_utf16_lossy(&units));
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

fn role(path: &str, name: &str, attributes: &[NameAttribute<'_>]) -> Role {
    if path.eq_ignore_ascii_case("INBOX") {
        return Role::Inbox;
    }
    for attribute in attributes {
        match attribute {
            NameAttribute::Drafts => return Role::Drafts,
            NameAttribute::Sent => return Role::Sent,
            NameAttribute::Archive => return Role::Archive,
            NameAttribute::All => return Role::All,
            NameAttribute::Junk => return Role::Junk,
            NameAttribute::Trash => return Role::Trash,
            _ => {}
        }
    }
    // Servers that do not say what a folder is for.
    match name.to_lowercase().as_str() {
        "drafts" | "draft" | "bozze" | "brouillons" | "entwürfe" | "borradores" => Role::Drafts,
        "sent" | "sent items" | "sent messages" | "sent mail" | "posta inviata" | "inviata" | "envoyés" | "gesendet" | "enviados" => Role::Sent,
        "archive" | "archives" | "archivio" | "archiv" => Role::Archive,
        "junk" | "spam" | "junk e-mail" | "bulk mail" | "posta indesiderata" => Role::Junk,
        "trash" | "deleted" | "deleted items" | "deleted messages" | "bin" | "cestino" | "corbeille" | "papierkorb" | "papelera" => Role::Trash,
        _ => Role::Other,
    }
}

fn people(list: Option<AddressList<'_>>) -> Vec<Person> {
    list.map(|list| {
        list.mailboxes()
            .filter_map(|m| Some(Person { name: m.name().unwrap_or_default().trim().into(), address: m.address()?.trim().into() }))
            .collect()
    })
    .unwrap_or_default()
}

fn set(ids: &[Id]) -> String {
    ids.iter().map(|id| id.uid.to_string()).collect::<Vec<_>>().join(",")
}

fn quoted(text: &str) -> String {
    format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
}

pub(crate) fn read(raw: &[u8]) -> Result<Message> {
    let mail = MessageParser::new().parse(raw).ok_or("Cannot decode this message.")?;
    let plain = mail.text_bodies().map(|s| s.replace("\r\n", "\n")).collect::<Vec<_>>().join("\n");
    // Both forms say the same: the one with links, unless it was only ever plain text.
    let html = mail.html_body().filter(|p| p.is_content_type("text", "html")).filter_map(|p| p.html_utf8()).collect::<Vec<_>>().join("<hr>");
    let shown = if html.is_empty() { text::plain(&plain) } else { text::html(&html) };
    let formatted = !html.is_empty() && text::says_more(&html, &shown, &plain);
    // A picture sent "inline" beside the text, as Apple Mail does, is a part of the body and not an attachment.
    let listed: Vec<_> = mail.attachments().map(|p| p.id()).collect();
    let attachments = mail
        .attachments()
        .chain(mail.html_body().filter(|p| !p.is_text() && !listed.contains(&p.id())))
        .filter_map(|part| {
            let kind = part.content_type().map(|t| format!("{}/{}", t.ctype(), t.subtype().unwrap_or("octet-stream")).to_lowercase()).unwrap_or_else(|| "application/octet-stream".into());
            let bytes = if part.is_message() { part.raw_body().to_vec() } else { part.decoded().into_owned() };
            // The small pictures a page is made of, as logos: only the ones it shows itself, and that nobody attached.
            let drawn = part.content_id().is_some_and(|id| html.contains(&format!("cid:{}", id.trim_matches(['<', '>']))));
            if drawn && kind.starts_with("image/") && bytes.len() < 20 * 1024 && !part.content_disposition().is_some_and(|d| d.is_attachment()) {
                return None;
            }
            let name = match part.attachment_name() {
                Some(name) => crate::file_name(name),
                None if part.is_message() => "message.eml".into(),
                None => format!("attachment.{}", kind.rsplit(['/', '+']).next().filter(|s| s.chars().all(|c| c.is_ascii_alphanumeric())).unwrap_or("bin")),
            };
            Some(Attachment { name, kind, bytes: bytes.into() })
        })
        .collect();
    let mut references: Vec<String> = mail.references().map(|l| l.iter().map(str::to_owned).collect()).unwrap_or_default();
    // The first says where it began, the last ones where it is now.
    if references.len() > 20 {
        references.drain(1..references.len() - 19);
    }
    Ok(Message {
        from: people(mail.from()).into_iter().next().unwrap_or_default(),
        reply_to: people(mail.reply_to()),
        to: people(mail.to()),
        cc: people(mail.cc()),
        bcc: people(mail.bcc()),
        subject: mail.subject().unwrap_or_default().trim().into(),
        date: mail.date().map(|d| d.to_timestamp()).unwrap_or_default(),
        message_id: mail.message_id().unwrap_or_default().into(),
        references,
        text: shown,
        plain,
        formatted,
        attachments,
    })
}

fn header(item: &imap::types::Fetch<'_>, validity: u32) -> Option<Header> {
    let (uid, head) = (item.uid?, item.header()?);
    if item.flags().contains(&Flag::Deleted) {
        return None;
    }
    let mut raw = head.to_vec();
    raw.extend_from_slice(item.text().unwrap_or_default());
    let mail = MessageParser::new().parse(&raw)?;
    let html = mail.html_body().find(|p| p.is_content_type("text", "html")).and_then(|p| p.html_utf8());
    let plain = mail.text_body().find(|p| p.is_content_type("text", "plain") || p.content_type().is_none()).and_then(|p| p.text());
    let start = match (plain, html) {
        (Some(plain), _) if !plain.trim().is_empty() => plain.into_owned(),
        (_, Some(html)) => text::html_words(&html),
        _ => String::new(),
    };
    Some(Header {
        id: Id { validity, uid },
        from: people(mail.from()).into_iter().next().unwrap_or_default(),
        to: people(mail.to()),
        subject: mail.subject().unwrap_or_default().trim().into(),
        preview: text::preview(&start),
        date: mail.date().map(|d| d.to_timestamp()).unwrap_or_default(),
        seen: item.flags().contains(&Flag::Seen),
        starred: item.flags().contains(&Flag::Flagged),
        answered: item.flags().contains(&Flag::Answered),
        attachments: mail.is_content_type("multipart", "mixed"),
        message_id: mail.message_id().unwrap_or_default().into(),
        size: item.size.unwrap_or(u32::MAX),
    })
}

impl Live {
    /// Opens the folder, or goes on in it. How many messages it has is fresh only with `again`.
    fn open(&mut self, folder: &str, again: bool) -> Result<(u32, u32)> {
        if let Some((open, validity)) = &self.folder
            && open == folder
            && !again
        {
            return Ok((*validity, 0));
        }
        self.folder = None;
        let mailbox = self.session.select(folder).map_err(|_| "Cannot open this folder.")?;
        let validity = mailbox.uid_validity.ok_or("The server does not number the messages of this folder.")?;
        self.folder = Some((folder.into(), validity));
        Ok((validity, mailbox.exists))
    }

    /// The messages asked for are still the ones their numbers meant.
    fn at(&mut self, folder: &str, ids: &[Id]) -> Result<()> {
        let (validity, _) = self.open(folder, false)?;
        if ids.is_empty() || ids.iter().any(|id| id.validity != validity) {
            return Err("The folder has changed. Refresh it and try again.");
        }
        Ok(())
    }

    pub(crate) fn perform(&mut self, action: Action) -> Result<Outcome> {
        match action {
            Action::Folders => self.folders().map(Outcome::Folders),
            Action::Peek(folder) => {
                let status = self.session.status(&folder, "(UIDNEXT UNSEEN)").map_err(|_| "Cannot look for new mail.")?;
                Ok(Outcome::Peek { next: status.uid_next.unwrap_or_default(), unread: status.unseen.unwrap_or_default() })
            }
            Action::Unread(folders) => Ok(Outcome::Unread(
                folders
                    .into_iter()
                    .filter_map(|folder| {
                        let unread = self.session.status(&folder, "(UNSEEN)").ok()?.unseen?;
                        Some((folder, unread))
                    })
                    .collect(),
            )),
            Action::List { folder, find, loaded } => self.list(&folder, &find, loaded).map(Outcome::Listed),
            Action::Read { folder, id, size } => {
                if size > MAX_MESSAGE {
                    return Err("This message is larger than 48 MB. Open it on your provider's site.");
                }
                self.at(&folder, &[id])?;
                let data = self.session.uid_fetch(id.uid.to_string(), "(UID BODY[])").map_err(|_| "Cannot load the message.")?;
                let raw = data.iter().find(|f| f.uid == Some(id.uid)).and_then(|f| f.body()).ok_or("The message is no longer in this folder.")?;
                read(raw).map(|m| Outcome::Message(Box::new(m)))
            }
            Action::Mark { folder, ids, mark, on } => {
                self.at(&folder, &ids)?;
                let flag = match mark {
                    Mark::Seen => "\\Seen",
                    Mark::Starred => "\\Flagged",
                };
                self.session
                    .uid_store(set(&ids), format!("{}FLAGS.SILENT ({flag})", if on { "+" } else { "-" }))
                    .map_err(|_| "Cannot change the message.")?;
                Ok(Outcome::Done)
            }
            Action::Move { folder, ids, to } => self.relocate(&folder, &ids, &to).map(|_| Outcome::Done),
            Action::Restore { from, message_ids, to } => {
                let (validity, _) = self.open(&from, true)?;
                let mut ids = Vec::new();
                for id in message_ids.iter().filter(|id| !id.is_empty() && !id.contains(|c: char| c.is_control() || !c.is_ascii())) {
                    let found = self.session.uid_search(format!("HEADER Message-ID {}", quoted(id))).map_err(|_| "Cannot find the message to bring back.")?;
                    ids.extend(found.into_iter().max().map(|uid| Id { validity, uid }));
                }
                if ids.is_empty() {
                    return Err("Cannot find the message to bring back. Look in the folder it went to.");
                }
                self.relocate(&from, &ids, &to).map(|_| Outcome::Done)
            }
            Action::Delete { folder, ids } => self.delete(&folder, &ids).map(|_| Outcome::Done),
            Action::Send(_) | Action::SaveDraft { .. } => unreachable!("handled by the account"),
        }
    }

    fn folders(&mut self) -> Result<Vec<Folder>> {
        let names = self.session.list(None, Some("*")).map_err(|_| "Cannot list the folders.")?;
        let mut folders: Vec<Folder> = names
            .iter()
            .filter(|n| !n.attributes().contains(&NameAttribute::NoSelect))
            .map(|n| {
                let path = n.name().to_owned();
                let delimiter = n.delimiter().filter(|d| !d.is_empty()).unwrap_or("/");
                let parts: Vec<&str> = path.split(delimiter).filter(|p| !p.eq_ignore_ascii_case("INBOX") && *p != "[Gmail]" && *p != "[Google Mail]").collect();
                let name = parts.last().map_or_else(|| "Inbox".into(), |p| decode(p));
                let role = role(&path, &name, n.attributes());
                Folder { depth: if role == Role::Other { parts.len().saturating_sub(1) } else { 0 }, path, name, role, unread: 0 }
            })
            .collect();
        // One folder for each use: a second with the same name is one of the person's own.
        for i in 0..folders.len() {
            if folders[i].role != Role::Other && folders[..i].iter().any(|f| f.role == folders[i].role) {
                folders[i].role = Role::Other;
            }
        }
        folders.sort_by(|a, b| a.role.cmp(&b.role).then_with(|| a.path.to_lowercase().cmp(&b.path.to_lowercase())));
        if folders.is_empty() {
            folders.push(Folder { path: "INBOX".into(), name: "Inbox".into(), depth: 0, role: Role::Inbox, unread: 0 });
        }
        Ok(folders)
    }

    fn list(&mut self, folder: &str, find: &Find, loaded: u32) -> Result<Listing> {
        const PARTS: &str = "(UID FLAGS RFC822.SIZE BODY.PEEK[HEADER]<0.65536> BODY.PEEK[TEXT]<0.3072>)";
        let (validity, exists) = self.open(folder, true)?;
        if exists == 0 {
            return Ok(Listing { rows: Vec::new(), total: 0, more: false });
        }
        let (messages, total) = if find.is_all() {
            let end = exists.saturating_sub(loaded);
            if end == 0 {
                return Ok(Listing { rows: Vec::new(), total: exists, more: false });
            }
            let start = end.saturating_sub(PAGE) + 1;
            (self.session.fetch(format!("{start}:{end}"), PARTS), exists)
        } else {
            let mut found: Vec<u32> = self.session.uid_search(self.query(find)).map_err(|_| "The server could not search this folder.")?.into_iter().collect();
            found.sort_unstable_by(|a, b| b.cmp(a));
            let page: Vec<Id> = found.iter().skip(loaded as usize).take(PAGE as usize).map(|uid| Id { validity, uid: *uid }).collect();
            if page.is_empty() {
                return Ok(Listing { rows: Vec::new(), total: found.len() as u32, more: false });
            }
            (self.session.uid_fetch(set(&page), PARTS), found.len() as u32)
        };
        let mut rows: Vec<Header> = messages.map_err(|_| "Cannot download the messages.")?.iter().filter_map(|item| header(item, validity)).collect();
        rows.sort_by_key(|row| std::cmp::Reverse(row.id.uid));
        Ok(Listing { rows, total, more: loaded + PAGE < total })
    }

    fn query(&self, find: &Find) -> String {
        let mut query = Vec::new();
        if find.unread {
            query.push("UNSEEN".into());
        }
        if find.starred {
            query.push("FLAGGED".into());
        }
        let words: String = find.words.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        for word in words.split_whitespace().take(12) {
            query.push(match word {
                _ if word.is_ascii() => format!("TEXT {}", quoted(word)),
                _ if self.literals => format!("TEXT {{{}+}}\r\n{word}", word.len()),
                _ => format!("TEXT {}", quoted(word)),
            });
        }
        let query = query.join(" ");
        if query.is_ascii() { query } else { format!("CHARSET UTF-8 {query}") }
    }

    fn relocate(&mut self, folder: &str, ids: &[Id], to: &str) -> Result<()> {
        self.at(folder, ids)?;
        if folder == to {
            return Ok(());
        }
        const FAILED: &str = "Cannot move the message.";
        let set = set(ids);
        let copy = |live: &mut Self| if live.moves { live.session.uid_mv(&set, to) } else { live.session.uid_copy(&set, to) };
        match copy(self) {
            Ok(()) => {}
            // The folder is not there yet.
            Err(imap::Error::No(_)) => {
                self.session.create(to).map_err(|_| FAILED)?;
                copy(self).map_err(|_| FAILED)?;
            }
            Err(_) => return Err(FAILED),
        }
        if self.moves { Ok(()) } else { self.erase(&set).map_err(|_| "The message was copied, but not removed from this folder.") }
    }

    pub(crate) fn delete(&mut self, folder: &str, ids: &[Id]) -> Result<()> {
        self.at(folder, ids)?;
        self.erase(&set(ids)).map_err(|_| "Cannot delete the message.")
    }

    /// Without UIDPLUS a server can only empty the whole folder of what any program marked: then the mark alone is
    /// left, and the list skips it.
    fn erase(&mut self, set: &str) -> imap::Result<()> {
        self.session.uid_store(set, "+FLAGS.SILENT (\\Deleted)")?;
        if self.expunges {
            self.session.uid_expunge(set)?;
        }
        Ok(())
    }

    pub(crate) fn append(&mut self, folder: &str, message: &[u8], flags: &[Flag<'static>]) -> Result<()> {
        const FAILED: &str = "Cannot save the message on the server.";
        if folder.contains(['\r', '\n', '\0']) {
            return Err(FAILED);
        }
        // The library puts the name between quotes and no more.
        let name = folder.replace('\\', "\\\\").replace('"', "\\\"");
        match self.session.append(&name, message).flags(flags.iter().cloned()).finish() {
            Ok(_) => Ok(()),
            Err(imap::Error::No(_)) => {
                self.session.create(folder).map_err(|_| FAILED)?;
                self.session.append(&name, message).flags(flags.iter().cloned()).finish().map(|_| ()).map_err(|_| FAILED)
            }
            Err(_) => Err(FAILED),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_names_and_uses() {
        assert_eq!(decode("Entw&APw-rfe"), "Entwürfe");
        assert_eq!(decode("R&-D"), "R&D");
        assert_eq!(decode("&U,BTFw-"), "台北");
        assert_eq!(decode("broken &AP"), "broken &AP");
        assert_eq!(role("inbox", "inbox", &[]), Role::Inbox);
        assert_eq!(role("Posta", "Posta", &[NameAttribute::Trash]), Role::Trash);
        assert_eq!(role("INBOX.Sent Items", "Sent Items", &[]), Role::Sent);
        assert_eq!(role("Work", "Work", &[]), Role::Other);
    }
}
