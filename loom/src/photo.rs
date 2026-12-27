//! What a photo knows about itself: where and when it was taken, from its
//! EXIF data (read with `kamadak-exif`, from JPEG, PNG, WebP, HEIC and AVIF
//! files).

use std::io::Cursor;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, TimeZone, Utc};
use chrono_tz::Tz;
use exif::{Exif, In, Reader, Tag, Value};

use crate::db::entry::Location;

/// Where and when a photo was taken, as far as it says.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Info {
    pub location: Option<Location>,
    pub taken: Option<Taken>,
}

/// When a photo was taken, on the camera's clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Taken {
    /// The date and time, as the camera showed them.
    pub local: NaiveDateTime,

    /// The camera's offset from UTC, if the photo has it (most recent phones
    /// save it; older cameras don't).
    pub offset: Option<FixedOffset>,
}

impl Taken {
    /// The moment, in UTC: with the photo's own offset, or else taking the
    /// time to be in `timezone`. `None` for a time that doesn't exist there
    /// (skipped by a clock change).
    pub fn to_utc(self, timezone: Tz) -> Option<DateTime<Utc>> {
        match self.offset {
            Some(offset) => offset
                .from_local_datetime(&self.local)
                .single()
                .map(|moment| moment.with_timezone(&Utc)),
            None => timezone
                .from_local_datetime(&self.local)
                .earliest()
                .map(|moment| moment.with_timezone(&Utc)),
        }
    }
}

/// Reads where and when the photo in `content` was taken. Files without
/// EXIF data, or that aren't images, have neither; so do values that make
/// no sense (a latitude past the poles, a 13th month).
pub fn read(content: &[u8]) -> Info {
    let Ok(exif) = Reader::new().read_from_container(&mut Cursor::new(content)) else {
        return Info::default();
    };
    Info {
        location: location(&exif),
        taken: taken(&exif),
    }
}

/// The GPS position: each coordinate as degrees, minutes and seconds, with
/// its hemisphere ("N" or "S", "E" or "W") apart.
fn location(exif: &Exif) -> Option<Location> {
    let latitude = coordinate(exif, Tag::GPSLatitude, Tag::GPSLatitudeRef, b'S')?;
    let longitude = coordinate(exif, Tag::GPSLongitude, Tag::GPSLongitudeRef, b'W')?;
    Location::new(latitude, longitude).ok()
}

/// One GPS coordinate in degrees, negative if its reference is `negative`.
fn coordinate(exif: &Exif, tag: Tag, reference: Tag, negative: u8) -> Option<f64> {
    let Value::Rational(parts) = &exif.get_field(tag, In::PRIMARY)?.value else {
        return None;
    };
    let [degrees, minutes, seconds] = parts.as_slice() else {
        return None;
    };
    let value = degrees.to_f64() + minutes.to_f64() / 60.0 + seconds.to_f64() / 3600.0;
    let Value::Ascii(reference) = &exif.get_field(reference, In::PRIMARY)?.value else {
        return None;
    };
    match reference.first()?.first()? {
        hemisphere if hemisphere.to_ascii_uppercase() == negative => Some(-value),
        _ => Some(value),
    }
}

/// When the photo was taken (`DateTimeOriginal`), with its offset
/// (`OffsetTimeOriginal`) if it has one.
fn taken(exif: &Exif) -> Option<Taken> {
    let mut taken = exif::DateTime::from_ascii(ascii(exif, Tag::DateTimeOriginal)?).ok()?;
    if let Some(offset) = ascii(exif, Tag::OffsetTimeOriginal) {
        // A broken offset is left out, keeping the time.
        let _ = taken.parse_offset(offset);
    }
    let local = NaiveDate::from_ymd_opt(
        i32::from(taken.year),
        u32::from(taken.month),
        u32::from(taken.day),
    )?
    .and_hms_opt(
        u32::from(taken.hour),
        u32::from(taken.minute),
        u32::from(taken.second),
    )?;
    let offset = taken
        .offset
        .and_then(|minutes| FixedOffset::east_opt(i32::from(minutes) * 60));
    Some(Taken { local, offset })
}

