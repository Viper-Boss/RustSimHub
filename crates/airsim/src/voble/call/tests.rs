// SPDX-License-Identifier: AGPL-3.0-only

use super::*;

const NOW: i64 = 1_700_000_000_500;
// Generated independently with Python hashlib/hmac and openssl EVP AES-GCM.
const IPHONE_CONTROL: &str = include_str!("../../../tests/data/voble-control.hex");
const IPHONE_AUDIO: &str = include_str!("../../../tests/data/voble-microphone.hex");

fn decode_hex(data: &str) -> Vec<u8> {
    let data = data.trim();
    (0..data.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&data[i..i + 2], 16).unwrap())
        .collect()
}

fn channel() -> Channel {
    Channel::new(&std::array::from_fn(|i| i as u8))
}

#[test]
fn iphone_control_envelope_authenticates_before_it_spends_a_nonce() {
    let mut channel = channel();
    let raw = decode_hex(IPHONE_CONTROL);
    let mut tampered = raw.clone();
    *tampered.last_mut().unwrap() ^= 1;
    assert!(matches!(
        channel.request(&tampered, NOW),
        Err(Error::Confirmation)
    ));
    assert!(!channel.established());
    assert!(matches!(
        channel.request(&raw, NOW + 30_001),
        Err(Error::Confirmation)
    ));
    let command = channel.request(&raw, NOW).unwrap();
    assert!(channel.established());
    assert_eq!(command.name, "start_media");
    assert_eq!(command.target.generation, 5);
    assert_eq!(command.target.call, "call-test");
    assert!(matches!(
        channel.request(&raw, NOW),
        Err(Error::Confirmation)
    ));
}

#[test]
fn encrypted_iphone_microphone_and_gateway_speaker_use_separate_crypto_directions() {
    let mut channel = channel();
    let command = channel.request(&decode_hex(IPHONE_CONTROL), NOW).unwrap();
    let mut media = channel.media(&command.target).unwrap();
    let wire = decode_hex(IPHONE_AUDIO);
    let now = Instant::now();
    let mut corrupted = wire.clone();
    *corrupted.last_mut().unwrap() ^= 1;
    assert!(matches!(
        media.uplink(&corrupted, now),
        Err(Error::Confirmation)
    ));
    let output = media.uplink(&wire, now).unwrap().unwrap();
    let samples: Vec<_> = output
        .as_chunks::<2>()
        .0
        .iter()
        .take(4)
        .map(|p| i16::from_le_bytes([p[0], p[1]]))
        .collect();
    assert_eq!(samples, [988, -988, 988, -988]);
    assert!(media.uplink(&wire, now).is_err());
    let frames = media.downlink(&output, 100).unwrap();
    assert_eq!(frames.len(), 3);
    assert!(frames.iter().all(|f| f.len() <= 100));
    let sealed: Vec<u8> = frames
        .iter()
        .flat_map(|f| f[AUDIO_HEADER..].iter().copied())
        .collect();
    let packet = Packet {
        flags: 0,
        stream: 2,
        seq: 0,
        stamp: 0,
        count: 3,
    };
    let plaintext = media
        .cipher
        .decrypt(
            Nonce::from_slice(&packet.nonce(2)),
            Payload {
                msg: &sealed,
                aad: &packet.aad(2),
            },
        )
        .unwrap();
    assert_eq!(plaintext, [0xce, 0x4e].repeat(80));
    assert!(media
        .cipher
        .decrypt(
            Nonce::from_slice(&packet.nonce(1)),
            Payload {
                msg: &sealed,
                aad: &packet.aad(1)
            }
        )
        .is_err());
}

#[test]
fn pairing_and_control_fragment_envelopes_do_not_interchange() {
    let now = Instant::now();
    let body = decode_hex(IPHONE_CONTROL);
    let nested = super::super::fragment_control(&body, 5, 20).unwrap();
    let mut pairing = super::super::Fragments::default();
    assert!(pairing.push(&nested[0], now).is_err());
    let mut control = super::super::Fragments::control();
    for outer in &nested[..nested.len() - 1] {
        assert!(control.push(outer, now).unwrap().is_none());
    }
    assert_eq!(
        control.push(nested.last().unwrap(), now).unwrap(),
        Some(body)
    );
}

