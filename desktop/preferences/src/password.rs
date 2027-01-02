//! The password of the lock screen. Only a slow, salted hash is kept, in a file this person alone
//! reads. It guards an open session from who passes by, not the files of a disk that is taken out.
//! Where Varco OS is installed there is one password, that of the account.
use argon2::Argon2;
use serde::{Deserialize, Serialize};
use std::{fs, io::{self, Write}, path::{Path, PathBuf}, process::{Command, Stdio}};

#[derive(Serialize, Deserialize)]
struct Saved { salt: Vec<u8>, hash: Vec<u8> }

fn file() -> io::Result<PathBuf> { Ok(crate::folder()?.join("lock.json")) }

fn hash(password: &str, salt: &[u8]) -> io::Result<Vec<u8>> {
    let mut hash = vec![0; 32];
    Argon2::default().hash_password_into(password.as_bytes(), salt, &mut hash).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(hash)
}

/// Whether the password is that of the account.
pub fn of_account() -> bool { crate::installed() }

/// Whether the screen asks for one.
pub fn is_set() -> bool { of_account() || file().is_ok_and(|file| file.exists()) }

/// The name of the account this program runs as, by its number: a variable could say another.
#[cfg(unix)]
fn account() -> Option<String> {
    let id = std::os::unix::fs::MetadataExt::uid(&fs::metadata("/proc/self").ok()?).to_string();
    fs::read_to_string("/etc/passwd").ok()?.lines().find_map(|line| {
        let mut parts = line.split(':');
        let name = parts.next()?;
        (parts.nth(1)? == id).then(|| name.to_owned())
    })
}

#[cfg(not(unix))]
fn account() -> Option<String> { None }

/// Asks the helper of PAM that may read the system's passwords: it answers only for who asks.
fn check_account(password: &str) -> bool {
    let Some(name) = account() else { return false };
    let Ok(mut helper) = Command::new("/usr/sbin/unix_chkpwd").args([&name, "nonull"]).stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return false };
    let told = helper.stdin.take().is_some_and(|mut ask| ask.write_all(password.as_bytes()).and_then(|()| ask.write_all(&[0])).is_ok());
    helper.wait().is_ok_and(|status| status.success()) && told
}

/// Changes the password of the account. `passwd` asks for the one of now too.
pub fn change(now: &str, new: &str) -> io::Result<()> {
    if [now, new].iter().any(|text| text.contains(['\n', '\0'])) { return Err(io::Error::other("A password is one line")) }
    if !check_account(now) { return Err(io::Error::other("That is not the password of now")) }
    let mut passwd = Command::new("/usr/bin/passwd").env("LC_ALL", "C").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::piped()).spawn()?;
    if let Some(mut ask) = passwd.stdin.take() { ask.write_all(format!("{now}\n{new}\n{new}\n").as_bytes())?; }
    let out = passwd.wait_with_output()?;
    if out.status.success() { return Ok(()) }
    // What it says of a password that is too easy is for the person, without the questions before it.
    let said = String::from_utf8_lossy(&out.stderr);
    let why = said.rsplit(['\n', ':']).map(str::trim).find(|part| !part.is_empty() && !part.starts_with("passwd")).unwrap_or("it was refused");
    Err(io::Error::other(why.to_owned()))
}

pub fn set(password: &str) -> io::Result<()> { set_in(&file()?, password) }

fn set_in(file: &Path, password: &str) -> io::Result<()> {
    let mut salt = vec![0; 16];
    getrandom::fill(&mut salt).map_err(|error| io::Error::other(error.to_string()))?;
    // The file is made for its owner alone.
    crate::replace(file, &serde_json::to_vec(&Saved { hash: hash(password, &salt)?, salt })?)
}

pub fn remove() -> io::Result<()> { fs::remove_file(file()?) }

/// A file that cannot be read opens nothing.
pub fn check(password: &str) -> bool { if of_account() { check_account(password) } else { file().is_ok_and(|file| check_in(&file, password)) } }

fn check_in(file: &Path, password: &str) -> bool {
    let Ok(Ok(saved)) = fs::read(file).map(|text| serde_json::from_slice::<Saved>(&text)) else { return false };
    let Ok(typed) = hash(password, &saved.salt) else { return false };
    typed.len() == saved.hash.len() && typed.iter().zip(&saved.hash).fold(0, |all, (a, b)| all | (a ^ b)) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_right_password_opens() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("varco/lock.json");
        assert!(!check_in(&file, ""));
        set_in(&file, "perché no 🌊").unwrap();
        assert!(check_in(&file, "perché no 🌊"));
        assert!(!check_in(&file, "perche no") && !check_in(&file, ""));
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(&file).unwrap().permissions()) & 0o777, 0o600);
        fs::write(&file, "{}").unwrap();
        assert!(!check_in(&file, ""));
    }
}
