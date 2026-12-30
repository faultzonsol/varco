//! The password of the lock screen. Only a slow, salted hash is kept, in a file this person alone
//! reads. It guards an open session from who passes by, not the files of a disk that is taken out.
use argon2::Argon2;
use serde::{Deserialize, Serialize};
use std::{fs, io, path::{Path, PathBuf}};

#[derive(Serialize, Deserialize)]
struct Saved { salt: Vec<u8>, hash: Vec<u8> }

fn file() -> io::Result<PathBuf> { Ok(crate::folder()?.join("lock.json")) }

fn hash(password: &str, salt: &[u8]) -> io::Result<Vec<u8>> {
    let mut hash = vec![0; 32];
    Argon2::default().hash_password_into(password.as_bytes(), salt, &mut hash).map_err(|error| io::Error::other(error.to_string()))?;
    Ok(hash)
}

/// Whether the screen asks for one.
pub fn is_set() -> bool { file().is_ok_and(|file| file.exists()) }

pub fn set(password: &str) -> io::Result<()> { set_in(&file()?, password) }

fn set_in(file: &Path, password: &str) -> io::Result<()> {
    let mut salt = vec![0; 16];
    getrandom::fill(&mut salt).map_err(|error| io::Error::other(error.to_string()))?;
    // The file is made for its owner alone.
    crate::replace(file, &serde_json::to_vec(&Saved { hash: hash(password, &salt)?, salt })?)
}

pub fn remove() -> io::Result<()> { fs::remove_file(file()?) }

/// A file that cannot be read opens nothing.
pub fn check(password: &str) -> bool { file().is_ok_and(|file| check_in(&file, password)) }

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
