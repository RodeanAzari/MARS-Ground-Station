#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::geo::Position;
use mars_core::packet::{DecodeError, FixType};
use mars_core::reading::Reading;
use mars_core::text::{TextDecoder, TextLine};
use proptest::prelude::*;

/// The example line from the build specification.
const SAMPLE: &str = "42,3,14,48.4758000,-81.3305000,1250.0,RSSI=-57.00,SNR=9.50";

fn synced_decoder() -> TextDecoder {
    let mut decoder = TextDecoder::new();
    assert!(decoder.push(b"\n").is_empty());
    decoder
}

fn decode(line: &str) -> Result<TextLine, DecodeError> {
    let mut results = synced_decoder().push(format!("{line}\r\n").as_bytes());
    assert_eq!(results.len(), 1, "{line}");
    results.remove(0)
}

fn sample_reading() -> Reading {
    Reading {
        seq: 42,
        fix: FixType::Fix3D,
        sats: 14,
        position: Some(Position {
            lat: 48.4758,
            lon: -81.3305,
        }),
        alt_msl_m: Some(1250.0),
        rssi_dbm: -57.0,
        snr_db: 9.5,
        unit_id: None,
        tow_ms: None,
        descent: None,
        battery_v: None,
        phase: None,
    }
}

#[test]
fn the_sample_line_decodes() {
    assert_eq!(decode(SAMPLE), Ok(TextLine::Reading(sample_reading())));
}

#[test]
fn a_position_without_a_fix_is_not_a_position() {
    for fix in ["0", "1"] {
        let line = format!("5,{fix},2,0.0000000,0.0000000,0.0,RSSI=-60.00,SNR=9.00");
        let Ok(TextLine::Reading(reading)) = decode(&line) else {
            panic!("did not decode")
        };
        assert_eq!((reading.position, reading.alt_msl_m), (None, None));
        assert_eq!(reading.rssi_dbm, -60.0);
    }
}

#[test]
fn receiver_messages_are_not_errors() {
    let header = "seq,fixType,satellites,latitude,longitude,altitude_m";
    let mut decoder = synced_decoder();
    for text in ["Radio OK", "CRC error", header] {
        assert_eq!(
            decoder.push(format!("{text}\r\n").as_bytes()),
            [Ok(TextLine::Message(text.to_owned()))]
        );
    }
    assert_eq!(decoder.counts().errors(), 0);
    assert_eq!(decoder.counts().ok, 0);
}

#[test]
fn messages_cannot_control_the_terminal() {
    let results = synced_decoder().push(b"\x1b[2JRadio\x07 OK\xff\n");
    assert_eq!(
        results,
        [Ok(TextLine::Message("?[2JRadio? OK\u{fffd}".to_owned()))]
    );
}

/// Text has no checksum, so a line cut at the front can look right.
#[test]
fn telemetry_on_the_first_line_is_not_trusted() {
    let line = format!("{SAMPLE}\r\n");
    for start in 0..line.len() - 1 {
        let mut decoder = TextDecoder::new();
        let results = decoder.push(&line.as_bytes()[start..]);
        assert!(
            !results
                .iter()
                .any(|r| matches!(r, Ok(TextLine::Reading(_)) | Err(_))),
            "start {start}"
        );
        assert_eq!(
            decoder.push(line.as_bytes()),
            [Ok(TextLine::Reading(sample_reading()))]
        );
    }
    // The startup message is worth showing.
    assert_eq!(TextDecoder::new().push(b"Radio OK\r\n").len(), 1);
}

#[test]
fn damaged_lines_name_the_problem() {
    use DecodeError::{BadLine, OutOfRange};
    let cases = [
        ("42,3,14,48.4", BadLine("field count")),
        (
            "42,3,14,48.4,-81.3,1250.0,RSSI=-57.00,SNR=9.50,1",
            BadLine("field count"),
        ),
        (
            "4x,3,14,48.4,-81.3,1250.0,RSSI=-57.00,SNR=9.50",
            BadLine("sequence"),
        ),
        (
            "42,4,14,48.4,-81.3,1250.0,RSSI=-57.00,SNR=9.50",
            BadLine("fix type"),
        ),
        (
            "42,3,-1,48.4,-81.3,1250.0,RSSI=-57.00,SNR=9.50",
            BadLine("satellites"),
        ),
        (
            "42,3,14,nan,-81.3,1250.0,RSSI=-57.00,SNR=9.50",
            BadLine("latitude"),
        ),
        (
            "42,3,14,48.4,,1250.0,RSSI=-57.00,SNR=9.50",
            BadLine("longitude"),
        ),
        (
            "42,3,14,48.4,-81.3,inf,RSSI=-57.00,SNR=9.50",
            BadLine("altitude"),
        ),
        ("42,3,14,48.4,-81.3,1250.0,-57.00,SNR=9.50", BadLine("RSSI")),
        ("42,3,14,48.4,-81.3,1250.0,RSSI=-57.00,SNR=", BadLine("SNR")),
        (
            "42,3,14,90.1,-81.3,1250.0,RSSI=-57.00,SNR=9.50",
            OutOfRange("latitude"),
        ),
        (
            "42,3,14,48.4,-180.1,1250.0,RSSI=-57.00,SNR=9.50",
            OutOfRange("longitude"),
        ),
    ];
    for (line, error) in cases {
        assert_eq!(decode(line), Err(error), "{line}");
    }
}

#[test]
fn an_endless_line_is_one_error() {
    let mut decoder = synced_decoder();
    assert_eq!(decoder.push(&[b'7'; 5000]), [Err(DecodeError::Overflow)]);
    assert!(decoder.push(b"\n").is_empty());
    assert_eq!(decoder.push(format!("{SAMPLE}\n").as_bytes()).len(), 1);
    assert_eq!((decoder.counts().errors(), decoder.counts().ok), (1, 1));
}

proptest! {
    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2000)) {
        synced_decoder().push(&bytes);
    }

    /// Gets further into the parser than random bytes do.
    #[test]
    fn arbitrary_fields_never_panic(line in "[0-9]{1,12}(,[-0-9.a-zA-Z=]{0,12}){0,9}") {
        let _ = decode(&line);
    }

    #[test]
    fn chunking_makes_no_difference(
        lines in prop::collection::vec(prop_oneof![
            Just(SAMPLE.to_owned()), Just("Radio OK".to_owned()), "[ -~]{0,300}",
        ], 0..10),
        size in 1..50_usize,
    ) {
        let stream = lines.join("\r\n");
        let mut whole = TextDecoder::new();
        let expected = whole.push(stream.as_bytes());
        let mut chunked = TextDecoder::new();
        let results: Vec<_> = stream
            .as_bytes()
            .chunks(size)
            .flat_map(|chunk| chunked.push(chunk))
            .collect();
        prop_assert_eq!(results, expected);
        prop_assert_eq!(chunked.counts(), whole.counts());
    }
}
