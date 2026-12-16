// SPDX-License-Identifier: AGPL-3.0-only
//! Read only existing controller metadata; never materialize policy/credentials.
use super::*;
use rustsimhub_core::update_health::{
    Error as HealthError, ForwarderLease, Result as HealthResult,
};
impl Controller {
    pub(crate) fn health_locked(
        &self,
        auth: &Auth,
        work: &mut dyn FnMut(ForwarderLease) -> HealthResult<()>,
    ) -> HealthResult<()> {
        let state = self.0.try_lock().map_err(|_| HealthError::Busy)?;
        // Keep a verified stop receipt available for queries without treating
        // it as an active probe. The worker lease is checked separately below.
        if state.quick.is_some() || matches!(state.quick_stop, Some((_, false))) {
            return Err(HealthError::Busy);
        }
        let idle_guard = if let Some(q) = &state.queue {
            q.current_binding(auth).map_err(|_| HealthError::Denied)?;
            None
        } else {
            rustsimhub_forwarder::inspect_disabled_outbox(&state.directory, auth)
                .map_err(|_| HealthError::Source)?
        };
        let (generation, until) = match &state.worker {
            Some(session) => {
                let (g, t) = session
                    .health_binding(auth)
                    .map_err(|_| HealthError::Denied)?;
                (Some(g), Some(t))
            }
            None => (None, None),
        };
        work(ForwarderLease {
            queue_owned: state.queue.is_some() || idle_guard.is_some(),
            admitted_generation: generation,
            admitted_until: until,
        })
    }
}
