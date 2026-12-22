// SPDX-License-Identifier: AGPL-3.0-only
//! Policy-gated long-term Owner authorization grant lifecycle (separate from participation.rs).
//! Default production policy is `UnapprovedLongTermPolicy` (fail-closed: refuses all grants).
use crate::{check_in::Cancellation, store::participation};
use serde::{Deserialize, Serialize};

pub const MAX_GRANT_LIFETIME_SECS: u64 = 365 * 86_400;
pub const MAX_GRANT_JSON_BYTES: usize = 4096;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuthError {
    NoApprovedPolicy,
    InvalidInput,
    WrongBinding,
    OwnerGenerationChanged,
    ParticipationDisabled,
    Expired,
    Revoked,
    Conflict,
    Exhausted,
}

impl std::fmt::Display for AuthError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "long-term authorization error: {self:?}")
    }
}

impl std::error::Error for AuthError {}

/// Policy interface for bounded unattended reporting grants. Production uses
/// `UnapprovedLongTermPolicy` until TTL, renewal UX, and authority rules are decided.
pub trait LongTermAuthPolicy {
    fn max_grant_ttl_secs(&self) -> Option<u64>;
    fn max_renewals(&self) -> Option<u64>;
}

/// Default fail-closed policy: no long-term grants may be issued or honored.
pub struct UnapprovedLongTermPolicy;

impl LongTermAuthPolicy for UnapprovedLongTermPolicy {
    fn max_grant_ttl_secs(&self) -> Option<u64> {
        None
    }

    fn max_renewals(&self) -> Option<u64> {
        None
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LongTermGrant {
    pub grant_id: [u8; 16],
    pub binding: participation::Binding,
    pub owner: participation::Actor,
    pub participation_generation: u64,
    pub issued_at: u64,
    pub expires_at: u64,
    pub revoked_at: Option<u64>,
    pub revision: u64,
}

impl std::fmt::Debug for LongTermGrant {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LongTermGrant")
            .field("participation_generation", &self.participation_generation)
            .field("issued_at", &self.issued_at)
            .field("expires_at", &self.expires_at)
            .field("revoked_at", &self.revoked_at)
            .field("revision", &self.revision)
            .finish_non_exhaustive()
    }
}

fn approved_ttl(policy: &dyn LongTermAuthPolicy, ttl_secs: u64) -> Result<u64, AuthError> {
    let max_ttl = policy
        .max_grant_ttl_secs()
        .filter(|v| *v > 0 && *v <= MAX_GRANT_LIFETIME_SECS)
        .ok_or(AuthError::NoApprovedPolicy)?;
    if ttl_secs == 0 || ttl_secs > max_ttl {
        return Err(AuthError::InvalidInput);
    }
    Ok(ttl_secs)
}

fn valid_actor(actor: &participation::Actor) -> bool {
    actor.public_key != [0; 32] && actor.generation > 0
}

impl LongTermGrant {
    pub fn issue(
        grant_id: [u8; 16],
        binding: participation::Binding,
        owner: participation::Actor,
        snapshot: participation::Snapshot,
        now_secs: u64,
        ttl_secs: u64,
        policy: &dyn LongTermAuthPolicy,
    ) -> Result<Self, AuthError> {
        let ttl = approved_ttl(policy, ttl_secs)?;
        policy.max_renewals().ok_or(AuthError::NoApprovedPolicy)?;
        if grant_id == [0; 16] || !valid_actor(&owner) || now_secs == 0 {
            return Err(AuthError::InvalidInput);
        }
        if !snapshot.enabled || snapshot.generation == 0 {
            return Err(AuthError::ParticipationDisabled);
        }
        let expires_at = now_secs.checked_add(ttl).ok_or(AuthError::Exhausted)?;
        Ok(Self {
            grant_id,
            binding,
            owner,
            participation_generation: snapshot.generation,
            issued_at: now_secs,
            expires_at,
            revoked_at: None,
            revision: 0,
        })
    }

