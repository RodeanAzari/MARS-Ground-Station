//! Bytes in, events and flight state out. Live reception, replay and the
//! simulator all go through here, so they cannot behave differently.

use crate::estimator::{Landing, LandingPredictor};
use crate::frame::{DecodeCounts, FrameDecoder};
use crate::packet::{DecodeError, Message, StatusResult};
use crate::rawlog::StreamFormat;
use crate::reading::Reading;
use crate::state::{FlightState, StateConfig, Update};
use crate::text::{TextDecoder, TextLine};

#[derive(Debug, Clone, PartialEq)]
pub enum Event {
    Telemetry(Reading, Update),
    /// The receiver's answer to a request.
    Status {
        request: u8,
        result: StatusResult,
        frequency_hz: u32,
    },
    /// Text from the receiver for the user to read.
    ReceiverMessage(String),
    Error(DecodeError),
}

#[derive(Debug)]
enum Decoder {
    Binary(FrameDecoder),
    Text(TextDecoder),
}

#[derive(Debug)]
pub struct Session {
    decoder: Decoder,
    pub state: FlightState,
    /// Nothing else depends on this. `None` switches it off.
    pub landing: Option<LandingPredictor>,
}

impl Session {
    pub fn new(format: StreamFormat, config: StateConfig) -> Self {
        Self {
            decoder: match format {
                StreamFormat::Binary => Decoder::Binary(FrameDecoder::new()),
                StreamFormat::Text => Decoder::Text(TextDecoder::new()),
            },
            state: FlightState::new(config),
            landing: None,
        }
    }

    pub fn receive(&mut self, now_ms: u32, bytes: &[u8]) -> Vec<Event> {
        let state = &mut self.state;
        let landing = &mut self.landing;
        let mut telemetry = |reading: Reading| {
            let update = state.update(now_ms, &reading);
            if let Some(landing) = landing {
                landing.update(state);
            }
            Event::Telemetry(reading, update)
        };
        match &mut self.decoder {
            Decoder::Binary(decoder) => decoder
                .push(bytes)
                .into_iter()
                .map(|result| match result {
                    Ok(Message::Telemetry(t)) => telemetry(Reading::from(&t)),
                    Ok(Message::Status {
                        request,
                        result,
                        frequency_hz,
                    }) => Event::Status {
                        request,
                        result,
                        frequency_hz,
                    },
                    Ok(Message::SetFrequency { .. } | Message::GetStatus) => {
                        Event::ReceiverMessage("receiver sent a command, not a reply".to_owned())
                    }
                    Err(error) => Event::Error(error),
                })
                .collect(),
            Decoder::Text(decoder) => decoder
                .push(bytes)
                .into_iter()
                .map(|result| match result {
                    Ok(TextLine::Reading(reading)) => telemetry(reading),
                    Ok(TextLine::Message(text)) => Event::ReceiverMessage(text),
                    Err(error) => Event::Error(error),
                })
                .collect(),
        }
    }

    /// The last landing prediction, if there is one.
    pub fn predicted_landing(&self) -> Option<&Landing> {
        self.landing.as_ref()?.latest()
    }

    /// Call this when the connection was lost and is back.
    pub fn reconnected(&mut self) {
        match &mut self.decoder {
            Decoder::Binary(decoder) => decoder.reconnected(),
            Decoder::Text(decoder) => decoder.reconnected(),
        }
    }

    pub fn counts(&self) -> DecodeCounts {
        match &self.decoder {
            Decoder::Binary(decoder) => decoder.counts(),
            Decoder::Text(decoder) => decoder.counts(),
        }
    }
}
