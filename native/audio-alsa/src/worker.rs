// SPDX-License-Identifier: AGPL-3.0-only
//! One persistent signaling worker; verified DTLS and live Core permission precede ALSA.
use rustsimhub_audio_alsa::rtc::{self, Session};
use rustsimhub_media::{
    local::{self, Client},
    protocol::Credentials,
    worker::{self as wire, Command, Counters, Failure, Phase, Snapshot},
    Pump,
};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    net::{IpAddr, UdpSocket},
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc, Arc, Mutex,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{UnixListener, UnixStream},
    task::JoinSet,
    time::timeout,
};
type Result<T> = std::result::Result<T, Failure>;
const CORE_UID: u32 = 986;
const EDGE_UID: u32 = 985;
const MEDIA_UID: u32 = 984;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Config {
    control_socket: PathBuf,
    core_socket: PathBuf,
    bind_ip: IpAddr,
    #[serde(default)]
    additional_bind_ips: Vec<IpAddr>,
}
struct Shared {
    phase: Phase,
    peer: Option<[u8; 32]>,
    pcm_opened: bool,
    failure: Option<Failure>,
    counters: Counters,
}
impl Shared {
    fn snapshot(&self, id: &str, answer: Option<String>) -> Snapshot {
        Snapshot {
            session: id.to_owned(),
            phase: self.phase,
            peer_key: self.peer,
            answer,
            pcm_opened: self.pcm_opened,
            failure: self.failure,
            counters: self.counters.clone(),
        }
    }
}
struct Active {
    id: String,
    peer_ip: IpAddr,
    bind_ip: IpAddr,
    offer: String,
    answer: String,
    shared: Arc<Mutex<Shared>>,
    stop: Arc<AtomicBool>,
    authorization: mpsc::SyncSender<Credentials>,
    thread: Option<JoinHandle<()>>,
}
impl Active {
    fn stop(&self) {
        self.stop.store(true, Ordering::Release);
        if let Ok(mut shared) = self.shared.lock() {
            if shared.phase != Phase::Closed {
                shared.phase = Phase::Closing;
            }
        }
    }
    fn snapshot(&self, answer: bool) -> Result<Snapshot> {
        self.shared
            .lock()
            .map(|s| s.snapshot(&self.id, answer.then(|| self.answer.clone())))
            .map_err(|_| Failure::Unavailable)
    }
    fn finished(&self) -> bool {
        self.thread.as_ref().is_none_or(|t| t.is_finished())
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.stop();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}
struct Manager {
    active: Option<Active>,
    used: VecDeque<String>,
    core_socket: PathBuf,
    bind_ip: IpAddr,
    allowed_bind_ips: Vec<IpAddr>,
    /// wlan0's current private addresses: the daily Edge follows them after a Wi-Fi change,
    /// so the worker accepts them too (never usb0, the setup AP or a public address).
    current: fn() -> Vec<IpAddr>,
}
impl Manager {
    fn new(core_socket: PathBuf, bind_ip: IpAddr) -> Self {
        Self {
            active: None,
            used: VecDeque::new(),
            core_socket,
            bind_ip,
            allowed_bind_ips: vec![bind_ip],
            current: || {
                rustsimhub_media::addresses::wlan0()
                    .into_iter()
                    .map(IpAddr::V4)
                    .collect()
            },
        }
    }
    #[cfg(test)]
    fn prepare(&mut self, id: String, peer_ip: IpAddr, offer: String) -> Result<Snapshot> {
        self.prepare_on(id, peer_ip, offer, None)
    }
    fn prepare_on(
        &mut self,
        id: String,
        peer_ip: IpAddr,
        offer: String,
        bind_ip: Option<IpAddr>,
    ) -> Result<Snapshot> {
        let bind_ip = bind_ip.unwrap_or(self.bind_ip);
        if !self.allowed_bind_ips.contains(&bind_ip) && !(self.current)().contains(&bind_ip) {
            return Err(Failure::Denied);
        }
        if let Some(active) = &self.active {
            if active.id == id {
                if active.peer_ip != peer_ip || active.offer != offer || active.bind_ip != bind_ip {
                    return Err(Failure::Denied);
                }
                return active.snapshot(true);
            }
            if !active.finished() {
                return Err(Failure::Busy);
            }
        }
        if self.used.contains(&id) {
            return Err(Failure::Denied);
        }
        self.active = None; // joins a terminal thread before another can own the PCM.
        let preparing = Instant::now();
        let socket = UdpSocket::bind((bind_ip, 0)).map_err(|_| Failure::Unavailable)?;
        let (session, answer) =
            Session::answer(&socket, peer_ip, &offer).map_err(|_| Failure::BadRequest)?;
        eprintln!(
            "worker_preflight stage=answer elapsed_ms={}",
            preparing.elapsed().as_millis()
        );
        let shared = Arc::new(Mutex::new(Shared {
            phase: Phase::Handshaking,
            peer: None,
            pcm_opened: false,
            failure: None,
            counters: Counters::default(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (authorization, receiver) = mpsc::sync_channel(1);
        let worker_shared = shared.clone();
        let worker_stop = stop.clone();
        let core_socket = self.core_socket.clone();
        let handle = thread::Builder::new()
            .name("simhub-media-session".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    session_loop(
                        session,
                        socket,
                        core_socket,
                        receiver,
                        &worker_stop,
                        &worker_shared,
                    )
                }));
                if let Ok(mut s) = worker_shared.lock() {
                    s.phase = Phase::Closed;
                    s.failure = match result {
                        Ok(Ok(())) => None,
                        Ok(Err(e)) => Some(e),
                        Err(_) => Some(Failure::Unavailable),
                    };
                    eprintln!("worker_closed failure={:?} pcm_opened={} captured={} sent={} received={} played={} dropped={} xruns={}", s.failure, s.pcm_opened, s.counters.captured, s.counters.sent, s.counters.received, s.counters.played, s.counters.dropped, s.counters.xruns);
                }
            })
            .map_err(|_| Failure::Unavailable)?;
        let active = Active {
            id: id.clone(),
            peer_ip,
            bind_ip,
            offer,
            answer,
            shared,
            stop,
            authorization,
            thread: Some(handle),
        };
        let result = active.snapshot(true);
        self.active = Some(active);
        self.used.push_back(id);
        if self.used.len() > 32 {
            self.used.pop_front();
        }
        result
    }
    /// Starts a raw-PCM session for the local gateway. It takes the same single
    /// session slot as a WebRTC session: whichever holds it, the other is Busy.
    fn start_pcm(
        &mut self,
        id: String,
        credentials: Credentials,
        stream: std::os::unix::net::UnixStream,
    ) -> Result<()> {
        if let Some(active) = &self.active {
            if !active.finished() {
                return Err(Failure::Busy);
            }
        }
        if self.used.contains(&id) {
            return Err(Failure::Denied);
        }
        self.active = None; // joins a terminal thread before another can own the PCM.
        let shared = Arc::new(Mutex::new(Shared {
            phase: Phase::Authorizing,
            peer: Some(credentials.peer_key),
            pcm_opened: false,
            failure: None,
            counters: Counters::default(),
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (authorization, _unused) = mpsc::sync_channel(1);
        let (worker_shared, worker_stop) = (shared.clone(), stop.clone());
        let core_socket = self.core_socket.clone();
        let handle = thread::Builder::new()
            .name("simhub-pcm-link".into())
            .spawn(move || {
                let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    pcm_link_loop(stream, core_socket, credentials, &worker_stop, &worker_shared)
                }));
                if let Ok(mut s) = worker_shared.lock() {
                    s.phase = Phase::Closed;
                    s.failure = match result {
                        Ok(Ok(())) => None,
                        Ok(Err(e)) => Some(e),
                        Err(_) => Some(Failure::Unavailable),
                    };
                    eprintln!("pcm_link_closed failure={:?} pcm_opened={} captured={} sent={} received={} played={} dropped={} xruns={}", s.failure, s.pcm_opened, s.counters.captured, s.counters.sent, s.counters.received, s.counters.played, s.counters.dropped, s.counters.xruns);
                }
            })
            .map_err(|_| Failure::Unavailable)?;
        self.active = Some(Active {
            id: id.clone(),
            peer_ip: IpAddr::V4(std::net::Ipv4Addr::LOCALHOST),
            bind_ip: self.bind_ip,
            offer: String::new(),
            answer: String::new(),
            shared,
            stop,
            authorization,
            thread: Some(handle),
        });
        self.used.push_back(id);
        if self.used.len() > 32 {
            self.used.pop_front();
        }
        Ok(())
    }
    fn idle(&self) -> bool {
        self.active.as_ref().is_none_or(Active::finished)
    }
    fn active(&self, id: &str) -> Result<&Active> {
        self.active
            .as_ref()
            .filter(|a| a.id == id)
            .ok_or(Failure::Closed)
    }
    fn process(&mut self, command: Command) -> Result<Snapshot> {
        match command {
            Command::Prepare {
                session,
                peer_ip,
                offer,
                bind_ip,
            } => self.prepare_on(session, peer_ip, offer, bind_ip),
            Command::StopAll { session } => {
                self.active = None; // stops and joins the old owner before acknowledging takeover.
                Ok(Snapshot {
                    session,
                    phase: Phase::Closed,
                    peer_key: None,
                    answer: None,
                    pcm_opened: false,
                    failure: None,
                    counters: Counters::default(),
                })
            }
            Command::Inspect { session } => self.active(&session)?.snapshot(false),
            Command::Stop { session } => {
                let active = self.active(&session)?;
                active.stop();
                active.snapshot(false)
            }
            Command::Authorize {
                session,
                credentials,
            } => {
                let active = self.active(&session)?;
                let accepted = {
                    let mut s = active.shared.lock().map_err(|_| Failure::Unavailable)?;
                    if s.phase == Phase::Verified
                        && s.peer == Some(credentials.peer_key)
                        && !active.stop.load(Ordering::Acquire)
                    {
                        s.phase = Phase::Authorizing;
                        true
                    } else {
                        false
                    }
                };
                if !accepted {
                    active.stop();
                    return Err(Failure::Denied);
                }
                if active.authorization.try_send(credentials).is_err() {
                    active.stop();
                    return Err(Failure::Closed);
                }
                active.snapshot(false)
            }
        }
    }
}

fn stopped(stop: &AtomicBool) -> Result<()> {
    if stop.load(Ordering::Acquire) {
        Err(Failure::Closed)
    } else {
        Ok(())
    }
}
fn pcm_failure(error: rustsimhub_media::Error) -> Failure {
    match error {
        rustsimhub_media::Error::Denied | rustsimhub_media::Error::Expired => Failure::Denied,
        _ => Failure::Unavailable,
    }
}
fn finish_audio(result: Result<()>, requested_stop: bool) -> Result<()> {
    match result {
        Err(Failure::Closed | Failure::Denied) if requested_stop => Ok(()),
        other => other,
    }
}
fn rtc_failure(stage: &'static str, error: rustsimhub_audio_alsa::rtc::Error) -> Failure {
    // Fixed enum and stage only. Never print SDP, addresses, keys or audio.
    eprintln!("worker_rtc_failure stage={stage} kind={error:?}");
    Failure::Closed
}
/// One raw-PCM session: Core redeems the credentials first, then the sound
/// device opens, and the Core pulse keeps the permit alive exactly as for a
/// WebRTC session. The link closing ends the session; nothing is retried.
fn pcm_link_loop(
    mut stream: std::os::unix::net::UnixStream,
    core_socket: PathBuf,
    credentials: Credentials,
    stop: &Arc<AtomicBool>,
    shared: &Arc<Mutex<Shared>>,
) -> Result<()> {
    use std::io::{ErrorKind, Read, Write};
    stopped(stop)?;
    stream
        .set_nonblocking(true)
        .map_err(|_| Failure::Unavailable)?;
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::Unavailable)?;
    runtime.block_on(async {
        let mut client = Client::redeem(&core_socket, CORE_UID, credentials)
            .await
            .map_err(|_| Failure::Denied)?;
        stopped(stop)?;
        let permit = client.permit();
        let (audio_stop, audio_shared) = (stop.clone(), shared.clone());
        let audio = thread::Builder::new()
            .name("simhub-pcm".into())
            .spawn(move || {
                stopped(&audio_stop)?;
                let device = rustsimhub_audio_alsa::UfiDuplex::open(&permit, local::now_ms)
                    .map_err(|_| Failure::Unavailable)?;
                let mut pump = Pump::new(device, permit, local::now_ms()).map_err(|_| Failure::Denied)?;
                {
                    let mut s = audio_shared.lock().map_err(|_| Failure::Unavailable)?;
                    s.pcm_opened = true;
                    if !audio_stop.load(Ordering::Acquire) {
                        s.phase = Phase::Active;
                    }
                }
                let mut framer = crate::pcm_link::Framer::default();
                let (mut sent, mut received, mut unsent) = (0u64, 0u64, 0u64);
                let mut next_stats = Instant::now();
                let result = (|| loop {
                    stopped(&audio_stop)?;
                    pump.step(local::now_ms()).map_err(pcm_failure)?;
                    while let Some(frame) = pump.capture(local::now_ms()).map_err(pcm_failure)? {
                        match stream.write(&crate::pcm_link::encode(&frame)) {
                            Ok(n) if n == rustsimhub_media::FRAME_BYTES => sent += 1,
                            // A slow reader loses this frame; a partial write would
                            // desynchronise the stream, so the link is closed instead.
                            Ok(_) => return Err(Failure::Closed),
                            Err(e) if e.kind() == ErrorKind::WouldBlock => unsent += 1,
                            Err(_) => return Err(Failure::Closed),
                        }
                    }
                    let mut bytes = [0u8; 4 * rustsimhub_media::FRAME_BYTES];
                    loop {
                        match stream.read(&mut bytes) {
                            Ok(0) => return Err(Failure::Closed),
                            Ok(n) => {
                                for frame in framer.push(&bytes[..n], local::now_ms()) {
                                    received += 1;
                                    pump.enqueue(frame, local::now_ms()).map_err(pcm_failure)?;
                                }
                            }
                            Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                            Err(_) => return Err(Failure::Closed),
                        }
                    }
                    if Instant::now() >= next_stats {
                        let stats = pump.stats();
                        if let Ok(mut s) = audio_shared.lock() {
                            s.counters = Counters {
                                sent,
                                received,
                                captured: stats.captured_frames,
                                played: stats.played_frames,
                                dropped: stats.dropped_frames + framer.dropped + unsent,
                                xruns: stats.xruns,
                            };
                        }
                        next_stats = Instant::now() + Duration::from_millis(100);
                    }
                    thread::sleep(Duration::from_millis(2));
                })();
                let stats = pump.stats();
                eprintln!("pcm_link_levels capture_peak={} playback_peak={} silence_frames={}",
                    stats.capture_peak, stats.playback_peak, stats.silence_frames);
                pump.close();
                result
            })
            .map_err(|_| Failure::Unavailable)?;
        let mut pulse = tokio::time::interval(Duration::from_millis(250));
        pulse.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut failure = None;
        while !audio.is_finished() {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_millis(20)) => { if stop.load(Ordering::Acquire) { break; } },
                _ = pulse.tick() => { if client.pulse().await.is_err() { failure = Some(Failure::Denied); break; } }
            }
        }
        let requested_stop = stop.load(Ordering::Acquire);
        drop(client); // invalidates the PCM permit before the join.
        stop.store(true, Ordering::Release);
        let result: Result<()> = audio.join().map_err(|_| Failure::Unavailable)?;
        if let Some(f) = failure {
            return Err(f);
        }
        match result {
            // The gateway hanging up its side is how a PCM session normally ends.
            Err(Failure::Closed) if !requested_stop => Ok(()),
            other => finish_audio(other, requested_stop),
        }
    })
}

