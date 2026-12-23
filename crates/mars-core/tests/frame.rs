//! Stream splitting, error handling and range checks.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

use mars_core::frame::{FrameDecoder, encode};
use mars_core::packet::{
    DecodeError, FixType, FlightPacket, Message, Phase, StatusResult, Telemetry,
};
use proptest::prelude::*;

fn packet() -> FlightPacket {
    FlightPacket {
        unit_id: 7,
        seq: 42,
        tow_ms: Some(318_245_000),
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

fn telemetry(packet: FlightPacket) -> Message {
    Message::Telemetry(Telemetry {
        packet,
        rssi_dbm: -97,
        snr_qdb: 29,
    })
}

/// Frames any body with a correct CRC. The CRC is written out bit by bit
/// here so that it checks the one in the library.
fn frame_body(body: &[u8]) -> Vec<u8> {
    let mut crc: u16 = 0xFFFF;
    for &byte in body {
        crc ^= u16::from(byte) << 8;
        for _ in 0..8 {
            let carry = crc & 0x8000 != 0;
            crc <<= 1;
            if carry {
                crc ^= 0x1021;
            }
        }
    }
    let mut bytes = body.to_vec();
    bytes.extend(crc.to_le_bytes());
    let mut frame = cobs::encode_vec(&bytes);
    frame.push(0);
    frame
}

fn synced_decoder() -> FrameDecoder {
    let mut decoder = FrameDecoder::new();
    assert!(decoder.push(&[0]).is_empty());
    decoder
}

fn telemetry_body(packet: [u8; 24]) -> Vec<u8> {
    let mut body = vec![0x01];
    body.extend(packet);
    body.extend([0x9f, 0xff, 0x1d]);
    body
}

#[test]
fn telemetry_frame_is_32_bytes_with_one_zero() {
    let frame = encode(&telemetry(packet()));
    assert_eq!(frame.len(), 32);
    assert_eq!(frame.iter().position(|&b| b == 0), Some(31));
}

#[test]
fn first_partial_frame_is_not_an_error() {
    let frame = encode(&telemetry(packet()));
    for start in 1..frame.len() {
        let mut decoder = FrameDecoder::new();
        assert!(decoder.push(&frame[start..]).is_empty(), "start {start}");
        assert_eq!(decoder.push(&frame), [Ok(telemetry(packet()))]);
        assert_eq!(decoder.counts().errors(), 0);
        // Only the first one is forgiven.
        assert_eq!(decoder.push(&[5, 5, 0]).len(), 1);
        assert_eq!(decoder.counts().errors(), 1);
    }
}

#[test]
fn first_frame_is_kept_when_it_is_complete() {
    let mut decoder = FrameDecoder::new();
    let results = decoder.push(&encode(&telemetry(packet())));
    assert_eq!(results, [Ok(telemetry(packet()))]);
}

#[test]
fn empty_frames_are_ignored() {
    let mut decoder = synced_decoder();
    assert!(decoder.push(&[0; 50]).is_empty());
    assert_eq!(decoder.counts(), FrameDecoder::new().counts());
}

#[test]
fn a_long_run_without_end_marker_is_one_overflow() {
    // 255 bytes and an end marker is a bad frame, 256 bytes an overflow.
    let mut decoder = synced_decoder();
    assert!(decoder.push(&[0x55; 255]).is_empty());
    let results = decoder.push(&[0]);
    assert_eq!(results.len(), 1);
    assert_ne!(results[0], Err(DecodeError::Overflow));

    for run in [256, 257, 600, 5000] {
        // Also counted right after connecting: no real frame is this long.
        for mut decoder in [synced_decoder(), FrameDecoder::new()] {
            assert_eq!(decoder.push(&vec![0x55; run]), [Err(DecodeError::Overflow)]);
            assert!(decoder.push(&[0]).is_empty());
            let good = decoder.push(&encode(&telemetry(packet())));
            assert_eq!(good, [Ok(telemetry(packet()))]);
            assert_eq!(decoder.counts().overflow, 1);
            assert_eq!(decoder.counts().errors(), 1);
        }
    }
}

#[test]
fn every_single_bit_flip_is_rejected() {
    let frame = encode(&telemetry(packet()));
    for bit in 0..(frame.len() - 1) * 8 {
        let mut bad = frame.clone();
        bad[bit / 8] ^= 1 << (bit % 8);
        let mut decoder = synced_decoder();
        assert!(decoder.push(&bad).iter().all(Result::is_err), "bit {bit}");
    }
}

#[test]
fn each_failure_has_its_own_error_and_counter() {
    let good = packet().encode();
    let with = |index: usize, value: &[u8]| {
        let mut bytes = good;
        bytes[index..index + value.len()].copy_from_slice(value);
        frame_body(&telemetry_body(bytes))
    };
    let mut long = telemetry_body(good);
    long.push(0);
    let mut bad_crc = encode(&telemetry(packet()));
    bad_crc[8] ^= 0x01;

    let cases: Vec<(Vec<u8>, DecodeError)> = vec![
        (vec![0x20, 1, 2, 0], DecodeError::Cobs),
        (bad_crc, DecodeError::Crc),
        (vec![2, 7, 0], DecodeError::WrongLength(1)),
        (frame_body(&[]), DecodeError::WrongLength(0)),
        (frame_body(&[0x01]), DecodeError::WrongLength(1)),
        (
            frame_body(&telemetry_body(good)[..27]),
            DecodeError::WrongLength(27),
        ),
        (frame_body(&long), DecodeError::WrongLength(29)),
        (frame_body(&[0x02, 0x10, 0]), DecodeError::WrongLength(3)),
        (frame_body(&[0x10, 1]), DecodeError::WrongLength(2)),
        (frame_body(&[0x11, 1]), DecodeError::WrongLength(2)),
        (frame_body(&[0x7e, 1]), DecodeError::UnknownType(0x7e)),
        (with(0, &[2]), DecodeError::UnsupportedVersion(2)),
        // A new version may have another length. The version is the useful part.
        (frame_body(&[0x01, 9]), DecodeError::UnsupportedVersion(9)),
        (with(23, &[5]), DecodeError::OutOfRange("flight phase")),
        (
            with(8, &900_000_001_i32.to_le_bytes()),
            DecodeError::OutOfRange("latitude"),
        ),
        (
            with(8, &i32::MIN.to_le_bytes()),
            DecodeError::OutOfRange("latitude"),
        ),
        (
            with(12, &(-1_800_000_001_i32).to_le_bytes()),
            DecodeError::OutOfRange("longitude"),
        ),
        (
            frame_body(&[0x02, 0x10, 3, 0, 0, 0, 0]),
            DecodeError::OutOfRange("status result"),
        ),
    ];
    let mut decoder = synced_decoder();
    for (frame, error) in &cases {
        assert_eq!(decoder.push(frame), [Err(error.clone())]);
    }
    let counts = decoder.counts();
    assert_eq!(counts.ok, 0);
    assert_eq!(counts.cobs, 1);
    assert_eq!(counts.crc, 1);
    assert_eq!(counts.wrong_length, 8);
    assert_eq!(counts.unknown_type, 1);
    assert_eq!(counts.unsupported_version, 2);
    assert_eq!(counts.out_of_range, 5);
    assert_eq!(counts.errors(), cases.len() as u64);
}

/// `FlightPacket::decode` can be called without the frame around it.
#[test]
fn a_bare_packet_of_another_version_is_refused() {
    for version in [0, 2, 255] {
        let mut bytes = packet().encode();
        bytes[0] = version;
        assert_eq!(
            FlightPacket::decode(&bytes),
            Err(DecodeError::UnsupportedVersion(version))
        );
    }
}

#[test]
fn positions_exactly_on_the_limits_are_valid() {
    for (lat_e7, lon_e7) in [(900_000_000, 1_800_000_000), (-900_000_000, -1_800_000_000)] {
        let message = telemetry(FlightPacket {
            lat_e7,
            lon_e7,
            ..packet()
        });
        assert_eq!(synced_decoder().push(&encode(&message)), [Ok(message)]);
    }
}

prop_compose! {
    fn any_packet()(
        unit_id: u8,
        seq: u16,
        tow_ms in prop_oneof![Just(None), (0..u32::MAX).prop_map(Some)],
        lat_e7 in -900_000_000..=900_000_000_i32,
        lon_e7 in -1_800_000_000..=1_800_000_000_i32,
        alt_m: i16,
        descent_cms: i16,
        fix in prop::sample::select(vec![
            FixType::None, FixType::DeadReckoning, FixType::Fix2D, FixType::Fix3D,
        ]),
        sats in 0..64_u8,
        battery_mv: u16,
        phase in prop::sample::select(vec![
            Phase::Pad, Phase::Boost, Phase::Coast, Phase::Descent, Phase::Landed,
        ]),
    ) -> FlightPacket {
        FlightPacket {
            unit_id, seq, tow_ms, lat_e7, lon_e7, alt_m, descent_cms, fix, sats, battery_mv, phase,
        }
    }
}

fn any_message() -> impl Strategy<Value = Message> {
    prop_oneof![
        (any_packet(), any::<i16>(), any::<i8>()).prop_map(|(packet, rssi_dbm, snr_qdb)| {
            Message::Telemetry(Telemetry {
                packet,
                rssi_dbm,
                snr_qdb,
            })
        }),
        (
            any::<u8>(),
            prop::sample::select(vec![
                StatusResult::Ok,
                StatusResult::OutOfRange,
                StatusResult::RadioError
            ]),
            any::<u32>()
        )
            .prop_map(|(request, result, frequency_hz)| Message::Status {
                request,
                result,
                frequency_hz
            }),
        any::<u32>().prop_map(|frequency_hz| Message::SetFrequency { frequency_hz }),
        Just(Message::GetStatus),
    ]
}

/// Good frames mixed with garbage and damaged frames.
fn any_stream() -> impl Strategy<Value = Vec<u8>> {
    let garbage = prop::collection::vec(any::<u8>(), 0..400);
    let non_zero = prop::collection::vec(1..=255_u8, 0..600);
    let good = any_message().prop_map(|m| encode(&m));
    prop::collection::vec(prop_oneof![1 => garbage, 1 => non_zero, 3 => good], 0..8)
        .prop_map(|parts| parts.concat())
}

proptest! {
    #[test]
    fn every_message_round_trips(message in any_message()) {
        prop_assert_eq!(synced_decoder().push(&encode(&message)), [Ok(message)]);
    }

    #[test]
    fn arbitrary_bytes_never_panic(bytes in prop::collection::vec(any::<u8>(), 0..2000)) {
        FrameDecoder::new().push(&bytes);
    }

    /// Random bytes nearly always fail the CRC. This gets past it.
    #[test]
    fn arbitrary_bodies_never_panic(
        kind in prop::sample::select(vec![0x01_u8, 0x02, 0x10, 0x11, 0x77]),
        rest in prop::collection::vec(any::<u8>(), 0..40),
    ) {
        let mut body = vec![kind];
        body.extend(rest);
        prop_assert_eq!(synced_decoder().push(&frame_body(&body)).len(), 1);
    }

    #[test]
    fn a_good_frame_after_garbage_decodes(
        garbage in prop::collection::vec(any::<u8>(), 0..1000),
        message in any_message(),
    ) {
        let mut decoder = FrameDecoder::new();
        decoder.push(&garbage);
        decoder.push(&[0]);
        prop_assert_eq!(decoder.push(&encode(&message)), [Ok(message)]);
    }

    #[test]
    fn chunking_makes_no_difference(
        stream in any_stream(),
        sizes in prop::collection::vec(1..70_usize, 1..20),
    ) {
        let mut whole = FrameDecoder::new();
        let expected = whole.push(&stream);

        let mut chunked = FrameDecoder::new();
        let mut results = Vec::new();
        let mut rest = &stream[..];
        for size in sizes.iter().cycle() {
            if rest.is_empty() {
                break;
            }
            let (chunk, after) = rest.split_at((*size).min(rest.len()));
            results.extend(chunked.push(chunk));
            rest = after;
        }
        prop_assert_eq!(results, expected);
        prop_assert_eq!(chunked.counts(), whole.counts());
    }
}
