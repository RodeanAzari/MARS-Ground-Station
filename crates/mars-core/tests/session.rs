//! Replaying a log must give exactly what the original run gave.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::packet::{FixType, StatusResult};
use mars_core::rawlog::{Log, LogSink, LogWriter, StreamFormat};
use mars_core::reading::Reading;
use mars_core::session::{Event, Session};
use mars_core::sim::{SimConfig, simulate};
use mars_core::state::StateConfig;
use std::cell::RefCell;
use std::io;
use std::rc::Rc;

#[derive(Clone, Default)]
struct Memory(Rc<RefCell<Vec<u8>>>);

impl LogSink for Memory {
    fn append(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.borrow_mut().extend(bytes);
        Ok(())
    }
    fn sync(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn cut_back_to(&mut self, len: u64) -> io::Result<()> {
        self.0.borrow_mut().truncate(len as usize);
        Ok(())
    }
}

/// Everything observable after one read: events, ages and the full state.
fn observe(session: &mut Session, now_ms: u32, bytes: &[u8]) -> String {
    let events = session.receive(now_ms, bytes);
    format!(
        "{now_ms} {events:?} {:?} {:?} {:?}",
        session.state.packet_age_ms(now_ms),
        session.state.fix_age_ms(now_ms),
        session.state
    )
}

#[test]
fn a_replay_equals_the_original_run() {
    for seed in 0..10 {
        let flight = simulate(&SimConfig {
            seed,
            loss: 0.15,
            noise_m: 3.0,
            wind_ms: 6.0,
        })
        .unwrap();
        let file = Memory::default();
        let mut log = LogWriter::new(file.clone(), 0, StreamFormat::Binary).unwrap();
        let mut live = Session::new(StreamFormat::Binary, StateConfig::default());
        let mut original = Vec::new();
        let mut readings = Vec::new();
        for chunk in &flight.chunks {
            log.write(chunk.ms_since_start, &chunk.bytes).unwrap();
            original.push(observe(&mut live, chunk.ms_since_start, &chunk.bytes));
        }

        let log = Log::parse(&file.0.borrow()).unwrap();
        let mut replay = Session::new(log.header.unwrap().format, StateConfig::default());
        let replayed: Vec<_> = log
            .records
            .iter()
            .map(|r| observe(&mut replay, r.ms_since_start, &r.bytes))
            .collect();
        assert_eq!(replayed, original);
        assert_eq!(replay.counts(), live.counts());

        // And both equal what the flight unit sent.
        let mut again = Session::new(StreamFormat::Binary, StateConfig::default());
        for r in &log.records {
            for event in again.receive(r.ms_since_start, &r.bytes) {
                let Event::Telemetry(reading, _) = event else {
                    panic!("unexpected {event:?}")
                };
                readings.push(reading);
            }
        }
        let sent: Vec<_> = flight.received.iter().map(Reading::from).collect();
        assert_eq!(readings, sent);

        let loss = live.state.loss();
        let first = usize::from(flight.received[0].packet.seq);
        let last = usize::from(flight.received.last().unwrap().packet.seq);
        assert_eq!((loss.received + loss.lost) as usize, last - first + 1);
        assert_eq!(live.state.restarts(), 0);
    }
}

#[test]
fn text_goes_through_the_same_session() {
    let mut session = Session::new(StreamFormat::Text, StateConfig::default());
    let stream = b"Radio OK\r\n\
        1,0,0,0.0000000,0.0000000,0.0,RSSI=-57.00,SNR=9.50\r\n\
        CRC error\r\n\
        3,3,9,48.4758000,-81.3305000,295.5,RSSI=-58.00,SNR=9.25\r\n\
        4,3,garbage\r\n";
    let events = session.receive(100, stream);
    assert!(matches!(&events[0], Event::ReceiverMessage(m) if m == "Radio OK"));
    assert!(matches!(&events[1], Event::Telemetry(r, _) if r.fix == FixType::None));
    assert!(matches!(&events[2], Event::ReceiverMessage(m) if m == "CRC error"));
    assert!(matches!(&events[3], Event::Telemetry(r, _) if r.seq == 3));
    assert!(matches!(&events[4], Event::Error(_)));
    assert_eq!(events.len(), 5);
    assert_eq!((session.counts().ok, session.counts().errors()), (2, 1));
    assert_eq!(session.state.loss().lost, 1);
    assert_eq!(session.state.altitude_msl_m(), Some(295.5));
}

#[test]
fn a_status_reply_is_reported() {
    let mut session = Session::new(StreamFormat::Binary, StateConfig::default());
    // status_ok_after_set from the golden vectors.
    let frame = [
        0x03, 0x02, 0x10, 0x07, 0xc0, 0xca, 0x89, 0x36, 0xae, 0x2e, 0x00,
    ];
    assert_eq!(
        session.receive(0, &frame),
        [Event::Status {
            request: 0x10,
            result: StatusResult::Ok,
            frequency_hz: 915_000_000
        }]
    );
    assert_eq!(session.state.packet_age_ms(0), None);
}

/// Without this, the end of one line and the start of another could form a
/// line that looks valid but was never sent.
#[test]
fn a_reconnect_does_not_join_two_halves() {
    let line = "42,3,14,48.4758000,-81.3305000,1250.0,RSSI=-57.00,SNR=9.50\r\n";
    let mut session = Session::new(StreamFormat::Text, StateConfig::default());
    session.receive(0, b"Radio OK\r\n");
    assert_eq!(session.receive(0, line.as_bytes()).len(), 1);
    assert!(session.receive(0, &line.as_bytes()[..12]).is_empty());
    session.reconnected();
    assert!(session.receive(0, &line.as_bytes()[12..]).is_empty());
    assert_eq!(session.receive(0, line.as_bytes()).len(), 1);
    assert_eq!((session.counts().ok, session.counts().errors()), (2, 0));

    let frame = mars_core::frame::encode(&mars_core::packet::Message::GetStatus);
    let mut session = Session::new(StreamFormat::Binary, StateConfig::default());
    session.receive(0, &[0]);
    session.receive(0, &frame[..2]);
    session.reconnected();
    session.receive(0, &frame[2..]);
    assert_eq!(session.counts().errors(), 0);
    assert_eq!(session.receive(0, &frame).len(), 1);
}