#[test]
fn packet_nonce_encodes_direction_stream_stamp_and_seq() {
    let packet = Packet {
        flags: 0,
        stream: 7,
        seq: 0x0102_0304,
        stamp: 0x0506_0708,
        count: 1,
    };
    let nonce = packet.nonce(2);
    assert_eq!(
        nonce,
        [2, 7, 0, 0, 0x05, 0x06, 0x07, 0x08, 0x01, 0x02, 0x03, 0x04]
    );
    assert_ne!(nonce, packet.nonce(1));
    assert_ne!(
        nonce,
        Packet {
            seq: 0x0102_0305,
            ..packet
        }
        .nonce(2)
    );
}

fn single_frame_uplink(media: &Media, seq: u32, stamp: u32, law_byte: u8) -> Vec<u8> {
    let packet = Packet {
        flags: 0,
        stream: 1,
        seq,
        stamp,
        count: 1,
    };
    let law = [law_byte; SAMPLES];
    let sealed = media
        .cipher
        .encrypt(
            Nonce::from_slice(&packet.nonce(1)),
            Payload {
                msg: &law,
                aad: &packet.aad(1),
            },
        )
        .unwrap();
    let mut bytes = vec![0xa5, 0x5a, 1, 1, packet.flags, 1, packet.stream];
    bytes.extend_from_slice(&packet.seq.to_be_bytes());
    bytes.extend_from_slice(&packet.stamp.to_be_bytes());
    bytes.extend_from_slice(&[0, packet.count, sealed.len() as u8]);
    bytes.extend_from_slice(&sealed);
    bytes
}

#[test]
fn downlink_sequence_advances_monotonically_and_fails_closed_at_u32_max() {
    let mut channel = channel();
    let command = channel.request(&decode_hex(IPHONE_CONTROL), NOW).unwrap();
    let mut media = channel.media(&command.target).unwrap();
    let pcm = [0x42u8; PCM_BYTES];

    let first = media.downlink(&pcm, 100).unwrap();
    let second = media.downlink(&pcm, 100).unwrap();
    assert_eq!(first[0][6], 2);
    assert_eq!(u32::from_be_bytes(first[0][7..11].try_into().unwrap()), 0);
    assert_eq!(u32::from_be_bytes(first[0][11..15].try_into().unwrap()), 0);
    assert_eq!(u32::from_be_bytes(second[0][7..11].try_into().unwrap()), 1);
    assert_eq!(
        u32::from_be_bytes(second[0][11..15].try_into().unwrap()),
        SAMPLES as u32
    );
    assert_ne!(first, second);

    media.sequence = u32::MAX - 1;
    let last = media.downlink(&pcm, 100).unwrap();
    assert_eq!(
        u32::from_be_bytes(last[0][7..11].try_into().unwrap()),
        u32::MAX - 1
    );
    assert_eq!(media.sequence, u32::MAX);
    assert!(matches!(media.downlink(&pcm, 100), Err(Error::Closed)));
    assert_eq!(media.sequence, u32::MAX);
}

#[test]
fn uplink_rejects_replay_wrong_direction_and_wrap_after_u32_max() {
    let mut channel = channel();
    let command = channel.request(&decode_hex(IPHONE_CONTROL), NOW).unwrap();
    let mut media = channel.media(&command.target).unwrap();
    let now = Instant::now();

    let mut downlink = media.downlink(&[0x11u8; PCM_BYTES], 300).unwrap();
    assert_eq!(downlink.len(), 1);
    assert!(matches!(
        media.uplink(&downlink[0], now),
        Err(Error::Invalid)
    ));
    downlink[0][6] = 1;
    assert!(matches!(
        media.uplink(&downlink[0], now),
        Err(Error::Confirmation)
    ));

    let pkt10 = single_frame_uplink(&media, 10, 1600, 0x55);
    assert!(media.uplink(&pkt10, now).unwrap().is_some());
    assert_eq!(media.rx, Some(10));
    assert!(matches!(media.uplink(&pkt10, now), Err(Error::Invalid)));

    let pkt9 = single_frame_uplink(&media, 9, 1440, 0x55);
    assert!(matches!(media.uplink(&pkt9, now), Err(Error::Invalid)));

    let pkt_max = single_frame_uplink(&media, u32::MAX, 0, 0x7f);
    assert!(media.uplink(&pkt_max, now).unwrap().is_some());
    assert_eq!(media.rx, Some(u32::MAX));

    let pkt_wrap = single_frame_uplink(&media, 0, 0, 0x7f);
    assert!(matches!(media.uplink(&pkt_wrap, now), Err(Error::Invalid)));
    assert!(matches!(media.uplink(&pkt_max, now), Err(Error::Invalid)));
}

