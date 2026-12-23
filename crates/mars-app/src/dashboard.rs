//! The terminal dashboard. Fits 80 x 24. Every state is a word, not only a
//! colour.

use crate::map::LiveMap;
use crate::report::{self, or_dashes, percent, seconds};
use crate::source::{Input, Source};
use anyhow::Result;
use mars_core::alarms::{Alarm, AlarmLimits, Alarms, Equipment};
use mars_core::gonogo::{self, Limits, Verdict};
use mars_core::packet::Phase;
use mars_core::session::{Event, Session};
use mars_core::state::Update;
use ratatui::Frame;
use ratatui::crossterm::event::{self, KeyCode, KeyEventKind, KeyModifiers};
use ratatui::crossterm::execute;
use ratatui::crossterm::style::Print;
use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style, Stylize};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Paragraph, Sparkline};
use std::collections::VecDeque;
use std::path::PathBuf;
use std::sync::mpsc::TryRecvError;
use std::time::Duration;

const REDRAW_EVERY: Duration = Duration::from_millis(100);
/// Older than this, a fix or packet no longer describes the present.
const OLD_MS: u32 = 10_000;
/// One column each in the sparklines.
const HISTORY: usize = 66;
const MESSAGES: usize = 100;

const PLAIN: Style = Style::new().fg(Color::White).bg(Color::Black);
const GOOD: Style = Style::new().fg(Color::Black).bg(Color::Green);
const BAD: Style = Style::new()
    .fg(Color::White)
    .bg(Color::Red)
    .add_modifier(Modifier::BOLD);
const CAUTION: Style = Style::new().fg(Color::Black).bg(Color::Yellow);

pub fn run(source: Source, mut app: App, mut map: LiveMap) -> Result<()> {
    // `init` also makes a panic restore the terminal.
    let mut terminal = ratatui::init();
    let result = run_loop(&mut terminal, &source, &mut app, &mut map);
    ratatui::restore();

    let now_ms = app.now_ms(source.clock.now_ms());
    for input in source.stop() {
        app.handle(input);
    }
    if let Some(message) = map.update(now_ms, &app.session.state, app.session.predicted_landing()) {
        println!("{message}");
    }
    println!("{}", app.title);
    match (&app.log, &app.log_path) {
        (Some(Err(error)), _) => println!("LOG INCOMPLETE, the last write failed: {error}"),
        (_, Some(path)) => println!("log                {}", path.display()),
        (_, None) => {}
    }
    report::summary(&app.session, now_ms);
    result
}

fn run_loop(
    terminal: &mut ratatui::DefaultTerminal,
    source: &Source,
    app: &mut App,
    map: &mut LiveMap,
) -> Result<()> {
    loop {
        loop {
            match source.inputs.try_recv() {
                Ok(input) => app.handle(input),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    app.source_gone();
                    break;
                }
            }
        }
        let now_ms = app.now_ms(source.clock.now_ms());
        app.update_alarms(now_ms);
        if let Some(message) =
            map.update(now_ms, &app.session.state, app.session.predicted_landing())
        {
            app.message(message);
        }
        terminal.draw(|frame| app.draw(frame, now_ms))?;
        if app.take_bell() {
            execute!(std::io::stdout(), Print('\x07'))?;
        }
        if event::poll(REDRAW_EVERY)?
            && let Some(key) = event::read()?.as_key_event()
            && key.kind == KeyEventKind::Press
        {
            let code = match key.code {
                KeyCode::Char('c') if key.modifiers.contains(KeyModifiers::CONTROL) => {
                    KeyCode::Char('q')
                }
                code => code,
            };
            if app.key(code, now_ms) {
                return Ok(());
            }
        }
    }
}

pub struct App {
    session: Session,
    limits: Limits,
    title: String,
    /// `None` until the log or the port has reported for the first time.
    log: Option<Result<(), String>>,
    log_path: Option<PathBuf>,
    connection: Option<Result<(), String>>,
    /// The time at which a replay or simulation ended.
    ended: Option<u32>,
    /// The source's thread stopped without saying so.
    failed: bool,
    messages: VecDeque<String>,
    altitudes: VecDeque<Option<f64>>,
    signals: VecDeque<Option<f64>>,
    show_gonogo: bool,
    confirm_quit: bool,
    alarms: Alarms,
    muted: bool,
    /// An alarm started since the bell was last rung.
    bell_due: bool,
}