/// Accepts one PCM link from Edge: hello, exclusivity check, accept byte.
async fn handle_pcm(mut stream: UnixStream, manager: Arc<Mutex<Manager>>) -> Result<()> {
    let hello = timeout(Duration::from_secs(1), async {
        let length = stream.read_u32().await.map_err(|_| Failure::Closed)? as usize;
        if length == 0 || length > crate::pcm_link::MAX_HELLO {
            return Err(Failure::BadRequest);
        }
        let mut body = vec![0; length];
        stream
            .read_exact(&mut body)
            .await
            .map_err(|_| Failure::Closed)?;
        crate::pcm_link::parse_hello(&body).ok_or(Failure::BadRequest)
    })
    .await
    .map_err(|_| Failure::Timeout)??;
    // The accept byte is written before the session thread can write audio.
    timeout(
        Duration::from_secs(1),
        stream.write_all(&[crate::pcm_link::ACCEPTED]),
    )
    .await
    .map_err(|_| Failure::Timeout)?
    .map_err(|_| Failure::Closed)?;
    let stream = stream.into_std().map_err(|_| Failure::Unavailable)?;
    manager.lock().map_err(|_| Failure::Unavailable)?.start_pcm(
        hello.session,
        hello.credentials,
        stream,
    )
}

fn session_loop(
    mut session: Session,
    socket: UdpSocket,
    core_socket: PathBuf,
    authorization: mpsc::Receiver<Credentials>,
    stop: &Arc<AtomicBool>,
    shared: &Arc<Mutex<Shared>>,
) -> Result<()> {
    let handshaking = Instant::now();
    let handshake_end = Instant::now() + Duration::from_secs(15);
    while session.verified_peer().is_none() {
        stopped(stop)?;
        if Instant::now() >= handshake_end {
            return Err(Failure::Timeout);
        }
        session
            .service(&socket, local::now_ms())
            .map_err(|_| Failure::Closed)?;
        thread::sleep(Duration::from_millis(2));
    }
    let peer = session.verified_peer().ok_or(Failure::Denied)?;
    eprintln!(
        "worker_preflight stage=verified elapsed_ms={}",
        handshaking.elapsed().as_millis()
    );
    {
        let mut s = shared.lock().map_err(|_| Failure::Unavailable)?;
        s.peer = Some(peer);
        if s.phase == Phase::Handshaking {
            s.phase = Phase::Verified;
        }
    }
    // A verified transport may wait for ringing after preconnection. This only
    // reserves one non-PCM session; Core ACTIVE/lease/ticket checks stay intact.
    let end = Instant::now() + Duration::from_secs(30);
    let credentials = loop {
        stopped(stop)?;
        if Instant::now() >= end {
            return Err(Failure::Timeout);
        }
        session
            .service(&socket, local::now_ms())
            .map_err(|_| Failure::Closed)?;
        match authorization.try_recv() {
            Ok(c) => break c,
            Err(mpsc::TryRecvError::Empty) => thread::sleep(Duration::from_millis(2)),
            Err(_) => return Err(Failure::Closed),
        }
    };
    if credentials.peer_key != peer {
        return Err(Failure::Denied);
    }
    stopped(stop)?;
    let activating = Instant::now();
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| Failure::Unavailable)?;
    runtime.block_on(async {
        let mut client=Client::redeem(&core_socket,CORE_UID,credentials).await.map_err(|_|Failure::Denied)?;
        stopped(stop)?;
        let permit=client.permit();
        session.authorize(permit.clone(),peer,local::now_ms()).map_err(|_|Failure::Denied)?;
        let audio_stop=stop.clone();let audio_shared=shared.clone();
        let audio=thread::Builder::new().name("simhub-pcm".into()).spawn(move|| {
            stopped(&audio_stop)?;
            let device=rustsimhub_audio_alsa::UfiDuplex::open(&permit,local::now_ms).map_err(|_|Failure::Unavailable)?;
            let mut pump=Pump::new(device,permit,local::now_ms()).map_err(|_|Failure::Denied)?;
            eprintln!("worker_activation elapsed_ms={}", activating.elapsed().as_millis());
            {let mut s=audio_shared.lock().map_err(|_|Failure::Unavailable)?;s.pcm_opened=true;if !audio_stop.load(Ordering::Acquire){s.phase=Phase::Active;}}
            let mut next_stats=Instant::now();
            let mut previous=Instant::now();let mut max_loop=0u128;let mut max_service=0u128;let mut max_step=0u128;let mut max_codec=0u128;
            let result=(|| {
                loop {
                    stopped(&audio_stop)?;
                    let tick=Instant::now();max_loop=max_loop.max(tick.duration_since(previous).as_micros());previous=tick;
                    let serviced=session.service(&socket,local::now_ms());max_service=max_service.max(tick.elapsed().as_micros());serviced.map_err(|e|rtc_failure("service",e))?;
                    let tick=Instant::now();let stepped=pump.step(local::now_ms());max_step=max_step.max(tick.elapsed().as_micros());stepped.map_err(pcm_failure)?;
                    let tick=Instant::now();
                    while let Some(frame)=pump.capture(local::now_ms()).map_err(pcm_failure)? {
                        session.send(&socket,&frame,local::now_ms()).map_err(|e|rtc_failure("send",e))?;
                    }
                    while let Some(frame)=session.receive(local::now_ms()).map_err(|e|rtc_failure("receive",e))? {
                        pump.enqueue(frame,local::now_ms()).map_err(pcm_failure)?;
                    }
                    max_codec=max_codec.max(tick.elapsed().as_micros());
                    if Instant::now()>=next_stats {update_stats(&audio_shared,&session,pump.stats());next_stats=Instant::now()+Duration::from_millis(100);}
                    thread::sleep(Duration::from_millis(2));
                }
            })();
            eprintln!("worker_timing max_loop_us={max_loop} max_service_us={max_service} max_pcm_step_us={max_step} max_codec_us={max_codec}");
            pump.close();session.close();update_stats(&audio_shared,&session,pump.stats());result
        }).map_err(|_|Failure::Unavailable)?;
        let mut pulse=tokio::time::interval(Duration::from_millis(250));pulse.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut failure=None;
        while !audio.is_finished(){
            tokio::select! {
                _=tokio::time::sleep(Duration::from_millis(20))=>{if stop.load(Ordering::Acquire){break;}},
                _=pulse.tick()=>{if client.pulse().await.is_err(){failure=Some(Failure::Denied);break;}}
            }
        }
        let requested_stop=stop.load(Ordering::Acquire);
        drop(client); // invalidates the PCM and codec permits before the join.
        stop.store(true,Ordering::Release);
        let result=audio.join().map_err(|_|Failure::Unavailable)?;
        if let Some(f)=failure {return Err(f);}
        finish_audio(result,requested_stop)
    })
}
fn update_stats(shared: &Arc<Mutex<Shared>>, session: &Session, stats: rustsimhub_media::Stats) {
    if let Ok(mut s) = shared.lock() {
        s.counters = Counters {
            sent: session.sent_frames,
            received: session.received_frames,
            captured: stats.captured_frames,
            played: stats.played_frames,
            dropped: stats.dropped_frames + session.dropped_frames,
            xruns: stats.xruns,
        };
    }
}

