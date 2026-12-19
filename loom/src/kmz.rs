//! Reading KMZ files: a ZIP archive with a KML file in it (usually
//! `doc.kml`), sometimes with the images it uses.
//!
//! Only what a KMZ needs is read: the archive's central directory (at its
//! end), to find the first KML file, and that file, stored as is or
//! compressed with DEFLATE (the two methods KMZ files use). Archives with
//! more than 4 GB or 65535 files (ZIP64), and encrypted files, aren't
//! supported. The files' checksums aren't checked.

use miniz_oxide::inflate::{TINFLStatus, decompress_to_vec_with_limit};

/// Why a KMZ's KML couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("not a ZIP archive")]
    NotZip,
    #[error("the archive is damaged")]
    Damaged,
    #[error("the archive has no KML file")]
    NoKml,
    #[error(
        "the KML file is stored in a way that isn't supported (ZIP64, encryption or method {0})"
    )]
    Unsupported(u16),
    #[error("the KML file is bigger than {0} bytes")]
    TooBig(usize),
}

/// Signature of the end of central directory record.
const END_SIGNATURE: u32 = 0x0605_4b50;
/// Size of the end of central directory record, without its comment.
const END_SIZE: usize = 22;
/// Signature of a central directory file header.
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
/// Size of a central directory file header, without its name, extra field
/// and comment.
const CENTRAL_SIZE: usize = 46;
/// Signature of a local file header.
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
/// Size of a local file header, without its name and extra field.
const LOCAL_SIZE: usize = 30;
/// Compression methods: stored as is, or compressed with DEFLATE.
const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// Marks sizes and offsets kept in a ZIP64 record instead.
const ZIP64: u32 = 0xFFFF_FFFF;

/// The first KML file in the KMZ `archive` (in the order the archive lists
/// them, which is what Google Earth opens), at most `limit` bytes once
/// extracted.
pub fn root_kml(archive: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let (entries, mut offset) = central_directory(archive)?;
    for _ in 0..entries {
        if u32_at(archive, offset)? != CENTRAL_SIGNATURE {
            return Err(Error::Damaged);
        }
        let flags = u16_at(archive, offset + 8)?;
        let method = u16_at(archive, offset + 10)?;
        let compressed_size = u32_at(archive, offset + 20)?;
        let size = u32_at(archive, offset + 24)?;
        let name_length = usize::from(u16_at(archive, offset + 28)?);
        let extra_length = usize::from(u16_at(archive, offset + 30)?);
        let comment_length = usize::from(u16_at(archive, offset + 32)?);
        let local_offset = u32_at(archive, offset + 42)?;
        let name = bytes_at(archive, offset + CENTRAL_SIZE, name_length)?;
        offset += CENTRAL_SIZE + name_length + extra_length + comment_length;

        if !name.to_ascii_lowercase().ends_with(b".kml") {
            continue;
        }
        // Bit 0 of the flags marks an encrypted file.
        if flags & 1 != 0 || [compressed_size, size, local_offset].contains(&ZIP64) {
            return Err(Error::Unsupported(method));
        }
        if usize::try_from(size).map_or(true, |size| size > limit) {
            return Err(Error::TooBig(limit));
        }

        // The data follows the local header, whose name and extra field may
        // differ in length from the central directory's.
        let local_offset = to_usize(local_offset)?;
        if u32_at(archive, local_offset)? != LOCAL_SIGNATURE {
            return Err(Error::Damaged);
        }
        let local_name_length = usize::from(u16_at(archive, local_offset + 26)?);
        let local_extra_length = usize::from(u16_at(archive, local_offset + 28)?);
        let data = bytes_at(
            archive,
            local_offset + LOCAL_SIZE + local_name_length + local_extra_length,
            to_usize(compressed_size)?,
        )?;

        return match method {
            STORED => Ok(data.to_vec()),
            // The size in the header can't be trusted, so the limit is
            // checked again while inflating.
            DEFLATED => {
                decompress_to_vec_with_limit(data, limit).map_err(|error| match error.status {
                    TINFLStatus::HasMoreOutput => Error::TooBig(limit),
                    _ => Error::Damaged,
                })
            }
            other => Err(Error::Unsupported(other)),
        };
    }
    Err(Error::NoKml)
}

/// Finds the end of central directory record, searching back from the end
/// (it's followed by a comment of up to 64 KB), and returns how many files
/// the archive has and where their headers start.
fn central_directory(archive: &[u8]) -> Result<(u16, usize), Error> {
    let last = archive.len().checked_sub(END_SIZE).ok_or(Error::NotZip)?;
    let first = last.saturating_sub(usize::from(u16::MAX));
    let end = (first..=last)
        .rev()
        .find(|&offset| u32_at(archive, offset).ok() == Some(END_SIGNATURE))
        .ok_or(Error::NotZip)?;
    let entries = u16_at(archive, end + 10)?;
    let start = u32_at(archive, end + 16)?;
    if entries == u16::MAX || start == ZIP64 {
        return Err(Error::Unsupported(0));
    }
    Ok((entries, to_usize(start)?))
}

