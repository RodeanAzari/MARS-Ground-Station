//! Where the bytes come from: the serial port, a recorded log or the
//! simulator. Each runs in its own thread, records first and then passes the
//! bytes on. It never waits for the screen.

use mars_core::rawlog::{LogError, LogWriter, StreamFormat};
use std::io::{self, ErrorKind, Read};
use std::path::PathBuf;
use std::str::FromStr;
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Logs go in this folder, inside the folder the app is started from.
const LOG_FOLDER: &str = "logs";
const BAUD_RATE: u32 = 115_200;
const READ_TIMEOUT: Duration = Duration::from_millis(100);
const RETRY_EVERY: Duration = Duration::from_secs(1);

#[derive(Debug, PartialEq)]
pub enum Input {
    Connected,
    Disconnected(String),
    Bytes {
        ms: u32,
        bytes: Vec<u8>,
    },
    LogOk(PathBuf),
    LogFailed(String),
    /// A replay or simulation is over.
    Ended {
        ms: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Speed {
    Times(f64),
    Max,
}

impl FromStr for Speed {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        if text == "max" {
            return Ok(Self::Max);
        }
        match text.parse() {
            Ok(times) if (0.01..=10_000.0).contains(&times) => Ok(Self::Times(times)),
            _ => Err("use a number from 0.01 to 10000, or \"max\"".to_owned()),
        }
    }
}

impl Speed {
    /// How long after the start something recorded at this time is due.
    fn due(self, ms: u32) -> Duration {
        match self {
            Self::Times(times) => Duration::from_secs_f64(f64::from(ms) / 1000.0 / times),
            Self::Max => Duration::ZERO,
        }
    }
}

/// Session time: ms since the start, running faster in a fast replay.
#[derive(Debug, Clone, Copy)]
pub struct Clock {
    started: Instant,
    pub speed: Speed,
}

impl Clock {
    pub fn start(speed: Speed) -> Self {
        Self {
            started: Instant::now(),
            speed,
        }
    }

    pub fn now_ms(&self) -> u32 {
        let times = match self.speed {
            Speed::Times(times) => times,
            Speed::Max => 1.0,
        };
        (self.started.elapsed().as_secs_f64() * 1000.0 * times) as u32
    }
}

pub struct Source {
    pub inputs: Receiver<Input>,
    pub clock: Clock,
    /// Dropping this tells the thread to stop.
    stop: Sender<()>,
    thread: JoinHandle<()>,
}

impl Source {
    pub fn live(port: String, recorder: Recorder, clock: Clock) -> Self {
        Self::spawn(clock, move |link| {
            let open = || {
                serialport::new(&port, BAUD_RATE)
                    .timeout(READ_TIMEOUT)
                    // The Feather does not run until DTR is set.
                    .dtr_on_open(true)
                    .open()
                    .map_err(io::Error::from)
            };
            read_port(open, recorder, clock, link);
        })
    }

    /// Plays recorded or simulated reads at their own times.
    pub fn play(reads: Vec<(u32, Vec<u8>)>, recorder: Option<Recorder>, clock: Clock) -> Self {
        Self::spawn(clock, move |link| play(reads, recorder, clock, link))
    }

    fn spawn(clock: Clock, run: impl FnOnce(&Link) + Send + 'static) -> Self {
        let (outputs, inputs) = mpsc::channel();
        let (stop, stopped) = mpsc::channel();
        let link = Link { outputs, stopped };
        Self {
            inputs,
            clock,
            stop,
            thread: std::thread::spawn(move || run(&link)),
        }
    }

    /// Stops the thread, waits for its last write and returns what it still
    /// had to say.
    pub fn stop(self) -> Vec<Input> {
        drop(self.stop);
        // If the thread panicked, the dashboard has already reported it.
        let _ = self.thread.join();
        self.inputs.try_iter().collect()
    }
}

/// The thread's side of the connection to the main thread.
struct Link {
    outputs: Sender<Input>,
    stopped: Receiver<()>,
}

impl Link {
    fn send(&self, input: Input) {
        // Fails only when the main thread is gone, and `wait` notices that.
        let _ = self.outputs.send(input);
    }