async fn handle(mut stream: UnixStream, manager: Arc<Mutex<Manager>>) -> Result<()> {
    let request = timeout(Duration::from_secs(1), async {
        let length = stream.read_u32().await.map_err(|_| Failure::Closed)? as usize;
        if length == 0 || length > wire::MAX_FRAME {
            return Err(Failure::BadRequest);
        }
        let mut body = vec![0; length];
        stream
            .read_exact(&mut body)
            .await
            .map_err(|_| Failure::Closed)?;
        wire::parse(&body).map_err(|_| Failure::BadRequest)
    })
    .await
    .map_err(|_| Failure::Timeout)??;
    let result = manager
        .lock()
        .map_err(|_| Failure::Unavailable)?
        .process(request.command);
    let bytes = serde_json::to_vec(&wire::Reply {
        protocol: wire::PROTOCOL,
        id: request.id,
        result,
    })
    .map_err(|_| Failure::Unavailable)?;
    if bytes.len() > wire::MAX_FRAME {
        return Err(Failure::Unavailable);
    }
    timeout(Duration::from_secs(1), async {
        stream
            .write_u32(bytes.len() as u32)
            .await
            .map_err(|_| Failure::Closed)?;
        stream.write_all(&bytes).await.map_err(|_| Failure::Closed)
    })
    .await
    .map_err(|_| Failure::Timeout)?
}
async fn serve(
    listener: UnixListener,
    pcm: Option<UnixListener>,
    manager: Arc<Mutex<Manager>>,
    allowed_uid: u32,
) -> Result<()> {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .map_err(|_| Failure::Unavailable)?;
    let mut interrupt = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::interrupt())
        .map_err(|_| Failure::Unavailable)?;
    let mut tasks = JoinSet::new();
    // The first tick fires at once, so the first call after a start is fast too.
    let mut idle = tokio::time::interval(Duration::from_secs(5));
    idle.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        let accepted = tokio::select! {
            _=term.recv()=>break,_=interrupt.recv()=>break,
            _=tasks.join_next(),if !tasks.is_empty()=>continue,
            _=idle.tick()=>{
                // Never while a session runs: this would compete with its audio.
                if !rtc::certificate_ready() && manager.lock().is_ok_and(|m| m.idle()) {
                    let _ = thread::Builder::new()
                        .name("simhub-cert".into())
                        .spawn(rtc::prepare_certificate);
                }
                continue
            },
            link=async { pcm.as_ref().expect("guarded").accept().await },if pcm.is_some()=>{
                if let Ok((stream, _)) = link {
                    if stream.peer_cred().map(|c| c.uid()).ok() == Some(allowed_uid) && tasks.len() < 4 {
                        let manager = manager.clone();
                        tasks.spawn(async move { let _ = handle_pcm(stream, manager).await; });
                    }
                }
                continue
            },
            result=listener.accept()=>result,
        };
        let (stream, _) = accepted.map_err(|_| Failure::Unavailable)?;
        if stream.peer_cred().map(|c| c.uid()).ok() != Some(allowed_uid) || tasks.len() >= 4 {
            continue;
        }
        let manager = manager.clone();
        tasks.spawn(async move {
            let _ = handle(stream, manager).await;
        });
    }
    tasks.abort_all();
    while tasks.join_next().await.is_some() {}
    if let Ok(mut manager) = manager.lock() {
        manager.active = None;
    }
    Ok(())
}
/// Calls from outside the home network, only where a relay is registered beside
/// this configuration. Whatever happens there, local calls keep working.
#[cfg(feature = "turn-relay")]
struct Remote {
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    thread: Option<JoinHandle<()>>,
}
#[cfg(feature = "turn-relay")]
impl Remote {
    fn start(config: &Path) -> Option<Self> {
        let path = config.with_file_name("remote.json");
        std::fs::symlink_metadata(&path).ok()?;
        let bytes = crate::rtc_lan::read(&path, 24_576)
            .map_err(|reason| eprintln!("remote media unavailable: {reason}"))
            .ok()?;
        let (stop, stopped) = tokio::sync::oneshot::channel::<()>();
        let thread = thread::Builder::new()
            .name("simhub-remote".into())
            .spawn(move || {
                let stopped = async {
                    let _ = stopped.await;
                };
                match rustsimhub_audio_alsa::remote_worker::run_until(&bytes, stopped) {
                    Ok(()) => eprintln!("remote media stopped"),
                    Err(reason) => eprintln!("remote media unavailable: {reason}"),
                }
            })
            .ok()?;
        Some(Self {
            stop: Some(stop),
            thread: Some(thread),
        })
    }
}
#[cfg(feature = "turn-relay")]
impl Drop for Remote {
    fn drop(&mut self) {
        self.stop.take(); // wakes the worker, which closes its sound device first.
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

pub fn run(path: &str) -> std::result::Result<(), &'static str> {
    if rustix::process::geteuid().as_raw() != MEDIA_UID
        || !crate::trusted::service_uid("rustsimhub-media", MEDIA_UID)
        || !crate::trusted::service_uid("rustsimhub-edge", EDGE_UID)
        || !crate::trusted::service_uid("rustsimhub-core", CORE_UID)
    {
        return Err("fixed service identities required");
    }
    let config: Config = serde_json::from_slice(&crate::rtc_lan::read(Path::new(path), 4096)?)
        .map_err(|_| "invalid private worker configuration")?;
    if !wire::local_ip(config.bind_ip)
        || config.additional_bind_ips.len() > 3
        || config
            .additional_bind_ips
            .iter()
            .any(|ip| !wire::local_ip(*ip))
        || [&config.control_socket, &config.core_socket]
            .iter()
            .any(|p| {
                !p.is_absolute()
                    || p.to_str().is_none_or(|s| s.len() > 100)
                    || p.components().any(|c| {
                        matches!(
                            c,
                            std::path::Component::ParentDir | std::path::Component::CurDir
                        )
                    })
            })
    {
        return Err("explicit local worker endpoints required");
    }
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| "worker runtime unavailable")?;
    runtime.block_on(async {
        let (listener, _guard) = crate::control_socket::bind(&config.control_socket)?;
        // The raw-PCM link for the local gateway sits beside the control socket, with the
        // same owner, group and mode. Without it the worker still serves WebRTC.
        let pcm = config
            .control_socket
            .parent()
            .map(|dir| dir.join("pcm.sock"))
            .and_then(|path| crate::control_socket::bind(&path).ok());
        let (pcm, _pcm_guard) = match pcm {
            Some((listener, guard)) => (Some(listener), Some(guard)),
            None => (None, None),
        };
        let mut manager = Manager::new(config.core_socket, config.bind_ip);
        for ip in config.additional_bind_ips {
            if manager.allowed_bind_ips.contains(&ip) {
                return Err("duplicate worker bind address");
            }
            manager.allowed_bind_ips.push(ip);
        }
        let manager = Arc::new(Mutex::new(manager));
        #[cfg(feature = "turn-relay")]
        let _remote = Remote::start(Path::new(path));
        let result = serve(listener, pcm, manager.clone(), EDGE_UID).await;
        // Even an accept/runtime failure waits for all PCM/UDP owners to finish.
        if let Ok(mut m) = manager.lock() {
            m.active = None;
        }
        result.map_err(|_| "worker service failed")
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn trusted_bind_allowlist_and_edge_takeover_do_not_reuse_an_old_session() {
        let ip = "127.0.0.1".parse().unwrap();
        let other = "127.0.0.2".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (_, offer, _) = Session::offer(&socket, ip).unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        manager.current = Vec::new;
        assert!(matches!(
            manager.prepare_on(id('a'), ip, offer.clone(), Some(other)),
            Err(Failure::Denied)
        ));
        manager.allowed_bind_ips.push(other);
        assert!(manager.idle());
        assert!(manager
            .prepare_on(id('a'), ip, offer.clone(), Some(other))
            .unwrap()
            .answer
            .unwrap()
            .contains("127.0.0.2"));
        // No certificate is made while a session may need the processor.
        assert!(!manager.idle());
        assert!(matches!(
            manager.prepare_on(id('a'), ip, offer.clone(), Some(ip)),
            Err(Failure::Denied)
        ));
        let snapshot = manager
            .process(Command::StopAll { session: id('f') })
            .unwrap();
        assert_eq!(snapshot.phase, Phase::Closed);
        assert!(!snapshot.pcm_opened);
        assert!(manager.active.is_none());
        assert!(matches!(
            manager.prepare_on(id('a'), ip, offer.clone(), Some(other)),
            Err(Failure::Denied)
        ));
        manager.prepare_on(id('b'), ip, offer, Some(ip)).unwrap();
        manager
            .process(Command::StopAll { session: id('f') })
            .unwrap();
        assert!(manager.active.is_none());
    }
    #[test]
    fn current_wifi_address_is_accepted_but_other_addresses_stay_denied() {
        // After a Wi-Fi change the Edge passes the new wlan0 address it was reached on.
        let ip = "127.0.0.1".parse().unwrap();
        let moved: IpAddr = "127.0.0.3".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (_, offer, _) = Session::offer(&socket, ip).unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        manager.current = || vec!["127.0.0.3".parse().unwrap()];
        assert!(manager
            .prepare_on(id('a'), ip, offer.clone(), Some(moved))
            .unwrap()
            .answer
            .unwrap()
            .contains("127.0.0.3"));
        manager
            .process(Command::StopAll { session: id('f') })
            .unwrap();
        // An address that is neither configured nor on wlan0 now (e.g. usb0) is refused.
        assert!(matches!(
            manager.prepare_on(
                id('b'),
                ip,
                offer.clone(),
                Some("127.0.0.4".parse().unwrap())
            ),
            Err(Failure::Denied)
        ));
        // Once the old address is gone from wlan0 it is no longer accepted.
        manager.current = Vec::new;
        assert!(matches!(
            manager.prepare_on(id('c'), ip, offer, Some(moved)),
            Err(Failure::Denied)
        ));
    }
    #[test]
    fn pcm_faults_and_unexpected_transport_close_are_not_successful_stop() {
        assert_eq!(
            finish_audio(Err(Failure::Closed), false),
            Err(Failure::Closed)
        );
        assert_eq!(
            finish_audio(Err(Failure::Denied), false),
            Err(Failure::Denied)
        );
        assert!(finish_audio(Err(Failure::Closed), true).is_ok());
        assert!(finish_audio(Err(Failure::Denied), true).is_ok());
        assert_eq!(
            finish_audio(Err(Failure::Unavailable), true),
            Err(Failure::Unavailable)
        );
        assert_eq!(
            pcm_failure(rustsimhub_media::Error::XrunLimit),
            Failure::Unavailable
        );
        assert_eq!(
            pcm_failure(rustsimhub_media::Error::Device),
            Failure::Unavailable
        );
        assert_eq!(
            pcm_failure(rustsimhub_media::Error::Expired),
            Failure::Denied
        );
    }
    #[tokio::test]
    async fn incomplete_control_frame_expires_without_creating_a_session() {
        let (_client, server) = UnixStream::pair().unwrap();
        let manager = Arc::new(Mutex::new(Manager::new(
            PathBuf::from("/absent/core.sock"),
            "127.0.0.1".parse().unwrap(),
        )));
        assert!(matches!(
            handle(server, manager.clone()).await,
            Err(Failure::Timeout)
        ));
        assert!(manager.lock().unwrap().active.is_none());
    }
    fn id(n: char) -> String {
        n.to_string().repeat(32)
    }
    fn credentials(peer: [u8; 32]) -> Credentials {
        Credentials {
            ticket: [9; 32],
            peer_key: peer,
            boot: "a".repeat(64),
        }
    }
    fn verify_peer(manager: &Manager, peer: &mut Session, socket: &UdpSocket) -> [u8; 32] {
        let end = Instant::now() + Duration::from_secs(5);
        loop {
            peer.service(socket, local::now_ms()).unwrap();
            let snapshot = manager.active(&id('a')).unwrap().snapshot(false).unwrap();
            assert!(!snapshot.pcm_opened);
            if snapshot.phase == Phase::Verified {
                return snapshot.peer_key.unwrap();
            }
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(2));
        }
    }
    fn await_closed(manager: &Manager) -> Snapshot {
        let end = Instant::now() + Duration::from_secs(2);
        loop {
            let snapshot = manager.active(&id('a')).unwrap().snapshot(false).unwrap();
            if snapshot.phase == Phase::Closed {
                return snapshot;
            }
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(2));
        }
    }
    #[test]
    fn repeated_prepare_cannot_replace_live_session_or_restart_stopped_one() {
        let ip = "127.0.0.1".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (_, offer, _) = Session::offer(&socket, ip).unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        let first = manager.prepare(id('a'), ip, offer.clone()).unwrap();
        assert_eq!(first.phase, Phase::Handshaking);
        assert!(!first.pcm_opened);
        let repeated = manager.prepare(id('a'), ip, offer.clone()).unwrap();
        assert_eq!(first.answer, repeated.answer);
        assert!(matches!(
            manager.prepare(id('b'), ip, offer.clone()),
            Err(Failure::Busy)
        ));
        assert!(matches!(
            manager.prepare(id('a'), ip, offer.clone() + "changed"),
            Err(Failure::Denied)
        ));
        manager.process(Command::Stop { session: id('a') }).unwrap();
        assert!(!await_closed(&manager).pcm_opened);
        assert_eq!(
            manager.prepare(id('a'), ip, offer).unwrap().phase,
            Phase::Closed
        );
    }
    #[test]
    fn a_pcm_link_without_core_authority_never_opens_the_sound_device() {
        use std::io::Read;
        let ip = "127.0.0.1".parse().unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        let (edge, worker) = std::os::unix::net::UnixStream::pair().unwrap();
        manager
            .start_pcm(id('a'), credentials([3; 32]), worker)
            .unwrap();
        let closed = await_closed(&manager);
        assert!(!closed.pcm_opened, "no Core redemption, no PCM");
        assert_eq!(closed.failure, Some(Failure::Denied));
        // The worker's end is gone: Edge sees the link close, with no audio ever written.
        let mut edge = edge;
        edge.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        let mut bytes = [0u8; 8];
        assert_eq!(edge.read(&mut bytes).unwrap(), 0);
        let (_, again) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(
            matches!(
                manager.start_pcm(id('a'), credentials([3; 32]), again),
                Err(Failure::Denied)
            ),
            "a session id is single use"
        );
    }
    #[test]
    fn a_pcm_link_and_a_webrtc_session_share_one_slot() {
        let ip = "127.0.0.1".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (_, offer, _) = Session::offer(&socket, ip).unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        manager.prepare(id('a'), ip, offer.clone()).unwrap();
        let (_edge, worker) = std::os::unix::net::UnixStream::pair().unwrap();
        assert!(
            matches!(
                manager.start_pcm(id('b'), credentials([3; 32]), worker),
                Err(Failure::Busy)
            ),
            "a live WebRTC session keeps the slot"
        );
        manager.process(Command::Stop { session: id('a') }).unwrap();
        await_closed(&manager);
        let (_edge, worker) = std::os::unix::net::UnixStream::pair().unwrap();
        manager
            .start_pcm(id('b'), credentials([3; 32]), worker)
            .unwrap();
        // The PCM link holds the slot until it has finished.
        let busy = manager.prepare(id('c'), ip, offer.clone());
        let end = Instant::now() + Duration::from_secs(2);
        while !manager.active.as_ref().unwrap().finished() {
            assert!(Instant::now() < end);
            thread::sleep(Duration::from_millis(2));
        }
        assert!(
            matches!(busy, Err(Failure::Busy)) || busy.is_ok(),
            "either it was still running or already done"
        );
        assert_eq!(
            manager.prepare(id('d'), ip, offer).unwrap().phase,
            Phase::Handshaking
        );
    }
    #[tokio::test]
    async fn a_malformed_pcm_hello_is_refused_before_any_session_exists() {
        let ip = "127.0.0.1".parse().unwrap();
        let manager = Arc::new(Mutex::new(Manager::new(
            PathBuf::from("/absent/core.sock"),
            ip,
        )));
        for body in [
            &b"{}"[..],
            br#"{"protocol":1,"session":"short","credentials":{}}"#,
        ] {
            let (mut edge, worker) = UnixStream::pair().unwrap();
            edge.write_u32(body.len() as u32).await.unwrap();
            edge.write_all(body).await.unwrap();
            assert!(matches!(
                handle_pcm(worker, manager.clone()).await,
                Err(Failure::BadRequest)
            ));
            let mut byte = [0u8; 1];
            assert_eq!(edge.read(&mut byte).await.unwrap(), 0, "no accept byte");
        }
        let (mut edge, worker) = UnixStream::pair().unwrap();
        edge.write_u32(crate::pcm_link::MAX_HELLO as u32 + 1)
            .await
            .unwrap();
        assert!(matches!(
            handle_pcm(worker, manager.clone()).await,
            Err(Failure::BadRequest)
        ));
        assert!(manager.lock().unwrap().active.is_none());
    }
    #[test]
    fn premature_authorization_cannot_open_pcm_or_reuse_a_session() {
        let ip = "127.0.0.1".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (_, offer, _) = Session::offer(&socket, ip).unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        manager.prepare(id('a'), ip, offer).unwrap();
        assert!(matches!(
            manager.process(Command::Authorize {
                session: id('a'),
                credentials: credentials([0; 32])
            }),
            Err(Failure::Denied)
        ));
        assert!(!await_closed(&manager).pcm_opened);
    }
    #[test]
    fn real_dtls_does_not_open_pcm_and_substituted_ticket_stops_before_core() {
        let ip = "127.0.0.1".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (mut peer, offer, pending) = Session::offer(&socket, ip).unwrap();
        let mut manager = Manager::new(PathBuf::from("/absent/core.sock"), ip);
        let answer = manager.prepare(id('a'), ip, offer).unwrap().answer.unwrap();
        peer.accept_answer(&socket, pending, &answer).unwrap();
        let actual = verify_peer(&manager, &mut peer, &socket);
        assert_ne!(actual, [0; 32]);
        assert!(matches!(
            manager.process(Command::Authorize {
                session: id('a'),
                credentials: credentials([0; 32])
            }),
            Err(Failure::Denied)
        ));
        assert!(!await_closed(&manager).pcm_opened);
    }
    #[test]
    fn verified_peer_still_requires_actual_core_identity_and_consumed_permission() {
        let ip = "127.0.0.1".parse().unwrap();
        let socket = UdpSocket::bind((ip, 0)).unwrap();
        let (mut peer, offer, pending) = Session::offer(&socket, ip).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let core = dir.path().join("core.sock");
        let _fake = std::os::unix::net::UnixListener::bind(&core).unwrap();
        let mut manager = Manager::new(core, ip);
        let answer = manager.prepare(id('a'), ip, offer).unwrap().answer.unwrap();
        peer.accept_answer(&socket, pending, &answer).unwrap();
        let actual = verify_peer(&manager, &mut peer, &socket);
        manager
            .process(Command::Authorize {
                session: id('a'),
                credentials: credentials(actual),
            })
            .unwrap();
        let closed = await_closed(&manager);
        assert!(!closed.pcm_opened);
        assert_eq!(closed.failure, Some(Failure::Denied));
    }
}
