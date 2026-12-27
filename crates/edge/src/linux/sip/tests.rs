use super::super::{
    media, router,
    tests::{app, request},
};
use super::*;
use serde_json::json;
use std::{
    os::unix::fs::{MetadataExt, PermissionsExt},
    sync::{Arc, Mutex},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixListener,
    time::timeout,
};
use tower::ServiceExt;
const TIME: Duration = Duration::from_secs(4);

#[test]
fn sip_policy_and_malformed_input() {
    assert_eq!(number("sip:912345@host"), Some("12345"));
    assert_eq!(number("sip:*1*+12345@host"), Some("+12345"));
    for uri in ["sip:12345@host", "sip:9*123#@host", "sip:99@host"] {
        assert!(number(uri).is_none())
    }
    assert!(Audio::offered(
        "c=IN IP4 192.168.9.8\r\nm=audio 4000 RTP/AVP 8",
        "192.168.9.9".parse().unwrap()
    )
    .is_none());
    assert!(Audio::offered("m=audio 4000 RTP/AVP 18", "192.168.9.9".parse().unwrap()).is_none());
    assert!(Packet::parse(
        b"REGISTER sip:x SIP/2.0\r\nCSeq: 1 REGISTER\r\n\r\n",
        "127.0.0.1:5060".parse().unwrap()
    )
    .is_none());
    assert_eq!(
        subnet(
            "192.168.9.9".parse().unwrap(),
            "wlan0 0009A8C0 00000000 1 0 0 0 00FFFFFF"
        ),
        Some(0xffffff00)
    );
}
#[tokio::test]
async fn sip_agent_is_not_a_browser_api() {
    let d = tempfile::tempdir().unwrap();
    let body = serde_json::to_vec(
        &json!({"protocol":2,"id":"test","command":command("","",0,0,"poll","","")}),
    )
    .unwrap();
    rustsimhub_wire::parse_auth_request(&body).unwrap();
    let response = router(app(d.path().join("missing.sock")))
        .oneshot(request("https://localhost:8443", "localhost:8443", body))
        .await
        .unwrap();
    assert_eq!(response.status(), 403);
}
async fn read(sock: &UdpSocket) -> Packet {
    let mut bytes = [0; 8192];
    let (n, peer) = timeout(TIME, sock.recv_from(&mut bytes))
        .await
        .unwrap()
        .unwrap();
    Packet::parse(&bytes[..n], peer).unwrap()
}
async fn put(sock: &UdpSocket, text: &str) {
    sock.send(text.as_bytes()).await.unwrap();
}
fn in_dialog(p: &Packet, method: &str, seq: u32, body: &str) -> String {
    let (from, to) = if p.code == 0 {
        (&p.to, &p.from)
    } else {
        (&p.from, &p.to)
    };
    let ty = if body.is_empty() {
        ""
    } else {
        "Content-Type: application/dtmf-relay\r\n"
    };
    format!("{method} sip:sim@{} SIP/2.0\r\nVia: SIP/2.0/UDP phone;branch=z9hG4bK{}\r\nFrom: {from}\r\nTo: {to}\r\nCall-ID: {}\r\nCSeq: {seq} {method}\r\n{ty}Content-Length: {}\r\n\r\n{body}",p.peer,random(),p.id,body.len())
}
async fn exchange(sock: &UdpSocket, msg: &str, code: u16) {
    put(sock, msg).await;
    let reply = read(sock).await;
    assert_eq!(reply.code, code);
    assert_eq!(reply.method, "INFO");
    assert!(reply.body.is_empty());
}
async fn login(sock: &UdpSocket, x: u16, pass: &str, method: &str, body: &str) -> String {
    let local = sock.local_addr().unwrap();
    let host = sock.peer_addr().unwrap();
    let uri = if method == "REGISTER" {
        format!("sip:{host}")
    } else {
        format!("sip:912345@{host}")
    };
    let id = random();
    let msg = |seq, auth: &str| {
        format!("{method} {uri} SIP/2.0\r\nVia: SIP/2.0/UDP {local};branch=z9hG4bK{};rport\r\nFrom: <sip:{x}@{host}>;tag=phone\r\nTo: <sip:{x}@{host}>\r\nContact: <sip:{x}@{local}>\r\nCall-ID: {id}\r\nCSeq: {seq} {method}\r\n{auth}Content-Length: {}\r\n\r\n{body}",random(),body.len())
    };
    put(sock, &msg(1, "")).await;
    let mut data = [0; 4096];
    let n = timeout(TIME, sock.recv(&mut data)).await.unwrap().unwrap();
    let response = std::str::from_utf8(&data[..n]).unwrap();
    assert!(response.starts_with("SIP/2.0 401"));
    let nonce = response
        .split("nonce=\"")
        .nth(1)
        .unwrap()
        .split('"')
        .next()
        .unwrap();
    let alg = if x == 201 { "SHA-256" } else { "MD5" };
    let mut ctx = digest_auth::AuthContext::new(x.to_string(), pass, uri.as_str());
    ctx.method = digest_auth::HttpMethod(method.into());
    let mut challenge = digest_auth::parse(&format!(
        "Digest realm=\"RustSimHub\", nonce=\"{nonce}\", algorithm={alg}, qop=\"auth\""
    ))
    .unwrap();
    let proof = challenge.respond(&ctx).unwrap();
    let signed = msg(2, &format!("Authorization: {proof}\r\n"));
    put(sock, &signed).await;
    signed
}
type Events = Arc<Mutex<Vec<(u16, String, String)>>>;
struct Station {
    addr: SocketAddr,
    pcm: UnixListener,
    log: Events,
    core: JoinHandle<()>,
    service: JoinHandle<()>,
}
fn station(dir: &tempfile::TempDir) -> Station {
    std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
    let mut a = app(dir.path().join("core.sock"));
    let listener = UnixListener::bind(a.socket.as_ref()).unwrap();
    let pcm = UnixListener::bind(dir.path().join("pcm.sock")).unwrap();
    a.media = Some(Arc::new(media::Bridge::isolated_pcm(
        dir.path().join("worker.sock"),
        dir.path().metadata().unwrap().uid(),
    )));
    let log = Arc::new(Mutex::new(Vec::new()));
    let events = log.clone();
    let core = tokio::spawn(async move {
        let mut active = false;
        let mut ring = false;
        let mut done = false;
        loop {
            let (mut s, _) = listener.accept().await.unwrap();
            let mut b = vec![0; s.read_u32().await.unwrap() as usize];
            s.read_exact(&mut b).await.unwrap();
            let request = rustsimhub_wire::parse_auth_request(&b).unwrap();
            let AuthCommand::SipAgent {
                registered,
                action,
                extension,
                value,
                ..
            } = request.command
            else {
                panic!()
            };
            let lose_reply = action == "digit" && value == "*";
            if action != "poll" && action != "check" {
                events
                    .lock()
                    .unwrap()
                    .push((extension, action.clone(), value))
            }
            if lose_reply {
                continue;
            }
            if registered == 7 && !done {
                ring = true
            }
            let result = match action.as_str() {
                "poll" if ring || active => {
                    json!({"ring":7,"outbound":7,"owned":active,"live":[{"id":"test","incoming":ring,"number":"12345","ringing":!active,"active":active}]})
                }
                "poll" => json!({"ring":7,"outbound":7,"live":[]}),
                "answer" => {
                    active = true;
                    json!({"ok":true})
                }
                "media" => {
                    json!({"session":"b".repeat(32),"credentials":{"ticket":vec![1;32],"peer_key":vec![2;32],"boot":"synthetic"}})
                }
                "hangup" => {
                    active = false;
                    ring = false;
                    done = true;
                    json!({"ok":true})
                }
                "dial" => {
                    active = true;
                    json!({"call":"test"})
                }
                _ => json!({"ok":true}),
            };
            let reply =
                serde_json::to_vec(&json!({"id":request.id,"protocol":2,"result":result})).unwrap();
            s.write_u32(reply.len() as u32).await.unwrap();
            s.write_all(&reply).await.unwrap();
        }
    });
    let sock = socket(Ipv4Addr::LOCALHOST, 0).unwrap();
    let addr = sock.local_addr().unwrap();
    let mut server = Server::new(
        a,
        sock,
        0xff000000,
        json!({"generation":"a","passwords":["one","two","three"],"ring":7,"outbound":7}),
    )
    .unwrap();
    let service = tokio::spawn(async move { server.run().await });
    Station {
        addr,
        pcm,
        log,
        core,
        service,
    }
}
#[tokio::test]
async fn sip_three_udp_phones_race_one_answer_pcm_both_ways_digits_and_no_redial() {
    let dir = tempfile::tempdir().unwrap();
    let Station {
        addr,
        pcm,
        log,
        core,
        service,
    } = station(&dir);
    let mut clients = vec![];
    for (i, password) in ["one", "two", "three"].into_iter().enumerate() {
        let client = socket(Ipv4Addr::new(127, 0, 0, 2 + i as u8), 0).unwrap();
        client.connect(addr).await.unwrap();
        if i == 0 {
            login(&client, 201, "incorrect", "REGISTER", "").await;
            assert_eq!(read(&client).await.code, 401)
        }
        login(&client, 201 + i as u16, password, "REGISTER", "").await;
        assert_eq!(read(&client).await.code, 200);
        clients.push(client);
    }
    let mut offers = vec![];
    for phone in &clients {
        let p = read(phone).await;
        assert_eq!(p.method, "INVITE");
        put(phone, &p.reply("180 Ringing", "", "")).await;
        offers.push(p);
    }
    let winner = &clients[1];
    let voice = socket(Ipv4Addr::new(127, 0, 0, 3), 0).unwrap();
    let remote = Audio::offered(&offers[1].body, addr.ip()).unwrap();
    voice.connect(remote.addr).await.unwrap();
    let answer = offers[1].reply("200 OK", "", &sdp(voice.local_addr().unwrap(), None));
    put(winner, &answer).await;
    let ack = read(winner).await;
    assert_eq!(ack.method, "ACK");
    for i in [0, 2] {
        let cancel = read(&clients[i]).await;
        assert_eq!(cancel.method, "CANCEL");
        put(&clients[i], &cancel.reply("200 OK", "", "")).await;
    }
    put(
        &clients[0],
        &offers[0].reply("200 OK", "", &sdp(clients[0].local_addr().unwrap(), None)),
    )
    .await;
    assert_eq!(read(&clients[0]).await.method, "ACK");
    let late_bye = read(&clients[0]).await;
    assert_eq!(late_bye.method, "BYE");
    put(&clients[0], &late_bye.reply("200 OK", "", "")).await;
    put(winner, &answer).await;
    assert_eq!(read(winner).await.method, "ACK");
    let (mut media, _) = timeout(TIME, pcm.accept()).await.unwrap().unwrap();
    let mut hello = vec![0; media.read_u32().await.unwrap() as usize];
    media.read_exact(&mut hello).await.unwrap();
    media.write_u8(1).await.unwrap();
    media.write_all(&[12; 640]).await.unwrap();
    let mut buf = [0; 640];
    assert_eq!(
        timeout(TIME, voice.recv(&mut buf)).await.unwrap().unwrap(),
        172
    );
    assert_eq!(buf[1] & 127, 8);
    assert_ne!(buf[12], 0xd5);
    let mut frame = [0x99; 172];
    frame[..4].copy_from_slice(&[128, 8, 0, 1]);
    voice.send(&frame).await.unwrap();
    timeout(TIME, async {
        loop {
            media.read_exact(&mut buf).await.unwrap();
            if buf[0] != 0 {
                break;
            }
        }
    })
    .await
    .unwrap();
    frame[1] = 101;
    frame[12] = 5;
    for seq in 2..=4 {
        frame[3] = seq;
        voice.send(&frame[..16]).await.unwrap();
    }
    let bye = in_dialog(&ack, "BYE", 3, "");
    put(&clients[0], &bye).await;
    assert_eq!(read(&clients[0]).await.code, 481);
    tokio::time::sleep(Duration::from_millis(100)).await;
    // A handset configured to send both RTP and INFO must not press twice.
    exchange(winner, &in_dialog(&ack, "INFO", 2, "Signal=5\r\n"), 488).await;
    put(winner, &bye).await;
    assert_eq!(read(winner).await.code, 200);
    let invite = login(
        winner,
        202,
        "two",
        "INVITE",
        &sdp(voice.local_addr().unwrap(), None),
    )
    .await;
    assert_eq!(read(winner).await.code, 100);
    assert_eq!(read(winner).await.code, 180);
    put(winner, &invite).await;
    assert_eq!(read(winner).await.code, 180);
    let (mut worker, _) = timeout(TIME, pcm.accept()).await.unwrap().unwrap();
    let mut hello = vec![0; worker.read_u32().await.unwrap() as usize];
    worker.read_exact(&mut hello).await.unwrap();
    worker.write_u8(1).await.unwrap();
    let success = read(winner).await;
    assert_eq!(success.code, 200);
    assert!(Audio::offered(&success.body, addr.ip()).is_some());
    let info = |seq, body: &str| in_dialog(&success, "INFO", seq, body);
    exchange(winner, &info(3, "Signal=0"), 488).await; // before ACK
    put(winner, &in_dialog(&success, "ACK", 2, "")).await;
    exchange(winner, &info(2, "Signal=0"), 500).await;
    let press = info(4, "Signal=#\r\nDuration=240\r\n");
    exchange(&clients[0], &press, 481).await;
    exchange(
        winner,
        &press.replace(&success.to, "<sip:sim@test>;tag=wrong"),
        481,
    )
    .await;
    exchange(winner, &press.replace(&success.id, "other"), 481).await;
    exchange(winner, &press, 200).await;
    exchange(winner, &press, 200).await; // exact retransmission
    exchange(winner, &info(4, "Signal=1"), 500).await; // different transaction
    exchange(winner, &info(5, "Signal=#\nSignal=#"), 400).await;
    exchange(
        winner,
        &info(6, "Signal=#").replace("application/dtmf-relay", "text/plain"),
        415,
    )
    .await;
    exchange(
        winner,
        &info(7, "Signal=#").replace("Content-Type:", "Info-Package: test\r\nContent-Type:"),
        469,
    )
    .await;
    exchange(winner, &info(8, "Signal=#"), 200).await; // intentional repeat
    let lost = info(9, "Signal=*");
    exchange(winner, &lost, 500).await;
    exchange(winner, &lost, 500).await;
    exchange(winner, &info(9, "Signal=*"), 500).await;
    put(winner, &in_dialog(&success, "BYE", 10, "")).await;
    assert_eq!(read(winner).await.code, 200);
    exchange(winner, &info(11, "Signal=*"), 481).await;
    timeout(TIME, async {
        while log.lock().unwrap().len() < 10 {
            tokio::task::yield_now().await
        }
    })
    .await
    .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            (202, "answer".into(), "".into()),
            (202, "media".into(), "".into()),
            (202, "digit".into(), "5".into()),
            (202, "hangup".into(), "".into()),
            (202, "dial".into(), "12345".into()),
            (202, "media".into(), "".into()),
            (202, "digit".into(), "#".into()),
            (202, "digit".into(), "#".into()),
            (202, "digit".into(), "*".into()),
            (202, "hangup".into(), "".into())
        ]
    );
    service.abort();
    core.abort()
}