    /// Returns true if it is time to stop.
    fn wait(&self, time: Duration) -> bool {
        self.stopped.recv_timeout(time) != Err(RecvTimeoutError::Timeout)
    }
}

fn play(reads: Vec<(u32, Vec<u8>)>, recorder: Option<Recorder>, clock: Clock, link: &Link) {
    let mut recorder = recorder;
    let mut last_ms = 0;
    for (ms, bytes) in reads {
        let due = clock.speed.due(ms);
        if link.wait(due.saturating_sub(clock.started.elapsed())) {
            break;
        }
        if let Some(recorder) = &mut recorder {
            recorder.record(ms, &bytes, link);
        }
        link.send(Input::Bytes { ms, bytes });
        last_ms = ms;
    }
    if let Some(recorder) = &mut recorder {
        recorder.save(link);
    }
    link.send(Input::Ended { ms: last_ms });
}

/// Reads until told to stop. Losing the port is not the end: the session and
/// the log stay open while we try to get it back.
fn read_port<P: Read>(
    mut open: impl FnMut() -> io::Result<P>,
    mut recorder: Recorder,
    clock: Clock,
    link: &Link,
) {
    // Creates the log straight away, so that problems show before launch.
    recorder.save(link);
    let mut buffer = [0; 1024];
    let mut last_problem = None;
    loop {
        let problem = match open() {
            Err(error) => error.to_string(),
            Ok(mut port) => {
                link.send(Input::Connected);
                last_problem = None;
                loop {
                    if link.wait(Duration::ZERO) {
                        recorder.save(link);
                        return;
                    }
                    match port.read(&mut buffer) {
                        Ok(0) => break "the port was closed".to_owned(),
                        Ok(count) => {
                            let (ms, bytes) = (clock.now_ms(), &buffer[..count]);
                            recorder.record(ms, bytes, link);
                            link.send(Input::Bytes {
                                ms,
                                bytes: bytes.to_vec(),
                            });
                        }
                        Err(e) if is_temporary(e.kind()) => recorder.retry(link),
                        Err(error) => break error.to_string(),
                    }
                }
            }
        };
        if last_problem.as_ref() != Some(&problem) {
            link.send(Input::Disconnected(problem.clone()));
            last_problem = Some(problem);
        }
        recorder.retry(link);
        if link.wait(RETRY_EVERY) {
            recorder.save(link);
            return;
        }
    }
}

fn is_temporary(kind: ErrorKind) -> bool {
    matches!(
        kind,
        ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted
    )
}

/// Writes the raw log and never gives up: what cannot be written now is kept
/// in memory and written as soon as the disk works again.
pub struct Recorder {
    folder: PathBuf,
    start_unix_ms: i64,
    format: StreamFormat,
    file: Option<(LogWriter, PathBuf)>,
    /// Reads from before the file could be created.
    waiting: Vec<(u32, Vec<u8>)>,
    /// What we last told the main thread.
    reported: Option<Result<(), String>>,
    last_try: Option<Instant>,
}

impl Recorder {
    pub fn new(format: StreamFormat) -> anyhow::Result<Self> {
        let since_1970 = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| anyhow::anyhow!("the system clock is set before 1970"))?;
        Ok(Self {
            folder: PathBuf::from(LOG_FOLDER),
            start_unix_ms: i64::try_from(since_1970.as_millis())?,
            format,
            file: None,
            waiting: Vec::new(),
            reported: None,
            last_try: None,
        })
    }

    fn record(&mut self, ms: u32, bytes: &[u8], link: &Link) {
        self.waiting.push((ms, bytes.to_vec()));
        self.save(link);
    }

    /// Tries again if the last attempt failed, but not too often.
    fn retry(&mut self, link: &Link) {
        let failed = matches!(self.reported, Some(Err(_)));
        if failed && self.last_try.is_none_or(|t| t.elapsed() >= RETRY_EVERY) {
            self.save(link);
        }
    }

    fn save(&mut self, link: &Link) {
        self.last_try = Some(Instant::now());
        let result = self.try_save().map_err(|error| error.to_string());
        if self.reported.as_ref() == Some(&result) {
            return;
        }
        link.send(match (&result, &self.file) {
            (Err(error), _) => Input::LogFailed(error.clone()),
            (Ok(()), Some((_, path))) => Input::LogOk(path.clone()),
            (Ok(()), None) => return,
        });
        self.reported = Some(result);
    }