/// The text of an ASCII field.
fn ascii(exif: &Exif, tag: Tag) -> Option<&[u8]> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(texts) => texts.first().map(Vec::as_slice),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use chrono::{DateTime, FixedOffset, NaiveDate, Utc};
    use exif::{Field, In, Rational, Tag, Value, experimental::Writer};

    use super::{Info, Taken, read};

    /// A field with a text.
    fn ascii(tag: Tag, text: &str) -> Field {
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Ascii(vec![text.as_bytes().to_vec()]),
        }
    }

    /// Degrees, minutes and seconds (in hundredths).
    fn dms(tag: Tag, degrees: u32, minutes: u32, hundredths: u32) -> Field {
        let rational = |num, denom| Rational { num, denom };
        Field {
            tag,
            ifd_num: In::PRIMARY,
            value: Value::Rational(vec![
                rational(degrees, 1),
                rational(minutes, 1),
                rational(hundredths, 100),
            ]),
        }
    }

    /// A JPEG holding these EXIF fields, and no picture: only its EXIF
    /// segment is read.
    fn jpeg(fields: &[Field]) -> Vec<u8> {
        let mut writer = Writer::new();
        for field in fields {
            writer.push_field(field);
        }
        let mut tiff = Cursor::new(Vec::new());
        writer.write(&mut tiff, false).unwrap();
        let tiff = tiff.into_inner();

        let length = u16::try_from(2 + 6 + tiff.len()).unwrap();
        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE1];
        jpeg.extend(length.to_be_bytes());
        jpeg.extend(b"Exif\0\0");
        jpeg.extend(tiff);
        jpeg.extend([0xFF, 0xD9]);
        jpeg
    }

    #[test]
    fn location_and_time() {
        let photo = jpeg(&[
            // 30 2' 4.56" S, 51 13' 3.72" W: Porto Alegre.
            dms(Tag::GPSLatitude, 30, 2, 456),
            ascii(Tag::GPSLatitudeRef, "S"),
            dms(Tag::GPSLongitude, 51, 13, 372),
            ascii(Tag::GPSLongitudeRef, "W"),
            ascii(Tag::DateTimeOriginal, "2026:08:02 10:15:30"),
            ascii(Tag::OffsetTimeOriginal, "-03:00"),
        ]);
        let info = read(&photo);

        let location = info.location.unwrap();
        assert!((location.latitude() - -30.034_6).abs() < 1e-6);
        assert!((location.longitude() - -51.217_7).abs() < 1e-6);

        let taken = info.taken.unwrap();
        assert_eq!(
            taken.local,
            NaiveDate::from_ymd_opt(2026, 8, 2)
                .unwrap()
                .and_hms_opt(10, 15, 30)
                .unwrap()
        );
        assert_eq!(taken.offset, FixedOffset::west_opt(3 * 3600));
        // The photo's own offset wins over the configured timezone.
        assert_eq!(
            taken.to_utc(chrono_tz::Europe::Berlin),
            "2026-08-02T13:15:30Z".parse::<DateTime<Utc>>().ok()
        );
    }

    #[test]
    fn time_without_an_offset() {
        let info = read(&jpeg(&[ascii(
            Tag::DateTimeOriginal,
            "2026:08:02 10:15:30",
        )]));
        assert_eq!(info.location, None);
        let taken = info.taken.unwrap();
        assert_eq!(taken.offset, None);
        // Read in the configured timezone (Berlin is UTC+2 in August).
        assert_eq!(
            taken.to_utc(chrono_tz::Europe::Berlin),
            "2026-08-02T08:15:30Z".parse::<DateTime<Utc>>().ok()
        );
    }

    #[test]
    fn nothing_to_read() {
        assert_eq!(read(b"not an image"), Info::default());
        // Nonsense values are left out.
        let info = read(&jpeg(&[
            dms(Tag::GPSLatitude, 95, 0, 0),
            ascii(Tag::GPSLatitudeRef, "N"),
            dms(Tag::GPSLongitude, 10, 0, 0),
            ascii(Tag::GPSLongitudeRef, "E"),
            ascii(Tag::DateTimeOriginal, "2026:13:02 10:15:30"),
        ]));
        assert_eq!(info, Info::default());
        // A location missing its hemisphere is no location.
        let info = read(&jpeg(&[dms(Tag::GPSLatitude, 30, 0, 0)]));
        assert_eq!(info.location, None);

        let skipped = Taken {
            local: NaiveDate::from_ymd_opt(2026, 3, 29)
                .unwrap()
                .and_hms_opt(2, 30, 0)
                .unwrap(),
            offset: None,
        };
        // 2:30 doesn't exist in Berlin that night: clocks jump from 2 to 3.
        assert_eq!(skipped.to_utc(chrono_tz::Europe::Berlin), None);
    }
}