fn registration_scenario() -> String {
    let mut scenario = String::from("<?xml version=\"1.0\"?>\n<scenario name=\"Register\">");
    for seq in 1..=2 {
        let auth = if seq == 2 {
            "[authentication username=201 password=one]\n"
        } else {
            ""
        };
        scenario += &format!(
            r#"<send><![CDATA[
REGISTER sip:[remote_ip]:[remote_port] SIP/2.0
Via: SIP/2.0/UDP [local_ip]:[local_port];branch=[branch];rport
From: <sip:201@[remote_ip]>;tag=[call_number]
To: <sip:201@[remote_ip]>
Call-ID: [call_id]
CSeq: {seq} REGISTER
Contact: <sip:201@[local_ip]:[local_port]>
Expires: 300
{auth}Content-Length: 0

]]></send>"#
        );
        scenario += if seq == 1 {
            r#"<recv response="401" auth="true"/>"#
        } else {
            r#"<recv response="200"/>"#
        };
    }
    scenario += "</scenario>";
    scenario
}

#[tokio::test]
#[ignore = "optional independent SIPp registration, requires sipp with Digest support"]
async fn sip_sipp_register() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(Ipv4Addr::LOCALHOST, 0).unwrap();
    let addr = sock.local_addr().unwrap();
    let mut server = Server::new(
        app(dir.path().join("unused")),
        sock,
        0xff000000,
        json!({"generation":"test","passwords":["one"],"ring":1,"outbound":1}),
    )
    .unwrap();
    let scenario = registration_scenario();
    let file = dir.path().join("register.xml");
    std::fs::write(&file, scenario).unwrap();
    let client = tokio::task::spawn_blocking(move || {
        std::process::Command::new("sipp")
            .current_dir(dir.path())
            .args([
                &addr.to_string(),
                "-i",
                "127.0.0.2",
                "-m",
                "1",
                "-timeout",
                "5s",
                "-timeout_error",
                "-sf",
                "register.xml",
                "-nostdin",
            ])
            .output()
            .unwrap()
    });
    for _ in 0..2 {
        let p = read(&server.sock).await;
        server.packet(p).await;
    }
    let output = client.await.unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(server.phones.contains_key(&201))
}

