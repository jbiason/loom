//! Folder names as IMAP writes them: what isn't ASCII is in a variant of
//! UTF-7 (RFC 3501, section 5.1.3), so "São Paulo" is "S&AOM-o Paulo".

/// Base64's digits, with a `,` where it usually has a `/`.
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+,";

/// The readable name of a folder, or `None` if it isn't well written.
pub fn decode(name: &str) -> Option<String> {
    let mut decoded = String::with_capacity(name.len());
    let mut rest = name;
    while let Some((before, after)) = rest.split_once('&') {
        decoded.push_str(before);
        let (encoded, next) = after.split_once('-')?;
        if encoded.is_empty() {
            decoded.push('&');
        }
        let mut units = Vec::new();
        let (mut bits, mut count) = (0, 0);
        for digit in encoded.bytes() {
            let value = DIGITS.iter().position(|known| *known == digit)?;
            bits = bits << 6 | u32::try_from(value).ok()?;
            count += 6;
            if count >= 16 {
                count -= 16;
                units.push(u16::try_from(bits >> count).ok()?);
                bits &= (1 << count) - 1;
            }
        }
        decoded.push_str(&String::from_utf16(&units).ok()?);
        rest = next;
    }
    decoded.push_str(rest);
    Some(decoded)
}

/// The name of a folder as IMAP writes it.
pub fn encode(name: &str) -> String {
    let mut encoded = String::with_capacity(name.len());
    let mut rest = name;
    while let Some(c) = rest.chars().next() {
        if is_plain(c) {
            encoded.push(c);
            if c == '&' {
                encoded.push('-');
            }
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let end = rest.find(is_plain).unwrap_or(rest.len());
        encoded.push('&');
        let (mut bits, mut count) = (0, 0);
        for unit in rest[..end].encode_utf16() {
            bits = bits << 16 | u32::from(unit);
            count += 16;
            while count >= 6 {
                count -= 6;
                encoded.push(digit(bits >> count));
                bits &= (1 << count) - 1;
            }
        }
        if count > 0 {
            encoded.push(digit(bits << (6 - count)));
        }
        encoded.push('-');
        rest = &rest[end..];
    }
    encoded
}

/// Whether a character is written as it is.
fn is_plain(c: char) -> bool {
    c == ' ' || c.is_ascii_graphic()
}

/// The digit for the last 6 bits of `value`.
fn digit(value: u32) -> char {
    char::from(DIGITS[(value & 63) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_and_reads_names() {
        for (name, encoded) in [
            ("INBOX", "INBOX"),
            ("Loom/My Travels", "Loom/My Travels"),
            ("Tom & Jerry", "Tom &- Jerry"),
            ("São Paulo", "S&AOM-o Paulo"),
            // The standard's own example.
            ("~peter/mail/台北/日本語", "~peter/mail/&U,BTFw-/&ZeVnLIqe-"),
            ("📷", "&2D3c9w-"),
        ] {
            assert_eq!(encode(name), encoded);
            assert_eq!(decode(encoded).as_deref(), Some(name));
        }
    }

    #[test]
    fn refuses_bad_names() {
        for name in ["a&b", "&AO/-", "&2D0-"] {
            assert_eq!(decode(name), None, "{name}");
        }
    }
}
