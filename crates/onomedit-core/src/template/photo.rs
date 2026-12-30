use std::fs::OpenOptions;
use std::io::{BufRead, BufReader, Read};
use std::path::Path;

use chrono::{DateTime, FixedOffset, NaiveDate, Offset, TimeZone, Utc};
use exif::{Exif, In, Reader, Tag, Value};

use crate::native_move::is_redirect;

// The generic EXIF container reader buffers the entire TIFF, including pixel data.
const MAX_READ: u64 = 4 * 1024 * 1024;

pub(crate) fn capture_time(path: &Path) -> Option<DateTime<FixedOffset>> {
    // Some RAW formats share TIFF's signature. Check both the original suffix and header.
    let jpeg = match path.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => true,
        "tif" | "tiff" => false,
        _ => return None,
    };
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_OPEN_REPARSE_POINT;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.read(true).open(path).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || is_redirect(&metadata) {
        return None;
    }
    let mut input = BufReader::new(file.take(MAX_READ));
    let data = if jpeg {
        // The JPEG extractor verifies SOI and stops at the EXIF APP1 segment.
        exif::get_exif_attr_from_jpeg(&mut input).ok()?
    } else {
        let header = input.fill_buf().ok()?;
        if !header.starts_with(b"II*\0") && !header.starts_with(b"MM\0*") {
            return None;
        }
        let mut data = Vec::new();
        input.read_to_end(&mut data).ok()?;
        data
    };
    let exif = Reader::new().read_raw(data).ok()?;
    original_time(&exif)
}

fn ascii(exif: &Exif, tag: Tag) -> Option<&[u8]> {
    match &exif.get_field(tag, In::PRIMARY)?.value {
        Value::Ascii(values) => Some(values.first()?.trim_ascii_end()),
        _ => None,
    }
}

