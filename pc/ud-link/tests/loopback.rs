//! Loopback suite: real QUIC endpoints on 127.0.0.1, through the lossy-link
//! relay where a test needs an imperfect network.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use ud_link::link::{Dialer, Link, Listener};
use ud_link::sim::{Impairment, LossyProxy};
use ud_link::{
    close_code, event, ChannelClass, ControlFraming, DialTarget, DialerConfig, FecLevel, FrameHeader, Identity, LinkConfig, LinkError,
    ListenerConfig, NoPeers, PeerDirectory, PeerTrust, Received, Role, VideoMode, FRAME_FLAG_KEYFRAME, FRAME_HEADER_LEN,
};

const HOST_ID: &str = "ffeeddccbbaa99887766554433221100";
const OTHER_HOST_ID: &str = "0123456789abcdef0123456789abcdef";
const DEVICE_ID: &str = "00112233445566778899aabbccddeeff";
const PAIR_KEY: [u8; 32] = [0x5a; 32];

struct Peers(HashMap<String, PeerTrust>);

impl PeerDirectory for Peers {
    fn lookup(&self, host_id: &str) -> PeerTrust {
        self.0.get(host_id).cloned().unwrap_or_default()
    }
}

fn peers(entries: &[(&str, PeerTrust)]) -> Arc<dyn PeerDirectory> {
    Arc::new(Peers(entries.iter().map(|(id, trust)| (id.to_string(), trust.clone())).collect()))
}

fn loopback() -> SocketAddr {
    "127.0.0.1:0".parse().unwrap()
}

fn listen(identity: &Identity, link: LinkConfig, peers: Arc<dyn PeerDirectory>) -> Listener {
    Listener::bind(ListenerConfig { bind: loopback(), device_id: DEVICE_ID.into(), identity: identity.clone(), link, peers }).unwrap()
}

fn dialer(identity: &Identity, host_id: &str, link: LinkConfig) -> Dialer {
    Dialer::new(DialerConfig { bind: loopback(), host_id: host_id.into(), identity: identity.clone(), link }).unwrap()
}

fn target(addr: SocketAddr, trust: PeerTrust) -> DialTarget {
    DialTarget { addr, device_id: DEVICE_ID.into(), trust, link: None }
}

const DIAL: Duration = Duration::from_secs(5);

/// A paired host and device, connected directly.
struct Pair {
    host: Link,
    device: Link,
    _dialer: Dialer,
    _listener: Listener,
}

async fn connect(link: LinkConfig) -> Pair {
    connect_via(link, None).await.0
}

