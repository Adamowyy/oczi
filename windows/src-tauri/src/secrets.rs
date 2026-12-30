// keys live in the Credential Manager, never on disk, the front end only asks

use windows::core::{PCWSTR, PWSTR};
use windows::Win32::Foundation::ERROR_NOT_FOUND;
use windows::Win32::Security::Credentials::{
    CredDeleteW, CredFree, CredReadW, CredWriteW, CREDENTIALW, CRED_PERSIST_LOCAL_MACHINE,
    CRED_TYPE_GENERIC,
};

const SERVICE: &str = "oczi";

/// Every key Oczi may store, anything else is refused
pub const KNOWN_KEYS: &[&str] = &[
    "deepseek-api-key",
    "gemini-api-key",
    "claude-api-key",
    "n8n-url",
    "n8n-api-key",
    "vercel-token",
    "github-token",
    "stripe-api-key",
    "resend-api-key",
    "notion-api-key",
    "ggdeals-api-key",
    "ggdeals-region",
    "calcom-api-key",
    "brave-api-key",
    "tavily-api-key",
];

/// Same target shape keyring used (`<key>.oczi`), so an entry written by an
/// older build is read and overwritten in place.
fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn known(key: &str) -> Result<(), String> {
    if KNOWN_KEYS.contains(&key) {
        Ok(())
    } else {
        Err(format!("unknown key {key}"))
    }
}

pub fn get(key: &str) -> Option<String> {
    known(key).ok()?;
    unsafe {
        let target = wide(&format!("{key}.{SERVICE}"));
        let mut raw: *mut CREDENTIALW = std::ptr::null_mut();
        CredReadW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None, &mut raw).ok()?;
        let cred = &*raw;
        let len = cred.CredentialBlobSize as usize;
        let blob: Vec<u8> = if len == 0 || cred.CredentialBlob.is_null() {
            Vec::new()
        } else {
            std::slice::from_raw_parts(cred.CredentialBlob, len).to_vec()
        };
        CredFree(raw as *const std::ffi::c_void);
        // keyring stored the value as UTF-16LE, no terminator
        if blob.len() % 2 != 0 || blob.is_empty() {
            return None;
        }
        let units: Vec<u16> = blob
            .chunks_exact(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).ok().filter(|v| !v.is_empty())
    }
}

pub fn set(key: &str, value: &str) -> Result<(), String> {
    known(key)?;
    if value.is_empty() {
        return clear(key);
    }
    unsafe {
        let mut target = wide(&format!("{key}.{SERVICE}"));
        let mut user = wide(key);
        let mut comment = wide(SERVICE);
        let mut alias = wide("");
        let mut blob: Vec<u8> = value.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let cred = CREDENTIALW {
            Flags: Default::default(),
            Type: CRED_TYPE_GENERIC,
            TargetName: PWSTR(target.as_mut_ptr()),
            Comment: PWSTR(comment.as_mut_ptr()),
            LastWritten: Default::default(),
            CredentialBlobSize: blob.len() as u32,
            CredentialBlob: blob.as_mut_ptr(),
            // keyring hardcoded enterprise persistence, which Windows roams with
            // the profile and can drop on logoff or a password change
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            AttributeCount: 0,
            Attributes: std::ptr::null_mut(),
            TargetAlias: PWSTR(alias.as_mut_ptr()),
            UserName: PWSTR(user.as_mut_ptr()),
        };
        CredWriteW(&cred, 0).map_err(|e| e.message())
    }
}

pub fn clear(key: &str) -> Result<(), String> {
    known(key)?;
    unsafe {
        let target = wide(&format!("{key}.{SERVICE}"));
        match CredDeleteW(PCWSTR(target.as_ptr()), CRED_TYPE_GENERIC, None) {
            Ok(()) => Ok(()),
            Err(e) if e.code() == ERROR_NOT_FOUND.to_hresult() => Ok(()),
            Err(e) => Err(e.message()),
        }
    }
}

/// Rewrites entries left by an older build so they stop roaming
pub fn harden() {
    for key in KNOWN_KEYS {
        if let Some(value) = get(key) {
            let _ = set(key, &value);
        }
    }
}

pub fn present(key: &str) -> bool {
    get(key).is_some()
}

/// Values the settings window may read back, keys are never among them
pub const READABLE_KEYS: &[&str] = &["n8n-url", "ggdeals-region"];

pub fn readable(key: &str) -> Option<String> {
    if !READABLE_KEYS.contains(&key) {
        return None;
    }
    get(key)
}
