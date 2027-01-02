//! When something needs an administrator, polkit asks who is at the computer. This passes the question to
//! the panel and the password to polkit's own helper, which alone checks it and tells polkit.
use std::{collections::HashMap, io::{BufRead, BufReader, Write}, process::{Command, Stdio}, sync::{Arc, Mutex, PoisonError}};
use zbus::{blocking::{Connection, Proxy, connection::Builder}, message::Header, zvariant::{OwnedValue, Value}};

use crate::ask::Ask;

const PATH: &str = "/org/varco/Agent";
const POLKIT: &str = "org.freedesktop.PolicyKit1";
const HELPER: &str = "/usr/lib/polkit-1/polkit-agent-helper-1";

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.PolicyKit1.Error")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    Failed(String),
    Cancelled(String),
}

type Waiting = Arc<Mutex<HashMap<String, async_channel::Sender<Option<String>>>>>;

struct Agent { ask: async_channel::Sender<Ask>, waiting: Waiting }

#[derive(Debug, PartialEq)]
enum Said { Right, Wrong(Option<String>), Nothing }

/// One conversation with the helper. `password` answers what it asks in secret.
fn check(helper: &str, user: &str, cookie: &str, password: &str) -> std::io::Result<Said> {
    let mut child = Command::new(helper).arg(user).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let (mut to, from) = (child.stdin.take().expect("It is a pipe"), child.stdout.take().expect("It is a pipe"));
    writeln!(to, "{cookie}")?;
    let (mut words, mut said) = (None, Said::Nothing);
    for line in BufReader::new(from).lines() {
        let line = line?;
        match line.split_once(' ').map_or((line.as_str(), ""), |(kind, rest)| (kind, rest)) {
            ("PAM_PROMPT_ECHO_OFF", _) => writeln!(to, "{password}")?,
            // A question that is not for a password has no answer here.
            ("PAM_PROMPT_ECHO_ON", _) => writeln!(to)?,
            ("PAM_ERROR_MSG", text) => words = Some(text.trim().to_owned()).filter(|text| !text.is_empty()),
            ("SUCCESS", _) => { said = Said::Right; break }
            ("FAILURE", _) => { said = Said::Wrong(words.take()); break }
            _ => {}
        }
    }
    drop(to);
    child.wait()?;
    Ok(said)
}

/// Who may answer: this person when they are among the administrators, else the first of these.
fn chosen(identities: Vec<(String, HashMap<String, OwnedValue>)>, own: u32, names: &str) -> Option<String> {
    let known: Vec<(u32, &str)> = names.lines().filter_map(|line| { let mut parts = line.split(':'); let name = parts.next()?; Some((parts.nth(1)?.parse().ok()?, name)) }).collect();
    let ids: Vec<u32> = identities.into_iter().filter(|(kind, _)| kind == "unix-user").filter_map(|(_, mut about)| u32::try_from(about.remove("uid")?).ok()).collect();
    let id = if ids.contains(&own) { own } else { *ids.first()? };
    known.iter().find(|(known, _)| *known == id).map(|(_, name)| (*name).to_owned())
}

fn own() -> u32 { std::fs::metadata("/proc/self").map_or(u32::MAX, |about| std::os::unix::fs::MetadataExt::uid(&about)) }

