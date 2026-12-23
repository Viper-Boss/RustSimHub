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
                if text(connection, "type")? != "802-11-wireless"
                    || text(connection, "interface-name")? != INTERFACE
                    || boolean(&self.properties(p.as_str(), SETTING).await?, "Unsaved")?
                    || candidate.is_some()
                {
                    return Err(Error::Changed);
                }
                // Enabling reconnection is the last step of a save.
                candidate = Some((p, station::autoconnect(connection)?));
            }
        }
        let saved = match candidate {
            Some((_, true)) => true,
            Some((p, false)) => {
                self.unused(&p).await?;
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
