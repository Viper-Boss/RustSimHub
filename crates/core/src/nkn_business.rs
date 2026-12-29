// SPDX-License-Identifier: AGPL-3.0-only
//! Finite candidate bridge to ORIGINAL normal Core and media dispatchers. The
//! host runs the synchronous router on an owned dedicated worker, retaining its
//! accepted source descriptor until all work drains. No listener or startup.
use rustsimhub_auth::{
    nkn_session::{NknBinding, NknScope},
    Auth,
};
use rustsimhub_nkn_agent::routing::{BusinessOutcome, BusinessPort, CallBudget, Service};
use rustsimhub_policy::{allows, Scope};
use rustsimhub_wire::AuthCommand;
use std::{
    sync::{
        atomic::{AtomicU64, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::UnixStream,
    runtime::Handle,
};

#[derive(Clone)]
pub struct CorePorts {
    pub(crate) auth: Arc<Mutex<Auth>>,
    pub(crate) metrics: Option<crate::observer::Metrics>,
    pub(crate) sender: Option<crate::sender::Controller>,
    pub(crate) calls: Option<crate::calls::Controller>,
    pub(crate) providers: crate::authenticated::Providers,
}
impl CorePorts {
    pub fn new(auth: Arc<Mutex<Auth>>) -> Self {
        Self {
            auth,
            metrics: None,
            sender: None,
            calls: None,
            providers: Default::default(),
        }
    }
}
static NEXT_MEDIA: AtomicU64 = AtomicU64::new(1u64 << 63);

// A new local AuthCommand must not silently become remotely routable just
// because it contains a token. The regular Core handler still enforces each
// admitted command's own scope, line, operation and lease requirements.
fn remote_token(
    command: &mut AuthCommand,
    scopes: u16,
) -> Result<Option<&mut String>, BusinessOutcome> {
    use AuthCommand::*;
    match command {
        Identity {} => Ok(None),
        Health { token }
        | Capabilities { token }
        | LineStatus { token }
        | SystemStatus { token }
        | DeviceHealth { token, .. }
        | DeviceBadgeStatus { token }
        | NetworkStatus { token }
        | DataRoamingStatus { token }
        | HistorySources { token } => Ok(Some(token)),
        // Notification acknowledgments and mutations of saved messages,
        // folders and call history stay local, even with all read scopes.
        HistoryPage { token, entity, .. } | HistoryDetail { token, entity, .. }
            if allows(
                scopes,
                match entity {
                    rustsimhub_domain::HistoryEntity::Calls => Scope::CallsRead,
                    _ => Scope::SmsRead,
                },
            ) =>
        {
            Ok(Some(token))
        }
        PrepareSms { token, .. } | SubmitSms { token, .. } | SmsOperation { token, .. }
            if allows(scopes, Scope::SmsSend) =>
        {
            Ok(Some(token))
        }
        Inbox { token, .. }
        | InboxRecent { token, .. }
        | InboxEvents { token, .. }
        | SmsSearch { token, .. }
        | SmsDetail { token, .. }
        | SmsManagementStatus { token }
        | SmsFolderStatus { token }
        | SmsOtpStatus { token }
        | SmsOtpRecent { token, .. }
        | DeletedInbox { token, .. }
        | DeletedSmsDetail { token, .. }
            if allows(scopes, Scope::SmsRead) =>
        {
            Ok(Some(token))
        }
        Calls { token, .. }
        | CallsRecent { token, .. }
        | CallNumbers { token, .. }
        | CallDetail { token, .. }
        | CallEvents { token, .. }
        | CallHistoryStatus { token }
        | CallStatus { token }
            if allows(scopes, Scope::CallsRead) =>
        {
            Ok(Some(token))
        }
        PrepareCall { token, .. }
        | SubmitCall { token, .. }
        | CallOperation { token, .. }
        | CancelPreparedCall { token, .. }
        | RenewCall { token, .. }
            if allows(scopes, Scope::CallsControl) =>
        {
            Ok(Some(token))
        }
        IssueMedia { token, .. }
        | CheckMediaLease { token, .. }
        | CheckMediaPreflight { token }
            if permits_media(scopes) =>
        {
            Ok(Some(token))
        }
        _ => Err(BusinessOutcome::Denied),
    }
}

fn permits_media(scopes: u16) -> bool {
    allows(scopes, Scope::CallsControl) && allows(scopes, Scope::MediaUse)
}

pub struct NknBusinessPort {
    ports: CorePorts,
    scope: NknScope,
    runtime: Handle,
    media_id: u64,
    media_previous: u64,
}
impl Drop for NknBusinessPort {
    fn drop(&mut self) {
        self.scope.invalidate();
        if let Some(calls) = &self.ports.calls {
            calls.nkn_media_disconnected(self.media_id);
        }
    }
}
impl NknBusinessPort {
    /// The supplied scope is an opaque output of real Noise + membership +
    /// registered identity checks; no wire constructor or boolean admission.
    pub fn new(ports: CorePorts, scope: NknScope, runtime: Handle) -> Result<Self, &'static str> {
        ports
            .auth
            .lock()
            .map_err(|_| "auth_busy")?
            .check_nkn_scope(&scope)
            .map_err(|_| "denied")?;
        let media_id = NEXT_MEDIA
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |v| v.checked_add(1))
            .map_err(|_| "media_connections_exhausted")?;
        Ok(Self {
            ports,
            scope,
            runtime,
            media_id,
            media_previous: 0,
        })
    }
    fn check(&self) -> Result<(), BusinessOutcome> {
        self.ports
            .auth
            .lock()
            .map_err(|_| BusinessOutcome::Unavailable)?
            .check_nkn_scope(&self.scope)
            .map_err(|_| BusinessOutcome::Denied)
    }
    async fn core_request(&mut self, body: &[u8]) -> Result<Vec<u8>, BusinessOutcome> {
        let mut request =
            rustsimhub_wire::parse_auth_request(body).map_err(|_| BusinessOutcome::Denied)?;
        // Only a server-authenticated Noise scope can turn the wire credential
        // into the normal Auth token. Never accept a local bearer in its place.
        let internal;
        let body = if let Some(token) =
            remote_token(&mut request.command, self.scope.principal().scopes)?
        {
            let local = self
                .ports
                .auth
                .lock()
                .map_err(|_| BusinessOutcome::Unavailable)?
                .resolve_nkn_token(&self.scope, token)
                .map_err(|_| BusinessOutcome::Denied)?;
            use zeroize::Zeroize;
            token.zeroize();
            token.push_str(local.expose());
            let encoded = serde_json::to_vec(&request);
            remote_token(&mut request.command, self.scope.principal().scopes)?
                .ok_or(BusinessOutcome::Denied)?
                .zeroize();
            internal = zeroize::Zeroizing::new(encoded.map_err(|_| BusinessOutcome::Denied)?);
            internal.as_slice()
        } else {
            body
        };
        // Same Core process, original parser, original dispatch/actors and
        // original command fields/UUIDs. This pair is not an external socket or
        // a route to another host. Original business authorization remains live.
        let (mut local, mut application) =
            UnixStream::pair().map_err(|_| BusinessOutcome::Unavailable)?;
        let exchange = async {
            local
                .write_u32(body.len() as u32)
                .await
                .map_err(|_| BusinessOutcome::Unknown)?;
            local
                .write_all(body)
                .await
                .map_err(|_| BusinessOutcome::Unknown)?;
            let len = local
                .read_u32()
                .await
                .map_err(|_| BusinessOutcome::Unknown)?;
            if len == 0 || len > 1024 {
                return Err(BusinessOutcome::Unknown);
            }
            let mut reply = vec![0; len as usize];
            local
                .read_exact(&mut reply)
                .await
                .map_err(|_| BusinessOutcome::Unknown)?;
            Ok(reply)
        };
        let handler = crate::authenticated::handle(
            &mut application,
            self.ports.auth.clone(),
            self.ports.metrics.clone(),
            self.ports.sender.clone(),
            self.ports.calls.clone(),
            self.ports.providers.clone(),
        );
        let (reply, handled) = tokio::join!(exchange, handler);
        handled.map_err(|_| BusinessOutcome::Unknown)?;
        reply
    }
    async fn media_request(
        &mut self,
        body: &[u8],
        deadline: Instant,
    ) -> Result<Vec<u8>, BusinessOutcome> {
        use rustsimhub_media::protocol::{self, Command};
        if !permits_media(self.scope.principal().scopes) {
            return Err(BusinessOutcome::Denied);
        }
        let request = protocol::parse(body).map_err(|_| BusinessOutcome::Denied)?;
        if self.media_previous.checked_add(1) != Some(request.id) {
            return Err(BusinessOutcome::Denied);
        }
        let action = match request.command {
            Command::Redeem { ticket, peer_key } if self.media_previous == 0 => {
                crate::media_ipc::Action::Redeem { ticket, peer_key }
            }
            Command::Pulse {} if self.media_previous > 0 => crate::media_ipc::Action::Pulse,
            _ => return Err(BusinessOutcome::Denied),
        };
        let calls = self
            .ports
            .calls
            .as_ref()
            .ok_or(BusinessOutcome::Unavailable)?;
        let result = calls
            .nkn_media(self.media_id, action, self.scope.clone(), deadline)
            .await
            .map_err(|_| BusinessOutcome::Unknown)?;
        self.media_previous = request.id;
        let reply = protocol::Reply {
            protocol: protocol::PROTOCOL,
            id: request.id,
            boot: result["boot"]
                .as_str()
                .ok_or(BusinessOutcome::Unknown)?
                .into(),
            until_ms: result["until_ms"]
                .as_u64()
                .ok_or(BusinessOutcome::Unknown)?,
        };
        serde_json::to_vec(&reply).map_err(|_| BusinessOutcome::Unknown)
    }
    fn execute(
        &mut self,
        binding: &NknBinding,
        body: &[u8],
        budget: &CallBudget,
        service: Service,
    ) -> BusinessOutcome {
        if binding != self.scope.binding() || body.len() > 1024 || budget.cancelled() {
            return BusinessOutcome::Denied;
        }
        if let Err(e) = self.check() {
            return e;
        }
        let runtime = self.runtime.clone();
        let deadline = budget.deadline().min(self.scope.deadline());
        if Instant::now() >= deadline {
            return BusinessOutcome::Denied;
        }
        // Must be called on the owning dedicated router worker, never inside a
        // Tokio reactor task. No additional business queue, retry or detached job.
        let result = runtime.block_on(async {
            let cancelled = async {
                while !budget.cancelled() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            };
            let work = async {
                match service {
                    Service::CoreAuthV2 => self.core_request(body).await,
                    Service::CallMediaV1 => self.media_request(body, deadline).await,
                }
            };
            tokio::select! {biased;
                _=cancelled=>Err(BusinessOutcome::Unknown),
                _=tokio::time::sleep_until(deadline.into())=>Err(BusinessOutcome::Unknown),
                result=work=>result,
            }
        });
        match result {
            Ok(bytes)
                if !budget.cancelled() && Instant::now() < deadline && self.check().is_ok() =>
            {
                BusinessOutcome::Reply(bytes)
            }
            Ok(_) | Err(BusinessOutcome::Unknown) => {
                self.scope.invalidate();
                BusinessOutcome::Unknown
            }
            Err(e) => e,
        }
    }
}
impl BusinessPort<NknBinding> for NknBusinessPort {
    fn core_auth(
        &mut self,
        binding: &NknBinding,
        body: &[u8],
        budget: &CallBudget,
    ) -> BusinessOutcome {
        self.execute(binding, body, budget, Service::CoreAuthV2)
    }
    fn call_media(
        &mut self,
        binding: &NknBinding,
        body: &[u8],
        budget: &CallBudget,
    ) -> BusinessOutcome {
        self.execute(binding, body, budget, Service::CallMediaV1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn remote_permissions_do_not_imply_neighboring_scopes_or_grant_media() {
        use rustsimhub_policy::mask;
        use AuthCommand::*;
        let token = || "session".to_owned();
        for (mut command, required) in [
            (
                InboxRecent {
                    token: token(),
                    before: None,
                    limit: 1,
                },
                Scope::SmsRead,
            ),
            (
                SmsOperation {
                    token: token(),
                    operation_id: "id".into(),
                },
                Scope::SmsSend,
            ),
            (CallStatus { token: token() }, Scope::CallsRead),
            (
                CallOperation {
                    token: token(),
                    operation_id: "id".into(),
                },
                Scope::CallsControl,
            ),
        ] {
            for scope in [
                Scope::StatusRead,
                Scope::SmsRead,
                Scope::SmsSend,
                Scope::CallsRead,
                Scope::CallsControl,
                Scope::MediaUse,
            ] {
                assert_eq!(
                    remote_token(&mut command, mask(&[scope]).unwrap()).is_ok(),
                    scope == required
                );
            }
        }
        let mut preflight = CheckMediaPreflight { token: token() };
        for only in [Scope::MediaUse, Scope::CallsControl, Scope::StatusRead] {
            assert!(remote_token(&mut preflight, mask(&[only]).unwrap()).is_err());
        }
        assert!(remote_token(
            &mut preflight,
            mask(&[Scope::CallsControl, Scope::MediaUse]).unwrap()
        )
        .is_ok());
    }

    #[test]
    fn remote_commands_require_the_supplied_credential_and_local_controls_stay_local() {
        use AuthCommand::*;
        let token = || "session".to_owned();
        let all = rustsimhub_policy::ALL_SCOPES;
        assert!(matches!(remote_token(&mut Identity {}, 0), Ok(None)));
        for mut command in [
            Health { token: token() },
            LineStatus { token: token() },
            InboxRecent {
                token: token(),
                before: None,
                limit: 1,
            },
            SmsOperation {
                token: token(),
                operation_id: "id".into(),
            },
            CallStatus { token: token() },
            CheckMediaPreflight { token: token() },
        ] {
            assert!(matches!(remote_token(&mut command, all), Ok(Some(s)) if s == "session"));
        }
        let cursor = || rustsimhub_domain::InboxCursor {
            db_epoch: "epoch".into(),
            seq: "1".into(),
        };
        for mut command in [
            NotificationRead {
                token: token(),
                entity: "sms".into(),
                record_id: "id".into(),
            },
            DeleteSms {
                token: token(),
                sms_id: "id".into(),
            },
            RestoreSms {
                token: token(),
                sms_id: "id".into(),
            },
            DeleteCallHistory {
                token: token(),
                call_ids: vec!["id".into()],
            },
            ClearCallHistory {
                token: token(),
                through: cursor(),
                expected: 1,
            },
            SetSmsDeletedBatch {
                token: token(),
                sms_ids: vec!["id".into()],
                deleted: true,
            },
            ApplySmsFolder {
                token: token(),
                version: cursor(),
                head_seq: "1".into(),
                purge: true,
            },
            ApplySmsOtpFolder {
                token: token(),
                version: cursor(),
                head_seq: "1".into(),
                expected: 1,
            },
            OpenPairing { token: token() },
            NknStatus { token: token() },
            UsageStatsQuery {
                token: token(),
                window: "24h".into(),
            },
            PrepareMobileData {
                token: token(),
                version: "1".into(),
            },
            SetMobileData {
                token: token(),
                version: "1".into(),
                enabled: true,
                confirmation: None,
            },
            SetForwardingEnabled {
                token: token(),
                expected_generation: 1,
                request_id: "id".into(),
                enabled: true,
            },
            ForwardingQuickTest {
                token: token(),
                expected_generation: 1,
                request_id: "id".into(),
                target_id: "target".into(),
            },
            WifiBegin {
                token: token(),
                idempotency_key: "id".into(),
                ssid: "test".into(),
                passphrase: String::new(),
                save_when_ready: false,
            },
        ] {
            assert!(matches!(
                remote_token(&mut command, all),
                Err(BusinessOutcome::Denied)
            ));
        }
    }
}
