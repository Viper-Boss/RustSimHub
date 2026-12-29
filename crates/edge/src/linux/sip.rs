//! Standalone WLAN SIP gateway. A single event loop serialises election of
//! the answering extension. Cellular ownership is always decided by Core.
mod info;
mod protocol;
mod rtp;
#[cfg(test)]
mod tests;
use super::{addresses, airsim, App};
use protocol::*;
use rtp::{sdp, Audio};
use rustsimhub_wire::AuthCommand;
use serde_json::Value;
use std::{
    collections::{HashMap, VecDeque},
    net::{IpAddr, Ipv4Addr, SocketAddr},
    time::{Duration, Instant},
};
use tokio::{net::UdpSocket, sync::mpsc, task::JoinHandle};

fn socket(ip: Ipv4Addr, port: u16) -> std::io::Result<UdpSocket> {
    let s = socket2::Socket::new(socket2::Domain::IPV4, socket2::Type::DGRAM, None)?;
    #[cfg(test)]
    let test = ip.is_loopback();
    #[cfg(not(test))]
    let test = false;
    if !test {
        s.bind_device(Some(b"wlan0"))?;
    }
    s.set_nonblocking(true)?;
    s.bind(&SocketAddr::from((ip, port)).into())?;
    UdpSocket::from_std(s.into())
}
fn subnet(ip: Ipv4Addr, routes: &str) -> Option<u32> {
    routes
        .lines()
        .filter_map(|line| {
            let f: Vec<_> = line.split_whitespace().collect();
            if f.first() != Some(&"wlan0") || f.get(2) != Some(&"00000000") {
                return None;
            }
            let network = addresses::route(f.get(1)?)?;
            let mask = addresses::route(f.get(7)?)?;
            (mask != 0 && u32::from(ip) & mask == network).then_some(mask)
        })
        .max()
}

