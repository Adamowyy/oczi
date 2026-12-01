// small shared helpers, no dependency for a base64 encoder

/// Standard base64 with padding, not worth a crate
pub fn base64_for(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
        let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

/// Base64 back to bytes, None when the input is not base64
pub fn base64_from(text: &str) -> Option<Vec<u8>> {
    fn value(byte: u8) -> Option<u8> {
        match byte {
            b'A'..=b'Z' => Some(byte - b'A'),
            b'a'..=b'z' => Some(byte - b'a' + 26),
            b'0'..=b'9' => Some(byte - b'0' + 52),
            b'+' => Some(62),
            b'/' => Some(63),
            _ => None,
        }
    }
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut slot: u32 = 0;
    let mut filled = 0;
    for &byte in text.as_bytes() {
        if byte == b'=' || byte == b'\n' || byte == b'\r' {
            continue;
        }
        let nibble = value(byte)?;
        slot = (slot << 6) | nibble as u32;
        filled += 1;
        if filled == 4 {
            out.push((slot >> 16) as u8);
            out.push((slot >> 8) as u8);
            out.push(slot as u8);
            slot = 0;
            filled = 0;
        }
    }
    match filled {
        0 => Some(out),
        2 => {
            out.push((slot >> 4) as u8);
            Some(out)
        }
        3 => {
            out.push((slot >> 10) as u8);
            out.push((slot >> 2) as u8);
            Some(out)
        }
        _ => None,
    }
}

/// Weekday names, indexed by Windows wDayOfWeek
const WEEKDAYS: [&str; 7] = [
    "Sunday",
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
];

/// Today as YYYY-MM-DD plus weekday, from Windows so DST is already applied
pub fn today() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{:04}-{:02}-{:02} ({})",
        now.wYear,
        now.wMonth,
        now.wDay,
        weekday(now.wDayOfWeek)
    )
}

/// Same clock with the time of day, the model needs it for relative times
pub fn now_line() -> String {
    let now = unsafe { windows::Win32::System::SystemInformation::GetLocalTime() };
    format!(
        "{} {:04}-{:02}-{:02} {:02}:{:02}",
        weekday(now.wDayOfWeek),
        now.wYear,
        now.wMonth,
        now.wDay,
        now.wHour,
        now.wMinute
    )
}

fn weekday(day_of_week: u16) -> &'static str {
    WEEKDAYS.get(day_of_week as usize % 7).copied().unwrap_or("")
}

#[cfg(test)]
mod tests {
    use super::{base64_for, base64_from};

    #[test]
    fn base64_comes_back_unchanged() {
        for sample in [b"" as &[u8], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            assert_eq!(base64_from(&base64_for(sample)).as_deref(), Some(sample));
        }
        assert_eq!(base64_from("not base64 at all!"), None);
    }

    #[test]
    fn base64_matches_rfc4648_vectors() {
        assert_eq!(base64_for(b""), "");
        assert_eq!(base64_for(b"f"), "Zg==");
        assert_eq!(base64_for(b"fo"), "Zm8=");
        assert_eq!(base64_for(b"foo"), "Zm9v");
        assert_eq!(base64_for(b"foob"), "Zm9vYg==");
        assert_eq!(base64_for(b"fooba"), "Zm9vYmE=");
        assert_eq!(base64_for(b"foobar"), "Zm9vYmFy");
    }
}
