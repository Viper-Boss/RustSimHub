// SPDX-License-Identifier: AGPL-3.0-only
//! Direct slot-1 EF_ADN via the system qmi-proxy. No modem path, file ID,
//! arbitrary byte payload or QMI operation can be supplied by the client.
use super::*;
use rustsimhub_auth::Error;
use rustsimhub_wire::SimRecord;
use std::io::{Read, Write};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    card: [u8; 32],
    request: SimRecord,
}

pub(crate) fn directory(card: [u8; 32], request: SimRecord) -> rustsimhub_auth::Result<Value> {
    let mut stream = crate::bluetooth_mode::connect(SOCKET, Duration::from_secs(12))?;
    let mut msg = if matches!(
        request,
        SimRecord::Slots { .. } | SimRecord::DeleteSlot { .. }
    ) {
        b"SMS:".to_vec()
    } else {
        b"ADN:".to_vec()
    };
    serde_json::to_writer(&mut msg, &Request { card, request }).map_err(|_| Error::InvalidInput)?;
    msg.push(b'\n');
    stream.write_all(&msg).map_err(|_| Error::Busy)?;
    let mut buf = Vec::new();
    stream
        .take(32768)
        .read_to_end(&mut buf)
        .map_err(|_| Error::Busy)?;
    let v: Value = serde_json::from_slice(&buf).map_err(|_| Error::Busy)?;
    if v.get("error").is_some() {
        return Err(Error::Busy);
    }
    Ok(v)
}