struct Registration {
    peer: SocketAddr,
    until: Instant,
    uri: String,
}
#[derive(Clone)]
struct Leg {
    ext: u16,
    peer: SocketAddr,
    id: String,
    seq: u32,
    local: String,
    remote: String,
    target: String,
    branch: String,
    original: String,
    provisional: bool,
}
impl Leg {
    fn request(&self, method: &str, server: SocketAddr, body: &str, success: bool) -> String {
        let seq = self.seq.wrapping_add(u32::from(method == "BYE"));
        let branch = if success {
            format!("z9hG4bK{}", random())
        } else {
            self.branch.clone()
        };
        let ty = if body.is_empty() {
            String::new()
        } else {
            format!("{}Content-Type: application/sdp\r\n", info::ALLOW)
        };
        let reason = if method == "CANCEL" {
            "Reason: SIP;cause=200;text=\"Call completed elsewhere\"\r\n"
        } else {
            ""
        };
        format!("{method} {} SIP/2.0\r\nVia: SIP/2.0/UDP {server};branch={branch};rport\r\nMax-Forwards: 70\r\nFrom: {}\r\nTo: {}\r\nCall-ID: {}\r\nCSeq: {seq} {method}\r\nContact: <sip:sim@{server}>\r\n{reason}{ty}Content-Length: {}\r\n\r\n{body}",self.target,self.local,self.remote,self.id,body.len())
    }
    fn response(&self, p: &Packet) -> bool {
        self.peer == p.peer
            && self.id == p.id
            && self.seq == p.seq
            && param(&p.via, "branch") == Some(&self.branch)
            && param(&p.from, "tag") == param(&self.local, "tag")
    }
    fn dialog(&self, p: &Packet) -> bool {
        self.peer == p.peer
            && self.id == p.id
            && param(&p.from, "tag") == param(&self.remote, "tag")
            && param(&p.to, "tag") == param(&self.local, "tag")
    }
}
struct Call {
    id: String,
    legs: Vec<Leg>,
    winner: Option<Leg>,
    outgoing: Option<Packet>,
    rtp: Option<UdpSocket>,
    audio: Option<Audio>,
    media: Option<JoinHandle<Option<()>>>,
    digits: mpsc::Receiver<char>,
    keys: info::Keys,
    start: Instant,
    retry: Instant,
    wait: u64,
    ack: bool,
}
impl Drop for Call {
    fn drop(&mut self) {
        if let Some(task) = &self.media {
            task.abort()
        }
    }
}
impl Call {
    fn new(id: String, rtp: UdpSocket) -> Self {
        let start = Instant::now();
        Self {
            id,
            rtp: Some(rtp),
            legs: vec![],
            winner: None,
            outgoing: None,
            audio: None,
            media: None,
            digits: mpsc::channel(1).1,
            keys: info::Keys::default(),
            start,
            retry: start + Duration::from_millis(500),
            wait: 500,
            ack: false,
        }
    }
    fn ext(&self) -> u16 {
        self.winner.as_ref().map_or(0, |l| l.ext)
    }
}
struct Cached {
    peer: SocketAddr,
    key: String,
    text: String,
    at: Instant,
}
struct Cleanup {
    peer: SocketAddr,
    id: String,
    method: String,
    text: String,
    due: Instant,
    interval: u64,
    until: Instant,
}
#[derive(Clone, Copy)]
struct Routes {
    ring: u8,
    outbound: u8,
}
impl Routes {
    fn read(value: &Value, count: usize) -> Option<Self> {
        if !(1..=3).contains(&count) {
            return None;
        }
        let mask = |key: &str| {
            value[key]
                .as_u64()
                .filter(|n| *n < (1 << count))
                .map(|n| n as u8)
        };
        Some(Self {
            ring: mask("ring")?,
            outbound: mask("outbound")?,
        })
    }
    fn allowed(mask: u8, extension: u16) -> bool {
        (201..=203).contains(&extension) && mask & (1 << (extension - 201)) != 0
    }
}
struct Server {
    app: App,
    sock: UdpSocket,
    addr: SocketAddr,
    mask: u32,
    generation: String,
    passwords: Vec<String>,
    routes: Routes,
    phones: HashMap<u16, Registration>,
    challenges: HashMap<(SocketAddr, u16), Challenge>,
    cache: VecDeque<Cached>,
    cleanup: VecDeque<Cleanup>,
    late: VecDeque<(Instant, Leg)>,
    call: Option<Call>,
    last_ring: String,
    last_ok: Instant,
}
fn command(
    generation: &str,
    address: &str,
    registered: u8,
    extension: u16,
    action: &str,
    call: &str,
    value: &str,
) -> AuthCommand {
    AuthCommand::SipAgent {
        generation: generation.into(),
        address: address.into(),
        registered,
        extension,
        action: action.into(),
        call: call.into(),
        value: value.into(),
    }
}
fn key(p: &Packet) -> String {
    let target = if p.method == "INFO" {
        p.to.as_str()
    } else {
        ""
    };
    format!(
        "{}\n{}\n{}\n{}\n{}\n{target}",
        p.method, p.seq, p.id, p.from, p.via
    )
}
impl Server {
    fn new(app: App, sock: UdpSocket, mask: u32, config: Value) -> Option<Self> {
        let passwords: Vec<String> = serde_json::from_value(config["passwords"].clone()).ok()?;
        Some(Self {
            app,
            addr: sock.local_addr().ok()?,
            sock,
            mask,
            generation: config["generation"].as_str()?.into(),
            routes: Routes::read(&config, passwords.len())?,
            passwords,
            phones: HashMap::new(),
            challenges: HashMap::new(),
            cache: VecDeque::new(),
            cleanup: VecDeque::new(),
            late: VecDeque::new(),
            call: None,
            last_ring: String::new(),
            last_ok: Instant::now(),
        })
    }
    fn ip(&self) -> Ipv4Addr {
        match self.addr.ip() {
            IpAddr::V4(ip) => ip,
            _ => unreachable!(),
        }
    }
    fn media_socket(&self) -> Option<UdpSocket> {
        socket(self.ip(), 0).ok()
    }
    async fn rpc(&self, ext: u16, action: &str, id: &str, value: &str) -> Option<Value> {
        let mask = self.phones.keys().fold(0, |m, x| m | (1 << (x - 201)));
        airsim::ask(
            &self.app,
            command(
                &self.generation,
                &self.ip().to_string(),
                mask,
                ext,
                action,
                id,
                value,
            ),
        )
        .await
    }
    async fn send(&self, peer: SocketAddr, text: &str) {
        let _ = self.sock.send_to(text.as_bytes(), peer).await;
    }
    async fn answer(&mut self, p: &Packet, text: String) {
        self.send(p.peer, &text).await;
        let k = key(p);
        self.cache.retain(|c| c.peer != p.peer || c.key != k);
        if self.cache.len() >= 128 {
            self.cache.pop_front();
        }
        self.cache.push_back(Cached {
            peer: p.peer,
            key: k,
            text,
            at: Instant::now(),
        });
    }
    async fn reply(&mut self, p: &Packet, status: &str) {
        self.answer(p, p.reply(status, "", "")).await
    }
    async fn packet(&mut self, p: Packet) {
        if p.code != 0 {
            if p.code >= 200 {
                self.cleanup.retain(|r| {
                    r.peer != p.peer
                        || r.id != p.id
                        || !(r.method == p.method || (r.method == "CANCEL" && p.method == "INVITE"))
                });
            }
            if p.method == "INVITE" {
                self.response(p).await
            }
            return;
        }
        let k = key(&p);
        if let Some(c) = self.cache.iter().find(|c| c.peer == p.peer && c.key == k) {
            self.send(p.peer, &c.text).await;
            return;
        }
        if p.method == "OPTIONS" {
            self.send(p.peer, &p.reply("200 OK", info::ALLOW, "")).await;
            return;
        }
        if p.method == "INFO" {
            self.info(&p).await;
            return;
        }
        if matches!(p.method.as_str(), "ACK" | "BYE" | "CANCEL") {
            if let Some(mut c) = self.call.take() {
                let valid = c.winner.as_ref().is_some_and(|leg| leg.dialog(&p));
                let cancel = p.method == "CANCEL"
                    && c.media.is_none()
                    && c.outgoing.as_ref().is_some_and(|i| {
                        i.peer == p.peer
                            && i.id == p.id
                            && i.seq == p.seq
                            && i.from == p.from
                            && param(&p.via, "branch") == param(&i.via, "branch")
                    });
                if cancel || (valid && p.method == "BYE") {
                    self.reply(&p, "200 OK").await;
                    self.close(c, true, false).await;
                    return;
                }
                if valid
                    && p.method == "ACK"
                    && c.media.is_some()
                    && c.outgoing.as_ref().is_some_and(|i| i.seq == p.seq)
                {
                    c.ack = true
                }
                self.call = Some(c);
            }
            if p.method != "ACK" {
                self.reply(&p, "481 Call Does Not Exist").await
            }
            return;
        }
        if !matches!(p.method.as_str(), "REGISTER" | "INVITE") {
            self.reply(&p, "405 Method Not Allowed").await;
            return;
        }
        let Some(x) = ext(&p.from).filter(|e| usize::from(*e - 201) < self.passwords.len()) else {
            self.reply(&p, "403 Forbidden").await;
            return;
        };
        let id = (p.peer, x);
        if !self
            .challenges
            .remove(&id)
            .is_some_and(|ch| ch.accepts(&p, x, &self.passwords[usize::from(x - 201)]))
        {
            if self.challenges.len() >= 64 {
                return;
            }
            let c = Challenge::new();
            self.answer(&p, p.reply("401 Unauthorized", &c.headers(), ""))
                .await;
            self.challenges.insert(id, c);
            return;
        }
        if p.method == "REGISTER" {
            if ext(&p.to) != Some(x) {
                self.reply(&p, "403 Forbidden").await;
                return;
            }
            let mut extra = String::new();
            if p.expires == 0 {
                self.phones.remove(&x);
            } else if !p.contact.is_empty() {
                let uri = p.target(&format!("sip:{x}@{}", p.peer));
                extra = format!(
                    "Contact: <{uri}>;expires={}\r\nExpires: {}\r\n",
                    p.expires, p.expires
                );
                self.phones.insert(
                    x,
                    Registration {
                        peer: p.peer,
                        until: Instant::now() + Duration::from_secs(p.expires.into()),
                        uri,
                    },
                );
            } else if let Some(r) = self.phones.get(&x) {
                extra = format!(
                    "Contact: <{}>;expires={}\r\n",
                    r.uri,
                    r.until.saturating_duration_since(Instant::now()).as_secs()
                );
            }
            self.answer(&p, p.reply("200 OK", &extra, "")).await;
            return;
        }
        if !self
            .phones
            .get(&x)
            .is_some_and(|r| r.peer == p.peer && r.until > Instant::now())
            || !Routes::allowed(self.routes.outbound, x)
            || param(&p.from, "tag").is_none()
            || param(&p.to, "tag").is_some()
        {
            self.reply(&p, "403 Forbidden").await;
            return;
        }
        let Some(n) = number(&p.uri) else {
            self.reply(&p, "404 Not Found").await;
            return;
        };
        if self.call.is_some() {
            self.reply(&p, "486 Busy Here").await;
            return;
        }
        let Some(audio) = Audio::offered(&p.body, p.peer.ip()) else {
            self.reply(&p, "488 Not Acceptable Here").await;
            return;
        };
        let Some(rtp) = self.media_socket() else {
            self.reply(&p, "503 Unavailable").await;
            return;
        };
        self.send(p.peer, &p.reply("100 Trying", "", "")).await;
        let Some(call) = self
            .rpc(x, "dial", "", n)
            .await
            .and_then(|r| r["call"].as_str().map(str::to_owned))
        else {
            self.reply(&p, "503 Service Unavailable").await;
            return;
        };
        let mut c = Call::new(call, rtp);
        let mut p = p;
        p.to += &format!(";tag={}", random());
        self.reply(&p, "180 Ringing").await;
        c.winner = Some(Leg {
            ext: x,
            peer: p.peer,
            id: p.id.clone(),
            seq: p.seq,
            local: p.to.clone(),
            remote: p.from.clone(),
            target: p.target(&self.phones[&x].uri),
            branch: String::new(),
            original: String::new(),
            provisional: false,
        });
        c.audio = Some(audio);
        c.outgoing = Some(p);
        self.call = Some(c)
    }

