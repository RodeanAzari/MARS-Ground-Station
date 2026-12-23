//! The golden vectors shared with the firmware (testdata/golden_packets.json).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::frame::{FrameDecoder, encode};
use mars_core::packet::{DecodeError, FlightPacket, Message, StatusResult, Telemetry};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Golden {
    telemetry: Vec<TelemetryVector>,
    control: Vec<ControlVector>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct TelemetryVector {
    name: String,
    packet_hex: Option<String>,
    usb_frame_hex: String,
    expect: Option<Expect>,
    expect_error: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlVector {
    name: String,
    usb_frame_hex: String,
}

#[derive(Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct Expect {
    version: u8,
    unit_id: u8,
    seq: u16,
    tow_ms: u32,
    lat_e7: i32,
    lon_e7: i32,
    alt_m: i16,
    descent_cms: i16,
    fix_type: u8,
    sats: u8,
    battery_mv: u16,
    phase: u8,
    rssi_dbm: i16,
    snr_qdb: i8,
}

fn golden() -> Golden {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../testdata/golden_packets.json"
    );
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn unhex(hex: &str) -> Vec<u8> {
    assert!(hex.len().is_multiple_of(2));
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect()
}

/// A decoder already past its first end marker, so it reports every error.
fn decode_one(frame: &[u8]) -> Result<Message, DecodeError> {
    let mut decoder = FrameDecoder::new();
    assert!(decoder.push(&[0]).is_empty());
    let mut results = decoder.push(frame);
    assert_eq!(results.len(), 1);
    results.remove(0)
}

fn as_expect(t: &Telemetry) -> Expect {
    let p = &t.packet;
    Expect {
        version: 1,
        unit_id: p.unit_id,
        seq: p.seq,
        tow_ms: p.tow_ms.unwrap_or(0xFFFF_FFFF),
        lat_e7: p.lat_e7,
        lon_e7: p.lon_e7,
        alt_m: p.alt_m,
        descent_cms: p.descent_cms,
        fix_type: p.fix as u8,
        sats: p.sats,
        battery_mv: p.battery_mv,
        phase: p.phase as u8,
        rssi_dbm: t.rssi_dbm,
        snr_qdb: t.snr_qdb,
    }
}

#[test]
fn valid_telemetry_decodes_and_reencodes() {
    let mut checked = 0;
    for v in golden().telemetry {
        let Some(expect) = v.expect else { continue };
        let frame = unhex(&v.usb_frame_hex);
        let packet_bytes = unhex(&v.packet_hex.unwrap());

        let message = decode_one(&frame).unwrap();
        let Message::Telemetry(telemetry) = message else {
            panic!("{}: not telemetry", v.name)
        };
        assert_eq!(as_expect(&telemetry), expect, "{}", v.name);
        assert_eq!(encode(&message), frame, "{}", v.name);

        let packet = FlightPacket::decode(&packet_bytes[..].try_into().unwrap()).unwrap();
        assert_eq!(packet, telemetry.packet, "{}", v.name);
        assert_eq!(packet.encode()[..], packet_bytes[..], "{}", v.name);
        checked += 1;
    }
    assert_eq!(checked, 7);
}

#[test]
fn never_had_a_fix_is_not_a_time() {
    let v = golden().telemetry;
    let v = v.iter().find(|v| v.name == "never_had_fix").unwrap();
    let Ok(Message::Telemetry(t)) = decode_one(&unhex(&v.usb_frame_hex)) else {
        panic!("did not decode")
    };
    assert_eq!(t.packet.tow_ms, None);
}

#[test]
fn bad_telemetry_gives_the_expected_error() {
    let mut checked = 0;
    for v in golden().telemetry {
        let Some(expected) = v.expect_error else {
            continue;
        };
        let error = decode_one(&unhex(&v.usb_frame_hex)).unwrap_err();
        match expected.as_str() {
            "any" => {}
            "crc" => assert_eq!(error, DecodeError::Crc, "{}", v.name),
            "unsupported_version" => {
                assert_eq!(error, DecodeError::UnsupportedVersion(2), "{}", v.name)
            }
            other => panic!("unknown expectation {other}"),
        }
        checked += 1;
    }
    assert_eq!(checked, 3);
}

#[test]
fn control_messages_decode_and_reencode() {
    let vectors = golden().control;
    assert_eq!(vectors.len(), 3);
    for v in vectors {
        let expected = match v.name.as_str() {
            "cmd_set_freq_915MHz" => Message::SetFrequency {
                frequency_hz: 915_000_000,
            },
            "cmd_get_status" => Message::GetStatus,
            "status_ok_after_set" => Message::Status {
                request: 0x10,
                result: StatusResult::Ok,
                frequency_hz: 915_000_000,
            },
            other => panic!("no expectation for {other}"),
        };
        let frame = unhex(&v.usb_frame_hex);
        assert_eq!(decode_one(&frame), Ok(expected), "{}", v.name);
        assert_eq!(encode(&expected), frame, "{}", v.name);
    }
}