impl App {
    pub fn new(session: Session, limits: Limits, alarm_limits: AlarmLimits, title: String) -> Self {
        Self {
            session,
            limits,
            title,
            log: None,
            log_path: None,
            connection: None,
            ended: None,
            failed: false,
            messages: VecDeque::new(),
            altitudes: VecDeque::new(),
            signals: VecDeque::new(),
            show_gonogo: false,
            confirm_quit: false,
            alarms: Alarms::new(alarm_limits),
            muted: false,
            bell_due: false,
        }
    }

    /// Time stands still once a replay is over.
    fn now_ms(&self, clock_ms: u32) -> u32 {
        self.ended.unwrap_or(clock_ms)
    }

    fn handle(&mut self, input: Input) {
        match input {
            Input::Bytes { ms, bytes } => {
                for event in self.session.receive(ms, &bytes) {
                    if let Some(notice) = report::notice(&event) {
                        self.message(format!("{:>8}  {notice}", seconds(ms)));
                    }
                    if let Event::Telemetry(r, Update::Accepted | Update::Restarted) = event {
                        push(
                            &mut self.altitudes,
                            self.session.state.altitude_msl_m(),
                            HISTORY,
                        );
                        push(&mut self.signals, Some(r.rssi_dbm), HISTORY);
                    }
                }
                // Not only when redrawing: a fast replay handles many
                // packets in between.
                self.update_alarms(ms);
            }
            Input::Connected => {
                self.session.reconnected();
                self.connection = Some(Ok(()));
                self.message("connected".to_owned());
            }
            Input::Disconnected(problem) => {
                self.message(format!("connection lost: {problem}"));
                self.connection = Some(Err(problem));
            }
            Input::LogOk(path) => {
                self.log = Some(Ok(()));
                self.message(format!("recording to {}", path.display()));
                self.log_path = Some(path);
            }
            Input::LogFailed(error) => self.log = Some(Err(error)),
            Input::Ended { ms } => {
                self.ended = Some(ms);
                self.message("end of data; the last values stay on screen".to_owned());
            }
        }
    }

    fn update_alarms(&mut self, now_ms: u32) {
        let equipment = Equipment {
            log_ok: self.log.as_ref().map(Result::is_ok),
            connected: self.connection.as_ref().map(Result::is_ok),
        };
        self.bell_due |= self.alarms.update(now_ms, &self.session.state, equipment);
    }

    /// Whether to ring now. An alarm that starts while muted never rings.
    fn take_bell(&mut self) -> bool {
        std::mem::take(&mut self.bell_due) && !self.muted
    }

    fn source_gone(&mut self) {
        self.failed = self.ended.is_none();
    }

    fn message(&mut self, text: String) {
        push(&mut self.messages, text, MESSAGES);
    }

    /// Returns true to quit.
    fn key(&mut self, key: KeyCode, now_ms: u32) -> bool {
        if self.confirm_quit {
            self.confirm_quit = false;
            return key == KeyCode::Char('y');
        }
        match key {
            KeyCode::Char('q') => {
                let age = self.session.state.packet_age_ms(now_ms);
                let receiving = self.ended.is_none() && age.is_some_and(|ms| ms < OLD_MS);
                self.confirm_quit = receiving;
                return !receiving;
            }
            KeyCode::Char('g') => self.show_gonogo = !self.show_gonogo,
            KeyCode::Char('m') => self.muted = !self.muted,
            KeyCode::Char('t') => {
                let text = if self.session.state.set_tripod_from_pad() {
                    "tripod and ground level set from the pad average"
                } else {
                    "tripod NOT set: no 3D fix on the pad yet"
                };
                self.message(text.to_owned());
            }
            _ => {}
        }
        false
    }

