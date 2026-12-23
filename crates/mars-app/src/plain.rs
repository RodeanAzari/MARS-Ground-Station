//! Plain lines instead of the dashboard.

use crate::map::LiveMap;
use crate::report;
use crate::source::{Input, Source, Speed};
use mars_core::session::Session;

pub fn run(source: Source, mut session: Session, mut map: LiveMap, title: &str) {
    println!("{title}");
    let mut now_ms = 0;
    // Ends when the source's thread does.
    for input in &source.inputs {
        match input {
            Input::Bytes { ms, bytes } => {
                now_ms = ms;
                for event in session.receive(ms, &bytes) {
                    report::packet(ms, &event, &session.state);
                    if let Some(notice) = report::notice(&event) {
                        println!("{:>8}  {notice}", report::seconds(ms));
                    }
                }
                // At full speed nobody watches the map, so only the end counts.
                if source.clock.speed != Speed::Max {
                    write_map(&mut map, ms, &session);
                }
            }
            Input::Connected => {
                session.reconnected();
                println!("connected");
            }
            Input::Disconnected(problem) => println!("NOT CONNECTED: {problem}"),
            Input::LogOk(path) => println!("log                {}", path.display()),
            Input::LogFailed(error) => println!("LOG WRITE FAILED: {error}"),
            Input::Ended { .. } => {}
        }
    }
    source.stop();
    write_map(&mut map, now_ms, &session);
    report::summary(&session, now_ms);
}

fn write_map(map: &mut LiveMap, now_ms: u32, session: &Session) {
    if let Some(message) = map.update(now_ms, &session.state, session.predicted_landing()) {
        println!("{message}");
    }
}