#[tokio::test]
async fn sip_profile_policy_suppresses_signalling_and_rejects_outbound_on_local_udp() {
    for bad in [
        json!({}),
        json!({"ring":1,"outbound":4}),
        json!({"ring":-1,"outbound":3}),
        json!({"ring":"1","outbound":3}),
        json!({"ring":1}),
    ] {
        assert!(Routes::read(&bad, 2).is_none());
    }
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(Ipv4Addr::LOCALHOST, 0).unwrap();
    let addr = sock.local_addr().unwrap();
    let mut server = Server::new(
        app(dir.path().join("unused")),
        sock,
        0xff000000,
        json!({"generation":"test","passwords":["one","two"],"ring":0,"outbound":2}),
    )
    .unwrap();
    let mut clients = vec![];
    for i in 0..2 {
        let client = socket(Ipv4Addr::new(127, 0, 0, i + 2), 0).unwrap();
        client.connect(addr).await.unwrap();
        let ext = 201 + u16::from(i);
        let peer = client.local_addr().unwrap();
        server.phones.insert(
            ext,
            Registration {
                peer,
                until: Instant::now() + TIME,
                uri: format!("sip:{ext}@{peer}"),
            },
        );
        clients.push(client);
    }
    server.ring("quiet", "12345").await;
    assert!(server.call.is_none());
    assert!(server.last_ring.is_empty());
    let receive = async {
        for _ in 0..2 {
            let packet = read(&server.sock).await;
            server.packet(packet).await;
        }
    };
    let request = async {
        login(&clients[0], 201, "one", "INVITE", "").await;
        assert_eq!(read(&clients[0]).await.code, 403);
    };
    tokio::join!(receive, request);
    assert!(server.call.is_none());
    server.routes.ring = 1;
    server.ring("next", "12345").await;
    assert_eq!(read(&clients[0]).await.method, "INVITE");
    assert_eq!(server.call.as_ref().unwrap().legs.len(), 1);
    assert!(
        timeout(Duration::from_millis(80), clients[1].recv(&mut [0; 1200]))
            .await
            .is_err()
    );
}

