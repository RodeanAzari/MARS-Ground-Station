# Packet and frame format

This describes what `crates/mars-core/src/packet.rs` and `frame.rs` implement.
The firmware and this app share `testdata/golden_packets.json`. Any format
change updates that file and this one in the same commit.

Items marked * are proposed and still need the team's agreement
(section 12 of the build specification).

All multi-byte values are little-endian*.

## Flight packet: 24 bytes over the radio

| Offset | Field | Type | Meaning |
| --- | --- | --- | --- |
| 0 | Format version | u8 | 1* |
| 1 | Unit ID | u8 | Identifies the tracker |
| 2 | Sequence | u16 | +1 per packet, wraps 65535 to 0 |
| 4 | GNSS time of week | u32 | Milliseconds, time of the last valid fix*. `0xFFFFFFFF`: no fix since power-on* |
| 8 | Latitude | i32 | Degrees x 10^7, within 90 degrees |
| 12 | Longitude | i32 | Degrees x 10^7, within 180 degrees |
| 16 | Altitude | i16* | Metres above mean sea level |
| 18 | Descent rate | i16 | cm/s, positive is down*. -32768 and 32767 mean "at least this fast" |
| 20 | Fix and satellites | u8 | Top 2 bits fix type, low 6 bits satellite count* |
| 21 | Battery | u16 | Millivolts |
| 23 | Flight phase | u8 | 0 pad, 1 boost, 2 coast, 3 descent, 4 landed* |

Fix type*: 0 none, 1 dead reckoning only, 2 2D, 3 3D. Without a fix the
tracker keeps sending the last known position and its time, with fix type 0*.

## USB frame

```
body  = type (1) + payload
frame = COBS( body + CRC16(body) ) + 0x00
```

CRC-16/IBM-3740*: polynomial 0x1021, initial value 0xFFFF, no reflection, no
final XOR. The check value for `"123456789"` is `0x29B1`.

| Type* | Direction | Payload |
| --- | --- | --- |
| `0x01` telemetry | receiver to app | 24-byte packet, RSSI i16 (dBm), SNR i8 (quarter dB*) |
| `0x02` status | receiver to app | request type u8, result u8 (0 ok, 1 out of range, 2 radio error), frequency u32 (Hz) |
| `0x10` set frequency | app to receiver | frequency u32 (Hz) |
| `0x11` get status | app to receiver | empty |

## Prototype text format

One line per packet at 115200 baud, ending in a line feed:

```
seq,fixType,satellites,latitude,longitude,altitude_m,RSSI=-57.00,SNR=9.50
```

- A line that starts with a digit and contains a comma is telemetry. Any other
  line is shown as a receiver message.
- Telemetry on the first line after connecting is dropped. Text has no
  checksum, so a line cut at the front (`42,3,...` to `2,3,...`) looks valid.
- With fix type 0 or 1 the coordinates and altitude are ignored.

## How the app decodes the binary format

1. Split on `0x00`. Empty frames are ignored.
2. After 256 bytes without a `0x00`, count one overflow and skip to the next
   `0x00`, however far away it is.
3. Undo COBS, check the CRC, then the type, version, length and ranges.
   Each kind of failure has its own counter.
4. If the first frame after connecting fails, it is not counted. We usually
   connect in the middle of one.

Bytes that arrive directly before a frame, with no `0x00` between them, spoil
that frame. The receiver can avoid this by sending one `0x00` when it starts.
