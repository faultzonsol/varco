//! The login, asked from greetd: it knows the accounts and opens the session, this only carries the password.
use std::{error::Error, fs, io::{Read, Write}, os::unix::net::UnixStream};

use serde_json::{Value, json};

/// What the person gets once they are in.
const SESSION: &str = "/usr/lib/varco/session";

/// The account and the name of the person this computer was installed for: the first that is not of the system.
pub fn person() -> Option<(String, String)> { person_in(&fs::read_to_string("/etc/passwd").ok()?) }

fn person_in(users: &str) -> Option<(String, String)> {
    let mut all: Vec<_> = users.lines().filter_map(|line| {
        let parts: Vec<_> = line.split(':').collect();
        let id: u32 = parts.get(2)?.parse().ok()?;
        let whole = parts.get(4)?.split(',').next()?.trim();
        (1000..60000).contains(&id).then(|| (id, parts[0].to_owned(), if whole.is_empty() { parts[0] } else { whole }.to_owned()))
    }).collect();
    all.sort();
    all.into_iter().next().map(|(_, account, name)| (account, name))
}

fn ask(greetd: &mut (impl Read + Write), question: &Value) -> Result<Value, Box<dyn Error>> {
    let text = serde_json::to_vec(question)?;
    greetd.write_all(&(text.len() as u32).to_ne_bytes())?;
    greetd.write_all(&text)?;
    let mut size = [0; 4];
    greetd.read_exact(&mut size)?;
    let size = u32::from_ne_bytes(size);
    if size > 65_536 { return Err("greetd said too much".into()) }
    let mut answer = vec![0; size as usize];
    greetd.read_exact(&mut answer)?;
    Ok(serde_json::from_slice(&answer)?)
}

/// Whether the password was right. The session then starts as soon as this program and its compositor end.
pub fn open(account: &str, password: &str) -> Result<bool, Box<dyn Error>> {
    let mut greetd = UnixStream::connect(std::env::var_os("GREETD_SOCK").ok_or("greetd is not there")?)?;
    enter(&mut greetd, account, password)
}

fn enter(greetd: &mut (impl Read + Write), account: &str, password: &str) -> Result<bool, Box<dyn Error>> {
    let mut answer = ask(greetd, &json!({ "type": "create_session", "username": account }))?;
    // Each question is answered once: a second one for the password would only hear the same again.
    for _ in 0..8 {
        match answer["type"].as_str() {
            Some("auth_message") => {
                let secret = answer["auth_message_type"] == "secret";
                answer = ask(greetd, &json!({ "type": "post_auth_message_response", "response": secret.then_some(password) }))?;
            }
            Some("success") => {
                let started = ask(greetd, &json!({ "type": "start_session", "cmd": [SESSION], "env": [] }))?;
                return if started["type"] == "success" { Ok(true) } else { Err(said(&started).into()) };
            }
            _ => break,
        }
    }
    let wrong = answer["error_type"] == "auth_error";
    let _ = ask(greetd, &json!({ "type": "cancel_session" }));
    if wrong { Ok(false) } else { Err(said(&answer).into()) }
}

fn said(answer: &Value) -> String { answer["description"].as_str().unwrap_or("the login did not answer as it should").to_owned() }

#[cfg(test)]
mod tests {
    use std::{os::unix::net::UnixStream, thread};

    use super::*;

    #[test]
    fn the_person_is_the_first_account_that_is_not_of_the_system() {
        let users = "root:x:0:0:root:/root:/bin/bash\n_greetd:x:995:995:Varco login:/var/lib/greetd:/usr/sbin/nologin\nsam:x:1001:1001::/home/sam:/bin/bash\nrobin:x:1000:1000:Robin Vale,,,:/home/robin:/bin/bash\nnobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin\n";
        assert_eq!(person_in(users), Some(("robin".into(), "Robin Vale".into())));
        assert_eq!(person_in("sam:x:1001:1001::/home/sam:/bin/bash"), Some(("sam".into(), "sam".into())));
        assert_eq!(person_in("root:x:0:0:root:/root:/bin/bash"), None);
    }

    /// A stand-in that says each answer in turn, and gives back what it was asked.
    fn greetd(answers: Vec<Value>, password: &str) -> (Result<bool, String>, Vec<Value>) {
        let (mut ours, mut theirs) = UnixStream::pair().unwrap();
        let said = thread::spawn(move || {
            let mut heard = Vec::new();
            for answer in answers {
                let mut size = [0; 4];
                if theirs.read_exact(&mut size).is_err() { break }
                let mut text = vec![0; u32::from_ne_bytes(size) as usize];
                theirs.read_exact(&mut text).unwrap();
                heard.push(serde_json::from_slice(&text).unwrap());
                let text = answer.to_string();
                theirs.write_all(&(text.len() as u32).to_ne_bytes()).unwrap();
                theirs.write_all(text.as_bytes()).unwrap();
            }
            heard
        });
        let result = enter(&mut ours, "robin", password).map_err(|error| error.to_string());
        drop(ours);
        (result, said.join().unwrap())
    }

    #[test]
    fn only_the_right_password_starts_the_session() {
        let question = json!({ "type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: " });
        let (result, heard) = greetd(vec![question.clone(), json!({ "type": "success" }), json!({ "type": "success" })], "a quiet harbour");
        assert_eq!(result, Ok(true));
        assert_eq!(heard[1]["response"], "a quiet harbour");
        assert_eq!(heard[2]["cmd"][0], SESSION);
        let (result, heard) = greetd(vec![question, json!({ "type": "error", "error_type": "auth_error", "description": "no" }), json!({ "type": "success" })], "wrong");
        assert_eq!(result, Ok(false));
        assert_eq!(heard[2]["type"], "cancel_session");
        let (result, _) = greetd(vec![json!({ "type": "error", "error_type": "error", "description": "no such service" }), json!({ "type": "success" })], "");
        assert_eq!(result, Err("no such service".into()));
    }
}
