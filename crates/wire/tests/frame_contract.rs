// SPDX-License-Identifier: AGPL-3.0-only
//! Boundary and round-trip checks using synthetic, in-memory messages only.
use rustsimhub_wire::{parse_auth_request, read_frame, write_frame, MAX_FRAME};
use std::io::ErrorKind;

#[test]
fn frame_prefix_and_body_respect_the_same_limit() {
    for n in [0, 1, 2, 255, 256, MAX_FRAME - 1, MAX_FRAME, MAX_FRAME + 1] {
        let body = vec![b'x'; n];
        let mut frame = Vec::new();
        if !(1..=MAX_FRAME).contains(&n) {
            assert!(write_frame(&mut frame, &body).is_err());
            assert!(frame.is_empty());
            continue;
        }
        write_frame(&mut frame, &body).unwrap();
        for pos in [0, 1, 2, 3, frame.len() - 1] {
            assert_eq!(
                read_frame(&mut &frame[..pos]).unwrap_err().kind(),
                ErrorKind::UnexpectedEof
            );
        }
        write_frame(&mut frame, b"next").unwrap();
        let mut input = frame.as_slice();
        assert_eq!(read_frame(&mut input).unwrap(), body);
        assert_eq!(read_frame(&mut input).unwrap(), b"next");
        assert!(input.is_empty());
    }
    for n in [0, MAX_FRAME as u32 + 1, u32::MAX] {
        let mut input = n.to_be_bytes().to_vec();
        input.extend_from_slice(b"unused");
        let mut buf = input.as_slice();
        assert_eq!(
            read_frame(&mut buf).unwrap_err().kind(),
            ErrorKind::InvalidData
        );
        assert_eq!(buf, b"unused");
    }
}

#[test]
fn identity_envelope_rejects_truncation_encoding_and_excess_depth() {
    let message = br#"{"protocol":2,"id":"fixture","command":{"op":"identity"}}"#;
    for n in 0..message.len() {
        assert!(parse_auth_request(&message[..n]).is_err());
        let mut changed = message.to_vec();
        changed[n] = 0xff;
        assert!(parse_auth_request(&changed).is_err());
    }
    let mut padded = message.to_vec();
    padded.resize(MAX_FRAME, b' ');
    assert!(parse_auth_request(&padded).is_ok());
    padded.push(b' ');
    assert!(parse_auth_request(&padded).is_err());
    let nested = format!("{}{}{}", "[".repeat(192), "0", "]".repeat(192));
    let body = format!(r#"{{"protocol":2,"id":"fixture","command":{nested}}}"#);
    assert!(parse_auth_request(body.as_bytes()).is_err());
}
