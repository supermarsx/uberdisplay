# ud-link wire protocol

Everything `ud-link` puts on the network, byte for byte. `src/wire.rs` is the
code form of this file; its tests pin the layouts given here.

All integers are little-endian. "Host" is the PC (it dials), "device" is the
tablet (it listens). Packet numbers and names such as `Configure` or
`FrameDone` refer to `spec.md` section 7.4; this link carries those packets
unchanged and does not look inside them.

## 1. Transport

| Item | Value |
|---|---|
| Protocol | QUIC version 1 (RFC 9000) over UDP, with the DATAGRAM extension (RFC 9221) |
| TLS | 1.3 only (RFC 9001) |
| ALPN | `uberdisplay/1` = `75 62 65 72 64 69 73 70 6c 61 79 2f 31`. A peer that offers anything else fails the handshake. |
| Server name | The host sends `uberdisplay`. Nobody checks it. |
| Roles | The device is the QUIC server, the host the QUIC client. |
| Keep-alive | A side that has sent nothing for 1 s sends a QUIC PING. |
| Idle timeout | 5 s without any packet from the peer closes the link (`max_idle_timeout` = 5000 on both sides). |
| Path MTU | Discovery starts at 1200 bytes of UDP payload and probes up to 1452. A setting caps it: 1200 switches discovery off; any other value is the upper bound. |
| Congestion control | Cubic by default; NewReno and BBR selectable per side. Not negotiated: each side controls only what it sends. |
| Acknowledgements | Each side asks its peer for a maximum ACK delay of 5 ms (QUIC ACK frequency extension, as implemented by `quinn`). |
| Streams | At most 1024 unidirectional and 8 bidirectional streams open per direction. |

The port is the caller's choice. The design uses the number of the TCP port
(1445) by default.

## 2. Certificates

Each side has one long-lived self-signed X.509 certificate with an ECDSA
P-256 key. There is no certificate authority. Both sides send their
certificate in the TLS handshake (the device requires a client certificate).

A side accepts any certificate that parses, and verifies the TLS 1.3
`CertificateVerify` signature against it. So a peer always proves it holds
the private key of the certificate it shows, and nothing more.

The **fingerprint** of a peer is SHA-256 over the DER
`SubjectPublicKeyInfo` of its certificate (32 bytes). The short form shown
to people and used as an mDNS hint is the first 16 hex digits.

Trust comes after the handshake, from section 4.

## 3. Streams

| Stream | Opened by | First byte | Carries | Send priority |
|---|---|---|---|---|
| Control: bidirectional stream 0 | Host, first thing after the handshake | `55` (`U` of `UDLA`) | Authentication preamble (4), then the hello line and section 7.2 framing (5) | 1 |
| Bulk: bidirectional | Host, right after authentication | `02` | Packets (6), both ways | lowest |
| Input: unidirectional | Device, with its first input packet | `01` | Packets (6), device to host | 2 (highest) |
| Video: unidirectional, one per frame | Host | `03` | One frame (7) | below control, above bulk; an older frame before a newer one |

Priorities order what a sender puts on the wire first when several streams
have data. They are local and not transmitted.

A bidirectional stream from the host that does not start with `02`, or a
unidirectional stream that starts with an unknown byte, closes the link with
code 5 (section 9). The control stream never ends while the link is up.

## 4. Authentication

Both messages travel on stream 0 before anything else.

### 4.1 Host message

```
55 44 4C 41      "UDLA"
01               version
mm               mode: 00 = no proof, 01 = proof follows
ll               length of hostId, 0..64
hostId[ll]       printable ASCII (0x21..0x7E)
dd               length of deviceId, 0..64
deviceId[dd]     the device the host means to reach; empty when unknown
proof[32]        only when mode = 01
```

### 4.2 Device message

```
55 44 4C 41      "UDLA"
01               version
ss               status: 00 = accepted, unpaired; 01 = accepted, paired
                 (proof follows); 02 = refused
rr               00 when accepted; otherwise the close code of section 9
dd               length of deviceId, 0..64 (0 in a refusal)
deviceId[dd]
proof[32]        only when status = 01
```