#[test]
fn channel_requires_establishment_pins_session_and_derives_distinct_media_keys() {
    fn control_nonce() -> [u8; 12] {
        let mut nonce = [0; 12];
        getrandom::fill(&mut nonce).unwrap();
        nonce
    }

    let root: Key = Zeroizing::new(std::array::from_fn(|i| i as u8));
    let session_a = [0x11u8; 16];
    let session_b = [0x22u8; 16];
    let target = Target {
        call: "call-a".into(),
        generation: 5,
    };
    let mut chan_a = Channel::new(&root);
    assert!(!chan_a.established());
    assert!(matches!(chan_a.media(&target), Err(Error::Confirmation)));

    let env_a1 = encode(
        &root,
        &session_a,
        "start_media",
        &target,
        serde_json::json!({"timestamp_ms": NOW}),
        NOW,
        &control_nonce(),
    )
    .unwrap();
    let env_b = encode(
        &root,
        &session_b,
        "hangup",
        &target,
        serde_json::json!({"timestamp_ms": NOW}),
        NOW,
        &control_nonce(),
    )
    .unwrap();
    let env_a2 = encode(
        &root,
        &session_a,
        "hangup",
        &target,
        serde_json::json!({"timestamp_ms": NOW}),
        NOW,
        &control_nonce(),
    )
    .unwrap();

    assert_eq!(chan_a.request(&env_a1, NOW).unwrap().name, "start_media");
    assert!(chan_a.established());
    assert!(matches!(
        chan_a.request(&env_b, NOW),
        Err(Error::Confirmation)
    ));
    assert!(matches!(
        chan_a.request(&env_a1, NOW),
        Err(Error::Confirmation)
    ));
    assert_eq!(chan_a.request(&env_a2, NOW).unwrap().name, "hangup");

    let mut chan_b = Channel::new(&root);
    chan_b.request(&env_b, NOW).unwrap();
    let other_root: Key = Zeroizing::new([0x5au8; 32]);
    let mut chan_other_root = Channel::new(&other_root);
    let env_other_root = encode(
        &other_root,
        &session_a,
        "start_media",
        &target,
        serde_json::json!({"timestamp_ms": NOW}),
        NOW,
        &control_nonce(),
    )
    .unwrap();
    chan_other_root.request(&env_other_root, NOW).unwrap();

    let mut base_media = chan_a.media(&target).unwrap();
    let frame = base_media
        .downlink(&[0x33u8; PCM_BYTES], 300)
        .unwrap()
        .remove(0);
    let packet = Packet {
        flags: 0,
        stream: 2,
        seq: 0,
        stamp: 0,
        count: 1,
    };

    let decrypt = |media: &Media| {
        media.cipher.decrypt(
            Nonce::from_slice(&packet.nonce(2)),
            Payload {
                msg: &frame[AUDIO_HEADER..],
                aad: &packet.aad(2),
            },
        )
    };
    assert_eq!(decrypt(&base_media).unwrap().len(), SAMPLES);
    let others = [
        chan_a
            .media(&Target {
                call: "call-b".into(),
                generation: 5,
            })
            .unwrap(),
        chan_a
            .media(&Target {
                call: "call-a".into(),
                generation: 6,
            })
            .unwrap(),
        chan_b.media(&target).unwrap(),
        chan_other_root.media(&target).unwrap(),
    ];
    for other in &others {
        assert!(decrypt(other).is_err());
    }
}
