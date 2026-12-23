//! The raw log: every byte received, written before anything interprets it.
//!
//! ```text
//! header:  "MARSLOG1" | start time, Unix ms (i64) | stream format (u8)
//! record:  ms since start (u32) | length (u16) | bytes
//! ```
//! All integers are little-endian. A record is never empty.

use std::fs::{File, OpenOptions};
use std::io::{self, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use thiserror::Error;

const MAGIC: &[u8; 8] = b"MARSLOG1";
const HEADER_LEN: usize = 17;
const RECORD_HEADER_LEN: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StreamFormat {
    Binary = 0,
    Text = 1,
}

#[derive(Debug, Error)]
pub enum LogError {
    #[error(transparent)]
    Io(#[from] io::Error),
    #[error("this is not a MARS log file")]
    NotALog,
    #[error("unknown stream format {0} in the log header")]
    UnknownFormat(u8),
}

/// Where the log goes. A trait so that tests can simulate a full disk.
pub trait LogSink {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Returns once the data has reached the disk.
    fn sync(&mut self) -> io::Result<()>;
    /// Discards everything after `len` and continues writing from there.
    fn cut_back_to(&mut self, len: u64) -> io::Result<()>;
}

impl LogSink for File {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.write_all(bytes)
    }

    fn sync(&mut self) -> io::Result<()> {
        self.sync_data()
    }

    fn cut_back_to(&mut self, len: u64) -> io::Result<()> {
        self.set_len(len)?;
        self.seek(SeekFrom::Start(len))?;
        Ok(())
    }
}

/// Writes records so that a failed write can be retried without damaging the
/// file: half-written data is cut off first, and nothing is dropped from
/// memory until it is on disk.
#[derive(Debug)]
pub struct LogWriter<S = File> {
    sink: S,
    /// Length of the file up to the last successful sync.
    synced_len: u64,
    /// Encoded records not yet known to be on disk.
    pending: Vec<u8>,
    /// The last attempt failed and may have left partial data behind.
    dirty: bool,
}

impl LogWriter<File> {
    /// Creates a new file in `folder`, named after the start time (UTC).
    /// An existing file is never touched: a second log in the same second
    /// gets `_2` added to its name.
    pub fn create(
        folder: &Path,
        start_unix_ms: i64,
        format: StreamFormat,
    ) -> Result<(Self, PathBuf), LogError> {
        let stem = file_stem(start_unix_ms);
        let mut attempt = 1;
        loop {
            let name = if attempt == 1 {
                format!("{stem}.marslog")
            } else {
                format!("{stem}_{attempt}.marslog")
            };
            let path = folder.join(name);
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(file) => {
                    return match Self::new(file, start_unix_ms, format) {
                        Ok(writer) => Ok((writer, path)),
                        Err(error) => {
                            // Callers retry, and each try would leave an
                            // empty file behind. This one is ours.
                            let _ = std::fs::remove_file(&path);
                            Err(error)
                        }
                    };
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => attempt += 1,
                Err(e) => return Err(e.into()),
            }
        }
    }
}

impl<S: LogSink> LogWriter<S> {
    /// Writes the header to an empty sink.
    pub fn new(sink: S, start_unix_ms: i64, format: StreamFormat) -> Result<Self, LogError> {
        let mut pending = MAGIC.to_vec();
        pending.extend(start_unix_ms.to_le_bytes());
        pending.push(format as u8);
        let mut writer = Self {
            sink,
            synced_len: 0,
            pending,
            dirty: false,
        };
        writer.flush()?;
        Ok(writer)
    }

    /// Records one read from the port. On an error the data is kept and goes
    /// out with the next successful `write` or `flush`.
    pub fn write(&mut self, ms_since_start: u32, bytes: &[u8]) -> Result<(), LogError> {
        for chunk in bytes.chunks(usize::from(u16::MAX)) {
            self.pending.extend(ms_since_start.to_le_bytes());
            // `chunks` guarantees that the length fits.
            self.pending.extend((chunk.len() as u16).to_le_bytes());
            self.pending.extend(chunk);
        }
        self.flush()
    }

    /// Puts everything still pending on disk.
    pub fn flush(&mut self) -> Result<(), LogError> {
        if self.pending.is_empty() {
            return Ok(());
        }
        if self.dirty {
            self.sink.cut_back_to(self.synced_len)?;
        }
        self.dirty = true;
        self.sink.append(&self.pending)?;
        self.sink.sync()?;
        self.dirty = false;
        self.synced_len += self.pending.len() as u64;
        self.pending.clear();
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogHeader {
    pub start_unix_ms: i64,
    pub format: StreamFormat,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogRecord {
    pub ms_since_start: u32,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Log {
    /// `None` if the file was cut off inside the header.
    pub header: Option<LogHeader>,
    pub records: Vec<LogRecord>,
    /// Offset of the first unusable byte, if the file is cut off or its end
    /// is damaged. Everything before it was read; the user should be warned.
    pub damaged_at: Option<usize>,
}

impl Log {
    pub fn open(path: &Path) -> Result<Self, LogError> {
        Self::parse(&std::fs::read(path)?)
    }

    pub fn parse(data: &[u8]) -> Result<Self, LogError> {
        let magic_len = data.len().min(MAGIC.len());
        if data[..magic_len] != MAGIC[..magic_len] {
            return Err(LogError::NotALog);
        }
        let Some((header, mut rest)) = data.split_first_chunk::<HEADER_LEN>() else {
            return Ok(Self {
                header: None,
                records: Vec::new(),
                damaged_at: Some(0),
            });
        };
        let [_, _, _, _, _, _, _, _, time @ .., format] = *header;
        let header = LogHeader {
            start_unix_ms: i64::from_le_bytes(time),
            format: match format {
                0 => StreamFormat::Binary,
                1 => StreamFormat::Text,
                other => return Err(LogError::UnknownFormat(other)),
            },
        };

        let mut records = Vec::new();
        while let Some((record, after)) = split_record(rest) {
            records.push(record);
            rest = after;
        }
        Ok(Self {
            header: Some(header),
            records,
            damaged_at: (!rest.is_empty()).then(|| data.len() - rest.len()),
        })
    }
}

fn split_record(data: &[u8]) -> Option<(LogRecord, &[u8])> {
    let (&[t0, t1, t2, t3, l0, l1], rest) = data.split_first_chunk::<RECORD_HEADER_LEN>()?;
    let len = usize::from(u16::from_le_bytes([l0, l1]));
    // We never write empty records, but a power cut can leave a file that
    // ends in zeros. Those would otherwise read as many empty records.
    if len == 0 {
        return None;
    }
    let (bytes, rest) = rest.split_at_checked(len)?;
    let record = LogRecord {
        ms_since_start: u32::from_le_bytes([t0, t1, t2, t3]),
        bytes: bytes.to_vec(),
    };
    Some((record, rest))
}

/// `YYYY-MM-DD_HHMMSS` in UTC.
fn file_stem(unix_ms: i64) -> String {
    let ([year, month, day], [hour, minute, second]) = utc(unix_ms);
    format!("{year:04}-{month:02}-{day:02}_{hour:02}{minute:02}{second:02}")
}

/// `YYYY-MM-DDTHH:MM:SS.mmmZ`
pub(crate) fn utc_text(unix_ms: i64) -> String {
    let ([year, month, day], [hour, minute, second]) = utc(unix_ms);
    let ms = unix_ms.rem_euclid(1000);
    format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:{second:02}.{ms:03}Z")
}

/// Calendar date and time of day.
fn utc(unix_ms: i64) -> ([i64; 3], [i64; 3]) {
    let secs = unix_ms.div_euclid(1000);
    let (days, time) = (secs.div_euclid(86_400), secs.rem_euclid(86_400));

    // Days to calendar date: Howard Hinnant's `civil_from_days`. It counts
    // years from 1 March, so the leap day comes last.
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);

    ([year, month, day], [time / 3600, time / 60 % 60, time % 60])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_names_use_the_utc_calendar() {
        // Reference values from Python's datetime.
        for (ms, expected) in [
            (0, "1970-01-01_000000"),
            (951_782_399_999, "2000-02-28_235959"),
            (951_782_400_000, "2000-02-29_000000"),
            (1_798_761_599_000, "2026-12-31_235959"),
            (1_798_761_600_000, "2027-01-01_000000"),
            (1_835_438_706_000, "2028-02-29_120506"),
            (4_107_542_400_000, "2100-03-01_000000"),
        ] {
            assert_eq!(file_stem(ms), expected);
        }
        assert_eq!(utc_text(951_782_399_007), "2000-02-28T23:59:59.007Z");
    }
}