/// Connects a paired host and device, through a lossy relay when given.
async fn connect_via(link: LinkConfig, impairment: Option<(Impairment, Impairment)>) -> (Pair, Option<LossyProxy>) {
    let listener = listen(&Identity::generate().unwrap(), link.clone(), peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]));
    let addr = listener.local_addr().unwrap();
    let proxy = impairment.map(|(up, down)| LossyProxy::start(addr, up, down, 0x5EED).unwrap());
    let dial_addr = proxy.as_ref().map_or(addr, LossyProxy::local_addr);
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, link);
    let host = dialer.dial(&target(dial_addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    let device = listener.accept().await.unwrap();
    (Pair { host, device, _dialer: dialer, _listener: listener }, proxy)
}

async fn next(link: &Link) -> Received {
    tokio::time::timeout(Duration::from_secs(10), link.recv()).await.expect("nothing received in 10 s").expect("link closed")
}

async fn next_of(link: &Link, class: ChannelClass) -> Vec<u8> {
    loop {
        let received = next(link).await;
        if received.class == class {
            return received.data;
        }
    }
}

/// Deterministic frame content, checkable on the other side.
fn frame_bytes(seq: u32, len: usize) -> Vec<u8> {
    let mut state = u64::from(seq).wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect()
}

fn split_frame(data: &[u8]) -> (FrameHeader, &[u8]) {
    (FrameHeader::decode(data).expect("a frame header"), &data[FRAME_HEADER_LEN..])
}

// ---------------------------------------------------------------------------
// Handshake and authentication
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn unpaired_handshake_is_encrypted_and_surfaces_fingerprints_for_trust_on_first_use() {
    let device_identity = Identity::generate().unwrap();
    let host_identity = Identity::generate().unwrap();
    let listener = listen(&device_identity, LinkConfig::default(), Arc::new(NoPeers));
    let dialer = dialer(&host_identity, HOST_ID, LinkConfig::default());

    let host = dialer.dial(&target(listener.local_addr().unwrap(), PeerTrust::unpaired()), DIAL).await.unwrap();
    let device = listener.accept().await.unwrap();

    let host_info = host.info();
    assert_eq!(host_info.role, Role::Host);
    assert!(!host_info.paired);
    assert!(!host_info.pinned);
    assert_eq!(host_info.peer_id, DEVICE_ID);
    assert_eq!(host_info.peer_fingerprint, device_identity.fingerprint());
    assert_eq!(host_info.hello_version, 4);

    let device_info = device.info();
    assert_eq!(device_info.role, Role::Device);
    assert!(!device_info.paired);
    assert_eq!(device_info.peer_id, HOST_ID);
    assert_eq!(device_info.peer_fingerprint, host_identity.fingerprint(), "the host shows a certificate too");
    assert_eq!(device_info.hello_version, 4, "the hello line travelled on stream 0");
    assert!(listener.take_rejections().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn paired_peers_prove_the_pair_key_to_each_other() {
    let pair = connect(LinkConfig::default()).await;
    assert!(pair.host.info().paired);
    assert!(pair.device.info().paired);
    // And the link works.
    pair.host.send(ChannelClass::Control, &[17, 1, 2, 3]).unwrap();
    assert_eq!(next_of(&pair.device, ChannelClass::Control).await, vec![17, 1, 2, 3]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_wrong_pair_key_is_refused_on_either_side() {
    // The host holds a wrong key: the device refuses it.
    let listener = listen(&Identity::generate().unwrap(), LinkConfig::default(), peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]));
    let addr = listener.local_addr().unwrap();
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let mut wrong = PAIR_KEY;
    wrong[31] ^= 1;
    let error = dialer.dial(&target(addr, PeerTrust::paired(wrong)), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::AuthFailed);
    tokio::time::sleep(Duration::from_millis(100)).await;
    let rejections = listener.take_rejections();
    assert_eq!(rejections.len(), 1);
    assert_eq!(rejections[0].reason, LinkError::AuthFailed);
    assert_eq!(rejections[0].peer_id, HOST_ID);

    // The right key still works afterwards.
    let host = dialer.dial(&target(addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    assert!(host.info().paired);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_proof_for_a_pairing_the_device_does_not_hold_is_refused() {
    let listener = listen(&Identity::generate().unwrap(), LinkConfig::default(), Arc::new(NoPeers));
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let error = dialer.dial(&target(listener.local_addr().unwrap(), PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::UnknownPeer);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_host_known_as_paired_cannot_downgrade_to_an_unproven_link() {
    let listener = listen(&Identity::generate().unwrap(), LinkConfig::default(), peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]));
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let error = dialer.dial(&target(listener.local_addr().unwrap(), PeerTrust::unpaired()), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::PairingRequired);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn require_pairing_refuses_unpaired_peers_on_both_sides() {
    let strict = LinkConfig { require_pairing: true, ..Default::default() };

    // Device requires pairing; an unpaired host is turned away.
    let listener = listen(&Identity::generate().unwrap(), strict.clone(), Arc::new(NoPeers));
    let addr = listener.local_addr().unwrap();
    let relaxed_dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let error = relaxed_dialer.dial(&target(addr, PeerTrust::unpaired()), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::PairingRequired);
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(listener.take_rejections()[0].reason, LinkError::PairingRequired);

    // Host requires pairing; it does not even dial an unpaired device.
    let strict_dialer = dialer(&Identity::generate().unwrap(), HOST_ID, strict.clone());
    let started = Instant::now();
    let error = strict_dialer.dial(&target(addr, PeerTrust::unpaired()), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::PairingRequired);
    assert!(started.elapsed() < Duration::from_millis(50), "refused locally");

    // Paired peers pass with the switch on at both ends.
    let listener = listen(&Identity::generate().unwrap(), strict.clone(), peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]));
    let host = strict_dialer.dial(&target(listener.local_addr().unwrap(), PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    assert!(host.info().paired);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_pinned_fingerprint_must_match_on_either_side() {
    let device_identity = Identity::generate().unwrap();
    let host_identity = Identity::generate().unwrap();
    let impostor = Identity::generate().unwrap();

    // Host pins the device.
    let listener = listen(&device_identity, LinkConfig::default(), Arc::new(NoPeers));
    let addr = listener.local_addr().unwrap();
    let host_dialer = dialer(&host_identity, HOST_ID, LinkConfig::default());
    let good = PeerTrust { pair_key: None, pinned_spki: Some(device_identity.fingerprint()) };
    let link = host_dialer.dial(&target(addr, good), DIAL).await.unwrap();
    assert!(link.info().pinned);
    drop(link);
    let bad = PeerTrust { pair_key: None, pinned_spki: Some(impostor.fingerprint()) };
    assert_eq!(host_dialer.dial(&target(addr, bad), DIAL).await.unwrap_err(), LinkError::PinMismatch);
    drop(listener);

    // Device pins the host: another certificate under the same host id is
    // refused, pairing key or not.
    let pinned_host = PeerTrust { pair_key: Some(PAIR_KEY), pinned_spki: Some(host_identity.fingerprint()) };
    let listener = listen(&device_identity, LinkConfig::default(), peers(&[(HOST_ID, pinned_host)]));
    let addr = listener.local_addr().unwrap();
    let impostor_dialer = dialer(&impostor, HOST_ID, LinkConfig::default());
    let error = impostor_dialer.dial(&target(addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::PinMismatch);
    let link = host_dialer.dial(&target(addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    let device = listener.accept().await.unwrap();
    assert!(device.info().pinned && device.info().paired);
    assert!(link.info().paired);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_with_another_id_is_not_the_one_asked_for() {
    let listener = listen(&Identity::generate().unwrap(), LinkConfig::default(), Arc::new(NoPeers));
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let wrong = DialTarget { device_id: "99999999999999999999999999999999".into(), ..target(listener.local_addr().unwrap(), PeerTrust::unpaired()) };
    assert_eq!(dialer.dial(&wrong, DIAL).await.unwrap_err(), LinkError::WrongDevice);
    // A host that does not know the id yet learns it.
    let unknown = DialTarget::unpaired(listener.local_addr().unwrap());
    assert_eq!(dialer.dial(&unknown, DIAL).await.unwrap().info().peer_id, DEVICE_ID);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn dialing_nothing_times_out() {
    // A bound socket nobody answers on.
    let silent = std::net::UdpSocket::bind("127.0.0.1:0").unwrap();
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let started = Instant::now();
    let error = dialer.dial(&target(silent.local_addr().unwrap(), PeerTrust::unpaired()), Duration::from_millis(400)).await.unwrap_err();
    assert_eq!(error, LinkError::Timeout);
    assert!(started.elapsed() < Duration::from_millis(900));
}

// ---------------------------------------------------------------------------
// Channels
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_channel_class_carries_packets_with_its_class() {
    let pair = connect(LinkConfig::default()).await;
    let (host, device) = (&pair.host, &pair.device);

    // Control, both ways, including a packet larger than one 7.2 chunk.
    host.send(ChannelClass::Control, &[1, 10, 20]).unwrap();
    let big: Vec<u8> = (0..200_000u32).map(|i| i as u8).collect();
    host.send(ChannelClass::Control, &big).unwrap();
    device.send(ChannelClass::Control, &[18, 7]).unwrap();
    assert_eq!(next(device).await, Received { class: ChannelClass::Control, data: vec![1, 10, 20] });
    assert_eq!(next(device).await, Received { class: ChannelClass::Control, data: big });
    assert_eq!(next(host).await, Received { class: ChannelClass::Control, data: vec![18, 7] });

    // Input: device to host only, in order.
    for i in 0..50u8 {
        device.send(ChannelClass::Input, &[8, i]).unwrap();
    }
    for i in 0..50u8 {
        assert_eq!(next(host).await, Received { class: ChannelClass::Input, data: vec![8, i] });
    }
    assert!(matches!(host.send(ChannelClass::Input, &[8]), Err(LinkError::Invalid(_))));

    // Bulk, both ways.
    let profile: Vec<u8> = (0..300_000u32).map(|i| (i * 7) as u8).collect();
    device.send(ChannelClass::Bulk, &profile).unwrap();
    host.send(ChannelClass::Bulk, &[22, 1]).unwrap();
    assert_eq!(next(host).await, Received { class: ChannelClass::Bulk, data: profile });
    assert_eq!(next(device).await, Received { class: ChannelClass::Bulk, data: vec![22, 1] });

    // Datagrams, both ways.
    device.send(ChannelClass::Datagram, &[4, 1, 0, 0, 0]).unwrap();
    host.send(ChannelClass::Datagram, &[5, 9]).unwrap();
    assert_eq!(next(host).await, Received { class: ChannelClass::Datagram, data: vec![4, 1, 0, 0, 0] });
    assert_eq!(next(device).await, Received { class: ChannelClass::Datagram, data: vec![5, 9] });
    let limit = host.max_datagram_packet();
    assert!(limit >= 1100, "datagram room {limit}");
    assert!(matches!(host.send(ChannelClass::Datagram, &vec![0u8; limit + 1]), Err(LinkError::TooLarge { .. })));

    // Video: header and access unit arrive as one packet of class Video.
    let unit = frame_bytes(0, 40_000);
    let seq = host.send_frame(FRAME_FLAG_KEYFRAME, 7, 123_456_789, &unit).unwrap();
    assert_eq!(seq, 0);
    let received = next(device).await;
    assert_eq!(received.class, ChannelClass::Video);
    let (header, data) = split_frame(&received.data);
    assert_eq!((header.flags, header.epoch, header.frame_seq, header.capture_ts_100ns, header.len), (1, 7, 0, 123_456_789, 40_000));
    assert_eq!(data, unit.as_slice());

    // Sending the receive-only classes is refused.
    assert!(matches!(host.send(ChannelClass::Video, &[1]), Err(LinkError::Invalid(_))));
    assert!(matches!(host.send(ChannelClass::Event, &[1]), Err(LinkError::Invalid(_))));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn raw_control_mode_passes_the_bytes_of_stream_0_untouched() {
    let raw = LinkConfig { control: ControlFraming::Raw, ..Default::default() };
    let pair = connect(raw).await;
    assert_eq!(pair.device.info().hello_version, 0, "the link read no hello line");

    // The caller speaks hello and framing itself, as over TCP.
    let mut expected = b"KELOCUBE_MIRR_004\0".to_vec();
    pair.host.send(ChannelClass::Control, &expected).unwrap();
    let chunk = [0u8, 6, 0, 2, 0, 0, 0, 17, 5];
    pair.host.send(ChannelClass::Control, &chunk).unwrap();
    expected.extend_from_slice(&chunk);

    let mut got = Vec::new();
    while got.len() < expected.len() {
        got.extend(next_of(&pair.device, ChannelClass::Control).await);
    }
    assert_eq!(got, expected);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_input_channel_is_not_held_up_by_bulk_or_video() {
    // A narrow link: bulk and video queue up, input must still be quick.
    let narrow = Impairment { rate_bps: 4_000_000, delay_us: 2_000, max_queue_us: 300_000, ..Default::default() };
    let (pair, _proxy) = connect_via(LinkConfig::default(), Some((narrow, narrow))).await;
    // 1.5 MB of bulk from the device takes about 3 s at 4 Mbit/s.
    pair.device.send(ChannelClass::Bulk, &vec![21u8; 1_500_000]).unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let started = Instant::now();
    pair.device.send(ChannelClass::Input, &[8, 42]).unwrap();
    let mut input_after = None;
    let mut bulk_after = None;
    while input_after.is_none() || bulk_after.is_none() {
        let received = next(&pair.host).await;
        match received.class {
            ChannelClass::Input => input_after = Some(started.elapsed()),
            ChannelClass::Bulk => bulk_after = Some(started.elapsed()),
            _ => {}
        }
    }
    let (input_after, bulk_after) = (input_after.unwrap(), bulk_after.unwrap());
    assert!(input_after < Duration::from_millis(500), "input took {input_after:?}");
    assert!(bulk_after > input_after + Duration::from_millis(500), "bulk {bulk_after:?}, input {input_after:?}");
}

// ---------------------------------------------------------------------------
// Video
// ---------------------------------------------------------------------------

fn lossy(loss: f64) -> Impairment {
    Impairment { loss, delay_us: 2_000, jitter_us: 1_000, ..Default::default() }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stream_mode_delivers_every_frame_in_order_under_loss() {
    let (pair, proxy) = connect_via(LinkConfig::default(), Some((lossy(0.05), lossy(0.05)))).await;
    let frames = 200u32;
    let size = |seq: u32| if seq.is_multiple_of(50) { 150_000 } else { 6_000 + (seq as usize * 131) % 9_000 };

    let sender = pair.host.clone();
    let sending = tokio::spawn(async move {
        for seq in 0..frames {
            let flags = if seq.is_multiple_of(50) { FRAME_FLAG_KEYFRAME } else { 0 };
            assert_eq!(sender.send_frame(flags, 1, u64::from(seq) * 83_333, &frame_bytes(seq, size(seq))).unwrap(), seq);
            tokio::time::sleep(Duration::from_millis(4)).await;
        }
    });

    for expected in 0..frames {
        let data = next_of(&pair.device, ChannelClass::Video).await;
        let (header, unit) = split_frame(&data);
        assert_eq!(header.frame_seq, expected, "frames arrive in sending order");
        assert_eq!(unit, frame_bytes(expected, size(expected)).as_slice(), "frame {expected} is intact");
    }
    sending.await.unwrap();

    let stats = proxy.unwrap().stats();
    assert!(stats.up_dropped > 20, "the relay dropped packets: {stats:?}");
    let feedback = pair.host.feedback();
    assert!(feedback.lost_packets > 20, "QUIC saw the loss: {feedback:?}");
    assert_eq!(feedback.frames_sent, u64::from(frames));
    let report = pair.device.receiver_report();
    assert_eq!((report.frames_delivered, report.frames_dropped), (frames, 0));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn datagram_mode_repairs_loss_with_parity_and_nack() {
    let config = LinkConfig { video_mode: VideoMode::Datagram, fec: FecLevel::Percent10, ..Default::default() };
    // 4 % loss with 10 % parity: parity covers most frames, NACK the rest.
    // The load (about 6 Mbit/s) stays below what a loss-based congestion
    // controller allows at this loss rate and round-trip time; above it
    // frames queue at the sender and no repair scheme can be in time.
    let path = Impairment { loss: 0.04, delay_us: 1_000, jitter_us: 500, ..Default::default() };
    let back = Impairment { delay_us: 1_000, ..Default::default() };
    let (pair, proxy) = connect_via(config, Some((path, back))).await;
    let frames = 300u32;
    let size = |seq: u32| if seq.is_multiple_of(60) { 40_000 } else { 5_000 + (seq as usize * 131) % 4_000 };

    let sender = pair.host.clone();
    let sending = tokio::spawn(async move {
        for seq in 0..frames {
            let flags = if seq.is_multiple_of(60) { FRAME_FLAG_KEYFRAME } else { 0 };
            sender.send_frame(flags, 1, u64::from(seq) * 83_333, &frame_bytes(seq, size(seq))).unwrap();
            tokio::time::sleep(Duration::from_millis(8)).await;
        }
    });

    let mut delivered = Vec::new();
    let mut keyframe_requests = 0;
    let deadline = Instant::now() + Duration::from_secs(20);
    while delivered.last() != Some(&(frames - 1)) && Instant::now() < deadline {
        let Ok(received) = tokio::time::timeout(Duration::from_secs(2), pair.device.recv()).await else { break };
        let received = received.unwrap();
        match received.class {
            ChannelClass::Video => {
                let (header, unit) = split_frame(&received.data);
                assert_eq!(unit, frame_bytes(header.frame_seq, size(header.frame_seq)).as_slice(), "frame {} is intact", header.frame_seq);
                assert!(delivered.last().is_none_or(|last| header.frame_seq > *last), "in order");
                delivered.push(header.frame_seq);
            }
            ChannelClass::Event if received.data == [event::KEYFRAME_NEEDED] => keyframe_requests += 1,
            _ => {}
        }
    }
    sending.await.unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;

    let dropped_by_relay = proxy.unwrap().stats().up_dropped;
    let report = pair.device.receiver_report();
    let feedback = pair.host.feedback();
    println!(
        "datagram mode: relay dropped {dropped_by_relay} packets; delivered {} of {frames}; fec_recovered {}; nacks {}; retransmits {}; \
         fec_sent {}; keyframe requests {keyframe_requests}",
        delivered.len(),
        report.fec_recovered,
        report.nacks_sent,
        feedback.retransmits,
        feedback.fec_sent
    );
    println!("{feedback:?}\n{report:?}");
    assert!(dropped_by_relay > 40, "the relay really dropped packets");
    assert!(report.fec_recovered > 20, "parity rebuilt fragments");
    assert!(report.nacks_sent > 0 && feedback.retransmits > 0, "NACK repaired what parity could not");
    assert!(feedback.fec_sent > 300);
    assert_eq!(delivered.len(), frames as usize, "every frame was repaired in time");
    assert_eq!(keyframe_requests, 0);
    // The sender learns of the repairs through the receiver report.
    assert!(feedback.fec_recovered > 20 && feedback.report_age_ms < 1_000, "{feedback:?}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn datagram_mode_asks_for_a_keyframe_when_a_frame_cannot_be_completed() {
    let config = LinkConfig { video_mode: VideoMode::Datagram, fec: FecLevel::Off, frame_deadline_ms: 60, ..Default::default() };
    let (pair, proxy) = connect_via(config, Some((Impairment::default(), Impairment::default()))).await;
    let proxy = proxy.unwrap();

    pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(0, 20_000)).unwrap();
    assert_eq!(split_frame(&next_of(&pair.device, ChannelClass::Video).await).0.frame_seq, 0);

    // Frame 1 disappears whole, and so does every repair attempt for it.
    proxy.set_blackout(true);
    pair.host.send_frame(0, 1, 0, &frame_bytes(1, 20_000)).unwrap();
    tokio::time::sleep(Duration::from_millis(150)).await;
    proxy.set_blackout(false);

    // Frame 2 arrives but depends on frame 1: it must not be delivered,
    // and the application is told to ask for a keyframe.
    pair.host.send_frame(0, 1, 0, &frame_bytes(2, 20_000)).unwrap();
    let received = next(&pair.device).await;
    assert_eq!(received, Received { class: ChannelClass::Event, data: vec![event::KEYFRAME_NEEDED] });

    // The keyframe resumes delivery.
    pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(3, 20_000)).unwrap();
    let data = next_of(&pair.device, ChannelClass::Video).await;
    assert_eq!(split_frame(&data).0.frame_seq, 3);
    let report = pair.device.receiver_report();
    assert_eq!(report.frames_delivered, 2);
    assert_eq!(report.frames_dropped, 2, "frame 1 and the frame that needed it");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn stale_frames_are_cancelled_and_a_keyframe_takes_over() {
    // 2 Mbit/s: thirty 40 kB frames are five seconds of backlog.
    let narrow = Impairment { rate_bps: 2_000_000, delay_us: 1_000, max_queue_us: 150_000, ..Default::default() };
    let (pair, _proxy) = connect_via(LinkConfig::default(), Some((narrow, Impairment::default()))).await;

    pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(0, 2_000)).unwrap();
    for seq in 1..=30u32 {
        pair.host.send_frame(0, 1, 0, &frame_bytes(seq, 40_000)).unwrap();
    }
    tokio::time::sleep(Duration::from_millis(600)).await;
    let feedback = pair.host.feedback();
    assert!(feedback.send_backlog_ms > 250, "backlog is visible: {} ms", feedback.send_backlog_ms);
    assert!(ud_link::should_skip_capture(feedback.send_backlog_ms, 16.7));
    assert!(ud_link::should_flush_to_keyframe(feedback.send_backlog_ms));
    assert!(feedback.send_backlog_bytes > 500_000);

    let cancelled = pair.host.cancel_stale_frames();
    assert!(cancelled >= 20, "cancelled {cancelled}");
    let keyframe = pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(31, 3_000)).unwrap();
    assert_eq!(keyframe, 31);
    let cancelled_at = Instant::now();

    // The device sees a prefix of the old frames, then the keyframe, and
    // the keyframe arrives long before the cancelled backlog would have.
    let mut seen = Vec::new();
    loop {
        let received = next(&pair.device).await;
        if received.class != ChannelClass::Video {
            continue;
        }
        let (header, unit) = split_frame(&received.data);
        assert_eq!(unit, frame_bytes(header.frame_seq, header.len as usize).as_slice());
        seen.push(header.frame_seq);
        if header.frame_seq == 31 {
            break;
        }
    }
    let took = cancelled_at.elapsed();
    assert!(took < Duration::from_millis(1_500), "the keyframe took {took:?}");
    let prefix = &seen[..seen.len() - 1];
    assert!(prefix.len() < 12, "most of the backlog never arrived: {seen:?}");
    assert!(prefix.iter().enumerate().all(|(i, seq)| *seq == i as u32), "what did arrive was in order: {seen:?}");

    tokio::time::sleep(Duration::from_millis(200)).await;
    let feedback = pair.host.feedback();
    assert_eq!(feedback.frames_cancelled, u64::from(cancelled));
    assert!(feedback.send_backlog_ms < 50, "backlog gone: {} ms", feedback.send_backlog_ms);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn send_frame_pushes_back_when_too_many_frames_are_in_flight() {
    let config = LinkConfig { max_inflight_frames: 8, ..Default::default() };
    let narrow = Impairment { rate_bps: 500_000, ..Default::default() };
    let (pair, _proxy) = connect_via(config, Some((narrow, Impairment::default()))).await;
    let mut accepted = 0;
    let mut refused = false;
    for seq in 0..20u32 {
        match pair.host.send_frame(if seq == 0 { FRAME_FLAG_KEYFRAME } else { 0 }, 1, 0, &frame_bytes(seq, 30_000)) {
            Ok(_) => accepted += 1,
            Err(LinkError::WouldBlock) => refused = true,
            Err(other) => panic!("{other}"),
        }
    }
    assert_eq!(accepted, 8);
    assert!(refused);
    assert!(matches!(pair.host.send_frame(0, 1, 0, &vec![0u8; 17 << 20]), Err(LinkError::TooLarge { .. })));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_video_mode_and_parity_can_change_on_a_live_link() {
    let pair = connect(LinkConfig::default()).await;
    pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(0, 30_000)).unwrap();
    pair.host.set_video_mode(VideoMode::Datagram);
    pair.host.set_fec(FecLevel::Percent20);
    // A keyframe after the switch, as the README asks.
    pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(1, 30_000)).unwrap();
    pair.host.send_frame(0, 1, 0, &frame_bytes(2, 30_000)).unwrap();
    // A keyframe does not wait for the frames before it, so the datagram
    // frames are taken first: a keyframe on a stream could overtake them.
    for expected in 0..4u32 {
        if expected == 3 {
            pair.host.set_video_mode(VideoMode::Stream);
            pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(3, 30_000)).unwrap();
        }
        let data = next_of(&pair.device, ChannelClass::Video).await;
        let (header, unit) = split_frame(&data);
        assert_eq!(header.frame_seq, expected);
        assert_eq!(unit, frame_bytes(expected, 30_000).as_slice());
    }
    assert!(pair.host.feedback().fec_sent > 0);
}

// ---------------------------------------------------------------------------
// Liveness, redial, busy
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn keep_alive_holds_an_idle_link_open_past_the_idle_timeout() {
    assert_eq!((LinkConfig::default().keep_alive_ms, LinkConfig::default().idle_timeout_ms), (1_000, 5_000));
    let pair = connect(LinkConfig::default()).await;
    // Nothing is sent by the application for longer than the idle timeout.
    tokio::time::sleep(Duration::from_millis(6_500)).await;
    assert!(!pair.host.is_closed() && !pair.device.is_closed());
    pair.device.send(ChannelClass::Input, &[8, 1]).unwrap();
    assert_eq!(next_of(&pair.host, ChannelClass::Input).await, vec![8, 1]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_dead_path_closes_both_ends_after_the_idle_timeout() {
    let config = LinkConfig { keep_alive_ms: 300, idle_timeout_ms: 1_500, ..Default::default() };
    let (pair, proxy) = connect_via(config, Some((Impairment::default(), Impairment::default()))).await;
    let proxy = proxy.unwrap();
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert!(!pair.host.is_closed());

    proxy.set_blackout(true);
    let started = Instant::now();
    let host_error = tokio::time::timeout(Duration::from_secs(5), pair.host.recv()).await.expect("the host noticed").unwrap_err();
    let host_took = started.elapsed();
    let device_error = tokio::time::timeout(Duration::from_secs(5), pair.device.recv()).await.expect("the device noticed").unwrap_err();
    assert_eq!(host_error, LinkError::Closed { code: None, reason: "idle timeout".into() });
    assert_eq!(device_error, LinkError::Closed { code: None, reason: "idle timeout".into() });
    assert!(host_took >= Duration::from_millis(1_000) && host_took < Duration::from_millis(2_500), "closed after {host_took:?}");
    assert!(pair.host.is_closed() && pair.device.is_closed());
    assert!(matches!(pair.host.send(ChannelClass::Control, &[1]), Err(LinkError::Closed { .. })));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn an_ordinary_close_carries_its_code_to_the_peer() {
    let pair = connect(LinkConfig::default()).await;
    pair.host.close(close_code::NORMAL, "session over");
    let error = tokio::time::timeout(Duration::from_secs(2), pair.device.recv()).await.unwrap().unwrap_err();
    assert_eq!(error, LinkError::Closed { code: Some(close_code::NORMAL), reason: "session over".into() });
    assert_eq!(pair.host.close_reason(), Some(LinkError::Closed { code: Some(close_code::NORMAL), reason: "session over".into() }));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_device_that_changed_address_is_reached_again_by_redial() {
    let device_identity = Identity::generate().unwrap();
    let known = peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]);
    let config = LinkConfig { keep_alive_ms: 200, idle_timeout_ms: 1_000, ..Default::default() };

    // The device at its first address, reached through a relay so the path
    // can be cut without either side being told.
    let first = listen(&device_identity, config.clone(), known.clone());
    let proxy = LossyProxy::start(first.local_addr().unwrap(), Impairment::default(), Impairment::default(), 1).unwrap();
    let old_addr = proxy.local_addr();
    let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, config.clone());
    let trust = PeerTrust { pair_key: Some(PAIR_KEY), pinned_spki: Some(device_identity.fingerprint()) };
    let link = dialer.dial(&target(old_addr, trust.clone()), DIAL).await.unwrap();
    let old_device_link = first.accept().await.unwrap();
    link.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(0, 10_000)).unwrap();
    next_of(&old_device_link, ChannelClass::Video).await;

    // The device moves: the old path goes dark, the same device (same
    // identity, same id) listens somewhere else.
    proxy.set_blackout(true);
    let cut_at = Instant::now();
    let second = listen(&device_identity, config.clone(), known);
    let new_addr = second.local_addr().unwrap();

    // The host notices by silence, then redials: the old address first
    // (as remembered), the new one from discovery second.
    let error = tokio::time::timeout(Duration::from_secs(3), link.recv()).await.expect("the host noticed").unwrap_err();
    assert!(matches!(error, LinkError::Closed { code: None, .. }));
    let noticed_after = cut_at.elapsed();
    let redial_started = Instant::now();
    let (link, answered) = dialer.dial_any(&[old_addr, new_addr], &target(old_addr, trust), Duration::from_millis(500)).await.unwrap();
    let redial_took = redial_started.elapsed();
    assert_eq!(answered, new_addr);
    assert!(link.info().paired && link.info().pinned, "the same device, proven again");
    println!("address change: silence noticed after {noticed_after:?}, redial took {redial_took:?}");
    assert!(redial_took < Duration::from_millis(1_000), "one failed attempt of 500 ms and one handshake: {redial_took:?}");

    // Video resumes with a keyframe on the new link; numbering restarts.
    let device_link = second.accept().await.unwrap();
    assert_eq!(link.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(0, 10_000)).unwrap(), 0);
    assert_eq!(split_frame(&next_of(&device_link, ChannelClass::Video).await).0.frame_seq, 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_same_host_dialing_again_replaces_its_old_link() {
    // The host moved to another address and dials before the device has
    // noticed that the old path is dead.
    let listener = listen(&Identity::generate().unwrap(), LinkConfig::default(), peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]));
    let addr = listener.local_addr().unwrap();
    let host_identity = Identity::generate().unwrap();
    let old_dialer = dialer(&host_identity, HOST_ID, LinkConfig::default());
    let _old_host = old_dialer.dial(&target(addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    let old_device = listener.accept().await.unwrap();

    let new_dialer = dialer(&host_identity, HOST_ID, LinkConfig::default());
    let new_host = new_dialer.dial(&target(addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    let new_device = listener.accept().await.unwrap();

    let error = tokio::time::timeout(Duration::from_secs(2), old_device.recv()).await.unwrap().unwrap_err();
    assert!(matches!(error, LinkError::Closed { .. }), "{error:?}");
    assert!(old_device.is_closed());
    new_host.send(ChannelClass::Control, &[1, 2]).unwrap();
    assert_eq!(next_of(&new_device, ChannelClass::Control).await, vec![1, 2]);
    assert!(listener.take_rejections().is_empty());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_second_host_is_refused_as_busy_and_the_first_is_not_disturbed() {
    let listener = listen(
        &Identity::generate().unwrap(),
        LinkConfig::default(),
        peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY)), (OTHER_HOST_ID, PeerTrust::paired([0x33; 32]))]),
    );
    let addr = listener.local_addr().unwrap();
    let first_dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
    let first = first_dialer.dial(&target(addr, PeerTrust::paired(PAIR_KEY)), DIAL).await.unwrap();
    let device = listener.accept().await.unwrap();

    // Another paired host, and an unpaired one claiming the first host's
    // id: both are busy-refused.
    let second_dialer = dialer(&Identity::generate().unwrap(), OTHER_HOST_ID, LinkConfig::default());
    let error = second_dialer.dial(&target(addr, PeerTrust::paired([0x33; 32])), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::Busy);
    let third_dialer = dialer(&Identity::generate().unwrap(), "11111111111111111111111111111111", LinkConfig::default());
    let error = third_dialer.dial(&target(addr, PeerTrust::unpaired()), DIAL).await.unwrap_err();
    assert_eq!(error, LinkError::Busy);

    tokio::time::sleep(Duration::from_millis(100)).await;
    let rejections = listener.take_rejections();
    assert_eq!(rejections.iter().map(|r| r.reason.clone()).collect::<Vec<_>>(), vec![LinkError::Busy, LinkError::Busy]);
    assert_eq!(rejections[0].peer_id, OTHER_HOST_ID);

    first.send(ChannelClass::Control, &[9]).unwrap();
    assert_eq!(next_of(&device, ChannelClass::Control).await, vec![9]);

    // Once the first host leaves, the second gets in.
    first.close(close_code::NORMAL, "bye");
    tokio::time::sleep(Duration::from_millis(200)).await;
    let second = second_dialer.dial(&target(addr, PeerTrust::paired([0x33; 32])), DIAL).await.unwrap();
    assert!(second.info().paired);
}

// ---------------------------------------------------------------------------
// Feedback, MTU, blocking facade
// ---------------------------------------------------------------------------

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn feedback_reports_rtt_window_mtu_and_the_receivers_view() {
    let delayed = Impairment { delay_us: 10_000, ..Default::default() };
    let (pair, _proxy) = connect_via(LinkConfig::default(), Some((delayed, delayed))).await;
    for seq in 0..60u32 {
        pair.host.send_frame(if seq == 0 { FRAME_FLAG_KEYFRAME } else { 0 }, 1, 0, &frame_bytes(seq, 8_000)).unwrap();
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pair.device.report_decoder(3, 5);
    for _ in 0..60 {
        next_of(&pair.device, ChannelClass::Video).await;
    }
    tokio::time::sleep(Duration::from_millis(400)).await;

    let feedback = pair.host.feedback();
    println!("{feedback:?}");
    assert!((18_000..40_000).contains(&feedback.rtt_us), "RTT near 2 x 10 ms: {}", feedback.rtt_us);
    assert!(feedback.cwnd_bytes >= 12_000);
    assert!(feedback.path_mtu >= 1200);
    assert!(feedback.max_datagram >= 1100);
    assert_eq!(feedback.loss_ratio, 0.0);
    assert_eq!(feedback.frames_sent, 60);
    assert_eq!(feedback.video_bytes_sent, 60 * 8_000);
    assert_eq!(feedback.frames_delivered, 60);
    assert_eq!((feedback.decoder_queue, feedback.late_frames), (3, 5));
    assert!(feedback.report_age_ms < 500);
    assert_eq!(feedback.send_backlog_ms, 0, "everything was delivered");
    assert_eq!(ud_link::LinkFeedback::ENCODED_LEN, feedback.encode().len());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn the_mtu_cap_limits_the_path_mtu() {
    let capped = LinkConfig { mtu_cap: 1200, ..Default::default() };
    let pair = connect(capped).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(pair.host.feedback().path_mtu, 1200);

    let bounded = LinkConfig { mtu_cap: 1350, ..Default::default() };
    let pair = connect(bounded).await;
    for seq in 0..20u32 {
        pair.host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(seq, 20_000)).unwrap();
    }
    tokio::time::sleep(Duration::from_millis(1_500)).await;
    let mtu = pair.host.feedback().path_mtu;
    assert!((1200..=1350).contains(&mtu), "path MTU {mtu}");

    assert!(matches!(
        Listener::bind(ListenerConfig {
            bind: loopback(),
            device_id: DEVICE_ID.into(),
            identity: Identity::generate().unwrap(),
            link: LinkConfig { mtu_cap: 900, ..Default::default() },
            peers: Arc::new(NoPeers),
        }),
        Err(LinkError::Invalid(_))
    ));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn every_congestion_controller_carries_video() {
    for congestion in [ud_link::CongestionControl::Cubic, ud_link::CongestionControl::NewReno, ud_link::CongestionControl::Bbr] {
        let pair = connect(LinkConfig { congestion, ..Default::default() }).await;
        for seq in 0..10u32 {
            pair.host.send_frame(if seq == 0 { FRAME_FLAG_KEYFRAME } else { 0 }, 1, 0, &frame_bytes(seq, 50_000)).unwrap();
        }
        for seq in 0..10u32 {
            assert_eq!(split_frame(&next_of(&pair.device, ChannelClass::Video).await).0.frame_seq, seq, "{congestion:?}");
        }
    }
}

/// The blocking facade and the numeric handles, from plain threads, the way
/// the host's worker threads and a JNI wrapper use them.
#[test]
fn blocking_facade_and_handles_work_from_plain_threads() {
    use ud_link::blocking::handle;

    let listener = handle::open_listener(ListenerConfig {
        bind: loopback(),
        device_id: DEVICE_ID.into(),
        identity: Identity::generate().unwrap(),
        link: LinkConfig::default(),
        peers: peers(&[(HOST_ID, PeerTrust::paired(PAIR_KEY))]),
    })
    .unwrap();
    let addr = handle::listener(listener).unwrap().local_addr().unwrap();
    assert_eq!(handle::accept(listener, 50).unwrap_err(), LinkError::Timeout);

    let dialer =
        handle::open_dialer(DialerConfig { bind: loopback(), host_id: HOST_ID.into(), identity: Identity::generate().unwrap(), link: LinkConfig::default() })
            .unwrap();

    let device_thread = std::thread::spawn(move || {
        let link = handle::accept(listener, 5_000).unwrap();
        let device = handle::link(link).unwrap();
        // Receive a control packet and a frame, answer with input.
        let mut got = Vec::new();
        while got.len() < 2 {
            if let Some(received) = device.recv(2_000).unwrap() {
                got.push(received);
            }
        }
        device.send(ChannelClass::Input, &[8, 1]).unwrap();
        (link, got)
    });

    let host_link = handle::dial(dialer, &target(addr, PeerTrust::paired(PAIR_KEY)), 5_000).unwrap();
    let host = handle::link(host_link).unwrap();
    assert!(host.info().paired);
    host.send(ChannelClass::Control, &[1, 2, 3]).unwrap();
    host.send_frame(FRAME_FLAG_KEYFRAME, 1, 0, &frame_bytes(0, 5_000)).unwrap();
    let (device_link, got) = device_thread.join().unwrap();
    assert!(got.iter().any(|r| r.class == ChannelClass::Control && r.data == [1, 2, 3]));
    assert!(got.iter().any(|r| r.class == ChannelClass::Video && r.data.len() == FRAME_HEADER_LEN + 5_000));
    assert_eq!(host.recv(2_000).unwrap(), Some(Received { class: ChannelClass::Input, data: vec![8, 1] }));
    assert_eq!(host.recv(30).unwrap(), None, "a timeout is not an error");

    // Closing by handle ends the link for the other side.
    assert!(handle::close(host_link));
    assert!(handle::link(host_link).is_none());
    assert!(!handle::close(host_link));
    let device = handle::link(device_link).unwrap();
    let error = loop {
        match device.recv(2_000) {
            Ok(Some(_)) => continue,
            Ok(None) => panic!("the device did not see the close"),
            Err(error) => break error,
        }
    };
    assert!(matches!(error, LinkError::Closed { code: Some(0), .. }), "{error:?}");
    assert!(handle::close(device_link) && handle::close(dialer) && handle::close(listener));
}

/// The identity is created once through the caller's storage and reused.
#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn a_stored_identity_keeps_its_fingerprint_across_restarts() {
    struct FileLike(std::sync::Mutex<Option<Vec<u8>>>);
    impl ud_link::IdentityStore for FileLike {
        fn load(&self) -> Option<Vec<u8>> {
            self.0.lock().unwrap().clone()
        }
        fn save(&self, blob: &[u8]) -> Result<(), String> {
            *self.0.lock().unwrap() = Some(blob.to_vec());
            Ok(())
        }
    }
    let store = FileLike(std::sync::Mutex::new(None));
    let mut seen = Vec::new();
    for _ in 0..2 {
        // "Restart": load the identity again and listen with it.
        let identity = Identity::load_or_create(&store).unwrap();
        let listener = listen(&identity, LinkConfig::default(), Arc::new(NoPeers));
        let dialer = dialer(&Identity::generate().unwrap(), HOST_ID, LinkConfig::default());
        let link = dialer.dial(&target(listener.local_addr().unwrap(), PeerTrust::unpaired()), DIAL).await.unwrap();
        seen.push(link.info().peer_fingerprint);
    }
    assert_eq!(seen[0], seen[1]);
}