fn original_time(exif: &Exif) -> Option<DateTime<FixedOffset>> {
    let raw = ascii(exif, Tag::DateTimeOriginal)?;
    let mut date = exif::DateTime::from_ascii(raw).ok()?;
    if raw.len() != 19 || date.year == 0 {
        return None;
    }
    if let Some(fraction) = ascii(exif, Tag::SubSecTimeOriginal)
        && !fraction.is_empty()
        && fraction.iter().all(u8::is_ascii_digit)
    {
        let _ = date.parse_subsec(fraction);
    }
    // EXIF parses the numeric components but does not validate their ranges.
    let local = NaiveDate::from_ymd_opt(date.year.into(), date.month.into(), date.day.into())?
        .and_hms_nano_opt(
            date.hour.into(),
            date.minute.into(),
            date.second.into(),
            date.nanosecond.unwrap_or_default(),
        )?;
    let offset = ascii(exif, Tag::OffsetTimeOriginal)
        .filter(|s| s.len() == 6 && s[4] <= b'5')
        .and_then(|s| {
            date.parse_offset(s).ok()?;
            FixedOffset::east_opt(i32::from(date.offset?) * 60)
        })
        // A neutral offset carries an unknown zone without shifting the camera's clock.
        .unwrap_or_else(|| Utc.fix());
    offset.from_local_datetime(&local).single()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::fs;
    use std::io::Cursor;

    const ORIGINAL: &str = "2024:02:29 23:30:25";

    pub(crate) fn tiff(tags: &[(Tag, &str)], little_endian: bool) -> Vec<u8> {
        let fields: Vec<_> = tags
            .iter()
            .map(|&(tag, text)| exif::Field {
                tag,
                ifd_num: In::PRIMARY,
                value: Value::Ascii(vec![text.as_bytes().to_vec()]),
            })
            .collect();
        let mut writer = exif::experimental::Writer::new();
        for field in &fields {
            writer.push_field(field);
        }
        let mut data = Cursor::new(Vec::new());
        writer.write(&mut data, little_endian).unwrap();
        data.into_inner()
    }

    fn jpeg(data: &[u8]) -> Vec<u8> {
        let mut bytes = b"\xff\xd8\xff\xe1".to_vec();
        bytes.extend(u16::try_from(data.len() + 8).unwrap().to_be_bytes());
        bytes.extend(b"Exif\0\0");
        bytes.extend(data);
        bytes.extend(b"\xff\xd9");
        bytes
    }

    #[test]
    fn jpeg_and_tiff_keep_camera_time_and_offset() {
        let dir = tempfile::tempdir().unwrap();
        for (name, offset, fraction, expected) in [
            ("a.JPG", "-07:30", "123456", "2024-02-29T23:30:25.123-07:30"),
            ("b.jpeg", "+09:00", "4", "2024-02-29T23:30:25.400+09:00"),
            ("c.tif", "+05:45", "05", "2024-02-29T23:30:25.050+05:45"),
            ("d.TIFF", "-03:00", "007", "2024-02-29T23:30:25.007-03:00"),
            ("e.jpg", "+12:60", "bad", "2024-02-29T23:30:25.000+00:00"),
            ("f.tif", "bad", "12x", "2024-02-29T23:30:25.000+00:00"),
        ] {
            let data = tiff(
                &[
                    (Tag::DateTimeOriginal, ORIGINAL),
                    (Tag::OffsetTimeOriginal, offset),
                    (Tag::SubSecTimeOriginal, fraction),
                ],
                name.ends_with("tif"),
            );
            let path = dir.path().join(name);
            let data = if name.to_ascii_lowercase().ends_with('g') {
                jpeg(&data)
            } else {
                data
            };
            fs::write(&path, data).unwrap();
            assert_eq!(
                capture_time(&path)
                    .unwrap()
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, false),
                expected,
                "{name}"
            );
        }
    }

    #[test]
    fn missing_corrupt_or_unrelated_dates_do_not_supply_capture_time() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        assert!(capture_time(&path).is_none());
        for bytes in [
            b"\xff\xd8\xff\xd9".to_vec(),
            b"\xff\xd8\xff\xe1\x00\x40Exif\0\0".to_vec(),
            jpeg(b"II*\0\xff\xff\xff\xff"),
            jpeg(&tiff(
                &[
                    (Tag::DateTime, ORIGINAL),
                    (Tag::DateTimeDigitized, ORIGINAL),
                ],
                false,
            )),
            jpeg(&tiff(
                &[(Tag::DateTimeOriginal, "2024:02:30 23:00:00")],
                true,
            )),
            jpeg(&tiff(
                &[(Tag::DateTimeOriginal, "2024:01:01 24:00:00")],
                true,
            )),
            jpeg(&tiff(
                &[(Tag::DateTimeOriginal, "0000:00:00 00:00:00")],
                true,
            )),
        ] {
            fs::write(&path, bytes).unwrap();
            assert!(capture_time(&path).is_none());
        }
    }

    #[test]
    fn only_regular_files_with_matching_formats_are_read_within_budget() {
        let dir = tempfile::tempdir().unwrap();
        let data = tiff(&[(Tag::DateTimeOriginal, ORIGINAL)], true);
        for name in ["image.dng", "image.png", "image.jpg", "image"] {
            let path = dir.path().join(name);
            fs::write(&path, &data).unwrap();
            assert!(capture_time(&path).is_none());
        }
        let folder = dir.path().join("folder.tif");
        fs::create_dir(&folder).unwrap();
        assert!(capture_time(&folder).is_none());
        let path = dir.path().join("large.tif");
        fs::write(&path, &data).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_len(MAX_READ + 1).unwrap();
        assert!(capture_time(&path).is_some());
        #[cfg(unix)]
        {
            let link = dir.path().join("link.tif");
            std::os::unix::fs::symlink(&path, &link).unwrap();
            assert!(capture_time(&link).is_none());
        }
        // Relocate only the first IFD, keeping all child offsets valid.
        let mut late = data;
        assert_eq!(&late[4..10], &[8, 0, 0, 0, 1, 0]);
        late[4..8].copy_from_slice(&(MAX_READ as u32).to_le_bytes());
        late.resize(MAX_READ as usize, 0);
        late.extend_from_within(8..26);
        fs::write(&path, &late).unwrap();
        assert!(original_time(&Reader::new().read_raw(late).unwrap()).is_some());
        assert!(capture_time(&path).is_none());
    }

    #[test]
    fn blank_subsec_time_original_preserves_capture_time() {
        let dir = tempfile::tempdir().unwrap();
        for (name, fraction, expected) in [
            ("empty.jpg", "", "2024-02-29T23:30:25.000+09:00"),
            ("spaces.jpg", "   ", "2024-02-29T23:30:25.000+09:00"),
            ("padded.tif", "45  ", "2024-02-29T23:30:25.450+09:00"),
        ] {
            let data = tiff(
                &[
                    (Tag::DateTimeOriginal, ORIGINAL),
                    (Tag::OffsetTimeOriginal, "+09:00"),
                    (Tag::SubSecTimeOriginal, fraction),
                ],
                name.ends_with("tif"),
            );
            let path = dir.path().join(name);
            let bytes = if name.ends_with("jpg") {
                jpeg(&data)
            } else {
                data
            };
            fs::write(&path, bytes).unwrap();
            assert_eq!(
                capture_time(&path)
                    .unwrap()
                    .to_rfc3339_opts(chrono::SecondsFormat::Millis, false),
                expected,
                "{name}"
            );
        }
    }
}
