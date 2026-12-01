// the registry calls this app needs, one place for the rights and the view

use windows::core::PCWSTR;
use windows::Win32::Foundation::ERROR_SUCCESS;
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteKeyExW, RegDeleteValueW, RegOpenKeyExW,
    RegQueryValueExW, RegSetValueExW, HKEY, KEY_CREATE_SUB_KEY, KEY_READ, KEY_SET_VALUE,
    KEY_WOW64_64KEY, REG_CREATE_KEY_DISPOSITION, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SAM_FLAGS,
    REG_SZ,
};

/// A key that closes itself, an early return cannot leak it
pub(crate) struct Key(pub(crate) HKEY);

impl Drop for Key {
    fn drop(&mut self) {
        let _ = unsafe { RegCloseKey(self.0) };
    }
}

pub(crate) fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// The view a value lives in, the machine hive is read and written 64-bit
fn view(machine: bool) -> u32 {
    if machine {
        KEY_WOW64_64KEY.0
    } else {
        0
    }
}

pub(crate) fn open(root: HKEY, path: &str, machine: bool, rights: REG_SAM_FLAGS) -> Option<Key> {
    let wide_path = wide(path);
    let mut out = HKEY::default();
    let flags = REG_SAM_FLAGS(rights.0 | view(machine));
    if unsafe { RegOpenKeyExW(root, PCWSTR(wide_path.as_ptr()), None, flags, &mut out) }
        != ERROR_SUCCESS
    {
        return None;
    }
    Some(Key(out))
}

/// A DWORD, or `None` when the key or value is missing, which is not an error
pub(crate) fn read_dword(root: HKEY, path: &str, name: &str, machine: bool) -> Option<u32> {
    let key = open(root, path, machine, KEY_READ)?;
    let wide_name = wide(name);
    let mut data = [0u8; 4];
    let mut size = data.len() as u32;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            None,
            Some(data.as_mut_ptr()),
            Some(&mut size),
        )
    };
    (status == ERROR_SUCCESS && size >= 4).then(|| u32::from_le_bytes(data))
}

/// Two calls: ask the length, then bring the value back
pub(crate) fn read_string(root: HKEY, path: &str, name: &str, machine: bool) -> Option<String> {
    let key = open(root, path, machine, KEY_READ)?;
    let wide_name = wide(name);
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS || size < 2 {
        return None;
    }
    // REG_SZ, UTF-16 code units including the terminator
    let mut data = vec![0u16; (size as usize).div_ceil(2)];
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            None,
            Some(data.as_mut_ptr() as *mut u8),
            Some(&mut size),
        )
    };
    if status != ERROR_SUCCESS {
        return None;
    }
    let end = data.iter().position(|&c| c == 0).unwrap_or(data.len());
    Some(String::from_utf16_lossy(&data[..end]))
}

/// Writes a DWORD, `false` means the write did not land
pub(crate) fn write_dword(root: HKEY, path: &str, name: &str, machine: bool, value: u32) -> bool {
    let Some(key) = create(root, path, machine) else {
        return false;
    };
    let wide_name = wide(name);
    let data = value.to_le_bytes();
    let written = unsafe {
        RegSetValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            REG_DWORD,
            Some(&data),
        )
    };
    written == ERROR_SUCCESS
}

/// Whether this account can change the value, a new key needs add access
pub(crate) fn can_write(root: HKEY, path: &str, machine: bool) -> bool {
    if open(root, path, machine, KEY_READ).is_some() {
        return open(root, path, machine, KEY_SET_VALUE).is_some();
    }
    let mut above = path;
    while let Some(cut) = above.rfind('\\') {
        above = &above[..cut];
        if open(
            root,
            above,
            machine,
            REG_SAM_FLAGS(KEY_CREATE_SUB_KEY.0),
        )
        .is_some()
        {
            return true;
        }
    }
    false
}

/// Empty string marker the classic context menu reads as set.
pub(crate) fn write_empty_string(root: HKEY, path: &str, name: &str, machine: bool) -> bool {
    let Some(key) = create(root, path, machine) else {
        return false;
    };
    let wide_name = wide(name);
    // `Some(&[])` is an empty REG_SZ: one terminating NUL, which is what Windows writes itself.
    let data = [0u8; 1];
    let written =
        unsafe { RegSetValueExW(key.0, PCWSTR(wide_name.as_ptr()), None, REG_SZ, Some(&data)) };
    written == ERROR_SUCCESS
}

