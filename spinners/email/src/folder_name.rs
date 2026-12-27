//! Folder names as IMAP writes them: what isn't ASCII is in a variant of
//! UTF-7 (RFC 3501, section 5.1.3), so "São Paulo" is "S&AOM-o Paulo".

use base64::{
    Engine,
    alphabet::IMAP_MUTF7,
    engine::{GeneralPurpose, general_purpose::NO_PAD},
};

const BASE64: GeneralPurpose = GeneralPurpose::new(&IMAP_MUTF7, NO_PAD);

/// The readable name of a folder, or `None` if it isn't well written.
pub fn decode(name: &str) -> Option<String> {
    let mut parts = name.split('&');
    let mut decoded = parts.next()?.to_owned();
    for part in parts {
        let (encoded, plain) = part.split_once('-')?;
        if encoded.is_empty() {
            decoded.push('&');
        }
        let bytes = BASE64.decode(encoded).ok()?;
        let units: Vec<_> = bytes
            .chunks(2)
            .map(|pair| Some(u16::from_be_bytes(pair.try_into().ok()?)))
            .collect::<Option<_>>()?;
        decoded.push_str(&String::from_utf16(&units).ok()?);
        decoded.push_str(plain);
    }
    Some(decoded)
}

/// The name of a folder as IMAP writes it.
pub fn encode(name: &str) -> String {
    let is_plain = |c: char| c == ' ' || c.is_ascii_graphic();
    let mut encoded = String::new();
    let mut rest = name;
    while !rest.is_empty() {
        let (plain, after) = rest.split_at(rest.find(|c| !is_plain(c)).unwrap_or(rest.len()));
        encoded.push_str(&plain.replace('&', "&-"));
        let (other, after) = after.split_at(after.find(is_plain).unwrap_or(after.len()));
        if !other.is_empty() {
            let bytes: Vec<_> = other.encode_utf16().flat_map(u16::to_be_bytes).collect();
            encoded.push_str(&format!("&{}-", BASE64.encode(bytes)));
        }
        rest = after;
    }
    encoded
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