/// The `length` bytes at `offset`, or `Damaged` if the archive is shorter.
fn bytes_at(archive: &[u8], offset: usize, length: usize) -> Result<&[u8], Error> {
    let end = offset.checked_add(length).ok_or(Error::Damaged)?;
    archive.get(offset..end).ok_or(Error::Damaged)
}

/// The little-endian `u16` at `offset`.
fn u16_at(archive: &[u8], offset: usize) -> Result<u16, Error> {
    let bytes = bytes_at(archive, offset, 2)?;
    Ok(u16::from_le_bytes([bytes[0], bytes[1]]))
}

/// The little-endian `u32` at `offset`.
fn u32_at(archive: &[u8], offset: usize) -> Result<u32, Error> {
    let bytes = bytes_at(archive, offset, 4)?;
    Ok(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
}

fn to_usize(value: u32) -> Result<usize, Error> {
    usize::try_from(value).map_err(|_| Error::Damaged)
}

#[cfg(test)]
mod tests {
    use miniz_oxide::deflate::compress_to_vec;

    use super::{DEFLATED, Error, STORED, root_kml};

    /// Builds a ZIP archive with these files (name, method, content), each
    /// compressed with `method`.
    fn archive(files: &[(&str, u16, &[u8])]) -> Vec<u8> {
        let mut data = Vec::new();
        let mut central = Vec::new();
        for (name, method, content) in files {
            let stored = match *method {
                DEFLATED => compress_to_vec(content, 6),
                _ => content.to_vec(),
            };
            let offset = u32::try_from(data.len()).unwrap();
            let name_length = u16::try_from(name.len()).unwrap();
            let sizes = [
                u32::try_from(stored.len()).unwrap(),
                u32::try_from(content.len()).unwrap(),
            ];

            data.extend(0x0403_4b50_u32.to_le_bytes());
            data.extend([20, 0, 0, 0]); // version, flags
            data.extend(method.to_le_bytes());
            data.extend([0; 8]); // time, date, checksum
            data.extend(sizes[0].to_le_bytes());
            data.extend(sizes[1].to_le_bytes());
            data.extend(name_length.to_le_bytes());
            data.extend(0_u16.to_le_bytes());
            data.extend(name.as_bytes());
            data.extend(&stored);

            central.extend(0x0201_4b50_u32.to_le_bytes());
            central.extend([20, 0, 20, 0, 0, 0]); // versions, flags
            central.extend(method.to_le_bytes());
            central.extend([0; 8]); // time, date, checksum
            central.extend(sizes[0].to_le_bytes());
            central.extend(sizes[1].to_le_bytes());
            central.extend(name_length.to_le_bytes());
            central.extend([0; 12]); // extra, comment, disk, attributes
            central.extend(offset.to_le_bytes());
            central.extend(name.as_bytes());
        }
        let start = u32::try_from(data.len()).unwrap();
        let count = u16::try_from(files.len()).unwrap();
        let size = u32::try_from(central.len()).unwrap();
        data.extend(central);
        data.extend(0x0605_4b50_u32.to_le_bytes());
        data.extend([0; 4]); // disks
        data.extend(count.to_le_bytes());
        data.extend(count.to_le_bytes());
        data.extend(size.to_le_bytes());
        data.extend(start.to_le_bytes());
        data.extend(0_u16.to_le_bytes()); // comment
        data
    }

    const KML: &[u8] =
        b"<kml><Placemark><Point><coordinates>1,2</coordinates></Point></Placemark></kml>";

    #[test]
    fn finds_the_first_kml() {
        let kmz = archive(&[
            ("images/icon.png", STORED, b"png"),
            ("doc.kml", DEFLATED, KML),
            ("files/other.kml", STORED, b"<kml/>"),
        ]);
        assert_eq!(root_kml(&kmz, 1024).unwrap(), KML);

        let kmz = archive(&[("DOC.KML", STORED, KML)]);
        assert_eq!(root_kml(&kmz, 1024).unwrap(), KML);
    }

    #[test]
    fn rejects_what_it_cant_read() {
        assert!(matches!(root_kml(b"<kml/>", 1024), Err(Error::NotZip)));
        assert!(matches!(
            root_kml(&archive(&[("icon.png", STORED, b"png")]), 1024),
            Err(Error::NoKml)
        ));
        assert!(matches!(
            root_kml(&archive(&[("doc.kml", 12, KML)]), 1024),
            Err(Error::Unsupported(12))
        ));

        // Too big, by the header's size and while inflating.
        let big = vec![b' '; 4096];
        assert!(matches!(
            root_kml(&archive(&[("doc.kml", DEFLATED, &big)]), 1024),
            Err(Error::TooBig(1024))
        ));
        let mut lying = archive(&[("doc.kml", DEFLATED, &big)]);
        let central = lying.len() - 22 - 46 - "doc.kml".len();
        lying[central + 24..central + 28].copy_from_slice(&10_u32.to_le_bytes());
        assert!(matches!(root_kml(&lying, 1024), Err(Error::TooBig(1024))));

        // Cut short.
        let kmz = archive(&[("doc.kml", DEFLATED, KML)]);
        let mut cut = kmz[..40].to_vec();
        cut.extend(&kmz[kmz.len() - 22 - 46 - 7..]);
        assert!(matches!(root_kml(&cut, 1024), Err(Error::Damaged)));
    }
}