// QMUX, CTL and UIM TLV field layouts per libqmi data/qmi-service-{ctl,uim}.json.
const UIM: u8 = 11;
const ADN: &[u8] = &[0x3a, 0x6f, 4, 0, 0x3f, 0x10, 0x7f];
const ICCID: &[u8] = &[0xe2, 0x2f, 2, 0, 0x3f];
const SESSION: &[u8] = &[6, 0];
fn word(b: &[u8]) -> Result<u16> {
    Ok(u16::from_le_bytes(b.get(..2).ok_or("short")?.try_into()?))
}
fn fields(mut b: &[u8]) -> Result<HashMap<u8, Vec<u8>>> {
    let mut out = HashMap::new();
    while !b.is_empty() {
        let n = word(&b[1..])? as usize;
        let v = b.get(3..3 + n).ok_or("bad length")?;
        if out.insert(b[0], v.to_vec()).is_some() {
            return Err("duplicate TLV".into());
        }
        b = &b[3 + n..];
    }
    if out.get(&2).map(Vec::as_slice) != Some(&[0, 0, 0, 0][..]) {
        return Err("command failed".into());
    }
    Ok(out)
}
struct Card {
    io: tokio::net::UnixStream,
    cid: u8,
    txn: u8,
}
impl Card {
    async fn open(service: u8) -> Result<Self> {
        let addr = SocketAddr::from_abstract_name(b"qmi-proxy")?;
        let io = std::os::unix::net::UnixStream::connect_addr(&addr)?;
        io.set_nonblocking(true)?;
        let io = tokio::net::UnixStream::from_std(io)?;
        if io.peer_cred()?.uid() != 0 {
            return Err("proxy".into());
        }
        let mut q = Self { io, cid: 0, txn: 0 };
        q.call(0, 0xff00, &[(1, b"/dev/wwan0qmi0")], 2).await?;
        let alloc = q.call(0, 0x22, &[(1, &[service])], 1).await?;
        if alloc.len() != 2 || alloc[0] != service || alloc[1] == 0 {
            return Err("no client".into());
        }
        q.cid = alloc[1];
        Ok(q)
    }
    async fn call(
        &mut self,
        service: u8,
        id: u16,
        args: &[(u8, &[u8])],
        want: u8,
    ) -> Result<Vec<u8>> {
        self.txn = self.txn.checked_add(1).ok_or("transaction limit")?;
        let cid = if service == 0 { 0 } else { self.cid };
        let mut buf = vec![1, 0, 0, 0, service, cid, 0, self.txn];
        if service != 0 {
            buf.push(0)
        }
        buf.extend(id.to_le_bytes());
        let off = buf.len();
        buf.extend([0, 0]);
        for (tag, x) in args {
            buf.push(*tag);
            buf.extend(u16::try_from(x.len())?.to_le_bytes());
            buf.extend(*x)
        }
        let len = buf.len();
        buf[1..3].copy_from_slice(&u16::try_from(len - 1)?.to_le_bytes());
        buf[off..off + 2].copy_from_slice(&u16::try_from(len - off - 2)?.to_le_bytes());
        self.io.write_all(&buf).await?;
        for _ in 0..12 {
            let mut h = [0u8; 6];
            self.io.read_exact(&mut h).await?;
            let len = word(&h[1..])? as usize;
            if h[0] != 1 || !(11..=4096).contains(&len) {
                return Err("frame".into());
            }
            let mut reply = vec![0u8; len - 5];
            self.io.read_exact(&mut reply).await?;
            if h[4] != service
                || h[5] != cid
                || reply[0] != if service == 0 { 1 } else { 2 }
                || reply[1] != self.txn
            {
                continue;
            }
            let i = off - 6;
            if (service != 0 && reply[2] != 0)
                || word(&reply[i - 2..])? != id
                || word(&reply[i..])? as usize + i + 2 != reply.len()
            {
                return Err("mismatch".into());
            }
            return fields(&reply[i + 2..])?
                .remove(&want)
                .ok_or_else(|| "missing TLV".into());
        }
        Err("no reply".into())
    }
    async fn verify(&mut self, expected: &[u8; 32]) -> Result<()> {
        let r = self
            .call(
                UIM,
                0x20,
                &[(1, SESSION), (2, ICCID), (3, &[0, 0, 10, 0])],
                0x11,
            )
            .await?;
        if r.len() != 12 || word(&r)? != 10 {
            return Err("invalid card".into());
        }
        let s: String = r[2..]
            .iter()
            .map(|b| format!("{:02X}", b.rotate_left(4)))
            .collect();
        let id = s.trim_end_matches('F');
        if !id.bytes().all(|x| x.is_ascii_digit())
            || ![s.as_str(), id]
                .iter()
                .any(|x| <[u8; 32]>::from(Sha256::digest(x.as_bytes())) == *expected)
        {
            return Err("SIM changed".into());
        }
        Ok(())
    }
    async fn read(&mut self, index: u16, size: u16) -> Result<Vec<u8>> {
        let a = [index.to_le_bytes(), size.to_le_bytes()].concat();
        let r = self
            .call(UIM, 0x21, &[(1, SESSION), (2, ADN), (3, &a)], 0x11)
            .await?;
        if word(&r)? != size || r.len() != size as usize + 2 {
            return Err("record size".into());
        }
        Ok(r[2..].to_vec())
    }
    async fn records(&mut self, r: Request) -> Result<Value> {
        self.verify(&r.card).await?;
        let a = self
            .call(UIM, 0x24, &[(1, SESSION), (2, ADN)], 0x11)
            .await?;
        if a.len() < 9 || word(&a[2..])? != 0x6f3a || a[4] != 2 {
            return Err("not ADN".into());
        }
        let size = word(&a[5..])?;
        let count = word(&a[7..])?;
        if !(14..=255).contains(&size) || !(1..=254).contains(&count) || word(&a)? != size * count {
            return Err("unsupported ADN".into());
        }
        if let SimRecord::List { offset } = r.request {
            let end = (offset + 16).min(count);
            let mut rows = vec![];
            for index in offset + 1..=end {
                let data = self.read(index, size).await?;
                if data.iter().all(|x| *x == 255) {
                    continue;
                }
                let mut row = json!({"index":index,"revision":revision(&r.card,index,&data)});
                match decode(&data) {
                    Some((name, number)) => {
                        row["text"] = name.into();
                        row["number"] = number.into()
                    }
                    None => row["unsupported"] = true.into(),
                }
                rows.push(row)
            }
            self.verify(&r.card).await?;
            return Ok(json!({"rows":rows,"next":(end<count).then_some(end),"total":count}));
        }
        let (index, key, replacement) = match r.request {
            SimRecord::Delete { index, revision } => (index, revision, vec![255; size.into()]),
            SimRecord::Edit {
                index,
                revision,
                number,
                text,
            } => (index, revision, encode(size as usize, &text, &number)?),
            _ => unreachable!(),
        };
        let index = u16::try_from(index)?;
        if index == 0 || index > count {
            return Err("range".into());
        }
        let old = self.read(index, size).await?;
        if revision(&r.card, index, &old) != key || decode(&old).is_none() {
            return Err("stale or extended".into());
        }
        self.verify(&r.card).await?;
        let data = [
            index.to_le_bytes().as_slice(),
            &size.to_le_bytes(),
            &replacement,
        ]
        .concat();
        self.call(UIM, 0x23, &[(1, SESSION), (2, ADN), (3, &data)], 2)
            .await?;
        if self.read(index, size).await? != replacement {
            return Err("unconfirmed".into());
        }
        self.verify(&r.card).await?;
        Ok(json!({"ok":true}))
    }
}
fn revision(card: &[u8; 32], i: u16, data: &[u8]) -> String {
    format!(
        "{:x}",
        Sha256::new()
            .chain_update(card)
            .chain_update(i.to_le_bytes())
            .chain_update(data)
            .finalize()
    )
}
mod slots;
pub(super) use slots::execute_slots;
pub(super) async fn execute(t: Option<Target>, input: &str) -> Result<Value> {
    let req: Request = serde_json::from_str(input)?;
    if !req.request.valid(true) || !t.is_some_and(|t| t.unlocked() && t.iccid == Some(req.card)) {
        return Err("invalid request".into());
    }
    let mut c = Card::open(UIM).await?;
    let response = c.records(req).await;
    let _ = c.call(0, 0x23, &[(1, &[UIM, c.cid])], 2).await;
    response
}

