//! Tokens and other secrets, encrypted for this Windows user (DPAPI) before they reach the disk. Nothing else may
//! hold them: no settings, logs, command lines or URLs.

use std::{
    io,
    path::{Path, PathBuf},
};

use windows::Win32::{
    Foundation::{HLOCAL, LocalFree},
    Security::Cryptography::{CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData},
};

use crate::files::write_atomic;

/// Mixed into the encryption, so a secret made for Macify is not opened by a generic tool that only knows DPAPI.
const PURPOSE: &[u8] = b"Macify secret v1";

pub struct Secrets {
    folder: PathBuf,
}

/// Names are file names: lower case letters, digits, '.', '-' and '_', and no leading dot.
fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 64
        && !name.starts_with('.')
        && name.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'-' | b'_'))
}

fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
    CRYPT_INTEGER_BLOB { cbData: bytes.len() as u32, pbData: bytes.as_ptr().cast_mut() }
}

/// Copy what DPAPI allocated, then wipe and free it.
unsafe fn take(output: CRYPT_INTEGER_BLOB) -> Vec<u8> {
    unsafe {
        let data = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = data.to_vec();
        data.fill(0);
        LocalFree(Some(HLOCAL(output.pbData.cast())));
        copy
    }
}

fn protect(secret: &[u8]) -> io::Result<Vec<u8>> {
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptProtectData(&blob(secret), None, Some(&blob(PURPOSE)), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
            .map_err(io::Error::other)?;
        Ok(take(output))
    }
}

fn unprotect(sealed: &[u8]) -> io::Result<Vec<u8>> {
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        CryptUnprotectData(&blob(sealed), None, Some(&blob(PURPOSE)), None, None, CRYPTPROTECT_UI_FORBIDDEN, &mut output)
            .map_err(io::Error::other)?;
        Ok(take(output))
    }
}

impl Secrets {
    /// Secrets kept in `folder` (an app's own folder).
    pub fn in_folder(folder: &Path) -> Self {
        Self { folder: folder.to_owned() }
    }

    fn path(&self, name: &str) -> io::Result<PathBuf> {
        if valid(name) {
            Ok(self.folder.join(format!("{name}.secret")))
        } else {
            Err(io::Error::new(io::ErrorKind::InvalidInput, "not a secret's name"))
        }
    }

    pub fn set(&self, name: &str, secret: &[u8]) -> io::Result<()> {
        write_atomic(&self.path(name)?, &protect(secret)?)
    }

    /// `None` when there is no such secret. A file made by another user or damaged is an error.
    pub fn get(&self, name: &str) -> io::Result<Option<Vec<u8>>> {
        match std::fs::read(self.path(name)?) {
            Ok(sealed) => unprotect(&sealed).map(Some),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn delete(&self, name: &str) -> io::Result<()> {
        match std::fs::remove_file(self.path(name)?) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::Scratch;

    #[test]
    fn a_secret_comes_back_but_is_not_stored_in_the_clear() {
        let scratch = Scratch::new("secrets");
        let secrets = Secrets::in_folder(&scratch.0);
        assert_eq!(secrets.get("token").unwrap(), None);
        secrets.set("token", b"refresh-1234567890").unwrap();
        assert_eq!(secrets.get("token").unwrap().as_deref(), Some(&b"refresh-1234567890"[..]));
        let stored = std::fs::read(scratch.0.join("token.secret")).unwrap();
        assert!(!stored.windows(10).any(|part| part == b"refresh-12"), "encrypted on disk");
        secrets.delete("token").unwrap();
        secrets.delete("token").unwrap();
        assert_eq!(secrets.get("token").unwrap(), None);
    }

    #[test]
    fn a_damaged_secret_is_an_error_not_an_empty_one() {
        let scratch = Scratch::new("damaged");
        let secrets = Secrets::in_folder(&scratch.0);
        secrets.set("token", b"value").unwrap();
        let path = scratch.0.join("token.secret");
        let mut sealed = std::fs::read(&path).unwrap();
        let middle = sealed.len() / 2;
        sealed[middle] ^= 0x55;
        std::fs::write(&path, sealed).unwrap();
        assert!(secrets.get("token").is_err());
    }

    #[test]
    fn a_name_cannot_leave_the_folder() {
        let secrets = Secrets::in_folder(Path::new("unused"));
        for name in ["", "../x", "a/b", "a\\b", ".hidden", "Upper", &"x".repeat(65)] {
            assert!(secrets.set(name, b"v").is_err(), "{name}");
        }
    }
}