#[tokio::test]
async fn sip_account_refresh_keeps_two_registered_phones_and_removes_the_changed_contact() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(Ipv4Addr::LOCALHOST, 0).unwrap();
    let addr = sock.local_addr().unwrap();
    let mut config = json!({"generation":"a".repeat(32),"passwords":["1".repeat(24),"2".repeat(24),"3".repeat(24)],"ring":7,"outbound":7});
    let mut server = Server::new(
        app(dir.path().join("unused")),
        sock,
        0xff000000,
        config.clone(),
    )
    .unwrap();
    async fn register(
        server: &mut Server,
        phone: &UdpSocket,
        extension: u16,
        password: &str,
        code: u16,
    ) {
        let receive = async {
            for _ in 0..2 {
                let p = read(&server.sock).await;
                server.packet(p).await;
            }
        };
        let send = async {
            login(phone, extension, password, "REGISTER", "").await;
            assert_eq!(read(phone).await.code, code);
        };
        tokio::join!(receive, send);
    }
    let mut phones = vec![];
    for i in 0..3u8 {
        let phone = socket(Ipv4Addr::new(127, 0, 0, i + 2), 0).unwrap();
        phone.connect(addr).await.unwrap();
        register(
            &mut server,
            &phone,
            201 + u16::from(i),
            &(i + 1).to_string().repeat(24),
            200,
        )
        .await;
        phones.push(phone);
    }
    assert_eq!(server.phones.len(), 3);
    assert!(server.replace_accounts(&config).is_none());
    config["generation"] = json!("b".repeat(32));
    config["passwords"][1] = json!("x");
    assert!(server.replace_accounts(&config).is_none());
    assert_eq!(server.phones.len(), 3);
    config["passwords"][1] = json!("4".repeat(24));
    server.replace_accounts(&config).unwrap();
    assert_eq!(server.phones.len(), 2);
    assert!(server.cache.is_empty() && server.challenges.is_empty());
    assert!(!server.phones.contains_key(&202));
    register(&mut server, &phones[1], 202, &"2".repeat(24), 401).await;
    assert!(!server.phones.contains_key(&202));
    server.ring("ring-kept", "12345").await;
    assert_eq!(read(&phones[0]).await.method, "INVITE");
    assert_eq!(read(&phones[2]).await.method, "INVITE");
    assert_eq!(server.call.as_ref().unwrap().legs.len(), 2);
    assert!(
        timeout(Duration::from_millis(80), phones[1].recv(&mut [0; 1200]))
            .await
            .is_err()
    );
    config["generation"] = json!("c".repeat(32));
    assert!(server.replace_accounts(&config).is_none());
    server.call.take();
    register(&mut server, &phones[1], 202, &"4".repeat(24), 200).await;
    assert_eq!(server.phones.len(), 3);
    config["passwords"].as_array_mut().unwrap().truncate(1);
    config["ring"] = json!(1);
    config["outbound"] = json!(0);
    server.replace_accounts(&config).unwrap();
    assert_eq!(server.phones.len(), 1);
    assert!(server.phones.contains_key(&201));
    assert_eq!(server.routes.outbound, 0);
}