// Basic ADN only. Never truncate a name or discard extension/capability records.
fn decode(b: &[u8]) -> Option<(String, String)> {
    let (alpha, n) = b.split_at(b.len().checked_sub(14)?);
    if !(2..=11).contains(&n[0]) || !matches!(n[1], 129 | 145) || n[12..] != [255, 255] {
        return None;
    }
    let mut number = String::new();
    if n[1] == 145 {
        number.push('+')
    }
    let digits = &n[2..=usize::from(n[0])];
    for (i, &x) in digits.iter().enumerate() {
        number.push(char::from_digit((x & 15).into(), 10)?);
        if x >> 4 != 15 || i + 1 != digits.len() {
            number.push(char::from_digit((x >> 4).into(), 10)?)
        }
    }
    let name = if let Some(a) = alpha.strip_prefix(&[128]) {
        let mut chars = Vec::new();
        let (chunks, tail) = a.as_chunks::<2>();
        let mut pairs = chunks.iter();
        for pair in &mut pairs {
            let x = u16::from_be_bytes([pair[0], pair[1]]);
            if x == 65535 {
                if pairs.by_ref().any(|v| *v != [255, 255]) || tail.iter().any(|x| *x != 255) {
                    return None;
                }
                return Some((String::from_utf16(&chars).ok()?, number));
            }
            chars.push(x);
        }
        if !tail.iter().all(|x| *x == 255) {
            return None;
        }
        String::from_utf16(&chars).ok()?
    } else {
        let n = alpha.iter().position(|x| *x == 255).unwrap_or(alpha.len());
        if alpha[n..].iter().any(|x| *x != 255) {
            return None;
        }
        let alphabet:Vec<char>="@£$¥èéùìòÇ\nØø\rÅåΔ_ΦΓΛΩΠΨΣΘΞ�ÆæßÉ !\"#¤%&'()*+,-./0123456789:;<=>?¡ABCDEFGHIJKLMNOPQRSTUVWXYZÄÖÑÜ§¿abcdefghijklmnopqrstuvwxyzäöñüà".chars().collect();
        alpha[..n]
            .iter()
            .map(|x| alphabet.get(*x as usize).copied().filter(|&c| c != '�'))
            .collect::<Option<String>>()?
    };
    Some((name, number))
}
fn encode(size: usize, name: &str, number: &str) -> Result<Vec<u8>> {
    let digits = number.strip_prefix('+').unwrap_or(number);
    if size < 14 || !(1..=20).contains(&digits.len()) || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return Err("number".into());
    }
    let mut data = vec![255; size];
    let (a, n) = data.split_at_mut(size - 14);
    let mut label = vec![];
    if !name.is_empty() {
        if name
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || b" -.".contains(&x))
        {
            label.extend(name.as_bytes())
        } else {
            label.push(128);
            for c in name.encode_utf16() {
                label.extend(c.to_be_bytes())
            }
        }
    }
    a.get_mut(..label.len())
        .ok_or("name too long")?
        .copy_from_slice(&label);
    n[0] = 1 + digits.len().div_ceil(2) as u8;
    n[1] = if number.starts_with('+') { 145 } else { 129 };
    for (i, pair) in digits.as_bytes().chunks(2).enumerate() {
        n[2 + i] = (pair[0] - 48) | (pair.get(1).map_or(15, |x| x - 48) << 4)
    }
    if decode(&data) != Some((name.into(), number.into())) {
        return Err("not representable".into());
    }
    Ok(data)
}
#[test]
fn adn_checks() {
    for (name, num) in [
        ("Alice", "12345"),
        ("李", " +1234".trim()),
        ("", "01234567890123456789"),
    ] {
        let mut a = encode(32, name, num).unwrap();
        assert_eq!(decode(&a), Some((name.into(), num.into())));
        assert_ne!(revision(&[0; 32], 1, &a), revision(&[1; 32], 1, &a));
        a[31] = 1;
        assert!(decode(&a).is_none())
    }
    assert!(encode(15, "名字", "1").is_err());
    assert!(encode(32, "Bob", "12;3").is_err());
    assert!(decode(&[255; 32]).is_none());
    assert!(fields(&[2, 4, 0, 0, 0, 0, 0]).is_ok());
    assert!(fields(&[2, 4, 0, 1, 0, 0, 0]).is_err());
    assert!(fields(&[2, 4, 0, 0, 0, 0]).is_err());
}

