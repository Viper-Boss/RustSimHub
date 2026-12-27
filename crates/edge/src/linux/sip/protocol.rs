//! Single-hop SIP/UDP on the WLAN. No routing via Via, Contact or SDP.
use super::*;
use digest_auth::{AuthContext, HttpMethod};
use subtle::ConstantTimeEq;

pub(super) const REALM: &str = "RustSimHub";
pub(super) fn random() -> String {
    let mut b = [0; 16];
    getrandom::fill(&mut b).expect("OS randomness");
    format!("{:032x}", u128::from_be_bytes(b))
}
pub(super) fn number(uri: &str) -> Option<&str> {
    let text = uri.split_once("sip:")?.1.split_once('@')?.0;
    let n = text
        .strip_prefix("*1*")
        .or_else(|| text.strip_prefix('9'))?;
    let digits = n.strip_prefix('+').unwrap_or(n);
    ((3..=20).contains(&digits.len()) && digits.bytes().all(|x| x.is_ascii_digit())).then_some(n)
}
pub(super) fn param<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    line.split(';').skip(1).find_map(|p| {
        p.trim()
            .split_once('=')
            .filter(|(k, _)| k.eq_ignore_ascii_case(key))
            .map(|(_, v)| v)
    })
}
pub(super) fn ext(line: &str) -> Option<u16> {
    let s = line.split_once("sip:")?.1.split_once('@')?.0;
    s.parse::<u16>().ok().filter(|x| (201..=203).contains(x))
}
#[derive(Clone)]
pub(super) struct Packet {
    pub peer: SocketAddr,
    pub method: String,
    pub uri: String,
    pub code: u16,
    pub seq: u32,
    pub id: String,
    pub via: String,
    pub from: String,
    pub to: String,
    pub contact: String,
    pub auth: String,
    pub expires: u32,
    pub info: Option<info::Digit>,
    pub body: String,
}
impl Packet {
    pub fn parse(bytes: &[u8], peer: SocketAddr) -> Option<Self> {
        let (head, body) = std::str::from_utf8(bytes).ok()?.split_once("\r\n\r\n")?;
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split_whitespace();
        let a = first.next()?;
        let uri = first.next()?;
        let code = if a == "SIP/2.0" {
            uri.parse().ok().filter(|n| (100..600).contains(n))?
        } else if first.next()? == "SIP/2.0" && uri.starts_with("sip:") {
            0
        } else {
            return None;
        };
        let mut h = HashMap::new();
        for line in lines {
            if line.len() > 1024 || line.contains(['\n', '\r', '\0']) {
                return None;
            }
            let (k, v) = line.split_once(':')?;
            let key = k.trim().to_ascii_lowercase();
            let k = match key.as_str() {
                "f" => "from",
                "t" => "to",
                "v" => "via",
                "i" => "call-id",
                "l" => "content-length",
                "c" => "content-type",
                "e" => "content-encoding",
                "m" => "contact",
                x => x,
            };
            if h.insert(k.to_owned(), v.trim()).is_some()
                && matches!(
                    k,
                    "via"
                        | "call-id"
                        | "from"
                        | "to"
                        | "cseq"
                        | "authorization"
                        | "content-length"
                        | "content-type"
                        | "content-encoding"
                        | "info-package"
                )
            {
                return None;
            }
        }
        if let Some(l) = h.get("content-length") {
            if l.parse::<usize>().ok()? != body.len() {
                return None;
            }
        }
        let mut c = h.get("cseq")?.split_whitespace();
        let serial = c.next()?;
        let seq = serial.parse::<u32>().ok()?;
        let method = c.next()?;
        if (code == 0 && a != method)
            || c.next().is_some()
            || !serial.bytes().all(|b| b.is_ascii_digit())
            || seq > i32::MAX as u32
        {
            return None;
        }
        let via = h.get("via")?.to_string();
        param(&via, "branch")?;
        let contact = h.get("contact").copied().unwrap_or("");
        let expires = param(contact, "expires")
            .or_else(|| h.get("expires").copied())
            .unwrap_or("3600")
            .parse::<u32>()
            .ok()?
            .min(3600);
        Some(Self {
            peer,
            method: method.to_owned(),
            uri: uri.to_owned(),
            code,
            seq,
            id: h.get("call-id")?.to_string(),
            via,
            from: h.get("from")?.to_string(),
            to: h.get("to")?.to_string(),
            contact: contact.to_owned(),
            auth: h.get("authorization").copied().unwrap_or("").to_owned(),
            expires,
            info: (code == 0 && method == "INFO").then(|| info::parse(&h, body)),
            body: if method == "INFO" {
                String::new()
            } else {
                body.to_owned()
            },
        })
    }
    pub fn reply(&self, status: &str, extra: &str, body: &str) -> String {
        let mut to = self.to.clone();
        if param(&to, "tag").is_none() && !status.starts_with("100") {
            to += &format!(";tag={}", random())
        }
        let via = self
            .via
            .split(';')
            .map(|x| {
                if x == "rport" {
                    format!("rport={}", self.peer.port())
                } else {
                    x.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(";");
        format!("SIP/2.0 {status}\r\nVia: {via}\r\nFrom: {}\r\nTo: {to}\r\nCall-ID: {}\r\nCSeq: {} {}\r\n{extra}Content-Length: {}\r\n\r\n{body}",self.from,self.id,self.seq,self.method,body.len())
    }
    pub fn target(&self, default: &str) -> String {
        self.contact
            .split_once("sip:")
            .map(|(_, u)| format!("sip:{}", u.split(['>', ' ']).next().unwrap_or("")))
            .unwrap_or_else(|| default.to_string())
    }
}
pub(super) struct Challenge {
    pub nonce: String,
    pub at: Instant,
}
impl Challenge {
    pub fn new() -> Self {
        Self {
            nonce: random(),
            at: Instant::now(),
        }
    }
    pub fn headers(&self) -> String {
        ["SHA-256","MD5"].map(|a|format!("WWW-Authenticate: Digest realm=\"{REALM}\", nonce=\"{}\", algorithm={a}, qop=\"auth\"\r\n",self.nonce)).concat()
    }
    pub fn accepts(&self, p: &Packet, ext: u16, password: &str) -> bool {
        if self.at.elapsed() > Duration::from_secs(60) {
            return false;
        }
        let Some(fields) = p.auth.strip_prefix("Digest ") else {
            return false;
        };
        let auth: HashMap<_, _> = fields
            .split(',')
            .filter_map(|f| {
                f.trim()
                    .split_once('=')
                    .map(|(k, v)| (k.trim(), v.trim().trim_matches('"')))
            })
            .collect();
        let get = |k| auth.get(k).copied().unwrap_or("");
        if get("realm") != REALM
            || get("username") != ext.to_string()
            || get("nonce") != self.nonce
            || get("uri") != p.uri
            || get("qop") != "auth"
            || get("cnonce").is_empty()
            || get("nc") != "00000001"
        {
            return false;
        }
        // Only negotiate algorithms actually offered. The library computes the
        // single-use wire proof, never a password database entry.
        let algorithm = match get("algorithm").to_ascii_uppercase().as_str() {
            "SHA-256" => "SHA-256",
            "MD5" | "" => "MD5",
            _ => return false,
        };
        let challenge = format!(
            "Digest realm=\"{REALM}\", nonce=\"{}\", algorithm={algorithm}, qop=\"auth\"",
            self.nonce
        );
        let mut ctx = AuthContext::new(ext.to_string(), password, p.uri.as_str());
        ctx.method = HttpMethod(p.method.as_str().into());
        ctx.set_custom_cnonce(get("cnonce"));
        let Ok(proof) = digest_auth::parse(&challenge).and_then(|mut ch| ch.respond(&ctx)) else {
            return false;
        };
        let expected = proof.response;
        bool::from(expected.as_bytes().ct_eq(get("response").as_bytes()))
    }
}
