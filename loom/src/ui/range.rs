//! Requests for only a part of a file (HTTP's `Range` header). Browsers play
//! videos and audio with them: to skip ahead without downloading everything
//! before, and Safari to play them at all.

use topcoat::router::HeaderMap;

/// What a request asks for, of a file.
#[derive(Debug, PartialEq)]
pub enum Range {
    /// All of it.
    Whole,

    /// The bytes from `first` to `last`, both included.
    Part { first: u64, last: u64 },

    /// A part that's past the end of the file.
    Outside,
}

impl Range {
    /// What the request with these headers asks for, of a file of `size`
    /// bytes.
    ///
    /// Anything but a single range gets the whole file, which the standard
    /// allows: several ranges at once (browsers don't ask for them), or a
    /// header that isn't valid. So does one with `If-Range`, which asks for
    /// the part only if the file is still the one it names, by a tag or date
    /// that Loom never sent.
    pub fn asked(headers: &HeaderMap, size: u64) -> Self {
        if headers.contains_key("if-range") {
            return Self::Whole;
        }
        headers
            .get("range")
            .and_then(|value| parse(value.to_str().ok()?, size))
            .unwrap_or(Self::Whole)
    }
}

/// Reads a `Range` header's value; `None` if it isn't a single valid range.
fn parse(value: &str, size: u64) -> Option<Range> {
    let (unit, range) = value.split_once('=')?;
    if !unit.trim().eq_ignore_ascii_case("bytes") {
        return None;
    }
    let (first, last) = range.trim().split_once('-')?;
    let (first, last) = match (first, last) {
        // The last bytes: `-500`. More than there are is all of them.
        ("", count) => match number(count)? {
            0 => return Some(Range::Outside),
            count => (size.saturating_sub(count), None),
        },
        // From a byte on: `500-`.
        (first, "") => (number(first)?, None),
        (first, last) => (number(first)?, Some(number(last)?)),
    };
    if last.is_some_and(|last| last < first) {
        return None;
    }
    if first >= size {
        return Some(Range::Outside);
    }
    let end = size - 1;
    Some(Range::Part {
        first,
        last: last.map_or(end, |last| last.min(end)),
    })
}

/// A number with only digits (`parse` alone would take a `+` too).
fn number(text: &str) -> Option<u64> {
    if text.bytes().all(|byte| byte.is_ascii_digit()) {
        text.parse().ok()
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use topcoat::router::{HeaderMap, HeaderValue};

    use super::Range;

    /// What a request with this `Range` header asks for, of a file of `size`
    /// bytes.
    fn asked(range: &'static str, size: u64) -> Range {
        let mut headers = HeaderMap::new();
        headers.insert("range", HeaderValue::from_static(range));
        Range::asked(&headers, size)
    }

    #[test]
    fn reads_ranges() {
        for (range, first, last) in [
            ("bytes=0-", 0, 99),
            ("bytes=0-0", 0, 0),
            ("bytes=10-19", 10, 19),
            ("bytes=99-", 99, 99),
            ("bytes=-10", 90, 99),
            ("bytes=-500", 0, 99),
            ("bytes=90-500", 90, 99),
            ("Bytes= 10-19 ", 10, 19),
        ] {
            assert_eq!(asked(range, 100), Range::Part { first, last }, "{range}");
        }
    }

    #[test]
    fn finds_ranges_outside() {
        for range in ["bytes=100-", "bytes=100-200", "bytes=-0"] {
            assert_eq!(asked(range, 100), Range::Outside, "{range}");
        }
        assert_eq!(asked("bytes=0-", 0), Range::Outside);
        assert_eq!(asked("bytes=-5", 0), Range::Outside);
    }

    #[test]
    fn sends_all_otherwise() {
        for range in [
            "",
            "bytes",
            "bytes=",
            "bytes=-",
            "bytes=a-b",
            "bytes=+1-5",
            "bytes=20-10",
            "bytes=0-1,5-6",
            "items=0-5",
            "bytes=99999999999999999999-",
        ] {
            assert_eq!(asked(range, 100), Range::Whole, "{range}");
        }
        assert_eq!(Range::asked(&HeaderMap::new(), 100), Range::Whole);

        let mut headers = HeaderMap::new();
        headers.insert("range", HeaderValue::from_static("bytes=0-9"));
        headers.insert("if-range", HeaderValue::from_static("\"tag\""));
        assert_eq!(Range::asked(&headers, 100), Range::Whole);
    }
}
