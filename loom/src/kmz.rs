//! Reading KMZ files: a ZIP archive with a KML file in it (usually
//! `doc.kml`), sometimes with the images it uses.

use std::io::{Cursor, Read};

use zip::{ZipArchive, result::ZipError};

/// Why a KMZ's KML couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// Not a ZIP archive, damaged, encrypted, or compressed with a method
    /// other than DEFLATE (the only one KMZ files use).
    #[error(transparent)]
    Zip(#[from] ZipError),
    #[error("the archive has no KML file")]
    NoKml,
    #[error("the KML file is bigger than {0} bytes")]
    TooBig(usize),
}

/// The first KML file in the KMZ `archive` (in the order the archive lists
/// them, which is what Google Earth opens), at most `limit` bytes once
/// extracted.
pub fn root_kml(archive: &[u8], limit: usize) -> Result<Vec<u8>, Error> {
    let mut archive = ZipArchive::new(Cursor::new(archive))?;
    let index = archive
        .file_names_raw()
        .position(|name| name.to_ascii_lowercase().ends_with(b".kml"))
        .ok_or(Error::NoKml)?;
    let file = archive.by_index(index)?;

    // The size in the archive can't be trusted, so what counts is how much
    // comes out: one byte over the limit is enough to know.
    let mut kml = Vec::new();
    file.take(limit as u64 + 1)
        .read_to_end(&mut kml)
        .map_err(ZipError::Io)?;
    if kml.len() > limit {
        return Err(Error::TooBig(limit));
    }
    Ok(kml)
}

#[cfg(test)]
mod tests {
    use std::io::{Cursor, ErrorKind, Write};

    use zip::{CompressionMethod, ZipWriter, write::SimpleFileOptions};

    use super::{Error, ZipError, root_kml};

    const STORED: CompressionMethod = CompressionMethod::Stored;
    const DEFLATED: CompressionMethod = CompressionMethod::Deflated;

    /// Builds a ZIP archive with these files (name, method, content).
    fn archive(files: &[(&str, CompressionMethod, &[u8])]) -> Vec<u8> {
        let mut archive = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, method, content) in files {
            let options = SimpleFileOptions::default().compression_method(*method);
            archive.start_file(*name, options).unwrap();
            archive.write_all(content).unwrap();
        }
        archive.finish().unwrap().into_inner()
    }

    /// Where the central directory's header of the archive's only file,
    /// `doc.kml`, starts.
    fn central_header(archive: &[u8]) -> usize {
        archive
            .windows(4)
            .rposition(|bytes| bytes == b"PK\x01\x02")
            .unwrap()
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
        assert!(matches!(root_kml(b"<kml/>", 1024), Err(Error::Zip(_))));
        assert!(matches!(
            root_kml(&archive(&[("icon.png", STORED, b"png")]), 1024),
            Err(Error::NoKml)
        ));

        // Compressed with a method no KMZ uses (12, BZIP2).
        let mut other = archive(&[("doc.kml", STORED, KML)]);
        let central = central_header(&other);
        other[8] = 12;
        other[central + 10] = 12;
        assert!(matches!(
            root_kml(&other, 1024),
            Err(Error::Zip(ZipError::Io(error))) if error.kind() == ErrorKind::Unsupported
        ));

        // Encrypted (bit 0 of the flags).
        let mut encrypted = archive(&[("doc.kml", STORED, KML)]);
        let central = central_header(&encrypted);
        encrypted[6] |= 1;
        encrypted[central + 8] |= 1;
        assert!(matches!(
            root_kml(&encrypted, 1024),
            Err(Error::Zip(ZipError::UnsupportedArchive(_)))
        ));

        // Cut short, and with a byte changed.
        let kmz = archive(&[("doc.kml", STORED, KML)]);
        assert!(root_kml(&kmz[..kmz.len() / 2], 1024).is_err());
        let mut changed = kmz.clone();
        changed[60] ^= 1;
        assert!(matches!(root_kml(&changed, 1024), Err(Error::Zip(_))));
    }

    #[test]
    fn limits_the_size() {
        let exact = vec![b' '; 1024];
        let kmz = archive(&[("doc.kml", DEFLATED, &exact)]);
        assert_eq!(root_kml(&kmz, 1024).unwrap(), exact);

        let big = vec![b' '; 4096];
        let mut kmz = archive(&[("doc.kml", DEFLATED, &big)]);
        assert!(matches!(root_kml(&kmz, 1024), Err(Error::TooBig(1024))));

        // Saying that it's smaller than it is.
        let central = central_header(&kmz);
        for size in [22, central + 24] {
            kmz[size..size + 4].copy_from_slice(&10_u32.to_le_bytes());
        }
        assert!(root_kml(&kmz, 1024).is_err());
    }
}