    fn try_save(&mut self) -> Result<(), LogError> {
        let (writer, _) = match &mut self.file {
            Some(file) => file,
            None => {
                std::fs::create_dir_all(&self.folder)?;
                let file = LogWriter::create(&self.folder, self.start_unix_ms, self.format)?;
                self.file.insert(file)
            }
        };
        // The writer takes over each read, even when writing fails.
        let mut result = writer.flush();
        for (ms, bytes) in self.waiting.drain(..) {
            result = writer.write(ms, &bytes);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mars_core::rawlog::Log;
    use std::collections::VecDeque;

    #[test]
    fn speed_scales_the_recorded_times() {
        let due = |text: &str, ms| text.parse::<Speed>().unwrap().due(ms);
        assert_eq!(due("1", 2500), Duration::from_millis(2500));
        assert_eq!(due("10", 2500), Duration::from_millis(250));
        assert_eq!(due("0.5", 2500), Duration::from_millis(5000));
        assert_eq!(due("max", u32::MAX), Duration::ZERO);
    }

    #[test]
    fn unusable_speeds_are_refused() {
        for text in ["0", "-1", "nan", "inf", "1e300", "fast", ""] {
            assert!(text.parse::<Speed>().is_err(), "{text}");
        }
    }

    fn temp_folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("mars-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        folder
    }

    fn recorder(folder: PathBuf) -> Recorder {
        Recorder {
            folder,
            ..Recorder::new(StreamFormat::Text).unwrap()
        }
    }

    /// A port that plays a script and then times out for ever.
    struct FakePort(VecDeque<io::Result<&'static [u8]>>);

    impl Read for FakePort {
        fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
            let Some(step) = self.0.pop_front() else {
                std::thread::sleep(Duration::from_millis(5));
                return Err(ErrorKind::TimedOut.into());
            };
            let bytes = step?;
            buffer[..bytes.len()].copy_from_slice(bytes);
            Ok(bytes.len())
        }
    }

    fn next(source: &Source) -> Input {
        source.inputs.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    fn next_bytes(source: &Source) -> Vec<u8> {
        match next(source) {
            Input::Bytes { bytes, .. } => bytes,
            other => panic!("expected bytes, got {other:?}"),
        }
    }

    #[test]
    fn an_unplugged_cable_keeps_the_session_and_the_log() {
        let folder = temp_folder("unplug");
        let mut attempts: VecDeque<io::Result<FakePort>> = [
            Err(io::Error::other("no such port")),
            Ok(FakePort(
                [
                    Ok(&b"one"[..]),
                    Err(ErrorKind::TimedOut.into()),
                    Ok(b"two"),
                    Err(io::Error::other("unplugged")),
                ]
                .into(),
            )),
            Ok(FakePort([Ok(&b"three"[..])].into())),
        ]
        .into();
        let recorder = recorder(folder.clone());
        let clock = Clock::start(Speed::Times(1.0));
        let source = Source::spawn(clock, move |link| {
            read_port(|| attempts.pop_front().unwrap(), recorder, clock, link);
        });

        let Input::LogOk(path) = next(&source) else {
            panic!("the log must come first")
        };
        assert_eq!(next(&source), Input::Disconnected("no such port".into()));
        assert_eq!(next(&source), Input::Connected);
        assert_eq!(next_bytes(&source), b"one");
        // What we have been given is already on disk.
        assert_eq!(Log::open(&path).unwrap().records[0].bytes, b"one");
        assert_eq!(next_bytes(&source), b"two");
        assert_eq!(next(&source), Input::Disconnected("unplugged".into()));
        assert_eq!(next(&source), Input::Connected);
        assert_eq!(next_bytes(&source), b"three");
        assert_eq!(source.stop(), []);

        let log = Log::open(&path).unwrap();
        let bytes: Vec<_> = log.records.iter().map(|r| &r.bytes[..]).collect();
        assert_eq!(bytes, [&b"one"[..], b"two", b"three"]);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 1);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn nothing_is_lost_while_the_log_cannot_be_created() {
        let folder = temp_folder("log-blocked");
        // A file where the log folder should be.
        let blocked = folder.join("logs");
        std::fs::write(&blocked, "in the way").unwrap();
        let mut port = Some(FakePort([Ok(&b"one"[..]), Ok(b"two")].into()));
        let recorder = recorder(blocked.clone());
        let clock = Clock::start(Speed::Times(1.0));
        let source = Source::spawn(clock, move |link| {
            let open = || port.take().ok_or(io::Error::other("only once"));
            read_port(open, recorder, clock, link);
        });
        assert!(matches!(next(&source), Input::LogFailed(_)));
        assert_eq!(next(&source), Input::Connected);
        assert_eq!(next_bytes(&source), b"one");
        assert_eq!(next_bytes(&source), b"two");

        std::fs::remove_file(&blocked).unwrap();
        // No new data arrives: the retry has to happen by itself.
        let Input::LogOk(path) = next(&source) else {
            panic!("the log did not recover")
        };
        source.stop();
        let log = Log::open(&path).unwrap();
        let bytes: Vec<_> = log.records.iter().map(|r| &r.bytes[..]).collect();
        assert_eq!(bytes, [b"one", b"two"]);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn stopping_does_not_wait_for_the_next_packet() {
        let start = Instant::now();
        let reads = vec![(3_600_000, vec![1])];
        let source = Source::play(reads, None, Clock::start(Speed::Times(1.0)));
        source.stop();
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