After a refusal the device closes the connection with the same code. The
host treats the message and the close code alike, whichever it sees first.

### 4.3 The pairing proof

For a peer with a stored `pairKey` (32 bytes, `spec.md` 7.6):

```
context  = hostId ‖ deviceId                      (ASCII, 64 bytes)
exporter = TLS-Exporter("EXPORTER-uberdisplay-auth", context, 32)
host proof   = HMAC-SHA256(pairKey, "host"   ‖ exporter)
device proof = HMAC-SHA256(pairKey, "device" ‖ exporter)
```

- `TLS-Exporter` is the exporter of RFC 8446 section 7.5 (interface of RFC
  5705) on this connection's TLS session, with the context given (not an
  absent context).
- Both ids must be exactly 32 hex digits, as in `spec.md` 7.6, so the
  concatenation is unambiguous. The device uses its own id, not the one the
  host wrote.
- Proofs are compared in constant time.

This is channel binding in the manner of `tls-exporter` (RFC 9266), with a
label of our own. Someone in the middle holds one TLS session with each side;
the two sessions export different bytes, so a proof taken from one side does
not verify on the other.

**Test vectors.** `pairKey` is the one from the vectors of `spec.md` 7.6.
The exporter cannot be fixed (it depends on the session), so the vector
covers the HMAC step with exporter = bytes `00..1f`:

| Value | hex |
|---|---|
| `pairKey` | `715d27c91532bb036df7329ef0aeb0cf0fb5a768213862f4324ff1488e987a04` |
| exporter | `000102030405060708090a0b0c0d0e0f101112131415161718191a1b1c1d1e1f` |
| context for hostId `ffeeddccbbaa99887766554433221100`, deviceId `00112233445566778899aabbccddeeff` | the 64 ASCII characters `ffeeddccbbaa9988776655443322110000112233445566778899aabbccddeeff` |
| host proof | `b33f9d6bab1c085f4145a431a0295b9ecf8eac74f9dec013544afbe32add7d79` |
| device proof | `a905f9eb5738ba1b9dd530417c62c5ff44350f99bf83db837d22d236a561ad38` |

They are checked by `auth::tests::pairing_proof_vectors`; that both ends of a
session export the same bytes and two sessions do not is checked by
`link::tests::the_exporter_agrees_within_a_session_and_differs_between_sessions`.

### 4.4 What the device decides

Checked in this order; the first that applies wins.

| Situation | Answer |
|---|---|
| The host names a `deviceId` that is not this device's | refuse 6 |
| Proof present, device holds a `pairKey` for `hostId`, proof verifies | accept, paired |
| Proof present, device holds a `pairKey`, proof does not verify (or an id is not 32 hex digits) | refuse 2 |
| Proof present, device holds no `pairKey` for `hostId` | refuse 9 |
| No proof, but the device holds a `pairKey` for `hostId` | refuse 3 (a paired host may not fall back to an unproven link) |
| No proof, no `pairKey`, "require pairing" is on | refuse 3 |
| No proof, no `pairKey` | accept, unpaired |
| The device has a pinned fingerprint for `hostId` and the certificate differs | refuse 4 |
| Another host is being served (4.6) | refuse 1 |

The host, for its part:

- does not dial at all when "require pairing" is on and it holds no `pairKey`
  for the device;
- when it sent a proof, requires status `01` and a device proof that
  verifies, else closes with code 2;
- when it named a `deviceId`, requires the same one back, else closes with
  code 6;
- when it has a pinned fingerprint for the device and the certificate
  differs, closes with code 4.

### 4.5 Unpaired peers

An unpaired link is encrypted and nothing else. Each side learns the other's
id (unproven) and fingerprint (proven key possession). The application shows
the fingerprint in its approval prompt and, if the user agrees, stores it as
the pin for that id. From then on that id is accepted only with that
certificate.

### 4.6 One host at a time