#[cfg(test)]
mod checks {
    use super::*;
    // Match the actual command sequence at the wire boundary. In particular a
    // changed revision must not emit a write even if its slot number is valid.
    async fn transact(request: SimRecord, should_write: bool) -> Result<Value> {
        let (io, mut peer) = tokio::net::UnixStream::pair().unwrap();
        let mut card = Card { io, cid: 9, txn: 0 };
        let tag: [u8; 32] = Sha256::digest(b"12345678901234567890").into();
        let modem = async move {
            let mut current = encode(32, "Example", "1234").unwrap();
            let mut writes = 0;
            while let Ok(1) = peer.read_u8().await {
                let len = peer.read_u16_le().await.unwrap();
                let mut body = vec![0; len as usize - 2];
                peer.read_exact(&mut body).await.unwrap();
                assert_eq!(&body[..4], &[0, 11, 9, 0]);
                assert_eq!(&body[10..15], &[1, 2, 0, 6, 0]);
                let cmd = word(&body[6..]).unwrap();
                let mut data = vec![2, 4, 0, 0, 0, 0, 0];
                let payload = match cmd {
                    0x20 => {
                        assert_eq!(&body[18..23], ICCID);
                        vec![
                            10, 0, 0x21, 0x43, 0x65, 0x87, 0x09, 0x21, 0x43, 0x65, 0x87, 0x09,
                        ]
                    }
                    0x24 => {
                        assert_eq!(&body[18..], ADN);
                        vec![32, 0, 0x3a, 0x6f, 2, 32, 0, 1, 0]
                    }
                    0x21 => {
                        assert_eq!(&body[18..25], ADN);
                        assert_eq!(&body[25..], &[3, 4, 0, 1, 0, 32, 0]);
                        [&[32, 0][..], &current].concat()
                    }
                    0x23 => {
                        assert_eq!(&body[18..25], ADN);
                        assert_eq!(&body[25..32], &[3, 36, 0, 1, 0, 32, 0]);
                        current = body[32..].to_vec();
                        writes += 1;
                        vec![]
                    }
                    _ => panic!("unexpected operation"),
                };
                if !payload.is_empty() {
                    data.extend([17, payload.len() as u8, 0]);
                    data.extend(payload)
                }
                body.truncate(8);
                body[0] = 128;
                body[3] = 2;
                body.extend((data.len() as u16).to_le_bytes());
                body.extend(data);
                peer.write_u8(1).await.unwrap();
                peer.write_u16_le(body.len() as u16 + 2).await.unwrap();
                peer.write_all(&body).await.unwrap();
            }
            assert_eq!(writes, usize::from(should_write));
        };
        let client = async move {
            let r = card.records(Request { card: tag, request }).await;
            drop(card);
            r
        };
        let (r, ()) = tokio::join!(client, modem);
        r
    }
    #[tokio::test]
    async fn sim_adn_roundtrip_and_stale_guard() {
        let rows = transact(SimRecord::List { offset: 0 }, false)
            .await
            .unwrap();
        let row = &rows["rows"][0];
        assert_eq!(row["number"], "1234");
        let revision = row["revision"].as_str().unwrap().to_owned();
        assert!(transact(
            SimRecord::Delete {
                index: 1,
                revision: "0".repeat(64)
            },
            false
        )
        .await
        .is_err());
        transact(
            SimRecord::Edit {
                index: 1,
                revision: revision.clone(),
                number: "+12345".into(),
                text: "示例".into(),
            },
            true,
        )
        .await
        .unwrap();
        transact(SimRecord::Delete { index: 1, revision }, true)
            .await
            .unwrap();
    }
}
