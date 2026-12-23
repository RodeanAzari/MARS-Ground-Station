#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::rawlog::{Log, LogError, LogHeader, LogRecord, LogSink, LogWriter, StreamFormat};
use std::cell::RefCell;
use std::io;
use std::path::PathBuf;
use std::rc::Rc;

/// 22 December 2026, 14:30:05 UTC.
const START: i64 = 1_797_949_805_000;

#[derive(Default)]
struct Disk {
    data: Vec<u8>,
    synced: usize,
    /// Bytes that still fit before the disk is full.
    space: Option<usize>,
    fail_sync: bool,
}

#[derive(Clone, Default)]
struct FakeFile(Rc<RefCell<Disk>>);

impl LogSink for FakeFile {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut disk = self.0.borrow_mut();
        let fits = disk.space.unwrap_or(usize::MAX).min(bytes.len());
        // Like a real disk, a failing write still leaves part of the data.
        disk.data.extend(&bytes[..fits]);
        if let Some(space) = &mut disk.space {
            *space -= fits;
        }
        if fits < bytes.len() {
            return Err(io::ErrorKind::StorageFull.into());
        }
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        let mut disk = self.0.borrow_mut();
        if disk.fail_sync {
            return Err(io::Error::other("sync failed"));
        }
        disk.synced = disk.data.len();
        Ok(())
    }

    fn cut_back_to(&mut self, len: u64) -> io::Result<()> {
        self.0.borrow_mut().data.truncate(len as usize);
        Ok(())
    }
}

fn record(ms_since_start: u32, bytes: &[u8]) -> LogRecord {
    LogRecord {
        ms_since_start,
        bytes: bytes.to_vec(),
    }
}

