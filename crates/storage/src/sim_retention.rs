// SPDX-License-Identifier: AGPL-3.0-only
//! Join a successful delivery to an observed object without exposing sender or body.
use super::*;
use std::collections::HashMap;

pub struct SimCopy {
    pub path: String,
    pub hash: [u8; 32],
    pub confirmed_at: i64,
}

impl Handle {
    pub fn sim_copies(
        &self,
        context: SendContext,
        paths: Vec<String>,
        proofs: Vec<(String, i64, i64)>,
    ) -> Result<Vec<SimCopy>> {
        self.call(move |db| match_copies(&db.connection, context, paths, proofs))
    }
}

fn match_copies(
    c: &Connection,
    context: SendContext,
    paths: Vec<String>,
    proofs: Vec<(String, i64, i64)>,
) -> Result<Vec<SimCopy>> {
    outgoing::ready(c, &context)?;
    if paths.len() > 4096 || proofs.len() > 4096 {
        return Err(Error::InvalidInput);
    }
    let mut times = HashMap::new();
    for (id, line, at) in proofs {
        times.insert((id, line), at);
    }
    // Inspect only the newest generation, even when its body has been purged.
    // Never fall back to an older object that used the same modem path.
    let mut current = c.prepare_cached(
        "SELECT id,content_hash,source,
                timestamp<>'' AND sender<>'' AND (length(body)>0 OR length(data)>0),
                timestamp='' AND sender='' AND length(body)=0 AND length(data)=0
                AND EXISTS(SELECT 1 FROM inbox_purged p WHERE p.sms_id=i.id)
                AND EXISTS(SELECT 1 FROM inbox_tombstones t WHERE t.sms_id=i.id)
         FROM inbox i WHERE line_epoch=?1 AND sim_fingerprint=?2 AND source>=?3 AND source<?4
         ORDER BY seq DESC LIMIT 1",
    )?;
    let mut prior = c.prepare_cached(
        "SELECT id,line_epoch FROM inbox WHERE sim_fingerprint=?1 AND content_hash=?2
                 ORDER BY seq DESC LIMIT 65",
    )?;
    let mut result = Vec::new();
    let epoch = checked_line(context.line)?;
    for path in paths {
        let Some(number) = path.strip_prefix("/org/freedesktop/ModemManager1/SMS/") else {
            continue;
        };
        if number.is_empty() || number.len() > 20 || !number.bytes().all(|b| b.is_ascii_digit()) {
            continue;
        }
        let row = current
            .query_row(
                params![
                    epoch,
                    context.fingerprint.as_slice(),
                    format!("{path}#"),
                    format!("{path}$")
                ],
                |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Vec<u8>>(1)?,
                        r.get::<_, String>(2)?,
                        r.get::<_, bool>(3)?,
                        r.get::<_, bool>(4)?,
                    ))
                },
            )
            .optional()?;
        let Some((id, hash, source, complete, purged)) = row else {
            continue;
        };
        if !source
            .split_once('#')
            .is_some_and(|(_, n)| n.parse::<u64>().is_ok_and(|i| i > 0))
        {
            continue;
        }
        let hash: [u8; 32] = hash.try_into().map_err(|_| Error::Corrupt)?;
        let mut at = times.get(&(id, epoch)).copied();
        // Erased copies need their own receipt on this line. The Core must
        // still verify the full live message against the retained digest.
        if !complete {
            if let (true, Some(confirmed_at)) = (purged, at) {
                result.push(SimCopy {
                    path,
                    hash,
                    confirmed_at,
                });
            }
            continue;
        }
        // A restart changes the MM owner and line epoch. Only carry a proof
        // across epochs when the full timestamped content is one-to-one.
        // Two equal objects on any one line require exact source receipts.
        let mut epochs = std::collections::HashSet::new();
        let mut inherited = None;
        for row in prior.query_map(
            params![context.fingerprint.as_slice(), hash.as_slice()],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)),
        )? {
            let (other, line) = row?;
            if !epochs.insert(line) || epochs.len() > 64 || line > epoch {
                inherited = None;
                break;
            }
            inherited = inherited.max(times.get(&(other, line)).copied());
        }
        at = at.max(inherited);
        if let Some(confirmed_at) = at {
            result.push(SimCopy {
                path,
                hash,
                confirmed_at,
            });
        }
    }
    result.sort_by_key(|v| v.confirmed_at);
    Ok(result)
}
