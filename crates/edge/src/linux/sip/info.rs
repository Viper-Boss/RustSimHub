//! Legacy, in-dialog SIP INFO for handsets configured for application/dtmf-relay.
//! A telephone key is a command, never a script or audio recording.
use super::*;

pub(super) const ALLOW: &str = "Allow: INVITE, ACK, CANCEL, BYE, REGISTER, OPTIONS, INFO\r\n";
const INVALID: &str = "400 Bad Request";
const UNSUPPORTED: &str = "415 Unsupported Media Type";
const PACKAGE: &str = "469 Bad Info Package";

pub(super) type Digit = Result<char, &'static str>;

pub(super) fn parse(headers: &HashMap<String, &str>, body: &str) -> Digit {
    if headers.contains_key("info-package") {
        return Err(PACKAGE);
    }
    if headers.contains_key("content-encoding")
        || !headers
            .get("content-type")
            .is_some_and(|kind| kind.eq_ignore_ascii_case("application/dtmf-relay"))
    {
        return Err(UNSUPPORTED);
    }
    if body.len() > 128 || !body.is_ascii() || body.contains('\0') {
        return Err(INVALID);
    }
    let mut digit = None;
    let mut duration = false;
    for line in body.lines() {
        let (field, value) = line.split_once('=').ok_or(INVALID)?;
        let field = field.trim();
        let value = value.trim();
        if field.eq_ignore_ascii_case("signal")
            && digit.is_none()
            && value.len() == 1
            && "0123456789*#".contains(value)
        {
            digit = value.chars().next();
        } else if field.eq_ignore_ascii_case("duration")
            && !duration
            && value.len() <= 4
            && value.bytes().all(|b| b.is_ascii_digit())
            && value
                .parse::<u16>()
                .is_ok_and(|ms| (1..=5000).contains(&ms))
        {
            // The modem accepts one key per command, never a user-controlled sleep.
            duration = true;
        } else {
            return Err(INVALID);
        }
    }
    digit.ok_or(INVALID)
}

#[derive(PartialEq, Clone, Copy)]
enum Source {
    Rtp,
    Info,
}

#[derive(Default)]
pub(super) struct Keys {
    source: Option<Source>,
    last_info: Option<u32>,
}
impl Keys {
    fn select(&mut self, source: Source) -> bool {
        // Some handsets send the same press via both protocols. Latch the
        // first valid transport until BYE; consecutive equal keys remain legal.
        *self.source.get_or_insert(source) == source
    }
}

impl Call {
    pub(super) fn accept_rtp_key(&mut self) -> bool {
        self.media.as_ref().is_some_and(|m| !m.is_finished()) && self.keys.select(Source::Rtp)
    }
    fn info_key(&mut self, p: &Packet) -> Digit {
        if !self.winner.as_ref().is_some_and(|leg| leg.dialog(p))
            || [&p.from, &p.to]
                .into_iter()
                .any(|field| param(field, "tag").is_none_or(str::is_empty))
        {
            return Err("481 Call Does Not Exist");
        }
        if !self.ack || self.media.as_ref().is_none_or(|m| m.is_finished()) {
            return Err("488 Not Acceptable Here");
        }
        let floor = self
            .keys
            .last_info
            .or_else(|| self.outgoing.as_ref().map(|i| i.seq));
        if floor.is_some_and(|n| p.seq <= n) {
            return Err("500 Request Out of Order");
        }
        // Consume the sequence before Core I/O. A lost local response, a new
        // Via branch or an evicted transaction must never repeat a key.
        self.keys.last_info = Some(p.seq);
        let digit = p.info.unwrap_or(Err(INVALID))?;
        if !self.keys.select(Source::Info) {
            return Err("488 Not Acceptable Here");
        }
        Ok(digit)
    }
}

impl Server {
    pub(super) async fn info(&mut self, p: &Packet) {
        let Some(c) = self.call.as_mut() else {
            self.reply(p, "481 Call Does Not Exist").await;
            return;
        };
        let status = match c.info_key(p) {
            Err(status) => status,
            Ok(key) => {
                let id = c.id.clone();
                let ext = c.ext();
                if self
                    .rpc(ext, "digit", &id, &key.to_string())
                    .await
                    .is_some_and(|r| r["ok"] == true)
                {
                    "200 OK"
                } else {
                    "500 Digit Unconfirmed"
                }
            }
        };
        let extra = match status {
            PACKAGE => "Recv-Info:\r\n",
            UNSUPPORTED => "Accept: application/dtmf-relay\r\n",
            _ => "",
        };
        self.answer(p, p.reply(status, extra, "")).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sip_info_only_accepts_a_single_legacy_key_and_discards_its_body() {
        let headers = HashMap::from([("content-type".to_owned(), "APPLICATION/dtmf-relay")]);
        for key in "0123456789*#".chars() {
            let body = format!("signal = {key}\r\nDURATION = 160\r\n");
            assert_eq!(parse(&headers, &body), Ok(key));
        }
        for body in [
            "",
            "Signal=",
            "Signal=11",
            "Signal=A",
            "Signal=１",
            "Signal=1\0",
            "Signal=1\r\nSignal=1",
            "Signal=2\nDuration=0",
            "Signal=3\nDuration=+1",
            "Duration=10",
            "Signal=1\nDuration=30000",
            "Signal=3\nDuration=10\nDuration=11",
            "Signal=3\nOther=1",
            &format!("Signal=2{}", " ".repeat(130)),
        ] {
            assert_eq!(parse(&headers, body), Err(INVALID));
        }
        let packet = |seq: &str, header: &str| {
            let msg=format!("INFO sip:sim@host SIP/2.0\r\nv: SIP/2.0/UDP phone;branch=key\r\ni: test\r\nf: <sip:201@host>;tag=one\r\nt: <sip:sim@host>;tag=two\r\nCSeq: {seq} INFO\r\nc: application/dtmf-relay\r\n{header}l: 8\r\n\r\nSignal=1");
            Packet::parse(msg.as_bytes(), "127.0.0.2:5060".parse().unwrap())
        };
        let p = packet("1", "").unwrap();
        assert_eq!(p.info, Some(Ok('1')));
        assert!(p.body.is_empty());
        assert_eq!(
            packet("1", "e: gzip\r\n").unwrap().info,
            Some(Err(UNSUPPORTED))
        );
        assert!(packet("1", "Content-Type: application/dtmf-relay\r\n").is_none());
        for seq in ["1 INFO", "2147483648", "+1", "1.1"] {
            assert!(packet(seq, "").is_none());
        }
        let mut keys = Keys::default();
        assert!(keys.select(Source::Info));
        assert!(!keys.select(Source::Rtp));
        assert!(keys.select(Source::Info));
    }
}