The device serves one host. A second connection is refused with code 1,
except when it is the same host again: same `hostId`, same paired state, and
either a valid proof or the same certificate. Then the old connection is
closed with code 7 and the new one takes over. That is how a host that
changed its address, or lost the old path, gets back in before the device
has timed the old link out.

## 5. Control stream after authentication

The host writes the hello line of `spec.md` 7.1 and both sides then use the
framing of 7.2, exactly as on TCP:

```
4B 45 4C 4F 43 55 42 45 5F 4D 49 52 52 5F 30 30 34 00    "KELOCUBE_MIRR_004\0"
then, per packet:
  00            stream_id (always 0 when written by ud-link; 0 or 1 accepted)
  ll ll         chunk_len, at most 65535
  chunk bytes   pieces of:  packet_len u32, packet_bytes[packet_len]
```

`packet_bytes` starts with the `data_type` byte. A packet longer than 65531
bytes continues in further chunks. A chunk on a `stream_id` above 1, or a
`packet_len` above the receiver's maximum (16 MiB by default), closes the
link with code 5.

A caller can instead take stream 0 as raw bytes after the preamble and write
the hello line and the framing itself; the bytes on the wire are the same.

Which packets belong on the control stream: `Capabilities`, `Configure`,
`State`, `Error`, `Stop`, `Command`, `DeviceInfo`, `HostInfo`, `SetName`,
`DisplayCaps`, `Scale`, `InputConfig`, `TakeScreenshot`.

## 6. Packet streams (input and bulk)

After the stream's first byte, a sequence of

```
packet_len u32
packet_bytes[packet_len]      data_type byte, then the payload
```

with no chunk layer. Input carries `Touch`, `Pen`, `Keyboard`, `InputKey`,
`MouseEvent`. Bulk carries the profile packets and `PointerShape`.

## 7. Video, stream mode

One unidirectional stream per frame:

```
03                      stream type
flags           u8      bit 0 = keyframe with its parameter sets
epoch           u32     encoderId of the Configure the frame belongs to
frameSeq        u32     0 for the first frame on the link, then +1, never reset
captureTs100ns  u64     capture time, 100 ns units, sender's clock
sendTsUs        u32     microseconds since the sender's link start when the
                        frame was handed to the link, modulo 2^32
len             u32     length of the access unit
accessUnit[len]
```

then the stream ends (FIN). Example header for a keyframe, epoch
`0x01020304`, frameSeq `0x11121314`, captureTs `0x2122232425262728`, sendTs
`0x31323334`, len `0x41424344`:

```
03  01  04 03 02 01  14 13 12 11  28 27 26 25 24 23 22 21  34 33 32 31  44 43 42 41
```

**Cancelling.** A sender that gives up a frame resets its stream with
`RESET_STREAM` and application error code = `frameSeq`. The receiver then
knows which frame is gone even when none of its bytes arrived. A frame
cancelled before its stream was opened leaves no trace; the next keyframe
closes that gap (below).

**Order at the receiver.** Streams complete in any order. The receiver
hands frames to the application in `frameSeq` order and only frames the
decoder can use:

1. Nothing is delivered before the first keyframe.
2. A frame waits for all frames before it.
3. A keyframe does not wait: when it is complete, everything before it that
   was not delivered is dropped and delivery continues from it.
4. When a frame is known to be lost (reset stream, or section 8.5), every
   later frame is dropped until the next keyframe, and the application is
   told once to ask for a keyframe (`Command` 1), then again every 500 ms
   while it still waits.
5. More than 64 frames waiting behind a missing one counts as that frame
   being lost.
6. A frame with a newer `epoch` than the last one seen starts over at rule
   1; a frame with an older `epoch` is dropped.

## 8. Datagrams

The first byte of every QUIC datagram is its kind.

| Kind | Meaning | Direction |
|---|---|---|
| `00` | One packet, latest wins | both |
| `01` | Video fragment | host to device |
| `02` | NACK | device to host |
| `03` | Receiver report (`Feedback`) | device to host |

Unknown kinds are ignored.

### 8.1 Packet (`00`)

