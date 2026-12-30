// SPDX-License-Identifier: AGPL-3.0-only
//! Owner-only EF_SMS inspection independent of ModemManager's object cache.
//! No raw UIM write. A manual removal requires an identical WMS read at the
//! corresponding zero-based SM index, followed by an allocation-bit check.
use super::*;

const WMS: u8 = 5;
const EF: &[u8] = &[0x3c, 0x6f, 4, 0, 0x3f, 0xff, 0x7f];
const USIM: &[u8] = &[0, 0];
const SIZE: usize = 176;

fn key(card: &[u8; 32], index: u16, data: &[u8]) -> String {
    format!(
        "{:x}",
        Sha256::new()
            .chain_update(b"EF_SMS-v1")
            .chain_update(card)
            .chain_update(index.to_le_bytes())
            .chain_update(data)
            .finalize()
    )
}

fn decimal(n: u8) -> Option<u8> {
    let (a, b) = (n & 15, n >> 4);
    (a < 10 && b < 10).then_some(a * 10 + b)
}

// Return only bounded, decodable GSM SMS-DELIVER records. Unsupported,
// unread and outgoing records still count towards capacity but stay protected.
fn deliver(data: &[u8]) -> Option<(Value, usize)> {
    if data.len() != SIZE || data[0] != 1 || data[1] > 12 {
        return None;
    }
    let start = 2 + usize::from(data[1]);
    let p = &data[start..];
    if p[0] & 3 != 0 || !(1..=20).contains(&p[1]) || !matches!(p[2], 129 | 145 | 160 | 161) {
        return None;
    }
    let digits = usize::from(p[1]);
    let pos = 3 + digits.div_ceil(2);
    let mut number = String::new();
    if p[2] == 145 {
        number.push('+');
    }
    for n in 0..digits {
        let digit = (p[3 + n / 2] >> (4 * (n % 2))) & 15;
        number.push(char::from_digit(digit.into(), 10)?);
    }
    if digits % 2 == 1 && p[pos - 1] >> 4 != 15 {
        return None;
    }
    if p[pos] != 0 || p[pos + 1] != 8 {
        return None;
    }
    let d = &p[pos + 2..pos + 9];
    let (y, m, day, h, min, s) = (
        decimal(d[0])?,
        decimal(d[1])?,
        decimal(d[2])?,
        decimal(d[3])?,
        decimal(d[4])?,
        decimal(d[5])?,
    );
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) || h >= 24 || min >= 60 || s >= 60 {
        return None;
    }
    let timestamp = format!("20{y:02}-{m:02}-{day:02} {h:02}:{min:02}:{s:02}");
    let len = usize::from(p[pos + 9]);
    if !(1..=140).contains(&len) {
        return None;
    }
    let end = pos + 10 + len;
    let mut body = p.get(pos + 10..end)?;
    let part = if p[0] & 64 != 0 {
        let split = usize::from(body[0]) + 1;
        let (a, b) = body.split_at_checked(split)?;
        body = b;
        let (total, seq) = match a {
            [5, 0, 3, _, n, i] | [6, 8, 4, _, _, n, i] if *n >= 2 && *i > 0 && i <= n => (*n, *i),
            _ => return None,
        };
        format!("分段 {seq}/{total}")
    } else {
        String::new()
    };
    if body.is_empty() || !body.len().is_multiple_of(2) {
        return None;
    }
    let chars: Vec<_> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|x| u16::from_be_bytes(*x))
        .collect();
    let text = String::from_utf16(&chars).ok()?;
    Some((
        json!({"number":number,"text":text,"timestamp":timestamp,"part":part}),
        start + end,
    ))
}