#[zbus::interface(name = "org.freedesktop.PolicyKit1.AuthenticationAgent")]
impl Agent {
    #[allow(clippy::too_many_arguments)]
    async fn begin_authentication(&self, #[zbus(header)] header: Header<'_>, #[zbus(connection)] bus: &zbus::Connection, _action: String, message: String, _icon: String,
        _details: HashMap<String, String>, cookie: String, identities: Vec<(String, HashMap<String, OwnedValue>)>) -> Result<(), Refused> {
        // Only polkit may have a password asked.
        let polkit = zbus::fdo::DBusProxy::new(bus).await?.get_name_owner(POLKIT.try_into().expect("It is a name")).await.map_err(zbus::Error::from)?;
        if header.sender().map(|sender| sender.as_str()) != Some(polkit.as_str()) { return Err(Refused::Failed("Only polkit asks here".into())) }
        let names = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
        let Some(user) = chosen(identities, own(), &names) else { return Err(Refused::Failed("There is no administrator".into())) };
        let mut wrong = None;
        loop {
            let (tell, told) = async_channel::bounded(1);
            self.waiting.lock().unwrap_or_else(PoisonError::into_inner).insert(cookie.clone(), tell.clone());
            let asked = self.ask.try_send(Ask::Password { message: message.clone(), user: user.clone(), wrong: wrong.take(), answer: tell });
            let password = if asked.is_ok() { told.recv().await.ok().flatten() } else { None };
            self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&cookie);
            let Some(password) = password else { return Err(Refused::Cancelled("The person said no".into())) };
            let (user, cookie) = (user.clone(), cookie.clone());
            let (tell, told) = async_channel::bounded(1);
            std::thread::spawn(move || { let _ = tell.try_send(check(HELPER, &user, &cookie, &password)); });
            match told.recv().await {
                Ok(Ok(Said::Right)) => return Ok(()),
                Ok(Ok(Said::Wrong(words))) => wrong = Some(words.unwrap_or_else(|| "That password is not right.".into())),
                Ok(Ok(Said::Nothing)) | Err(_) => return Err(Refused::Failed("The password could not be checked".into())),
                Ok(Err(error)) => return Err(Refused::Failed(format!("The password could not be checked: {error}"))),
            }
        }
    }

    fn cancel_authentication(&self, cookie: String) {
        if let Some(waiting) = self.waiting.lock().unwrap_or_else(PoisonError::into_inner).remove(&cookie) {
            let _ = waiting.try_send(None);
            let _ = self.ask.try_send(Ask::Withdrawn);
        }
    }
}

/// Answers for this session from now on. Keep what it gives.
pub fn serve(ask: async_channel::Sender<Ask>) -> zbus::Result<Connection> {
    let bus = Builder::system()?.serve_at(PATH, Agent { ask, waiting: Waiting::default() })?.build()?;
    let login = Proxy::new(&bus, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
    let session = match std::env::var("XDG_SESSION_ID") {
        Ok(session) if !session.is_empty() => session,
        _ => {
            let path: zbus::zvariant::OwnedObjectPath = login.call("GetSessionByPID", &(std::process::id(),))?;
            Proxy::new(&bus, "org.freedesktop.login1", path, "org.freedesktop.login1.Session")?.get_property("Id")?
        }
    };
    let subject = ("unix-session", HashMap::from([("session-id", Value::from(session))]));
    Proxy::new(&bus, POLKIT, "/org/freedesktop/PolicyKit1/Authority", "org.freedesktop.PolicyKit1.Authority")?
        .call::<_, _, ()>("RegisterAuthenticationAgent", &(subject, "en_US.UTF-8", PATH))?;
    Ok(bus)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_helper_hears_the_cookie_and_the_password_and_its_answer_counts() {
        let dir = tempfile::tempdir().unwrap();
        let helper = dir.path().join("helper");
        std::fs::write(&helper, "#!/bin/sh\nread cookie\nprintf 'PAM_PROMPT_ECHO_OFF Password: \\n'\nread password\n\
            if [ \"$1 $cookie $password\" = \"anna c00kie a b\" ]; then echo SUCCESS; else printf 'PAM_ERROR_MSG Locked out\\nFAILURE\\n'; fi\n").unwrap();
        std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o700)).unwrap();
        let helper = helper.to_str().unwrap();
        assert_eq!(check(helper, "anna", "c00kie", "a b").unwrap(), Said::Right);
        assert_eq!(check(helper, "anna", "c00kie", "a").unwrap(), Said::Wrong(Some("Locked out".into())));
        assert_eq!(check("/bin/true", "anna", "", "").map_or(Said::Nothing, |said| said), Said::Nothing);
    }

    #[test]
    fn the_person_at_the_computer_answers_before_root() {
        let user = |uid: u32| ("unix-user".to_owned(), HashMap::from([("uid".to_owned(), OwnedValue::from(uid))]));
        let names = "root:x:0:0:root:/root:/bin/bash\nanna:x:1000:1000::/home/anna:/bin/bash\n";
        assert_eq!(chosen(vec![user(0), user(1000)], 1000, names).as_deref(), Some("anna"));
        assert_eq!(chosen(vec![user(0)], 1000, names).as_deref(), Some("root"));
        assert_eq!(chosen(vec![("unix-group".into(), HashMap::new())], 1000, names), None);
    }
}
