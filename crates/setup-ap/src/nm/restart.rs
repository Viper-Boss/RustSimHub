// SPDX-License-Identifier: AGPL-3.0-only
//! What a reboot left of an interrupted hotspot session. The AP profile and both checkpoints
//! live only in NetworkManager's memory, so a new boot can be checked instead of guessed.
use super::*;

impl NetworkManager {
    /// Proves that nothing of the earlier session is left and reports whether its confirmed
    /// network was completely saved. Any doubt is an error: the session then stays Unknown.
    /// The only write removes this session's own half-saved profile (final step not reached),
    /// which its lost checkpoint would have removed as well. No other profile is touched.
    pub(crate) async fn settled_after_restart(
        &mut self,
        ap: &Credentials,
        commit: Option<&str>,
        profile: Option<[u8; 32]>,
    ) -> Result<bool> {
        if self.owner.is_some() {
            return Err(Error::Denied);
        }
        self.owner = Some(self.current_owner().await?);
        self.no_checkpoints().await?;
        let mut candidate = None;
        for p in self.connections().await? {
            let s = self.get_settings(&p).await?;
            let connection = s.get("connection").ok_or(Error::Io)?;
            let uuid = text(connection, "uuid")?;
            if uuid == ap.uuid() {
                return Err(Error::Changed);
            }
            if Some(uuid) == commit {
                let identity = profile.ok_or(Error::Changed)?;
                if candidate.is_some() || !station::matches_profile(&s, uuid, identity, true)? {
                    return Err(Error::Changed);
                }
                // Enabling reconnection is the last step of a save.
                candidate = Some((p, station::autoconnect(connection)?, identity));
            }
        }
        let saved = match candidate {
            Some((p, enabled, identity)) => {
                if !enabled {
                    self.unused(&p).await?;
                }
                // Re-read after enumeration and the active-profile check. Never
                // claim or delete a profile that was replaced while we waited.
                let flags = self.properties(p.as_str(), SETTING).await?;
                let current = self.get_settings(&p).await?;
                if boolean(&flags, "Unsaved")?
                    || number(&flags, "Flags")? != 0
                    || !station::matches_profile(
                        &current,
                        commit.ok_or(Error::Changed)?,
                        identity,
                        true,
                    )?
                    || station::autoconnect(&current["connection"])? != enabled
                {
                    return Err(Error::Changed);
                }
                if enabled {
                    true
                } else {
                    self.fence().await?;
                    let _: () = self
                        .proxy(p.as_str(), SETTING)
                        .await?
                        .call("Delete", &())
                        .await
                        .map_err(|_| Error::Io)?;
                    if self.connections().await?.contains(&p) {
                        return Err(Error::Changed);
                    }
                    false
                }
            }
            None => false,
        };
        self.no_checkpoints().await?;
        self.fence().await?;
        Ok(saved)
    }
    async fn no_checkpoints(&self) -> Result<()> {
        let points: Vec<OwnedObjectPath> = self
            .properties(ROOT, NAME)
            .await?
            .get("Checkpoints")
            .ok_or(Error::Io)?
            .try_clone()
            .map_err(|_| Error::Io)?
            .try_into()
            .map_err(|_| Error::Io)?;
        if points.is_empty() {
            Ok(())
        } else {
            Err(Error::Busy)
        }
    }
    async fn unused(&self, profile: &OwnedObjectPath) -> Result<()> {
        let active: Vec<OwnedObjectPath> = self
            .properties(ROOT, NAME)
            .await?
            .get("ActiveConnections")
            .ok_or(Error::Io)?
            .try_clone()
            .map_err(|_| Error::Io)?
            .try_into()
            .map_err(|_| Error::Io)?;
        for a in active {
            let p = self
                .properties(
                    a.as_str(),
                    "org.freedesktop.NetworkManager.Connection.Active",
                )
                .await?;
            if path(&p, "Connection")? == *profile {
                return Err(Error::Busy);
            }
        }
        Ok(())
    }
}