fn matches_sm(data: &[u8], raw: &[u8]) -> bool {
    let Some((_, end)) = deliver(data) else {
        return false;
    };
    // libqmi WMS Raw Read: MT read, GSM/WCDMA point-to-point, PDU size, PDU.
    raw.starts_with(&[0, 6])
        && raw.len() >= 4
        && word(&raw[2..]).ok().map(usize::from) == Some(raw.len() - 4)
        && raw.len() - 4 >= end - 1
        && data[1..].starts_with(&raw[4..])
}
impl Card {
    async fn slot(&mut self, i: u16) -> Result<Vec<u8>> {
        let arg = [i.to_le_bytes(), (SIZE as u16).to_le_bytes()].concat();
        let r = self
            .call(UIM, 0x21, &[(1, USIM), (2, EF), (3, &arg)], 0x11)
            .await?;
        if r.len() != SIZE + 2 || usize::from(word(&r)?) != SIZE {
            return Err("invalid slot".into());
        }
        Ok(r[2..].to_vec())
    }
    async fn remove_one(
        &mut self,
        w: &mut Card,
        card: &[u8; 32],
        i: u16,
        data: &[u8],
    ) -> Result<Value> {
        let idx = u32::from(i.checked_sub(1).ok_or("index")?).to_le_bytes();
        let mut loc = [0; 5];
        loc[1..].copy_from_slice(&idx);
        let raw = w.call(WMS, 0x22, &[(1, &loc), (0x10, &[1])], 1).await?;
        if !matches_sm(data, &raw) || self.slot(i).await? != data {
            return Err("changed".into());
        }
        self.verify(card).await?;
        w.call(WMS, 0x24, &[(1, &[0]), (0x10, &idx), (0x12, &[1])], 2)
            .await?;
        if self.slot(i).await?[0] & 1 != 0 {
            return Err("unconfirmed".into());
        }
        self.verify(card).await?;
        Ok(json!({"ok":true}))
    }
    async fn slots(&mut self, r: Request) -> Result<Value> {
        self.verify(&r.card).await?;
        let a = self.call(UIM, 0x24, &[(1, USIM), (2, EF)], 0x11).await?;
        if a.len() < 9
            || word(&a[2..])? != 0x6f3c
            || a[4] != 2
            || usize::from(word(&a[5..])?) != SIZE
        {
            return Err("not EF_SMS".into());
        }
        let count = word(&a[7..])?;
        if !(1..=254).contains(&count) || usize::from(word(&a)?) != SIZE * usize::from(count) {
            return Err("size".into());
        }
        match r.request {
            SimRecord::Slots { offset } if offset < count => {
                let end = (offset + 8).min(count);
                let mut rows = vec![];
                for i in offset + 1..=end {
                    let data = self.slot(i).await?;
                    if data[0] & 1 == 0 {
                        continue;
                    }
                    let mut row = if let Some((mut v, _)) = deliver(&data) {
                        v["revision"] = key(&r.card, i, &data).into();
                        v
                    } else {
                        json!({"unsupported":true})
                    };
                    row["index"] = i.into();
                    rows.push(row);
                }
                self.verify(&r.card).await?;
                Ok(
                    json!({"rows":rows,"first":offset+1,"last":end,"total":count,"next":(end<count).then_some(end)}),
                )
            }
            SimRecord::DeleteSlot { index, revision } if (1..=count).contains(&index) => {
                let data = self.slot(index).await?;
                if key(&r.card, index, &data) != revision || deliver(&data).is_none() {
                    return Err("stale or protected".into());
                }
                let mut w = Card::open(WMS).await?;
                let out = self.remove_one(&mut w, &r.card, index, &data).await;
                let _ = w.call(0, 0x23, &[(1, &[WMS, w.cid])], 2).await;
                out
            }
            _ => Err("invalid slot request".into()),
        }
    }
}
pub(in crate::sim_pin) async fn execute_slots(t: Option<Target>, input: &str) -> Result<Value> {
    let req: Request = serde_json::from_str(input)?;
    if !matches!(
        req.request,
        SimRecord::Slots { .. } | SimRecord::DeleteSlot { .. }
    ) || !req.request.valid(false)
        || !t.is_some_and(|t| t.unlocked() && t.iccid == Some(req.card))
    {
        return Err("invalid request".into());
    }
    let mut c = Card::open(UIM).await?;
    let result = c.slots(req).await;
    let _ = c.call(0, 0x23, &[(1, &[UIM, c.cid])], 2).await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    fn sample() -> Vec<u8> {
        let mut v = vec![
            1, 0, 64, 4, 160, 0x21, 0x43, 0, 8, 0x62, 0x21, 0x03, 0x01, 0x20, 0x00, 0x23, 8, 5, 0,
            3, 17, 2, 1, 0x4e, 0x2d,
        ];
        v.resize(SIZE, 255);
        v
    }
    #[test]
    fn sms_slot_handles_chinese_multipart_and_refuses_bad_wms() {
        let mut data = sample();
        let (v, end) = deliver(&data).unwrap();
        assert_eq!(
            v,
            json!({"number":"1234","text":"中","part":"分段 1/2","timestamp":"2026-12-30 10:02:00"})
        );
        let mut raw = vec![0, 6, (end - 1) as u8, 0];
        raw.extend(&data[1..end]);
        assert!(matches_sm(&data, &raw));
        for i in [0, 1, 2, 3, 5, raw.len() - 1] {
            raw[i] ^= 1;
            assert!(!matches_sm(&data, &raw));
            raw[i] ^= 1;
        }
        for n in 0..raw.len() {
            assert!(!matches_sm(&data, &raw[..n]));
        }
        for (i, b) in [
            (0, 0),
            (0, 3),
            (0, 5),
            (0, 7),
            (1, 255),
            (3, 42),
            (4, 208),
            (8, 4),
            (16, 141),
            (17, 20),
            (22, 3),
        ] {
            let old = data[i];
            data[i] = b;
            assert!(deliver(&data).is_none());
            data[i] = old;
        }
        assert_ne!(key(&[1; 32], 1, &data), key(&[2; 32], 1, &data));
        assert_ne!(key(&[1; 32], 1, &data), key(&[1; 32], 2, &data));
        let prev = key(&[1; 32], 1, &data);
        data[24] ^= 1;
        assert_ne!(prev, key(&[1; 32], 1, &data));
    }
    #[test]
    fn sms_slot_bounds_and_card_binding() {
        let req = |index| SimRecord::DeleteSlot {
            index,
            revision: "a".repeat(64),
        };
        assert!(req(1).valid(false));
        assert!(!req(1).valid(true));
        assert!(!req(0).valid(false));
        assert!(!req(255).valid(false));
        assert!(!SimRecord::Slots { offset: 254 }.valid(false));
        assert!(!SimRecord::Slots { offset: 0 }.valid(true));
        assert!(!SimRecord::DeleteSlot {
            index: 1,
            revision: "?".repeat(64)
        }
        .valid(false));
        for i in 0..SIZE {
            let mut v = sample();
            v[i] = 255;
            let _ = deliver(&v);
            assert!(deliver(&v[..i]).is_none());
        }
    }

    // Synthetic qmi-proxy peers exercise the actual TLVs without accessing a SIM.
    fn pair() -> (Card, tokio::net::UnixStream) {
        let (io, peer) = tokio::net::UnixStream::pair().unwrap();
        (Card { io, cid: 7, txn: 0 }, peer)
    }

    async fn respond(
        io: &mut tokio::net::UnixStream,
        service: u8,
        op: u16,
        value: &[u8],
    ) -> Vec<u8> {
        let mut h = [0; 13];
        io.read_exact(&mut h).await.unwrap();
        assert_eq!(h[4], service);
        assert_eq!(word(&h[9..]).unwrap(), op);
        let mut args = vec![0; usize::from(word(&h[11..]).unwrap())];
        io.read_exact(&mut args).await.unwrap();
        let mut reply = vec![2, 4, 0, 0, 0, 0, 0];
        if !value.is_empty() {
            reply.push(if service == UIM { 17 } else { 1 });
            reply.extend((value.len() as u16).to_le_bytes());
            reply.extend(value);
        }
        h[3] = 128;
        h[6] = 2;
        h[1..3].copy_from_slice(&((reply.len() + 12) as u16).to_le_bytes());
        h[11..13].copy_from_slice(&(reply.len() as u16).to_le_bytes());
        io.write_all(&h).await.unwrap();
        io.write_all(&reply).await.unwrap();
        args
    }
    #[tokio::test]
    async fn sim_slot_delete_requires_same_pdu_and_readback() {
        for scenario in ["stale", "occupied", "free"] {
            let (mut u, mut uim) = pair();
            let (mut w, mut wms) = pair();
            let data = sample();
            let card = Sha256::digest(b"11111111111111111111").into();
            let fake = async {
                let mut pdu = vec![0, 6, 24, 0];
                pdu.extend(&data[1..25]);
                if scenario == "stale" {
                    pdu[7] ^= 1;
                }
                let request = respond(&mut wms, WMS, 0x22, &pdu).await;
                assert_eq!(request, [1, 5, 0, 0, 0, 0, 0, 0, 16, 1, 0, 1]);
                if scenario == "stale" {
                    return;
                }
                let mut bytes = vec![176, 0];
                bytes.extend(&data);
                let id = [&[10, 0][..], &[17; 10]].concat();
                respond(&mut uim, UIM, 0x21, &bytes).await;
                respond(&mut uim, UIM, 0x20, &id).await;
                let del = respond(&mut wms, WMS, 0x24, &[]).await;
                assert_eq!(del, [1, 1, 0, 0, 16, 4, 0, 0, 0, 0, 0, 18, 1, 0, 1]);
                if scenario == "free" {
                    bytes[2] = 0;
                }
                respond(&mut uim, UIM, 0x21, &bytes).await;
                if scenario == "free" {
                    respond(&mut uim, UIM, 0x20, &id).await;
                }
            };
            let (result, _) = tokio::time::timeout(Duration::from_secs(2), async {
                tokio::join!(u.remove_one(&mut w, &card, 1, &data), fake)
            })
            .await
            .unwrap();
            assert_eq!(result.is_ok(), scenario == "free");
            assert_eq!(w.txn, if scenario == "stale" { 1 } else { 2 });
        }
    }
}