```
00
packet_bytes        data_type byte, then the payload; fills the datagram
```

For `FrameDone`, `PointerMove` and anything else where a newer packet makes
an older one worthless. Not retransmitted, not ordered. The largest packet
is the path's datagram size minus 1.

### 8.2 Video fragment (`01`)

```
01
epoch       u16     low 16 bits of the frame's epoch
frameSeq    u32
fragIndex   u16     0..fragCount-1 = data, fragCount..fragCount+parityCount-1 = parity
fragCount   u16     number of data fragments, 1..16384
parityCount u8      number of parity fragments, 0..255
body
```

Example: epoch `0x0102`, frameSeq `0x11121314`, fragIndex `0x2122`,
fragCount `0x3132`, parityCount `0x41`:

```
01  02 01  14 13 12 11  22 21  32 31  41
```

How a frame becomes fragments:

1. `blob` = the 25-byte frame header of section 7 (without the `03` byte)
   followed by the access unit. `total` = its length.
2. `room` = largest datagram the path takes now, minus 12, rounded down to
   an even number.
3. `fragCount` = ceil(`total` / `room`).
4. Shard length `S` = ceil(`total` / `fragCount`), rounded up to an even
   number.
5. `blob` is cut into `fragCount` shards of `S` bytes; the last is padded
   with zero bytes to `S`.
6. Parity: `parityCount` = ceil(percent × `fragCount` / 100), at least 1
   when parity is on, at most 255. The parity shards are the recovery
   shards of `reed-solomon-simd` 3 (`ReedSolomonEncoder::new(fragCount,
   parityCount, S)`), a Reed-Solomon code over GF(2^16); each is `S` bytes.
   A fixed vector is in section 8.6.
7. Data fragment `i` carries shard `i`; the last data fragment is sent
   without its padding. Parity fragment `fragCount + j` carries recovery
   shard `j`.

At the receiver any `fragCount` of the fragments rebuild the frame. `S` is
the body length of any fragment other than the last data fragment. The
frame's exact length comes from `len` in the rebuilt header. A frame whose
rebuilt header does not match the fragment headers (`frameSeq`, low 16 bits
of `epoch`) or does not fit is discarded as lost.

Parity levels: off, 10 %, 20 %, 40 %, or automatic: off while RTT ≤ 20 ms
and loss ≤ 1 %, 10 % when only RTT is above 20 ms, 20 % for loss up to 5 %,
40 % above. The level is the sender's choice per frame; `parityCount` tells
the receiver.

### 8.3 NACK (`02`)

```
02
epoch       u16
frameSeq    u32
base        u16     fragment index that bit 0 stands for
bitmapLen   u8      1..64
bitmap[bitmapLen]   bit i (byte i/8, bit i%8, least significant first)
                    set = please send data fragment base+i again
```

Example, frame 99 of epoch 7, fragments 3, 4, 12 and 40:

```
02  07 00  63 00 00 00  03 00  05  03 02 00 00 20
```

Only data fragments are asked for and sent again.

### 8.4 Receiver report (`03`)

Sent by a video receiver every 100 ms once it has seen video. 43 bytes; a
longer datagram is accepted and the rest ignored. Counters are totals since
the link started, modulo 2^32.

| Offset | Type | Field |
|---:|---|---|
| 0 | u8 | `03` |
| 1 | u32 | `reportSeq`; a report older than the last one seen is dropped |
| 5 | u32 | highest `frameSeq` delivered to the application |
| 9 | u32 | frames delivered |
| 13 | u32 | frames dropped (lost, cancelled, or unusable after a loss) |
| 17 | u32 | frames the application presented late |
| 21 | i32 | delay trend: slope of (arrival − `sendTsUs`) over the last second, µs per second; positive = a queue is building |
| 25 | u32 | arrival jitter: 95th percentile of that delay above its 10 s minimum, µs |
| 29 | u32 | data fragments rebuilt from parity |
| 33 | u32 | NACKs sent |
| 37 | u32 | fragments received, duplicates included |
| 41 | u16 | pictures waiting in the application's decoder |