    async fn ring(&mut self, id: &str, caller: &str) {
        if !self
            .phones
            .keys()
            .any(|&ext| Routes::allowed(self.routes.ring, ext))
        {
            // Do not occupy a call or expose the caller to muted extensions.
            return;
        }
        let Some(sock) = self.media_socket() else {
            return;
        };
        let Ok(addr) = sock.local_addr() else { return };
        self.last_ring = id.into();
        let body = sdp(addr, None);
        let mut c = Call::new(id.into(), sock);
        let caller =
            if caller.is_empty() || !caller.bytes().all(|b| b.is_ascii_digit() || b == b'+') {
                "anonymous"
            } else {
                caller
            };
        for (&ext, r) in &self.phones {
            if !Routes::allowed(self.routes.ring, ext) {
                continue;
            }
            let mut leg = Leg {
                ext,
                peer: r.peer,
                id: random(),
                seq: 1,
                local: format!("<sip:{caller}@{}>;tag={}", self.addr, random()),
                remote: format!("<sip:{ext}@{}>", self.addr),
                target: r.uri.clone(),
                branch: format!("z9hG4bK{}", random()),
                original: String::new(),
                provisional: false,
            };
            leg.original = leg.request("INVITE", self.addr, &body, false);
            self.send(leg.peer, &leg.original).await;
            c.legs.push(leg);
        }
        self.call = Some(c);
    }
    // Keep terminating transactions independent of the cellular lease. A
    // dropped cancellation must not leave another handset ringing indefinitely.
    async fn terminate(&mut self, leg: &Leg, method: &str) {
        let text = leg.request(method, self.addr, "", method == "BYE");
        self.send(leg.peer, &text).await;
        self.cleanup
            .retain(|r| r.peer != leg.peer || r.id != leg.id);
        if self.cleanup.len() >= 24 {
            self.cleanup.pop_front();
        }
        let now = Instant::now();
        self.cleanup.push_back(Cleanup {
            peer: leg.peer,
            id: leg.id.clone(),
            method: method.into(),
            text,
            due: now + Duration::from_millis(500),
            interval: 500,
            until: now + Duration::from_secs(32),
        });
    }
    async fn cancel(&mut self, c: &mut Call) {
        for leg in c.legs.drain(..) {
            self.terminate(&leg, "CANCEL").await;
            self.retire(leg)
        }
    }
    fn retire(&mut self, l: Leg) {
        if self.late.len() >= 24 {
            self.late.pop_front();
        }
        self.late.push_back((Instant::now(), l))
    }
    async fn response(&mut self, p: Packet) {
        let ok = p.code < 300;
        let mut call = self.call.take();
        let mut elected = None;
        let mut late = false;
        if let Some(c) = &mut call {
            if let Some(i) = c.legs.iter().position(|l| l.response(&p)) {
                if p.code < 200 {
                    c.legs[i].provisional = true
                } else {
                    elected = Some(c.legs.remove(i))
                }
            } else if let Some(w) = c
                .winner
                .as_ref()
                .filter(|w| w.response(&p) && p.code >= 200 && ok)
            {
                self.send(w.peer, &w.request("ACK", self.addr, "", true))
                    .await;
            }
        }
        if elected.is_none() && p.code >= 200 {
            elected = self
                .late
                .iter()
                .find(|(_, l)| l.response(&p))
                .map(|(_, l)| l.clone());
            late = true;
        }
        if let Some(mut leg) = elected {
            leg.remote = p.to.clone();
            if ok {
                leg.target = p.target(&leg.target)
            }
            self.send(leg.peer, &leg.request("ACK", self.addr, "", ok))
                .await;
            if ok {
                let audio = Audio::offered(&p.body, p.peer.ip())
                    .filter(|a| a.event.is_none() || a.event == Some(101));
                if late || audio.is_none() || param(&p.to, "tag").is_none() {
                    self.terminate(&leg, "BYE").await;
                } else if let Some(c) = &mut call {
                    self.cancel(c).await;
                    c.audio = audio;
                    c.winner = Some(leg);
                    c.ack = true;
                    c.start = Instant::now();
                    if !self
                        .rpc(c.ext(), "answer", &c.id, "")
                        .await
                        .is_some_and(|r| r["ok"] == true)
                    {
                        self.close(call.take().unwrap(), true, true).await;
                        return;
                    }
                }
            } else if !late {
                self.retire(leg)
            }
        }
        self.call = call.filter(|c| !c.legs.is_empty() || c.winner.is_some());
    }
    async fn close(&mut self, mut c: Call, hangup: bool, notify: bool) {
        if let Some(media) = &c.media {
            media.abort()
        }
        self.cancel(&mut c).await;
        if let Some(w) = c.winner.take() {
            if let Some(p) = c.outgoing.as_ref().filter(|_| c.media.is_none()) {
                self.reply(p, "487 Request Terminated").await;
            } else if notify {
                self.terminate(&w, "BYE").await
            }
            if hangup {
                let _ = self.rpc(w.ext, "hangup", &c.id, "").await;
            }
            if c.outgoing.is_none() {
                self.retire(w)
            }
        }
    }
    async fn activate(&mut self, c: &mut Call) -> Option<()> {
        let audio = c.audio?;
        let rtp = c.rtp.take()?;
        let grant = self.rpc(c.ext(), "media", &c.id, "").await?;
        let stream = airsim::pcm::worker_stream(&self.app, &grant, |_| {}).await?;
        if let Some(p) = &c.outgoing {
            let body = sdp(rtp.local_addr().ok()?, Some(audio));
            let answer = p.reply(
                "200 OK",
                &format!(
                    "Contact: <sip:sim@{}>\r\n{}Content-Type: application/sdp\r\n",
                    self.addr,
                    info::ALLOW
                ),
                &body,
            );
            self.answer(p, answer.clone()).await;
            c.winner.as_mut()?.original = answer;
        }
        c.start = Instant::now();
        c.retry = c.start + Duration::from_millis(500);
        c.wait = 500;
        let (tx, rx) = mpsc::channel(16);
        c.digits = rx;
        c.media = Some(tokio::spawn(rtp::bridge(rtp, audio, stream, tx)));
        Some(())
    }
    async fn step(&mut self, mut c: Call, status: &Value) {
        let live = status["live"]
            .as_array()
            .and_then(|a| a.iter().find(|v| v["id"] == c.id));
        let Some(live) = live else {
            self.close(c, false, true).await;
            return;
        };
        if c.winner.is_none() {
            if live["ringing"] != true || c.start.elapsed() > Duration::from_secs(45) {
                self.close(c, false, true).await;
                return;
            }
        } else if status["owned"] != true {
            self.close(c, false, true).await;
            return;
        } else if let Some(media) = &c.media {
            if media.is_finished()
                || (!c.ack && c.start.elapsed() > Duration::from_secs(32))
                || !self
                    .rpc(c.ext(), "check", &c.id, "")
                    .await
                    .is_some_and(|r| r["ok"] == true)
            {
                self.close(c, true, true).await;
                return;
            }
        } else if live["active"] == true {
            if self.activate(&mut c).await.is_none() {
                self.close(c, true, true).await;
                return;
            }
        } else if c.start.elapsed() > Duration::from_secs(75) {
            self.close(c, true, true).await;
            return;
        }
        if Instant::now() >= c.retry {
            if c.winner.is_none() {
                for leg in c.legs.iter().filter(|l| !l.provisional) {
                    self.send(leg.peer, &leg.original).await
                }
            } else if let Some(w) = c.winner.as_ref().filter(|_| !c.ack && c.media.is_some()) {
                self.send(w.peer, &w.original).await
            }
            c.wait = (c.wait * 2).min(4000);
            c.retry = Instant::now() + Duration::from_millis(c.wait);
        }
        self.call = Some(c)
    }
    // Core replaces the private generation on account edits. Accept the
    // replacement only while idle, and keep a registration only when that
    // exact extension still has the same credentials.
    fn replace_accounts(&mut self, config: &Value) -> Option<()> {
        if self.call.is_some() || config.get("live").is_some() {
            return None;
        }
        let generation = config["generation"].as_str()?;
        let hex = |s: &str, len| {
            s.len() == len
                && s.bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        };
        if !hex(generation, 32) || generation == self.generation {
            return None;
        }
        let raw = config["passwords"].as_array()?;
        let routes = Routes::read(config, raw.len())?;
        let passwords = raw
            .iter()
            .map(|v| v.as_str().filter(|s| hex(s, 24)).map(str::to_owned))
            .collect::<Option<Vec<_>>>()?;
        self.phones.retain(|ext, _| {
            let i = usize::from(ext.saturating_sub(201));
            (201..=203).contains(ext)
                && self
                    .passwords
                    .get(i)
                    .is_some_and(|old| passwords.get(i) == Some(old))
        });
        self.challenges.clear();
        self.cache.clear();
        self.passwords = passwords;
        self.generation = generation.to_owned();
        self.routes = routes;
        self.last_ok = Instant::now();
        Some(())
    }