fn temp_folder(name: &str) -> PathBuf {
    let folder = std::env::temp_dir().join(format!("mars-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    folder
}

#[test]
fn layout_matches_the_specification() {
    let file = FakeFile::default();
    let mut writer = LogWriter::new(file.clone(), 0x0102, StreamFormat::Text).unwrap();
    writer.write(0x0A0B, &[0xDE, 0xAD, 0x00]).unwrap();
    let expected = [
        &b"MARSLOG1"[..],
        &[2, 1, 0, 0, 0, 0, 0, 0],
        &[1],
        &[0x0B, 0x0A, 0, 0],
        &[3, 0],
        &[0xDE, 0xAD, 0x00],
    ]
    .concat();
    assert_eq!(file.0.borrow().data, expected);
}

#[test]
fn every_write_is_synced() {
    let file = FakeFile::default();
    let mut writer = LogWriter::new(file.clone(), START, StreamFormat::Binary).unwrap();
    for ms in 0..5 {
        writer.write(ms, &[1, 2, 3]).unwrap();
        let disk = file.0.borrow();
        assert_eq!(disk.synced, disk.data.len());
    }
}

#[test]
fn a_log_cut_at_any_length_still_opens() {
    let file = FakeFile::default();
    let mut writer = LogWriter::new(file.clone(), START, StreamFormat::Binary).unwrap();
    let records = [
        record(10, &[1, 2, 3]),
        record(2000, &[0; 40]),
        record(u32::MAX, &[9]),
    ];
    let mut ends = vec![17];
    for r in &records {
        writer.write(r.ms_since_start, &r.bytes).unwrap();
        ends.push(file.0.borrow().data.len());
    }
    let data = file.0.borrow().data.clone();

    for cut in 0..=data.len() {
        let log = Log::parse(&data[..cut]).unwrap();
        if cut < 17 {
            assert_eq!(log.header, None);
            assert_eq!(log.damaged_at, Some(0));
            continue;
        }
        assert_eq!(
            log.header,
            Some(LogHeader {
                start_unix_ms: START,
                format: StreamFormat::Binary
            })
        );
        let complete = ends.iter().filter(|&&end| end <= cut).count() - 1;
        assert_eq!(log.records, records[..complete], "cut at {cut}");
        let at_boundary = ends.contains(&cut);
        assert_eq!(
            log.damaged_at,
            (!at_boundary).then_some(ends[complete]),
            "cut at {cut}"
        );
    }
}

#[test]
fn zeros_left_by_a_power_cut_are_not_records() {
    let file = FakeFile::default();
    let mut writer = LogWriter::new(file.clone(), START, StreamFormat::Binary).unwrap();
    writer.write(5, &[1]).unwrap();
    let mut data = file.0.borrow().data.clone();
    let good_len = data.len();
    data.extend([0; 4096]);
    let log = Log::parse(&data).unwrap();
    assert_eq!(log.records, [record(5, &[1])]);
    assert_eq!(log.damaged_at, Some(good_len));
}

#[test]
fn other_files_are_refused() {
    assert!(matches!(Log::parse(b"PK\x03\x04"), Err(LogError::NotALog)));
    assert!(matches!(
        Log::parse(b"MARSLOG2 and then some more"),
        Err(LogError::NotALog)
    ));
    let mut unknown_format = b"MARSLOG1".to_vec();
    unknown_format.extend([0; 8]);
    unknown_format.push(2);
    assert!(matches!(
        Log::parse(&unknown_format),
        Err(LogError::UnknownFormat(2))
    ));
}

#[test]
fn large_and_empty_reads() {
    let file = FakeFile::default();
    let mut writer = LogWriter::new(file.clone(), START, StreamFormat::Binary).unwrap();
    let big: Vec<u8> = (0..65_536_u32).map(|i| i as u8).collect();
    writer.write(1, &[]).unwrap();
    writer.write(2, &big).unwrap();
    let log = Log::parse(&file.0.borrow().data).unwrap();
    assert_eq!(
        log.records,
        [record(2, &big[..65_535]), record(2, &big[65_535..])]
    );
    assert_eq!(log.damaged_at, None);
}

#[test]
fn nothing_is_lost_or_damaged_when_the_disk_fills_up() {
    // Try every point at which the disk could run out.
    for space in 0..18 {
        let file = FakeFile::default();
        let mut writer = LogWriter::new(file.clone(), START, StreamFormat::Binary).unwrap();
        writer.write(1, &[1; 10]).unwrap();

        file.0.borrow_mut().space = Some(space);
        assert!(writer.write(2, &[2; 12]).is_err());
        assert!(writer.write(3, &[3; 12]).is_err());

        file.0.borrow_mut().space = None;
        writer.write(4, &[4; 10]).unwrap();
        let log = Log::parse(&file.0.borrow().data).unwrap();
        let expected = [
            record(1, &[1; 10]),
            record(2, &[2; 12]),
            record(3, &[3; 12]),
            record(4, &[4; 10]),
        ];
        assert_eq!(log.records, expected, "space {space}");
        assert_eq!(log.damaged_at, None);
    }
}

#[test]
fn a_failed_sync_is_retried_without_duplicates() {
    let file = FakeFile::default();
    let mut writer = LogWriter::new(file.clone(), START, StreamFormat::Binary).unwrap();
    file.0.borrow_mut().fail_sync = true;
    assert!(writer.write(1, &[1]).is_err());
    assert!(writer.flush().is_err());
    file.0.borrow_mut().fail_sync = false;
    writer.flush().unwrap();
    let log = Log::parse(&file.0.borrow().data).unwrap();
    assert_eq!(log.records, [record(1, &[1])]);
}

#[test]
fn an_existing_log_is_never_touched() {
    let folder = temp_folder("no-overwrite");
    let (mut first, first_path) = LogWriter::create(&folder, START, StreamFormat::Binary).unwrap();
    first.write(1, &[1]).unwrap();
    let before = std::fs::read(&first_path).unwrap();

    let (mut second, second_path) = LogWriter::create(&folder, START, StreamFormat::Text).unwrap();
    second.write(2, &[2]).unwrap();

    let name = |path: &PathBuf| path.file_name().unwrap().to_str().unwrap().to_owned();
    assert_eq!(name(&first_path), "2026-12-22_143005.marslog");
    assert_eq!(name(&second_path), "2026-12-22_143005_2.marslog");
    assert_eq!(std::fs::read(&first_path).unwrap(), before);
    assert_eq!(Log::open(&second_path).unwrap().records, [record(2, &[2])]);
    std::fs::remove_dir_all(&folder).unwrap();
}

/// The fake disk can't show whether cutting back works on a real file.
#[test]
fn a_real_file_can_be_cut_back() {
    let folder = temp_folder("cut-back");
    let mut file = std::fs::File::create(folder.join("file")).unwrap();
    file.append(b"good, partial").unwrap();
    file.cut_back_to(4).unwrap();
    file.append(b" again").unwrap();
    file.sync().unwrap();
    assert_eq!(std::fs::read(folder.join("file")).unwrap(), b"good again");
    std::fs::remove_dir_all(&folder).unwrap();
}