#[tokio::test]
async fn sip_pcm_exit_keeps_other_registrations_and_sends_one_bye() {
    let dir = tempfile::tempdir().unwrap();
    let sock = socket(Ipv4Addr::LOCALHOST, 0).unwrap();
    let addr = sock.local_addr().unwrap();
    let mut server = Server::new(
        app(dir.path().join("unavailable.sock")),
        sock,
        0xff000000,
        json!({"generation":"test","passwords":["one","two"],"ring":3,"outbound":3}),
    )
    .unwrap();
    let mut clients = vec![];
    for i in 0..2 {
        let phone = socket(Ipv4Addr::new(127, 0, 0, 2 + i), 0).unwrap();
        phone.connect(addr).await.unwrap();
        server.phones.insert(
            201 + u16::from(i),
            Registration {
                peer: phone.local_addr().unwrap(),
                until: Instant::now() + Duration::from_secs(100),
                uri: format!("sip:phone@{}", phone.local_addr().unwrap()),
            },
        );
        clients.push(phone);
    }
    server.ring("first", "12345").await;
    let winner = read(&clients[0]).await;
    let other = read(&clients[1]).await;
    let c = server.call.as_mut().unwrap();
    let i = c.legs.iter().position(|l| l.ext == 201).unwrap();
    let mut leg = c.legs.remove(i);
    leg.remote += ";tag=answered";
    c.winner = Some(leg);
    c.ack = true;
    // A dropped PCM producer closes the digit channel before the next Core poll.
    c.media = Some(tokio::spawn(std::future::pending()));
    server.last_ok = Instant::now();
    let confirm = async {
        let bye = read(&clients[0]).await;
        assert_eq!((&bye.id, bye.method.as_str()), (&winner.id, "BYE"));
        let cancel = read(&clients[1]).await;
        assert_eq!((&cancel.id, cancel.method.as_str()), (&other.id, "CANCEL"));
        put(&clients[0], &bye.reply("200 OK", "", "")).await;
        put(&clients[1], &cancel.reply("200 OK", "", "")).await;
        let options=format!("OPTIONS sip:sim@{addr} SIP/2.0\r\nVia: SIP/2.0/UDP phone;branch=z9hG4bKoptions\r\nFrom: <sip:202@{addr}>;tag=test\r\nTo: <sip:sim@{addr}>\r\nCall-ID: probe\r\nCSeq: 1 OPTIONS\r\n\r\n");
        put(&clients[1], &options).await;
        assert_eq!(read(&clients[1]).await.code, 200);
    };
    tokio::select! {
        _=server.run()=>panic!("PCM exit stopped the registrar"),
        r=timeout(Duration::from_secs(1),confirm)=>r.unwrap(),
    }
    assert!(server.call.is_none());
    assert_eq!(server.phones.len(), 2);
    server.ring("second", "12345").await;
    for client in &clients {
        let next = read(client).await;
        assert_eq!(next.method, "INVITE");
        assert_ne!(next.id, winner.id);
        assert_ne!(next.id, other.id);
    }
}

