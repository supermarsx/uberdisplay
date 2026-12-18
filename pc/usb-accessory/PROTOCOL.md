# UberDisplay USB accessory link: wire protocol

This is what the host (`pc/usb-accessory`) puts on the accessory bulk pipes
and expects back. It is the reference for the Android side. Every byte
sequence below is pinned by a unit test in `src/session.rs`, `src/link.rs` or
`src/aoa.rs`.

Numbers are hexadecimal bytes unless stated. Multi-byte integers are little
endian.

## 1. Accessory identity

The host switches the tablet with AOA requests 51, 52 and 53 (vendor
requests to the device, endpoint 0). Request 52 is sent six times, `wIndex`
= string id, data = UTF-8 text plus one `00`:

| id | String | Value |
|---:|---|---|
| 0 | manufacturer | `UberDisplay` |
| 1 | model | `AOAP` |
| 2 | description | `UberDisplay host` |
| 3 | version | `1` |
| 4 | URI | `https://github.com/supermarsx/uberdisplay` |
| 5 | serial | a name for the host; not the tablet's serial number |

The Android accessory filter matches manufacturer and model. The version is
always sent, but the filter should not name it.

## 2. USB transfer rules

Host to tablet (bulk OUT):

- No transfer is longer than 16,384 bytes.
- A transfer whose length is an exact multiple of the endpoint packet size
  (512 at high speed, 1024 at SuperSpeed) and shorter than 16,384 bytes is
  followed by a zero-length packet. Without it the tablet's `read` does not
  return until more data arrives. A 16,384-byte transfer gets none: it fills
  the tablet's read exactly.
- The tablet must read with a 16,384-byte buffer every time. A smaller
  buffer loses whatever does not fit.
- The tablet must not treat a zero-length read as end of stream. (The
  accessory driver in current Android kernels throws zero-length packets
  away before the app sees them. This has not been checked on hardware.)
- Transfer boundaries carry no meaning. A protocol unit may be split across
  transfers or share one with others.

Tablet to host (bulk IN):

- The host always asks for 16,384 bytes, so a tablet write must not exceed
  that.
- A tablet write whose length is an exact multiple of the packet size may
  sit in the host's request until the next write arrives, unless the tablet
  kernel adds a zero-length packet (current kernels do). Avoid those lengths
  where it is easy; the heartbeat bounds the delay to one second where it is
  not.

The host gives each transfer 3,000 ms. A transfer that does not complete
ends the link on the host: part of a unit may be on the wire, so the stream
cannot be continued.

## 3. Session start

Accessory mode lasts until the cable is pulled, so it outlives both apps. A
host that starts may find the tablet already in accessory mode, with bytes of
an older session still in flight in either direction. Every session
therefore starts with a marker and a nonce.

Host to tablet, 21 bytes:

```
55 44 41 43   "UDAC"
01            preamble version
nn × 16       nonce, random, new for every session attempt
```

Tablet to host, 20 bytes:

```
55 44 41 4B   "UDAK"
nn × 16       the same 16 nonce bytes
```

Host to tablet, 18 bytes, the hello of spec section 7.1:

```
4B 45 4C 4F 43 55 42 45 5F 4D 49 52 52 5F 30 30 34 00   "KELOCUBE_MIRR_004\0"
```

After the hello both directions carry the chunk stream of spec section 7.2
(`stream_id` u8, `chunk_len` u16, body), plus the control stream of section 4
below.

Tablet rules:

1. While no session is running, discard incoming bytes until a complete
   21-byte preamble with version `01` has been seen, at any offset. A
   preamble with another version byte is not answered.
2. Answer each preamble found with `UDAK` and its nonce.
3. The next 18 bytes must be the hello. If they are not, or do not arrive
   within 3,000 ms, there is no session: search those bytes, and what
   follows, for the next preamble.
4. When a session ends for any reason (bye in either direction, silence, a
   chunk on a stream id other than `00`, `01` or `FF`), go back to rule 1.
   Keep the accessory open: Android does not reliably allow reopening it
   without a replug.

Host rules:

1. Send the preamble. Discard everything received until the 20 bytes
   `UDAK` + this nonce appear. An ack for any other nonce is stale data.
2. If no ack arrives within 1,000 ms, send the same preamble again. Give up
   after 10,000 ms.
3. On the ack, send the hello at once.
4. The tablet answers every preamble it sees, so when the host sent it N
   times, up to N-1 further identical acks can follow the first. They all
   come before the tablet's first session byte, and a session never starts
   with `55` (the first byte is a stream id), so the host drops whole
   leading copies of the ack and nothing else.

## 4. Control stream: heartbeat and bye

Control messages are chunks on stream id `FF`. That stream carries no
packets; each chunk is one message, selected by the first body byte. Both
directions use the same format.

| Message | Bytes | Body |
|---|---|---|
| Heartbeat | `FF 01 00 01` | `01` |
| Bye | `FF 02 00 02 rr` | `02`, reason |
| Bye, no reason | `FF 01 00 02` | `02` |

- Only the first body byte selects the message. A receiver ignores body
  bytes it does not know, and ignores a whole control chunk whose first
  byte it does not know. A bye without a reason byte means reason `00`.
- Bye reasons: `00` normal, `01` the sending app is closing, `02` the
  session moves to another transport, `03` protocol error, `04` the peer
  was silent. Other values are reserved; treat them as `00`.

Heartbeat: a side that has written nothing for 1,000 ms writes a heartbeat.
Any bytes count as activity, so a side that is streaming sends none. A
heartbeat is not answered. A side that has received no byte for 5,000 ms
ends the session; if it can still write, it sends a bye with reason `04`
first.

Bye: sent by the side that ends a session on purpose. It ends the session,
not the link. After a bye:

- the tablet goes back to waiting for a preamble (section 3, rule 4);
- the host either starts a new session with a new nonce or closes its end.

The host sends a bye before it closes the link deliberately. Closing alone
is invisible to the tablet, whose read stays blocked until data arrives or
the cable is pulled.

## 5. Example

Host starts, tablet was left mid-session by a host that crashed:

```
host   -> 55 44 41 43 01 <nonce A>                 preamble
tablet    (still parsing the old session; takes the preamble for payload)
host   -> 55 44 41 43 01 <nonce A>                 1,000 ms later, again
tablet    (old session ended by silence or lost framing; now scanning)
tablet -> FF 01 00 02                              bye for the old session
tablet -> 55 44 41 4B <nonce A>                    ack
host      (discarded everything up to the ack, the bye included)
host   -> 4B 45 4C 4F ... 30 30 34 00              hello
       <> chunk stream; FF 01 00 01 from whichever side is idle
host   -> FF 02 00 02 01                           bye, app closing
```
