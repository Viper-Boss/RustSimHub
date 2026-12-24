// SPDX-License-Identifier: AGPL-3.0-only
//! Persistent cleanup scope. Only versions this updater itself rotated out or
//! rejected, or the Owner explicitly retired, may be reclaimed. The list lives
//! beside state.json because older updaters refuse unknown ledger fields.
use super::*;
use retention::RETIRED_PREFIX;
use rustsimhub_wire::{UpdateBackup, UpdateCleanup, UpdateSlot, UPDATE_CLEANUP_LIMIT};
use std::collections::BTreeSet;

const SCOPE: &str = "reclaim.json";
const SCOPE_NEXT: &str = "reclaim.next";
const SCOPE_LIMIT: usize = 8192;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Scope {
    format: u16,
    slots: BTreeSet<String>,
}

impl Store {
    /// A missing or damaged list permits nothing.
    pub(super) fn reclaim_scope(&self) -> BTreeSet<String> {
        read_checked(&self.root.join(SCOPE), SCOPE_LIMIT)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Scope>(&bytes).ok())
            .filter(|scope| scope.format == 1 && scope.slots.iter().all(|hash| hex_digest(hash)))
            .map(|scope| scope.slots)
            .unwrap_or_default()
    }

    /// Call after the ledger dropped these versions. The ledger change already
    /// stands, so a failed write only leaves the slots for the Owner to review.
    pub(super) fn allow_reclaim(&self, versions: impl IntoIterator<Item = Version>) {
        let added: Vec<_> = versions.into_iter().map(|version| version.hash).collect();
        if !added.is_empty() && self.extend_scope(added).is_err() {
            eprintln!("application cleanup scope not updated; slots are kept");
        }
    }

    pub(super) fn extend_scope(&self, added: Vec<String>) -> Result<(), Error> {
        let mut slots = self.reclaim_scope();
        slots.extend(added);
        let versions = self.root.join("versions");
        slots.retain(|hash| {
            fs::symlink_metadata(versions.join(hash)).is_ok()
                || fs::symlink_metadata(versions.join(format!("{RETIRED_PREFIX}{hash}"))).is_ok()
        });
        let bytes = serde_json::to_vec(&Scope { format: 1, slots }).map_err(|_| Error::Invalid)?;
        if bytes.len() > SCOPE_LIMIT {
            return Err(Error::Invalid);
        }
        let next = self.root.join(SCOPE_NEXT);
        match fs::remove_file(&next) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => return Err(Error::Io),
            _ => {}
        }
        write_new(&next, &bytes, false)?;
        fs::rename(next, self.root.join(SCOPE)).map_err(|_| Error::Io)?;
        sync_dir(&self.root)
    }

    /// Directory names the ledger does not reference, including retired ones.
    pub(super) fn unreferenced_slots(&self) -> Result<Vec<String>, Error> {
        let entries = fs::read_dir(self.root.join("versions"))
            .and_then(|entries| entries.collect::<std::io::Result<Vec<_>>>())
            .map_err(|_| Error::Io)?;
        Ok(entries
            .into_iter()
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                ![&self.state.confirmed, &self.state.candidate]
                    .into_iter()
                    .flatten()
                    .chain(&self.state.history)
                    .any(|version| name.ends_with(&version.hash))
            })
            .collect())
    }

    fn slot(&self, hash: &str) -> Result<UpdateSlot, Error> {
        let (path, epoch) = self.managed_slot(hash)?;
        let mut bytes = 0;
        for entry in fs::read_dir(path).map_err(|_| Error::Io)? {
            bytes += entry
                .and_then(|entry| entry.metadata())
                .map_err(|_| Error::Io)?
                .len();
        }
        Ok(UpdateSlot {
            version: UpdateBackup {
                epoch,
                manifest_sha256: hash.into(),
            },
            bytes,
        })
    }

    pub(crate) fn cleanup_status(
        &self,
        runtime: &Path,
        payload_root: &Path,
    ) -> Result<UpdateCleanup, Error> {
        let current = self.retention_status(runtime, payload_root)?.current;
        let scope = self.reclaim_scope();
        let (mut reclaimable, mut unlisted, mut omitted) = (Vec::new(), Vec::new(), 0u16);
        for name in self.unreferenced_slots()? {
            match self.slot(&name) {
                // The automatic path never removes a slot above the floor.
                Ok(slot) if scope.contains(&name) && slot.version.epoch <= self.state.floor => {
                    reclaimable.push(slot)
                }
                Ok(slot) => unlisted.push(slot),
                Err(_) => omitted = omitted.saturating_add(1),
            }
        }
        for list in [&mut reclaimable, &mut unlisted] {
            list.sort_unstable_by_key(|slot| slot.version.epoch);
            let hidden = list.len().saturating_sub(UPDATE_CLEANUP_LIMIT);
            list.truncate(UPDATE_CLEANUP_LIMIT);
            omitted = omitted.saturating_add(hidden as u16);
        }
        let rotates_out = match self.state.history.get(retention::BACKUP_LIMIT - 1) {
            // A damaged backup still rotates out, but is not size-checked here.
            Some(oldest) => self.slot(&oldest.hash).ok(),
            None => None,
        };
        Ok(UpdateCleanup {
            format: 1,
            current,
            rotates_out,
            reclaimable,
            unlisted,
            omitted,
        })
    }

    /// Explicit Owner removal of one signed slot outside the ledger.
    pub(crate) fn remove_unlisted_application(
        &self,
        runtime: &Path,
        payload_root: &Path,
        target: &UpdateBackup,
    ) -> Result<bool, Error> {
        self.check_maintenance_selection(runtime, payload_root)?;
        // A repeated request finds nothing left to remove.
        if !self.unreferenced_slots()?.contains(&target.manifest_sha256) {
            return Ok(false);
        }
        let (path, epoch) = self.managed_slot(&target.manifest_sha256)?;
        if epoch != target.epoch {
            return Err(Error::Integrity);
        }
        self.remove_slot(&path).map(|()| true)
    }
}