    async fn tick(&mut self) -> bool {
        let now = Instant::now();
        self.cleanup.retain(|r| r.until > now);
        for r in &mut self.cleanup {
            if r.due <= now {
                let _ = self.sock.send_to(r.text.as_bytes(), r.peer).await;
                r.interval = (r.interval * 2).min(4000);
                r.due = now + Duration::from_millis(r.interval);
            }
        }
        self.phones.retain(|_, r| r.until > now);
        self.cache
            .retain(|c| c.at.elapsed() < Duration::from_secs(32));
        self.late
            .retain(|(t, _)| t.elapsed() < Duration::from_secs(32));
        self.challenges
            .retain(|_, c| c.at.elapsed() < Duration::from_secs(60));
        let (ext, id) = self
            .call
            .as_ref()
            .map_or((0, ""), |c| (c.ext(), c.id.as_str()));
        let Some(status) = self.rpc(ext, "poll", id, "lines-v1").await else {
            return self.last_ok.elapsed() < Duration::from_secs(2);
        };
        if status["unknown"] == true {
            return self.call.is_none() || self.last_ok.elapsed() < Duration::from_secs(3);
        }
        if status.get("generation").is_some() {
            return self.replace_accounts(&status).is_some();
        }
        if !status["live"].is_array() {
            return false;
        }
        let Some(routes) = Routes::read(&status, self.passwords.len()) else {
            return false;
        };
        self.routes = routes;
        self.last_ok = Instant::now();
        if let Some(c) = self.call.take() {
            self.step(c, &status).await
        } else if !self.phones.is_empty() {
            if let Some(v) = status["live"].as_array().and_then(|a| {
                a.iter()
                    .find(|v| v["incoming"] == true && v["ringing"] == true)
            }) {
                if let Some(id) = v["id"].as_str().filter(|id| *id != self.last_ring) {
                    self.ring(id, v["number"].as_str().unwrap_or("")).await
                }
            } else {
                self.last_ring.clear()
            }
        }
        true
    }
    async fn run(&mut self) {
        let mut buf = [0; 8193];
        let mut clock = tokio::time::interval(Duration::from_millis(500));
        clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut check = Instant::now();
        loop {
            tokio::select! {
                _=clock.tick()=>{
                    if check.elapsed()>=Duration::from_secs(3){
                        if !(cfg!(test) && self.ip().is_loopback()) && !addresses::wlan0().contains(&self.ip()){break}
                        check=Instant::now();
                    }
                    if !self.tick().await{break}
                }
                d=async{match self.call.as_mut().filter(|c|c.media.is_some()){Some(c)=>c.digits.recv().await,None=>std::future::pending().await}}=>{
                    if let (Some(ch),Some(c))=(d,&mut self.call) {
                        if c.accept_rtp_key() {
                            let (ext,id)=(c.ext(),c.id.clone());
                            let _=self.rpc(ext,"digit",&id,&ch.to_string()).await;
                        }
                    } else if let Some(c)=self.call.take() {
                        // PCM ending independently must release only this call. Keep
                        // registrations, pending BYEs and late-answer handling alive.
                        self.close(c,true,true).await;
                    }
                }
                result=self.sock.recv_from(&mut buf)=>{
                    let Ok((n,peer))=result else{break};
                    let IpAddr::V4(ip)=peer.ip() else{continue};
                    if n>=buf.len() || peer.port()<1024 || !(ip.is_private() || (cfg!(test) && ip.is_loopback())) || ip==self.ip() || (u32::from(ip)^u32::from(self.ip()))&self.mask!=0{continue}
                    if let Some(p)=Packet::parse(&buf[..n],peer){self.packet(p).await}
                }
            }
        }
        if let Some(c) = self.call.take() {
            self.close(c, true, true).await
        }
    }
}
pub(super) async fn serve(app: App) {
    loop {
        tokio::time::sleep(Duration::from_secs(3)).await;
        let Some(config) = airsim::ask(&app, command("", "", 0, 0, "poll", "", "lines-v1")).await
        else {
            continue;
        };
        if config["disabled"] == true {
            continue;
        }
        let Some(ip) = addresses::wlan0().first().copied() else {
            continue;
        };
        let Some(mask) = subnet(
            ip,
            &std::fs::read_to_string("/proc/net/route").unwrap_or_default(),
        ) else {
            continue;
        };
        let Ok(sock) = socket(ip, 5060) else { continue };
        if let Some(mut server) = Server::new(app.clone(), sock, mask, config) {
            server.run().await
        }
    }
}