fn create(root: HKEY, path: &str, machine: bool) -> Option<Key> {
    let wide_path = wide(path);
    let mut out = HKEY::default();
    let mut created = REG_CREATE_KEY_DISPOSITION::default();
    let status = unsafe {
        RegCreateKeyExW(
            root,
            PCWSTR(wide_path.as_ptr()),
            None,
            PCWSTR::null(),
            REG_OPTION_NON_VOLATILE,
            REG_SAM_FLAGS(KEY_SET_VALUE.0 | KEY_READ.0 | view(machine)),
            None,
            &mut out,
            Some(&mut created),
        )
    };
    (status == ERROR_SUCCESS).then_some(Key(out))
}

/// Whether the value exists at all.
pub(crate) fn value_exists(root: HKEY, path: &str, name: &str, machine: bool) -> bool {
    let Some(key) = open(root, path, machine, KEY_READ) else {
        return false;
    };
    let wide_name = wide(name);
    let mut size = 0u32;
    let status = unsafe {
        RegQueryValueExW(
            key.0,
            PCWSTR(wide_name.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        )
    };
    status == ERROR_SUCCESS
}

/// Removes a value, which is how Windows spells "back to the default". A key that is already clean
/// is not a failure.
pub(crate) fn delete_value(root: HKEY, path: &str, name: &str, machine: bool) -> bool {
    let Some(key) = open(root, path, machine, KEY_SET_VALUE) else {
        return false;
    };
    let wide_name = wide(name);
    let status = unsafe { RegDeleteValueW(key.0, PCWSTR(wide_name.as_ptr())) };
    // ERROR_FILE_NOT_FOUND (2) means there was nothing to delete, which is the wished-for state.
    status == ERROR_SUCCESS || status.0 == 2
}

// The four calls above are wrapped here on purpose: a `REG_SZ` that is one NUL is "set" to Windows,
// and that is the whole of the classic-context-menu setting.

/// A CLSID override is the key itself, an empty key still resolves.
pub(crate) fn delete_key(root: HKEY, path: &str, machine: bool) -> bool {
    let wide_path = wide(path);
    let status = unsafe { RegDeleteKeyExW(root, PCWSTR(wide_path.as_ptr()), view(machine), Some(0)) };
    // ERROR_FILE_NOT_FOUND (2) and ERROR_PATH_NOT_FOUND (3) both mean it is already gone.
    status == ERROR_SUCCESS || status.0 == 2 || status.0 == 3
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Registry::HKEY_CURRENT_USER;

    /// A round trip against a throwaway key: the same four calls the tweaks table makes, on a path
    /// nobody else reads. It also proves the delete-then-absent reading, which is what "default"
    /// means everywhere above.
    #[test]
    fn a_value_can_be_written_read_and_deleted() {
        let path = "Software\\Oczi\\RegistryProbe";
        let name = "Probe";
        assert!(
            write_dword(HKEY_CURRENT_USER, path, name, false, 0),
            "the first write must land"
        );
        assert_eq!(read_dword(HKEY_CURRENT_USER, path, name, false), Some(0));
        assert!(write_dword(HKEY_CURRENT_USER, path, name, false, 1));
        assert_eq!(read_dword(HKEY_CURRENT_USER, path, name, false), Some(1));
        assert!(value_exists(HKEY_CURRENT_USER, path, name, false));
        assert!(delete_value(HKEY_CURRENT_USER, path, name, false));
        assert_eq!(read_dword(HKEY_CURRENT_USER, path, name, false), None);
        assert!(!value_exists(HKEY_CURRENT_USER, path, name, false));
        // Deleting what is already gone is the state the caller wanted, not an error.
        assert!(delete_value(HKEY_CURRENT_USER, path, name, false));
    }

    #[test]
    fn a_marker_is_presence() {
        let path = "Software\\Oczi\\RegistryProbeMarker";
        assert!(write_empty_string(HKEY_CURRENT_USER, path, "", false));
        assert!(value_exists(HKEY_CURRENT_USER, path, "", false));
        assert!(delete_value(HKEY_CURRENT_USER, path, "", false));
        assert!(!value_exists(HKEY_CURRENT_USER, path, "", false));
    }

    #[test]
    fn a_key_nobody_ever_wrote_reads_as_none() {
        assert_eq!(
            read_dword(
                HKEY_CURRENT_USER,
                "Software\\Oczi\\NoSuchKey",
                "NoSuchValue",
                false
            ),
            None
        );
    }
}
