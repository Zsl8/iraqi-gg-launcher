//! Remembered sign-in, encrypted for the current Windows user with DPAPI: another account
//! on the PC (or a copy of the file on another machine) cannot read it.

use serde::{Deserialize, Serialize};
use std::path::Path;

const FILE: &str = "session.bin";

#[derive(Serialize, Deserialize)]
pub struct Saved {
    pub api: String,
    pub username: String,
    pub token: String,
}

pub fn load(dir: &Path) -> Option<Saved> {
    let raw = std::fs::read(dir.join(FILE)).ok()?;
    serde_json::from_slice(&unprotect(&raw)?).ok()
}

pub fn store(dir: &Path, s: &Saved) {
    let _ = std::fs::create_dir_all(dir);
    if let Some(b) = protect(&serde_json::to_vec(s).unwrap()) {
        let tmp = dir.join(format!("{FILE}.tmp"));
        if std::fs::write(&tmp, b).is_ok() {
            let _ = std::fs::rename(tmp, dir.join(FILE));
        }
    }
}

pub fn clear(dir: &Path) {
    let _ = std::fs::remove_file(dir.join(FILE));
}

#[cfg(windows)]
fn dpapi(data: &[u8], encrypt: bool) -> Option<Vec<u8>> {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB};
    const ENTROPY: &[u8] = b"iraqi.gg launcher session v1";
    let input = CRYPT_INTEGER_BLOB { cbData: data.len() as u32, pbData: data.as_ptr() as *mut u8 };
    let entropy = CRYPT_INTEGER_BLOB { cbData: ENTROPY.len() as u32, pbData: ENTROPY.as_ptr() as *mut u8 };
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
    // SAFETY: all pointers are valid for the call; the output buffer is freed with LocalFree.
    unsafe {
        let ok = if encrypt {
            CryptProtectData(&input, std::ptr::null(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        } else {
            CryptUnprotectData(&input, std::ptr::null_mut(), &entropy, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out)
        };
        if ok == 0 || out.pbData.is_null() {
            return None;
        }
        let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData as _);
        Some(v)
    }
}

#[cfg(windows)]
fn protect(d: &[u8]) -> Option<Vec<u8>> {
    dpapi(d, true)
}
#[cfg(windows)]
fn unprotect(d: &[u8]) -> Option<Vec<u8>> {
    dpapi(d, false)
}

// Other platforms: the file is only readable by the user (config dir permissions).
#[cfg(not(windows))]
fn protect(d: &[u8]) -> Option<Vec<u8>> {
    Some(d.to_vec())
}
#[cfg(not(windows))]
fn unprotect(d: &[u8]) -> Option<Vec<u8>> {
    Some(d.to_vec())
}