    fn draw(&self, frame: &mut Frame, now_ms: u32) {
        frame.render_widget(Block::new().style(PLAIN), frame.area());
        let [title, body, alarms, banner, footer] = Layout::vertical([
            Constraint::Length(1),
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .areas(frame.area());
        self.draw_title(frame, title);
        if self.show_gonogo {
            self.draw_gonogo(frame, body, now_ms);
        } else {
            self.draw_flight(frame, body, now_ms);
        }
        self.draw_alarms(frame, alarms);
        self.draw_banner(frame, banner);

        let mute = if self.muted {
            "[m] sound is MUTED"
        } else {
            "[m] mute sound"
        };
        let help = if self.confirm_quit {
            Line::from(" Packets are arriving. Quit anyway?  [y] yes   any other key: stay ")
                .style(CAUTION)
        } else if self.show_gonogo {
            Line::from(format!(
                " [g] dashboard   [t] set tripod   {mute}   [q] quit"
            ))
        } else {
            Line::from(format!(
                " [g] go/no-go   [t] set tripod   {mute}   [q] quit"
            ))
        };
        frame.render_widget(help, footer);
    }

    fn draw_title(&self, frame: &mut Frame, area: Rect) {
        let mut spans = vec![
            Span::from(format!(" MARS   {} ", self.title))
                .bold()
                .reversed(),
        ];
        if self.ended.is_some() {
            spans.push(Span::from(" ENDED ").style(CAUTION));
        }
        spans.push(Span::from("  "));
        spans.push(match &self.log {
            Some(Ok(())) => Span::from(" LOG OK ").style(GOOD),
            Some(Err(_)) => Span::from(" LOG FAILED ").style(BAD),
            None => Span::from(" NOT RECORDING ").style(CAUTION),
        });
        spans.push(Span::from("  "));
        match &self.connection {
            Some(Ok(())) => spans.push(Span::from(" CONNECTED ").style(GOOD)),
            Some(Err(_)) => spans.push(Span::from(" NOT CONNECTED ").style(BAD)),
            None => {}
        }
        frame.render_widget(Line::from(spans), area);
    }

    /// Muting silences the bell but never hides this.
    fn draw_alarms(&self, frame: &mut Frame, area: Rect) {
        let names: Vec<&str> = self
            .alarms
            .active()
            .iter()
            .map(|alarm| match alarm {
                Alarm::PacketAge => "NO PACKETS",
                Alarm::FixLost => "FIX LOST",
                Alarm::LowBattery => "LOW BATTERY",
                Alarm::LogFailure => "LOG FAILED",
                Alarm::Disconnected => "NO RECEIVER",
            })
            .collect();
        let widget = if names.is_empty() {
            Paragraph::new(" ALARMS: none")
        } else {
            Paragraph::new(format!(" ALARM:  {}", names.join(" | "))).style(BAD)
        };
        frame.render_widget(widget, area);
    }

    /// Details of problems that must not scroll away.
    fn draw_banner(&self, frame: &mut Frame, area: Rect) {
        let text = if self.failed {
            " RECEPTION STOPPED by a program error. Quit and start again. ".to_owned()
        } else if let Some(Err(error)) = &self.log {
            format!(" LOG WRITE FAILED, retrying: {error}")
        } else if let Some(Err(problem)) = &self.connection {
            format!(" NOT CONNECTED, retrying: {problem}")
        } else {
            return;
        };
        frame.render_widget(Paragraph::new(text).style(BAD), area);
    }

    fn draw_flight(&self, frame: &mut Frame, area: Rect, now_ms: u32) {
        let [values, radio, landing, messages] = Layout::vertical([
            Constraint::Length(6),
            Constraint::Length(8),
            Constraint::Length(2),
            Constraint::Fill(1),
        ])
        .areas(area);
        let [left, right] =
            Layout::horizontal([Constraint::Length(48), Constraint::Fill(1)]).areas(values);

        let state = &self.session.state;
        let latest = state.latest();
        let fix_age = state.fix_age_ms(now_ms);
        let packet_age = state.packet_age_ms(now_ms);
        let is_old = |age: Option<u32>| age.is_none_or(|ms| ms > OLD_MS);
        // The tracker repeats the last values when it has no fix. They are
        // worth showing, but not as current.
        let old_fix = is_old(fix_age) || latest.is_some_and(|r| !r.fix.is_valid());

        let metres = |m: f64| format!("{m:.0} m");
        let altitude = format!(
            "{} MSL   {} AGL",
            or_dashes(state.altitude_msl_m(), metres),
            or_dashes(state.altitude_agl_m(), metres)
        );
        let descent = latest.and_then(|r| r.descent);
        let from_tripod = or_dashes(state.from_tripod(), |(distance, bearing)| {
            let distance = if distance < 1000.0 {
                format!("{distance:.0} m")
            } else {
                format!("{:.2} km", distance / 1000.0)
            };
            // 359.6 degrees rounds to north, not to 360.
            format!("{:03.0} deg   DIST {distance}", bearing.round() % 360.0)
        });
        let flight = vec![
            value(
                "ALTITUDE",
                altitude,
                old_fix && state.altitude_msl_m().is_some(),
            ),
            value(
                "DESCENT",
                or_dashes(descent, report::descent),
                old_fix && descent.is_some(),
            ),
            value(
                "POSITION",
                report::position(state),
                old_fix && state.position().is_some(),
            ),
            value(
                "BEARING",
                from_tripod,
                old_fix && state.from_tripod().is_some(),
            ),
        ];
        frame.render_widget(
            Paragraph::new(flight).block(Block::bordered().title(" FLIGHT ")),
            left,
        );

        let fix = or_dashes(latest, |r| {
            format!("{}  {} sats", report::fix(r.fix), r.sats)
        });
        let phase = or_dashes(latest.and_then(|r| r.phase), report::phase);
        let status = vec![
            value("PHASE", phase, false),
            value("FIX", fix, false),
            value(
                "FIX AGE",
                or_dashes(fix_age, seconds),
                fix_age.is_some() && is_old(fix_age),
            ),
            value(
                "PKT AGE",
                or_dashes(packet_age, seconds),
                packet_age.is_some() && is_old(packet_age),
            ),
        ];
        frame.render_widget(
            Paragraph::new(status).block(Block::bordered().title(" TRACKER ")),
            right,
        );

        self.draw_radio(frame, radio);
        self.draw_landing(frame, landing, now_ms);

        // Only as many as fit, so that the newest is always visible.
        let block = Block::bordered().title(" MESSAGES ");
        let rows = usize::from(block.inner(messages).height);
        let skip = self.messages.len().saturating_sub(rows);
        let lines: Vec<Line> = self
            .messages
            .iter()
            .skip(skip)
            .map(|m| Line::from(m.as_str()))
            .collect();
        frame.render_widget(Paragraph::new(lines).block(block), messages);
    }

    fn draw_landing(&self, frame: &mut Frame, area: Rect, now_ms: u32) {
        let lines = match self.session.predicted_landing() {
            None => {
                let reason = if self.session.landing.is_none() {
                    "OFF in mars.toml"
                } else {
                    "--  (from the third fix of the descent on)"
                };
                vec![value(" LANDING", reason.to_owned(), false)]
            }
            Some(landing) => {
                let when = if landing.landing_ms > now_ms {
                    format!(
                        "in {:.0} s",
                        f64::from(landing.landing_ms - now_ms) / 1000.0
                    )
                } else {
                    "by now".to_owned()
                };
                let age = now_ms.saturating_sub(landing.made_ms);
                let mut second = value("", format!("{when}   AGE {}", seconds(age)), age > OLD_MS);
                if landing.single_stage {
                    second.push_span(Span::from("  "));
                    second.push_span(Span::from(report::SINGLE_STAGE).style(CAUTION));
                }
                vec![value(" LANDING", report::landing(landing), false), second]
            }
        };
        frame.render_widget(Paragraph::new(lines), area);
    }

    fn draw_radio(&self, frame: &mut Frame, area: Rect) {
        let state = &self.session.state;
        let latest = state.latest();
        let block = Block::bordered().title(" RADIO AND BATTERY ");
        let [text, altitude, signal] = Layout::vertical([
            Constraint::Length(2),
            Constraint::Length(2),
            Constraint::Length(2),
        ])
        .areas(block.inner(area));
        frame.render_widget(block, area);

        let lines = vec![
            Line::from(format!(
                "RSSI {}  SNR {}  LOSS {} (last 30: {})  BATTERY {}",
                or_dashes(latest, |r| format!("{:.0} dBm", r.rssi_dbm)),
                or_dashes(latest, |r| format!("{:.1} dB", r.snr_db)),
                or_dashes(state.loss().overall(), percent),
                or_dashes(state.loss().recent(), percent),
                or_dashes(latest.and_then(|r| r.battery_v), |v| format!("{v:.2} V")),
            ))
            .bold(),
            Line::from(format!(
                "decode errors {}   duplicates {}   restarts {}   other units {}",
                self.session.counts().errors(),
                state.duplicates(),
                state.restarts(),
                state.other_unit(),
            )),
        ];
        frame.render_widget(Paragraph::new(lines), text);
        draw_history(frame, altitude, "ALTITUDE", &self.altitudes);
        draw_history(frame, signal, "RSSI", &self.signals);
    }

    fn draw_gonogo(&self, frame: &mut Frame, area: Rect, now_ms: u32) {
        let log_ok = self.log.as_ref().map(Result::is_ok);
        let checks = gonogo::checks(&self.session.state, now_ms, log_ok, &self.limits);
        let overall = gonogo::overall(&checks);
        let mut lines = vec![
            Line::from(vec![
                Span::from("  OVERALL            ").bold(),
                verdict(overall),
            ]),
            Line::default(),
        ];
        for check in &checks {
            lines.push(Line::from(vec![
                Span::from(format!("  {:<18} ", check.name)).bold(),
                verdict(check.verdict),
                Span::from(format!("  {}", check.detail)),
            ]));
        }
        let launched = self
            .session
            .state
            .latest()
            .and_then(|r| r.phase)
            .is_some_and(|phase| phase != Phase::Pad);
        if launched {
            lines.push(Line::default());
            lines.push(Line::from(
                "  The rocket is not on the pad. These checks are for before launch.",
            ));
        }
        frame.render_widget(
            Paragraph::new(lines).block(Block::bordered().title(" GO / NO-GO ")),
            area,
        );
    }
}

fn push<T>(list: &mut VecDeque<T>, item: T, limit: usize) {
    if list.len() == limit {
        list.pop_front();
    }
    list.push_back(item);
}

fn value(name: &str, text: String, old: bool) -> Line<'static> {
    let mut spans = vec![Span::from(format!("{name:<9} ")), Span::from(text).bold()];
    if old {
        spans.push(Span::from(" "));
        spans.push(Span::from(" OLD ").style(CAUTION));
    }
    Line::from(spans)
}

fn verdict(verdict: Verdict) -> Span<'static> {
    let (text, style) = match verdict {
        Verdict::Go => ("   GO    ", GOOD),
        Verdict::NoGo => ("  NO-GO  ", BAD),
        Verdict::Unknown => (" UNKNOWN ", CAUTION),
        Verdict::NoLimit => ("   --    ", PLAIN),
    };
    Span::from(text).style(style)
}

