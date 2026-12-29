// SPDX-License-Identifier: AGPL-3.0-only
//! Closes a session that a reboot interrupted, once its remains are proven gone. A session of
//! the current boot is never touched here: there an unproven end stays Unknown.
use super::*;

pub(super) trait Aftermath {
    /// `commit` is the profile UUID of an unfinished save; true only when it was fully saved.
    async fn settled(&mut self, commit: Option<&str>, profile: Option<[u8; 32]>) -> Result<bool>;
}
pub(super) struct System<'a>(pub &'a Credentials);
impl Aftermath for System<'_> {
    async fn settled(&mut self, commit: Option<&str>, profile: Option<[u8; 32]>) -> Result<bool> {
        crate::guard::absent().await?;
        let mut network = crate::nm::NetworkManager::system().await?;
        network.settled_after_restart(self.0, commit, profile).await
    }
}
impl Worker {
    pub(super) fn interrupted_by_restart(&self) -> Result<Option<Binding>> {
        Ok(self.journal.pending()?.filter(|b| b.boot_id != self.boot))
    }
    /// Returns whether a session was closed. An error leaves every marker as it was.
    pub(super) async fn settle_restart(&self, aftermath: &mut impl Aftermath) -> Result<bool> {
        let Some(binding) = self.interrupted_by_restart()? else {
            return Ok(false);
        };
        if self.journal.committed(&binding)?.is_some() || self.journal.closed(&binding)?.is_some() {
            return Ok(false); // recover() republishes the existing proof
        }
        let commit = self.journal.active_commit(&binding)?;
        let saved = timeout(
            Duration::from_secs(10),
            aftermath.settled(
                commit.as_ref().map(|i| i.intent.commit_id.as_str()),
                commit.as_ref().and_then(|i| i.profile),
            ),
        )
        .await
        .map_err(|_| Error::Busy)??;
        if let Some(active) = commit {
            let intent = active.intent;
            use channel::commit::Phase;
            // An Unknown receipt already handed out is immutable, whatever is found now.
            let done = match self.journal.commit_result(&intent)? {
                Some(old) => old,
                None => {
                    let phase = if saved { Phase::Saved } else { Phase::Unknown };
                    configuration::commit::status(intent, phase)?
                }
            };
            self.journal.finish_commit(&done)?;
            let phase = done.phase;
            self.publish_commit(done)?;
            if phase == Phase::Saved {
                return Ok(true);
            }
        }
        let done = receipt(&binding, State::Closed, 1)?;
        self.journal.finish_closed(&done, done.sample_uptime_ms)?;
        publish(&self.output, &done)?;
        Ok(true)
    }
}
#[cfg(test)]
pub(crate) mod tests;