### 8.5 Receiver rules for datagram video

- **Reorder wait** `W` = RTT / 2, at least 1 ms, at most 5 ms.
- A frame's **end has passed** when its last fragment (index `fragCount +
  parityCount − 1`) or any fragment of a later frame has arrived.
- A frame in reassembly that still needs fragments beyond what parity can
  rebuild gets a NACK when no fragment of it arrived for `W` and its end
  has passed, or for max(2 `W`, RTT + `W`) otherwise. The NACK names as many
  missing data fragments as are still needed, lowest indices first.
- A NACK for the same frame is repeated no sooner than max(RTT + 2 `W`,
  4 ms) after the previous one.
- A frame of which **no fragment** arrived, while a later frame's did, gets
  a NACK for fragment 0 after `W`; the answer reveals its size. Gaps of more
  than 64 frames are only followed for the newest 64.
- **Deadline**: a frame not complete 100 ms after its first fragment (or
  after its absence was noticed) is given up: rule 4 of section 7.
- The sender answers a NACK only while the frame is younger than the same
  100 ms and at most 8 times per fragment, and never for a cancelled frame.
- Completed frames go through the ordering rules of section 7.

Both video modes are always accepted; the sender chooses per frame. After a
change of mode the sender should send a keyframe.

### 8.6 Parity test vector

`fragCount` 3, `parityCount` 2, `S` 4:

| Shard | hex |
|---|---|
| data 0 | `00010203` |
| data 1 | `10111213` |
| data 2 | `20212223` |
| parity 0 | `c669b8bc` |
| parity 1 | `f6588a8f` |

Checked by `fec::tests::parity_bytes_are_pinned`.

## 9. Close codes

Application error codes of QUIC `CONNECTION_CLOSE`. The reason phrase is
free text for logs.

| Code | Meaning |
|---:|---|
| 0 | Ordinary end of a session |
| 1 | Busy: the device serves another host |
| 2 | A pairing proof did not verify |
| 3 | Pairing required |
| 4 | Certificate differs from the pinned one |
| 5 | Protocol error |
| 6 | Not the device that was asked for |
| 7 | Replaced by a new link from the same host |
| 8 | The listener or dialer is shutting down |
| 9 | The device holds no pairing for this host |

A link that ends without a close frame ended by the idle timeout or a
transport error.

## 10. Limits and timers

| Item | Value |
|---|---|
| Keep-alive / idle timeout | 1 s / 5 s |
| Authentication exchange | 5 s after the QUIC handshake, then the connection is closed with code 5 |
| Largest packet on a stream, largest access unit | 16 MiB |
| Ids in the preamble | at most 64 printable ASCII bytes; 32 hex digits for pairing |
| Frames in flight per sender | 256 |
| Frame deadline and retransmit deadline (datagram video) | 100 ms |
| NACK bitmap | at most 64 bytes (512 fragments); further fragments in further NACKs |
| Receiver report interval | 100 ms |
| Keyframe reminder | 500 ms |

## 11. A complete start, unpaired

```
host   -> QUIC Initial ... TLS 1.3 handshake, ALPN uberdisplay/1, both certificates
host   -> stream 0:  55 44 4C 41 01 00 20 <32 bytes hostId> 00
device -> stream 0:  55 44 4C 41 01 00 00 20 <32 bytes deviceId>
host   -> stream 0:  4B 45 4C 4F 43 55 42 45 5F 4D 49 52 52 5F 30 30 34 00
host   -> stream 4:  02                          (bulk stream opened)
host   -> stream 0:  00 0D 00 09 00 00 00 11 ...  Capabilities, as on TCP
host   -> stream 0:  ...                          Configure
host   -> new unidirectional stream:  03 01 <epoch> 00 00 00 00 <captureTs> <sendTs> <len> <access unit>
device -> datagram:  00 04 <encoderId>            FrameDone
device -> datagram:  03 ...                       receiver report, every 100 ms
device -> new unidirectional stream:  01 <len> 08 ...   first Touch packet
```