/// Scaled between the lowest and highest value shown.
fn draw_history(frame: &mut Frame, area: Rect, name: &str, values: &VecDeque<Option<f64>>) {
    let [label, chart] =
        Layout::horizontal([Constraint::Length(11), Constraint::Fill(1)]).areas(area);
    frame.render_widget(Line::from(name.to_owned()), label);
    let known = || values.iter().flatten().copied();
    let low = known().fold(f64::INFINITY, f64::min);
    let range = (known().fold(f64::NEG_INFINITY, f64::max) - low).max(1.0);
    // At least 1, so that the lowest value is still visible.
    let bars = values
        .iter()
        .map(|v| v.map(|v| 1 + ((v - low) / range * 99.0) as u64));
    frame.render_widget(
        Sparkline::default().data(bars.collect::<Vec<_>>()).max(100),
        chart,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use mars_core::estimator::{LandingConfig, LandingPredictor, MainParachute, Method};
    use mars_core::frame::encode;
    use mars_core::packet::{FixType, FlightPacket, Message, Telemetry};
    use mars_core::rawlog::StreamFormat;
    use mars_core::sim::{SimConfig, simulate};
    use mars_core::state::StateConfig;
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;

    fn app(format: StreamFormat) -> App {
        let config = StateConfig {
            unit_id: Some(7),
            ..StateConfig::default()
        };
        App::new(
            Session::new(format, config),
            Limits::default(),
            AlarmLimits::default(),
            "LIVE COM5".into(),
        )
    }

    fn screen_of(app: &App, now_ms: u32, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| app.draw(frame, now_ms)).unwrap();
        terminal.backend().to_string()
    }

    fn screen(app: &App, now_ms: u32) -> String {
        screen_of(app, now_ms, 80, 24)
    }

    fn line(screen: &str, name: &str) -> String {
        let found = screen.lines().find(|l| l.contains(name));
        found
            .unwrap_or_else(|| panic!("no {name} in\n{screen}"))
            .to_owned()
    }

    fn packet(seq: u16) -> FlightPacket {
        FlightPacket {
            unit_id: 7,
            seq,
            tow_ms: Some(1_000_000 + u32::from(seq) * 2000),
            lat_e7: 484_758_000,
            lon_e7: -813_305_000,
            alt_m: 1250,
            descent_cms: 1830,
            fix: FixType::Fix3D,
            sats: 14,
            battery_mv: 3912,
            phase: Phase::Descent,
        }
    }

    fn receive(app: &mut App, ms: u32, packet: FlightPacket) {
        let bytes = encode(&Message::Telemetry(Telemetry {
            packet,
            rssi_dbm: -97,
            snr_qdb: 29,
        }));
        app.handle(Input::Bytes { ms, bytes });
    }

    /// The acceptance check of milestone 3.
    #[test]
    fn a_simulated_flight_runs_from_start_to_finish() {
        let flight = simulate(&SimConfig {
            seed: 1,
            loss: 0.0,
            noise_m: 2.0,
            wind_ms: 6.0,
        })
        .unwrap();
        let mut app = app(StreamFormat::Binary);
        app.handle(Input::LogOk("logs/x.marslog".into()));
        let mut phases = Vec::new();
        let mut was_go = false;
        for chunk in flight.chunks {
            let ms = chunk.ms_since_start;
            app.handle(Input::Bytes {
                ms,
                bytes: chunk.bytes,
            });
            let text = screen(&app, ms);
            for name in [
                "ALTITUDE", "DESCENT", "POSITION", "FIX AGE", "PKT AGE", "RSSI", "[q] quit",
            ] {
                line(&text, name);
            }
            let phase = line(&text, "PHASE")
                .split("PHASE")
                .nth(1)
                .unwrap()
                .to_owned();
            let phase = phase.trim_matches([' ', '│', '"']).to_owned();
            if phases.last() != Some(&phase) {
                phases.push(phase);
            }
            if ms > 66_000 && app.session.state.config().tripod.is_none() {
                app.key(KeyCode::Char('t'), ms);
            }
            app.key(KeyCode::Char('g'), ms);
            let checks = screen(&app, ms);
            line(&checks, "Tripod and site");
            was_go |= line(&checks, "OVERALL").contains("   GO    ");
            app.key(KeyCode::Char('g'), ms);
        }
        // The first read holds only part of a frame.
        assert_eq!(phases, ["--", "PAD", "BOOST", "COAST", "DESCENT", "LANDED"]);
        assert!(was_go, "a healthy rocket on the pad must reach GO");

        app.handle(Input::Ended { ms: 282_000 });
        assert_eq!(app.now_ms(999_999), 282_000);
        let end = screen(&app, 282_000);
        assert!(end.contains(" ENDED "), "{end}");
        assert!(!line(&end, "POSITION").contains("--"), "{end}");
        assert!(line(&end, "BEARING").contains("km"), "{end}");
        assert!(app.key(KeyCode::Char('q'), 282_000));
    }

    #[test]
    fn before_the_first_packet_everything_is_dashes() {
        let text = screen(&app(StreamFormat::Binary), 5000);
        for name in ["ALTITUDE", "│DESCENT", "POSITION", "BEARING", "RSSI"] {
            let line = line(&text, name);
            assert!(line.contains("--"), "{line}");
            let line = line.replace("last 30", "");
            assert!(!line.contains(|c: char| c.is_ascii_digit()), "{line}");
        }
        assert!(text.contains("NOT RECORDING"));
        assert!(!text.contains("OLD"));
    }

    #[test]
    fn values_the_text_format_lacks_are_dashes() {
        let mut app = app(StreamFormat::Text);
        let bytes = b"Radio OK\r\n1,3,14,48.4758000,-81.3305000,1250.0,RSSI=-57.00,SNR=9.50\r\n";
        app.handle(Input::Bytes {
            ms: 0,
            bytes: bytes.to_vec(),
        });
        let text = screen(&app, 0);
        assert!(line(&text, "PHASE").contains("PHASE     --"), "{text}");
        assert!(line(&text, "│DESCENT").contains("DESCENT   --"), "{text}");
        assert!(line(&text, "RSSI -57").contains("BATTERY --"), "{text}");
        assert!(
            line(&text, "ALTITUDE").contains("1250 m MSL   -- AGL"),
            "{text}"
        );
        assert!(text.contains("receiver: Radio OK"));
    }

    #[test]
    fn values_are_marked_old_without_a_fix() {
        let mut app = app(StreamFormat::Binary);
        receive(&mut app, 0, packet(1));
        assert!(!screen(&app, 1000).contains("OLD"));
        // The fix is lost: the tracker repeats its last values.
        let lost = FlightPacket {
            seq: 2,
            fix: FixType::None,
            ..packet(1)
        };
        receive(&mut app, 2000, lost);
        let text = screen(&app, 2000);
        for (name, shown) in [
            ("ALTITUDE", "1250 m"),
            ("│DESCENT", "18.3 m/s"),
            ("POSITION", "48.4758000, -81.3305000"),
        ] {
            let line = line(&text, name);
            assert!(line.contains(shown) && line.contains(" OLD "), "{line}");
        }
        assert!(!line(&text, "PKT AGE").contains("OLD"));
    }

    #[test]
    fn after_packets_stop_the_last_position_stays_with_its_age() {
        let mut app = app(StreamFormat::Binary);
        receive(&mut app, 0, packet(1));
        let text = screen(&app, 754_300);
        let position = line(&text, "POSITION");
        assert!(position.contains("48.4758000, -81.3305000  OLD "), "{text}");
        assert!(line(&text, "PKT AGE").contains("754.3 s  OLD "), "{text}");
        assert!(line(&text, "FIX AGE").contains("754.3 s  OLD "), "{text}");
    }

    #[test]
    fn the_longest_values_fit() {
        let mut app = app(StreamFormat::Binary);
        receive(
            &mut app,
            0,
            FlightPacket {
                phase: Phase::Pad,
                alt_m: 0,
                ..packet(0)
            },
        );
        app.key(KeyCode::Char('t'), 0);
        let extreme = FlightPacket {
            lat_e7: -899_999_999,
            lon_e7: -1_799_999_999,
            alt_m: i16::MAX,
            descent_cms: i16::MIN,
            sats: 63,
            battery_mv: u16::MAX,
            ..packet(1000)
        };
        receive(&mut app, 0, extreme);
        let text = screen(&app, 9_999_999);
        assert!(
            line(&text, "ALTITUDE").contains("32767 m MSL   32767 m AGL  OLD "),
            "{text}"
        );
        assert!(
            line(&text, "│DESCENT").contains("-328 m/s or faster  OLD "),
            "{text}"
        );
        assert!(
            line(&text, "POSITION").contains("-89.9999999, -179.9999999  OLD "),
            "{text}"
        );
        assert!(line(&text, "BEARING").contains(" km  OLD "), "{text}");
        assert!(line(&text, "PKT AGE").contains("10000.0 s  OLD "), "{text}");
        assert!(
            line(&text, "RSSI -97").contains("BATTERY 65.53 V"),
            "{text}"
        );
    }

    #[test]
    fn a_log_failure_stays_visible_until_it_is_solved() {
        let mut app = app(StreamFormat::Binary);
        app.handle(Input::LogOk("a".into()));
        assert!(screen(&app, 0).contains(" LOG OK "));
        app.handle(Input::LogFailed("disk full".into()));
        for seq in 0..50 {
            receive(&mut app, 0, packet(seq));
        }
        for _ in 0..2 {
            let text = screen(&app, 0);
            assert!(text.contains(" LOG FAILED ") && !text.contains("LOG OK"));
            assert!(
                text.contains("LOG WRITE FAILED, retrying: disk full"),
                "{text}"
            );
            app.key(KeyCode::Char('g'), 0);
        }
        app.handle(Input::LogOk("a".into()));
        app.update_alarms(0);
        assert!(!screen(&app, 0).contains("FAILED"));
    }

    #[test]
    fn a_lost_connection_and_a_dead_thread_are_visible() {
        let mut app = app(StreamFormat::Binary);
        app.handle(Input::Connected);
        app.handle(Input::Disconnected("unplugged".into()));
        assert!(screen(&app, 0).contains("NOT CONNECTED, retrying: unplugged"));
        app.handle(Input::Connected);
        assert!(!screen(&app, 0).contains("NOT CONNECTED"));
        app.source_gone();
        assert!(screen(&app, 0).contains("RECEPTION STOPPED"));
    }

    #[test]
    fn quitting_while_packets_arrive_needs_confirmation() {
        let q = KeyCode::Char('q');
        let mut app = app(StreamFormat::Binary);
        assert!(app.key(q, 0), "nothing received: quit at once");
        receive(&mut app, 0, packet(1));
        assert!(!app.key(q, 5000));
        assert!(screen(&app, 5000).contains("Quit anyway?"));
        assert!(!app.key(q, 5000), "q again is not a yes");
        assert!(!screen(&app, 5000).contains("Quit anyway?"));
        assert!(!app.key(q, 5000));
        assert!(app.key(KeyCode::Char('y'), 5000));
        assert!(app.key(q, 60_000), "packets have stopped");
    }

    #[test]
    fn the_newest_message_is_visible_and_restarts_are_announced() {
        let mut app = app(StreamFormat::Binary);
        for i in 0..200 {
            app.message(format!("message {i}"));
        }
        receive(&mut app, 0, packet(500));
        receive(&mut app, 0, packet(3));
        let text = screen(&app, 0);
        assert!(text.contains("the tracker restarted"), "{text}");
        assert!(text.contains("message 199"), "{text}");
    }

    #[test]
    fn a_tiny_window_does_not_crash() {
        let mut app = app(StreamFormat::Binary);
        receive(&mut app, 0, packet(1));
        for (width, height) in [(1, 1), (10, 3), (79, 23), (300, 100)] {
            screen_of(&app, 0, width, height);
            app.key(KeyCode::Char('g'), 0);
            screen_of(&app, 0, width, height);
        }
    }

    #[test]
    fn an_alarm_rings_once_and_stays_visible_when_muted() {
        let mut app = app(StreamFormat::Binary);
        receive(&mut app, 0, packet(1));
        app.update_alarms(10_000);
        assert!(!app.take_bell());
        assert!(screen(&app, 10_000).contains("ALARMS: none"));

        app.update_alarms(10_100);
        assert!(app.take_bell());
        app.update_alarms(10_200);
        assert!(!app.take_bell(), "only once");
        for _ in 0..2 {
            let text = screen(&app, 10_200);
            assert!(text.contains("ALARM:  NO PACKETS | FIX LOST"), "{text}");
            app.key(KeyCode::Char('m'), 10_200);
            assert!(screen(&app, 10_200).contains("MUTED"));
            assert!(screen(&app, 10_200).contains("ALARM:  NO PACKETS | FIX LOST"));
            app.key(KeyCode::Char('m'), 10_200);
            app.key(KeyCode::Char('g'), 10_200);
        }

        app.key(KeyCode::Char('m'), 10_200);
        app.handle(Input::LogFailed("disk full".into()));
        app.update_alarms(10_300);
        assert!(!app.take_bell(), "muted");
        app.key(KeyCode::Char('m'), 10_300);
        assert!(!app.take_bell(), "unmuting does not ring for old alarms");
        assert!(screen(&app, 10_300).contains("LOG FAILED"));
    }

    #[test]
    fn all_alarms_fit_at_once() {
        let mut app = app(StreamFormat::Binary);
        let flat = FlightPacket {
            battery_mv: 3400,
            ..packet(1)
        };
        receive(&mut app, 0, flat);
        app.handle(Input::LogFailed("full".into()));
        app.handle(Input::Disconnected("gone".into()));
        app.update_alarms(60_000);
        let text = screen(&app, 60_000);
        let all = "NO PACKETS | FIX LOST | LOW BATTERY | LOG FAILED | NO RECEIVER";
        assert!(text.contains(all), "{text}");
    }

    fn app_with_landing(main: Option<MainParachute>) -> App {
        let mut app = app(StreamFormat::Binary);
        app.session = Session::new(
            StreamFormat::Binary,
            StateConfig {
                site_elevation_m: Some(295.0),
                ..StateConfig::default()
            },
        );
        app.session.landing = Some(LandingPredictor::new(LandingConfig {
            method: Method::LineFit,
            main,
        }));
        app
    }

    fn landing_lines(text: &str) -> String {
        let mut lines = text.lines().skip_while(|l| !l.contains("LANDING"));
        format!("{}\n{}", lines.next().unwrap(), lines.next().unwrap())
    }

    #[test]
    fn the_landing_area_is_shown_with_its_age() {
        let main = MainParachute {
            deploy_agl_m: 300.0,
            descent_rate_ms: 6.0,
        };
        let mut app = app_with_landing(Some(main));
        assert!(landing_lines(&screen(&app, 0)).contains("--"));
        for seq in 0..3 {
            receive(&mut app, u32::from(seq) * 2000, packet(seq));
        }
        // 955 m up at 18.3 m/s: 35.8 s to the main parachute, then 50 s.
        let shown = landing_lines(&screen(&app, 5000));
        assert!(
            shown.contains("48.4758000, -81.3305000   95 % radius "),
            "{shown}"
        );
        assert!(shown.contains("in 85 s   AGE 1.0 s "), "{shown}");
        assert!(
            !shown.contains("OLD") && !shown.contains("SINGLE"),
            "{shown}"
        );
        // Packets stop: the area stays.
        let shown = landing_lines(&screen(&app, 600_000));
        assert!(shown.contains("48.4758000, -81.3305000"), "{shown}");
        assert!(shown.contains("by now   AGE 596.0 s  OLD "), "{shown}");
    }

    #[test]
    fn a_single_stage_estimate_says_so() {
        let mut app = app_with_landing(None);
        for seq in 0..3 {
            receive(&mut app, u32::from(seq) * 2000, packet(seq));
        }
        // Even with the longest values nothing may be cut off.
        for now in [4000, 9_999_999] {
            let shown = landing_lines(&screen(&app, now));
            assert!(shown.contains(report::SINGLE_STAGE), "{shown}");
        }
    }

    #[test]
    fn a_disabled_estimator_is_visible() {
        let shown = screen(&app(StreamFormat::Binary), 0);
        assert!(
            landing_lines(&shown).contains("OFF in mars.toml"),
            "{shown}"
        );
    }
}
