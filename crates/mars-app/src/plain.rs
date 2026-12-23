//! Plain lines instead of the dashboard.

use crate::report;
use crate::source::{Input, Source};
use mars_core::session::Session;

pub fn run(source: Source, mut session: Session, title: &str) {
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
    report::summary(&session, now_ms);
}
