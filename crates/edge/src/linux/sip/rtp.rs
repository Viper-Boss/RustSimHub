//! G.711 at 8 kHz, 20 ms. The authorised media worker speaks 16 kHz PCM.
use super::super::airsim::pcm::convert;
use super::*;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    sync::mpsc,
    time::timeout,
};

#[derive(Clone, Copy)]
pub(super) struct Audio {
    pub addr: SocketAddr,
    pub law: u8,
    pub event: Option<u8>,
}
impl Audio {
    pub fn offered(s: &str, peer: IpAddr) -> Option<Self> {
        let mut m = s
            .lines()
            .find_map(|l| l.strip_prefix("m=audio "))?
            .split_whitespace();
        let port = m.next()?.parse::<u16>().ok()?;
        if port < 1024
            || m.next()? != "RTP/AVP"
            || s.lines()
                .any(|l| matches!(l, "a=inactive" | "a=sendonly" | "a=recvonly"))
        {
            return None;
        }
        if s.lines()
            .filter(|l| l.starts_with("c="))
            .any(|l| l != format!("c=IN IP4 {peer}"))
        {
            return None;
        }
        let types: Vec<u8> = m.filter_map(|v| v.parse().ok()).collect();
        let law = *types.iter().find(|&&x| matches!(x, 0 | 8))?;
        let event = s.lines().find_map(|l| {
            let (n, fmt) = l.strip_prefix("a=rtpmap:")?.split_once(' ')?;
            let pt = n.parse::<u8>().ok()?;
            (fmt.eq_ignore_ascii_case("telephone-event/8000")
                && (96..128).contains(&pt)
                && types.contains(&pt))
            .then_some(pt)
        });
        Some(Self {
            addr: SocketAddr::new(peer, port),
            law,
            event,
        })
    }
}
pub(super) fn sdp(addr: SocketAddr, choice: Option<Audio>) -> String {
    let ip = addr.ip();
    let law = match choice.map(|a| a.law) {
        Some(0) => "0",
        Some(_) => "8",
        None => "8 0",
    };
    let mut fmt = law.to_owned();
    let mut map = String::new();
    if law.contains('8') {
        map += "a=rtpmap:8 PCMA/8000\r\n"
    }
    if law.contains('0') {
        map += "a=rtpmap:0 PCMU/8000\r\n"
    }
    if let Some(n) = choice.map_or(Some(101), |a| a.event) {
        fmt += &format!(" {n}");
        map += &format!("a=rtpmap:{n} telephone-event/8000\r\na=fmtp:{n} 0-15\r\n")
    }
    let id = u32::from_be_bytes(random().as_bytes()[..4].try_into().unwrap());
    format!("v=0\r\no=- {id} 1 IN IP4 {ip}\r\ns=RustSimHub\r\nc=IN IP4 {ip}\r\nt=0 0\r\nm=audio {} RTP/AVP {fmt}\r\n{map}a=ptime:20\r\na=sendrecv\r\n",addr.port())
}
fn decode(b: u8, law: u8) -> i16 {
    let x = if law == 8 { b ^ 0x55 } else { !b };
    let e = (x >> 4) & 7;
    let f = i32::from(x & 15);
    let v = if law == 8 {
        if e == 0 {
            f * 16 + 8
        } else {
            (f * 16 + 264) << (e - 1)
        }
    } else {
        ((f * 8 + 132) << e) - 132
    };
    if (x & 128 != 0) == (law == 8) {
        v as i16
    } else {
        (-v) as i16
    }
}
fn encode(sample: i16, law: u8) -> u8 {
    let mut v = i32::from(sample);
    let negative = v < 0;
    if negative {
        v = -v - i32::from(law == 8)
    }
    let mask = match (law, negative) {
        (8, true) => 0x55,
        (8, false) => 0xd5,
        (_, true) => 0x7f,
        _ => 0xff,
    };
    if law == 8 && v < 256 {
        return mask ^ (v >> 4) as u8;
    }
    if law == 0 {
        v = (v + 132).min(32767)
    }
    let e = (24 - v.leading_zeros()) as u8;
    mask ^ (e << 4) ^ (((v >> (e + 3)) & 15) as u8)
}
#[derive(Default)]
struct Receiver {
    seq: Option<u16>,
    digit: Option<u32>,
    samples: VecDeque<i16>,
}
impl Receiver {
    fn push(&mut self, packet: &[u8], audio: Audio, digits: &mpsc::Sender<char>) -> bool {
        if packet.len() < 13 || packet[0] >> 6 != 2 {
            return false;
        }
        let mut off = 12 + 4 * usize::from(packet[0] & 15);
        if packet[0] & 16 != 0 {
            if packet.len() < off + 4 {
                return false;
            }
            off += 4 + 4 * usize::from(u16::from_be_bytes([packet[off + 2], packet[off + 3]]));
        }
        let pad = if packet[0] & 32 != 0 {
            usize::from(packet[packet.len() - 1])
        } else {
            0
        };
        if packet.len() <= off + pad {
            return false;
        }
        let data = &packet[off..packet.len() - pad];
        let pt = packet[1] & 127;
        let seq = u16::from_be_bytes([packet[2], packet[3]]);
        if self
            .seq
            .is_some_and(|n| !(1..32768).contains(&seq.wrapping_sub(n)))
        {
            return false;
        }
        if pt == audio.law {
            self.samples
                .extend(data.iter().map(|b| decode(*b, audio.law)));
            while self.samples.len() > 480 {
                self.samples.drain(..160);
            }
        } else if Some(pt) == audio.event && data.len() >= 4 && data[0] < 12 {
            let stamp = u32::from_be_bytes(packet[4..8].try_into().unwrap());
            if self.digit != Some(stamp) {
                self.digit = Some(stamp);
                let _ = digits.try_send(b"0123456789*#"[data[0] as usize] as char);
            }
        } else {
            return false;
        }
        self.seq = Some(seq);
        true
    }
}
pub(super) async fn bridge(
    sock: UdpSocket,
    phone: Audio,
    media: UnixStream,
    digits: mpsc::Sender<char>,
) -> Option<()> {
    sock.connect(phone.addr).await.ok()?;
    let (mut rx, mut tx) = media.into_split();
    let up = async {
        let mut state = Receiver::default();
        let mut buf = [0; 1500];
        let mut clock = tokio::time::interval(Duration::from_millis(20));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut last = Instant::now();
        loop {
            tokio::select! {
                received=sock.recv_from(&mut buf)=>{
                    // The socket may still hold datagrams queued before the winning
                    // leg was selected. Reject media from all other ring targets.
                    let (n,source)=received.ok()?;
                    if source==phone.addr && state.push(&buf[..n],phone,&digits){
                        last=Instant::now();
                    }
                },
                _=clock.tick()=>{
                    if last.elapsed()>Duration::from_secs(30){return None}
                    let pcm:Vec<_>=(0..160).flat_map(|_|state.samples.pop_front().unwrap_or(0).to_le_bytes()).collect();
                    timeout(Duration::from_millis(100),tx.write_all(&convert(&pcm,8000,16000)?)).await.ok()?.ok()?;
                }
            }
        }
    };
    let down = async {
        let mut buf = [0; 640];
        let mut packet = [0; 172];
        packet[0] = 128;
        packet[1] = phone.law | 128;
        getrandom::fill(&mut packet[2..12]).ok()?;
        let mut seq = u16::from_be_bytes([packet[2], packet[3]]);
        let mut stamp = u32::from_be_bytes(packet[4..8].try_into().ok()?);
        loop {
            timeout(Duration::from_secs(3), rx.read_exact(&mut buf))
                .await
                .ok()?
                .ok()?;
            for (b, s) in packet[12..]
                .iter_mut()
                .zip(convert(&buf, 16000, 8000)?.as_chunks::<2>().0)
            {
                *b = encode(i16::from_le_bytes([s[0], s[1]]), phone.law)
            }
            sock.send(&packet).await.ok()?;
            packet[1] = phone.law;
            seq = seq.wrapping_add(1);
            stamp = stamp.wrapping_add(160);
            packet[2..4].copy_from_slice(&seq.to_be_bytes());
            packet[4..8].copy_from_slice(&stamp.to_be_bytes());
        }
    };
    tokio::select! {r=up=>r,r=down=>r}
}

#[test]
fn sip_g711_silence_polarity_peaks_and_rtp_rollover() {
    for (law, silence, positive, negative) in [(8, 0xd5, 0xaa, 0x2a), (0, 0xff, 0x80, 0x00)] {
        assert_eq!(encode(0, law), silence);
        assert!(decode(silence, law).abs() <= 8);
        assert_eq!(encode(i16::MAX, law), positive);
        assert_eq!(encode(i16::MIN, law), negative);
        for value in [i16::MIN, -1234, 1234, i16::MAX] {
            assert!(decode(encode(value, law), law).abs_diff(value) < 1024);
        }
    }
    let mut receiver = Receiver::default();
    let audio = Audio {
        addr: "127.0.0.1:4000".parse().unwrap(),
        law: 0,
        event: None,
    };
    let (tx, _) = mpsc::channel(1);
    let mut packet = [0; 172];
    packet[0] = 128;
    for seq in [65535u16, 0, 1] {
        packet[2..4].copy_from_slice(&seq.to_be_bytes());
        assert!(receiver.push(&packet, audio, &tx));
        assert!(!receiver.push(&packet, audio, &tx));
    }
    assert_eq!(receiver.samples.len(), 480);
}
