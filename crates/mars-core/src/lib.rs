//! Core of the MARS ground station: no terminal, no serial port, no clock.
//! Time is always passed in, so replay and tests are deterministic.

pub mod frame;
pub mod packet;
pub mod rawlog;
pub mod sim;
