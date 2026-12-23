//! Core of the MARS ground station: no terminal, no serial port, no clock.
//! Time is always passed in, so replay and tests are deterministic.

pub mod frame;
pub mod geo;
pub mod gonogo;
pub mod packet;
pub mod rawlog;
pub mod reading;
pub mod session;
pub mod sim;
pub mod state;
pub mod text;