#[tokio::test]
#[ignore = "independent loopback SIPp handset and mock Core, requires SIPp with Digest"]
async fn sip_sipp_outbound_info_digits_and_bye() {
    let dir = tempfile::tempdir().unwrap();
    let Station {
        addr,
        pcm,
        log,
        core,
        service,
    } = station(&dir);
    let worker = tokio::spawn(async move {
        let (mut stream, _) = pcm.accept().await.unwrap();
        let mut hello = vec![0; stream.read_u32().await.unwrap() as usize];
        stream.read_exact(&mut hello).await.unwrap();
        stream.write_u8(1).await.unwrap();
        let mut buf = [0; 640];
        while stream.read_exact(&mut buf).await.is_ok() {}
    });
    std::fs::write(
        dir.path().join("test-handset.xml"),
        include_str!("test-handset.xml"),
    )
    .unwrap();
    std::fs::write(dir.path().join("register.xml"), registration_scenario()).unwrap();
    let local = socket(Ipv4Addr::new(127, 0, 0, 2), 0)
        .unwrap()
        .local_addr()
        .unwrap();
    let path = dir.path().to_owned();
    // SIPp uses one Digest URI for the process. Run both scenarios at the same
    // UDP endpoint and set the outgoing call's full URI for the second one.
    tokio::task::spawn_blocking(move || {
        for file in ["register.xml", "test-handset.xml"] {
            let mut run = std::process::Command::new("sipp");
            run.current_dir(&path).args([
                &addr.to_string(),
                "-i",
                "127.0.0.2",
                "-p",
                &local.port().to_string(),
                "-mi",
                "127.0.0.2",
                "-s",
                "912345",
                "-m",
                "1",
                "-timeout",
                "8s",
                "-timeout_error",
                "-sf",
                file,
                "-nostdin",
            ]);
            if file == "test-handset.xml" {
                run.args(["-auth_uri", &format!("912345@{addr}")]);
            }
            let out = run.output().unwrap();
            assert!(
                out.status.success(),
                "SIPp {file}: {}",
                String::from_utf8_lossy(&out.stderr)
            );
        }
    })
    .await
    .unwrap();
    timeout(TIME, async {
        while log.lock().unwrap().len() < 5 {
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        *log.lock().unwrap(),
        [
            (201, "dial".into(), "12345".into()),
            (201, "media".into(), "".into()),
            (201, "digit".into(), "8".into()),
            (201, "digit".into(), "8".into()),
            (201, "hangup".into(), "".into())
        ]
    );
    worker.abort();
    service.abort();
    core.abort();
}