    pub fn renew(
        &mut self,
        actor: &participation::Actor,
        snapshot: participation::Snapshot,
        now_secs: u64,
        ttl_secs: u64,
        policy: &dyn LongTermAuthPolicy,
    ) -> Result<(), AuthError> {
        let ttl = approved_ttl(policy, ttl_secs)?;
        let max_renewals = policy.max_renewals().ok_or(AuthError::NoApprovedPolicy)?;
        if self.revoked_at.is_some() {
            return Err(AuthError::Revoked);
        }
        if !valid_actor(actor) || actor.public_key != self.owner.public_key {
            return Err(AuthError::WrongBinding);
        }
        if actor.generation != self.owner.generation {
            return Err(AuthError::OwnerGenerationChanged);
        }
        if !snapshot.enabled || snapshot.generation != self.participation_generation {
            return Err(AuthError::ParticipationDisabled);
        }
        if now_secs < self.issued_at || now_secs >= self.expires_at {
            return Err(AuthError::Expired);
        }
        if self.revision >= max_renewals {
            return Err(AuthError::Exhausted);
        }
        let next_expiry = now_secs.checked_add(ttl).ok_or(AuthError::Exhausted)?;
        let next_rev = self.revision.checked_add(1).ok_or(AuthError::Exhausted)?;
        self.expires_at = next_expiry;
        self.revision = next_rev;
        Ok(())
    }

    /// Revokes the grant and immediately trips the check-in `Cancellation` fence.
    /// Repeated revocation by the same Owner identity is idempotent.
    pub fn revoke(
        &mut self,
        actor: &participation::Actor,
        now_secs: u64,
        cancellation: &Cancellation,
    ) -> Result<(), AuthError> {
        if !valid_actor(actor) || actor.public_key != self.owner.public_key {
            return Err(AuthError::WrongBinding);
        }
        if now_secs == 0 {
            return Err(AuthError::InvalidInput);
        }
        cancellation.cancel();
        if self.revoked_at.is_none() {
            self.revoked_at = Some(now_secs);
            self.revision = self.revision.checked_add(1).ok_or(AuthError::Exhausted)?;
        }
        Ok(())
    }

    pub fn authorize(
        &self,
        binding: &participation::Binding,
        owner: &participation::Actor,
        snapshot: participation::Snapshot,
        now_secs: u64,
        policy: &dyn LongTermAuthPolicy,
    ) -> Result<(), AuthError> {
        if policy
            .max_grant_ttl_secs()
            .filter(|v| *v > 0 && *v <= MAX_GRANT_LIFETIME_SECS)
            .is_none()
            || policy.max_renewals().is_none()
        {
            return Err(AuthError::NoApprovedPolicy);
        }
        if self.revoked_at.is_some() {
            return Err(AuthError::Revoked);
        }
        if &self.binding != binding || owner.public_key != self.owner.public_key {
            return Err(AuthError::WrongBinding);
        }
        if owner.generation != self.owner.generation {
            return Err(AuthError::OwnerGenerationChanged);
        }
        if !snapshot.enabled || snapshot.generation != self.participation_generation {
            return Err(AuthError::ParticipationDisabled);
        }
        if now_secs < self.issued_at || now_secs >= self.expires_at {
            return Err(AuthError::Expired);
        }
        Ok(())
    }

    pub fn persist_json(&self) -> Result<Vec<u8>, AuthError> {
        let bytes = serde_json::to_vec(self).map_err(|_| AuthError::InvalidInput)?;
        if bytes.len() > MAX_GRANT_JSON_BYTES {
            return Err(AuthError::Conflict);
        }
        Ok(bytes)
    }

    pub fn restore_json(raw: &[u8]) -> Result<Self, AuthError> {
        if raw.len() > MAX_GRANT_JSON_BYTES {
            return Err(AuthError::InvalidInput);
        }
        let grant: Self = serde_json::from_slice(raw).map_err(|_| AuthError::InvalidInput)?;
        if grant.grant_id == [0; 16]
            || !valid_actor(&grant.owner)
            || grant.participation_generation == 0
            || grant.issued_at == 0
            || grant.expires_at <= grant.issued_at
            || (grant.revision == 0
                && grant.expires_at.saturating_sub(grant.issued_at) > MAX_GRANT_LIFETIME_SECS)
        {
            return Err(AuthError::InvalidInput);
        }
        Ok(grant)
    }
}
