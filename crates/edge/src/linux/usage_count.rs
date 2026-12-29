// SPDX-License-Identifier: AGPL-3.0-only
//! Read public installation counts over wlan0. No account, seed, or arbitrary RPC input.
use super::*;
use axum::{body::Body, http::Request as HttpRequest};
use hyper::{body::Body as _, client::conn::http1};
use std::{
    future::{poll_fn, Future},
    net::{Ipv4Addr, SocketAddrV4},
};
use tokio::io::{AsyncRead, AsyncWrite};

const WIFI: &str = "wlan0";
const OFFICIAL: &str = "mainnet-rpc-node-0001.nkn.org";
const DOMESTIC: [Ipv4Addr; 2] = [
    Ipv4Addr::new(183, 53, 109, 99),
    Ipv4Addr::new(183, 53, 109, 45),
];
const TOPIC_PREFIX: &str = "rustsimhub-usage-v1-";
const BODY_MAX: usize = 4096;
static QUERY: Semaphore = Semaphore::const_new(1);
static LAST: Mutex<Option<Instant>> = Mutex::new(None);

#[derive(Debug, PartialEq, Eq)]
enum Failure {
    Transient,
    Rejected,
}
type Attempt<T> = std::result::Result<T, Failure>;

#[derive(Clone, Copy)]
enum Node {
    Domestic(Ipv4Addr),
    Official(Ipv4Addr),
}

async fn request(
    stream: impl AsyncRead + AsyncWrite + Unpin,
    host: &str,
    path: &str,
    window: &str,
) -> Attempt<u64> {
    let body = serde_json::json!({
        "jsonrpc": "2.0", "id": "rsh-usage", "method": "getsubscriberscount",
        "params": {"topic": format!("{TOPIC_PREFIX}{window}"), "subscriberHashPrefix": ""}
    })
    .to_string();
    let req = HttpRequest::post(path)
        .header(header::HOST, host)
        .header(header::CONNECTION, "close")
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::USER_AGENT, "RustSimHub-Progress/1.0")
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .map_err(|_| Failure::Rejected)?;
    let (mut sender, connection) = http1::Builder::new()
        .max_buf_size(8192)
        .handshake(TokioIo::new(stream))
        .await
        .map_err(|_| Failure::Transient)?;
    // Both futures are scoped to this request and are dropped at its deadline.
    let read = async {
        let reply = sender
            .send_request(req)
            .await
            .map_err(|_| Failure::Transient)?;
        if reply.status() != StatusCode::OK {
            return Err(match reply.status() {
                StatusCode::BAD_GATEWAY
                | StatusCode::SERVICE_UNAVAILABLE
                | StatusCode::GATEWAY_TIMEOUT => Failure::Transient,
                _ => Failure::Rejected,
            });
        }
        let mut body = Box::pin(reply.into_body());
        let mut bytes = Vec::new();
        while let Some(frame) = poll_fn(|cx| body.as_mut().poll_frame(cx)).await {
            let frame = frame.map_err(|_| Failure::Transient)?;
            if let Ok(data) = frame.into_data() {
                if bytes.len() + data.len() > BODY_MAX {
                    return Err(Failure::Rejected);
                }
                bytes.extend_from_slice(&data);
            }
        }
        decode(&bytes).map_err(|_| Failure::Rejected)
    };
    tokio::pin!(read);
    tokio::select! {
        result = &mut read => result,
        result = connection => {
            result.map_err(|_| Failure::Transient)?;
            read.await
        }
    }
}

fn decode(bytes: &[u8]) -> Result<u64> {
    let value: serde_json::Value = serde_json::from_slice(bytes).map_err(|_| "invalid NKN JSON")?;
    if value["jsonrpc"] != "2.0" || value["id"] != "rsh-usage" || value.get("error").is_some() {
        return Err("invalid NKN reply");
    }
    value["result"]
        .as_u64()
        .filter(|value| *value <= 9_007_199_254_740_991)
        .ok_or("invalid NKN count")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Read {
    Initial,
    Retry,
}

// The first HTTP read already has a deadline. If the replacement TCP socket
// is still waiting for a SYN-ACK, drop it before the overall deadline and try
// one last connection to the same address. No third RPC is sent.
async fn official_socket<T, F: Future<Output = Attempt<T>>>(
    attempt: Read,
    connect_budget: Duration,
    mut connect: impl FnMut() -> F,
) -> Attempt<T> {
    if attempt == Read::Initial {
        return connect().await;
    }
    match timeout(connect_budget, connect()).await {
        Ok(result) => result,
        Err(_) => connect().await,
    }
}

async fn count(source: Ipv4Addr, node: Node, window: &str, attempt: Read) -> Attempt<u64> {
    match node {
        Node::Domestic(ip) => {
            let addr = SocketAddrV4::new(ip, 30003);
            let stream = network_test::connect_ipv4(source, WIFI, addr)
                .await
                .map_err(|_| Failure::Transient)?;
            request(stream, &addr.to_string(), "/", window).await
        }
        Node::Official(ip) => {
            let tcp = official_socket(attempt, Duration::from_millis(1800), || async {
                network_test::connect_ipv4(source, WIFI, SocketAddrV4::new(ip, 443))
                    .await
                    .map_err(|_| Failure::Transient)
            })
            .await?;
            let tls = network_test::connect_tls(tcp, OFFICIAL)
                .await
                .map_err(|_| Failure::Transient)?;
            request(tls, OFFICIAL, "/mainnet/api/wallet", window).await
        }
    }
}

// One additional read for a stalled or transiently failed read only. The
// outer nine-second deadline covers both attempts, DNS and the backoff.
async fn retry_once<T, F: Future<Output = Attempt<T>>>(
    first_budget: Duration,
    mut read: impl FnMut(Read) -> F,
) -> Attempt<T> {
    match timeout(first_budget, read(Read::Initial)).await {
        Ok(Err(Failure::Transient)) | Err(_) => {
            tokio::time::sleep(Duration::from_millis(120)).await;
            read(Read::Retry).await
        }
        Ok(result) => result,
    }
}

async fn window_counts<F: Future<Output = Attempt<u64>>>(
    node: Node,
    read: impl Fn(&'static str, Read) -> F,
) -> Attempt<[u64; 3]> {
    // Never combine results from different nodes, including on retry.
    let read = &read;
    let one = |window| async move {
        match node {
            Node::Domestic(_) => read(window, Read::Initial).await,
            Node::Official(_) => {
                retry_once(Duration::from_millis(2300), |attempt| read(window, attempt)).await
            }
        }
    };
    let (daily, monthly, quarterly) = tokio::try_join!(one("24h"), one("30d"), one("90d"))?;
    Ok([daily, monthly, quarterly])
}

fn dns_servers(config: &str) -> Vec<Ipv4Addr> {
    let mut servers = Vec::new();
    for line in config.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some("nameserver") {
            continue;
        }
        let Some(ip) = fields
            .next()
            .and_then(|field| field.parse::<Ipv4Addr>().ok())
        else {
            continue;
        };
        if ip.is_loopback()
            || ip.is_unspecified()
            || ip.is_multicast()
            || ip.is_broadcast()
            || servers.contains(&ip)
        {
            continue;
        }
        servers.push(ip);
        if servers.len() == 3 {
            break;
        }
    }
    servers
}

async fn resolve_official<F>(
    servers: Vec<Ipv4Addr>,
    resolve: impl Fn(Ipv4Addr) -> F,
) -> Result<Ipv4Addr>
where
    F: Future<Output = Result<Ipv4Addr>> + Send + 'static,
{
    let mut queries = JoinSet::new();
    for dns in servers {
        queries.spawn(resolve(dns));
    }
    while let Some(result) = queries.join_next().await {
        if let Ok(Ok(address)) = result {
            return Ok(address);
        }
    }
    Err("Wi-Fi DNS unavailable")
}

// Give the preferred node a head start, but never wait out two separate
// connection timeouts. Only a complete set from one node may win. Losing
// requests are local futures and drop with this function.
async fn domestic_counts<F: Future<Output = Attempt<[u64; 3]>>>(
    read: impl Fn(Ipv4Addr) -> F,
) -> Option<[u64; 3]> {
    let [first, second] = DOMESTIC;
    let primary = read(first);
    tokio::pin!(primary);
    match timeout(Duration::from_millis(200), &mut primary).await {
        Ok(Ok(counts)) => Some(counts),
        Ok(Err(_)) => read(second).await.ok(),
        Err(_) => tokio::select! {
            biased;
            Ok(counts) = &mut primary => Some(counts),
            Ok(counts) = read(second) => Some(counts),
            else => None,
        },
    }
}

async fn fetch_counts(source: Ipv4Addr) -> Attempt<(&'static str, [u64; 3])> {
    let domestic = domestic_counts(|ip| async move {
        let node = Node::Domestic(ip);
        window_counts(node, |window, attempt| count(source, node, window, attempt)).await
    });
    if let Ok(Some(counts)) = timeout(Duration::from_millis(1500), domestic).await {
        return Ok(("domestic", counts));
    }
    // Keep at least 5.5 s of the nine-second budget for official reads,
    // even when a resolver ignores both UDP requests.
    let dns = retry_once(Duration::from_millis(1200), |_| async {
        let config = std::fs::read_to_string("/etc/resolv.conf").map_err(|_| Failure::Transient)?;
        resolve_official(dns_servers(&config), |dns| {
            network_test::resolve_ipv4(source, dns, WIFI, OFFICIAL)
        })
        .await
        .map_err(|_| Failure::Transient)
    });
    let ip = timeout(Duration::from_secs(2), dns)
        .await
        .map_err(|_| Failure::Transient)??;
    let node = Node::Official(ip);
    Ok((
        "official",
        window_counts(node, |window, attempt| count(source, node, window, attempt)).await?,
    ))
}

pub(super) async fn api(body: Bytes) -> Response {
    if body.as_ref() != b"{}" {
        return denied(StatusCode::BAD_REQUEST);
    }
    let Some(source) = addresses::wlan0().into_iter().next() else {
        return denied(StatusCode::SERVICE_UNAVAILABLE);
    };
    let Ok(_permit) = QUERY.try_acquire() else {
        return denied(StatusCode::TOO_MANY_REQUESTS);
    };
    {
        let Ok(mut last) = LAST.lock() else {
            return denied(StatusCode::SERVICE_UNAVAILABLE);
        };
        if last.is_some_and(|at| at.elapsed() < Duration::from_secs(5)) {
            return denied(StatusCode::TOO_MANY_REQUESTS);
        }
        *last = Some(Instant::now());
    }
    match timeout(Duration::from_secs(9), fetch_counts(source)).await {
        Ok(Ok((node, counts))) => axum::Json(serde_json::json!({
            "source": node, "counts": counts
        }))
        .into_response(),
        _ => denied(StatusCode::SERVICE_UNAVAILABLE),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_up_to_three_distinct_usable_ipv4_resolvers() {
        let config = "search test.invalid\n\
            nameserver 127.0.0.53\nnameserver ::1\nnameserver 0.0.0.0\n\
            nameserver 224.0.0.1\nnameserver 255.255.255.255\n\
            nameserver 10.0.0.1\nnameserver 10.0.0.1\n\
            nameserver 10.0.0.2\nnameserver 10.0.0.3\nnameserver 10.0.0.4";
        assert_eq!(
            dns_servers(config),
            [1, 2, 3].map(|last| Ipv4Addr::new(10, 0, 0, last))
        );
    }

    #[tokio::test]
    async fn an_unresponsive_primary_cannot_block_the_working_resolver() {
        let servers = dns_servers("nameserver 10.0.0.1\nnameserver 10.0.0.2\n");
        let address = Ipv4Addr::new(203, 0, 113, 1);
        let resolution = resolve_official(servers, |dns| async move {
            if dns.octets()[3] == 1 {
                std::future::pending::<()>().await;
            }
            Ok(address)
        });
        assert_eq!(
            timeout(Duration::from_millis(200), resolution).await,
            Ok(Ok(address))
        );
    }

    #[tokio::test]
    async fn reports_failure_without_making_counts_when_no_resolver_succeeds() {
        let servers = dns_servers("nameserver 10.0.0.1\nnameserver 10.0.0.2\n");
        let resolve = |_| async { Err("invalid DNS response") };
        for config in [servers, Vec::new()] {
            assert_eq!(
                resolve_official(config, resolve).await,
                Err("Wi-Fi DNS unavailable")
            );
        }
    }

    #[tokio::test]
    async fn domestic_prefers_fast_primary_and_skips_backup() {
        let counts = domestic_counts(|ip| async move {
            assert_eq!(ip, DOMESTIC[0]);
            Ok([0, 7, 8])
        })
        .await;
        assert_eq!(counts, Some([0, 7, 8]));
    }

    #[tokio::test]
    async fn a_stalled_primary_does_not_consume_the_domestic_budget() {
        let counts = domestic_counts(|ip| async move {
            if ip == DOMESTIC[0] {
                std::future::pending::<()>().await;
            }
            Ok([6, 7, 8])
        });
        assert_eq!(
            timeout(Duration::from_millis(1500), counts).await,
            Ok(Some([6, 7, 8]))
        );
    }

    #[tokio::test]
    async fn rejected_backup_leaves_slow_primary_eligible() {
        let started = &tokio::sync::Notify::new();
        let counts = domestic_counts(|ip| async move {
            if ip == DOMESTIC[0] {
                started.notified().await;
                Ok([6, 8, 8])
            } else {
                started.notify_one();
                Err(Failure::Rejected)
            }
        });
        assert_eq!(
            timeout(Duration::from_millis(1500), counts).await,
            Ok(Some([6, 8, 8]))
        );
    }

    #[tokio::test]
    async fn complementary_partial_nodes_do_not_create_a_result() {
        let counts = domestic_counts(|ip| async move {
            window_counts(Node::Domestic(ip), |window, attempt| async move {
                assert_eq!(attempt, Read::Initial);
                if (ip == DOMESTIC[0] && window == "90d") || (ip == DOMESTIC[1] && window == "24h")
                {
                    Err(Failure::Transient)
                } else {
                    Ok(1)
                }
            })
            .await
        })
        .await;
        assert_eq!(counts, None);
    }

    #[tokio::test]
    async fn replacement_handshake_can_stall_without_spending_a_third_rpc() {
        let connections = &std::cell::Cell::new(0);
        let requests = &std::cell::Cell::new(0);
        let budget = Duration::from_millis(20);
        let query = retry_once(budget, |attempt| async move {
            official_socket(attempt, budget, || async move {
                connections.set(connections.get() + 1);
                if connections.get() == 2 {
                    std::future::pending::<()>().await;
                }
                Ok(())
            })
            .await?;
            requests.set(requests.get() + 1);
            match attempt {
                Read::Initial => Err(Failure::Transient),
                Read::Retry => Ok(42),
            }
        });
        assert_eq!(timeout(Duration::from_secs(2), query).await, Ok(Ok(42)));
        assert_eq!((connections.get(), requests.get()), (3, 2));
    }

    #[tokio::test]
    async fn final_handshake_is_still_cancelled_by_the_outer_deadline() {
        let attempts = &std::cell::Cell::new(0);
        let sockets = official_socket::<(), _>(Read::Retry, Duration::from_millis(10), || {
            attempts.set(attempts.get() + 1);
            std::future::pending()
        });
        assert!(timeout(Duration::from_millis(250), sockets).await.is_err());
        assert_eq!(attempts.get(), 2);
    }

    #[tokio::test]
    async fn only_the_failed_official_window_is_retried() {
        use std::cell::Cell;
        let attempts = Cell::new([0; 3]);
        let counts = window_counts(Node::Official(Ipv4Addr::LOCALHOST), |window, attempt| {
            let i = match window {
                "24h" => 0,
                "30d" => 1,
                "90d" => 2,
                _ => panic!("unexpected window"),
            };
            let mut n = attempts.get();
            assert_eq!(attempt == Read::Retry, n[i] == 1);
            n[i] += 1;
            attempts.set(n);
            async move {
                if i == 1 && n[i] == 1 {
                    Err(Failure::Transient)
                } else {
                    Ok([0, 7, 8][i])
                }
            }
        })
        .await;
        assert_eq!(counts, Ok([0, 7, 8]));
        assert_eq!(attempts.get(), [1, 2, 1]);
    }

    #[tokio::test]
    async fn no_partial_result_or_domestic_retry_on_persistent_failure() {
        use std::cell::Cell;
        for (node, limit) in [
            (Node::Domestic(DOMESTIC[0]), 1),
            (Node::Official(Ipv4Addr::LOCALHOST), 2),
        ] {
            let attempts = &Cell::new(0);
            let counts = window_counts(node, |window, _| async move {
                if window == "90d" {
                    attempts.set(attempts.get() + 1);
                    Err(Failure::Transient)
                } else {
                    Ok(8)
                }
            })
            .await;
            assert_eq!(counts, Err(Failure::Transient));
            assert_eq!(attempts.get(), limit);
        }
    }

    #[tokio::test]
    async fn stalled_first_attempt_does_not_exhaust_the_request_budget() {
        let mut attempts = 0;
        let result = timeout(
            Duration::from_secs(2),
            retry_once(Duration::from_millis(10), |_| {
                attempts += 1;
                let stall = attempts == 1;
                async move {
                    if stall {
                        std::future::pending::<()>().await;
                    }
                    Ok(42)
                }
            }),
        )
        .await;
        assert_eq!(result, Ok(Ok(42)));
        assert_eq!(attempts, 2);
    }

    async fn http_reply(status: &str, body: &str) -> Attempt<u64> {
        let (client, mut server) = tokio::io::duplex(8192);
        let serve = async {
            let mut request = [0; 2048];
            assert!(server.read(&mut request).await.unwrap() > 0);
            let header = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            server.write_all(header.as_bytes()).await.unwrap();
            server.write_all(body.as_bytes()).await.unwrap();
        };
        let (reply, ()) = tokio::join!(
            request(client, OFFICIAL, "/mainnet/api/wallet", "24h"),
            serve
        );
        reply
    }

    #[tokio::test]
    async fn retries_unavailable_but_not_throttled_or_malformed_replies() {
        let valid = r#"{"jsonrpc":"2.0","id":"rsh-usage","result":0}"#;
        let mut attempts = 0;
        let reply = retry_once(Duration::from_secs(1), |_| {
            attempts += 1;
            http_reply(
                if attempts == 1 {
                    "503 Unavailable"
                } else {
                    "200 OK"
                },
                valid,
            )
        })
        .await;
        assert_eq!(reply, Ok(0));
        assert_eq!(attempts, 2);
        for (status, body) in [
            ("429 Too Many Requests", valid),
            ("200 OK", "{}"),
            ("302 Found", valid),
        ] {
            let mut attempts = 0;
            let reply = retry_once(Duration::from_secs(1), |_| {
                attempts += 1;
                http_reply(status, body)
            })
            .await;
            assert_eq!(reply, Err(Failure::Rejected));
            assert_eq!(attempts, 1);
        }
    }

    #[test]
    fn accepts_only_correlated_nonnegative_exact_counts() {
        assert_eq!(
            decode(br#"{"jsonrpc":"2.0","id":"rsh-usage","result":0}"#),
            Ok(0)
        );
        for body in [
            br#"{"id":"other","jsonrpc":"2.0","result":1}"#.as_slice(),
            br#"{"id":"rsh-usage","jsonrpc":"2.0","result":9007199254740992}"#,
            br#"{"id":"rsh-usage","jsonrpc":"2.0","error":{},"result":1}"#,
            br#"{"id":"rsh-usage","jsonrpc":"2.0","result":-1}"#,
            br#"{"id":"rsh-usage","jsonrpc":"2.0","result":"0"}"#,
        ] {
            assert!(decode(body).is_err());
        }
    }
}
