// SPDX-License-Identifier: AGPL-3.0-only
use crate::linux::{probe, read_frame, write_frame};
use rustsimhub_auth::{Auth, Identity};
use rustsimhub_policy::Scope;
use rustsimhub_storage::Store;
use rustsimhub_wire::{parse_auth_request, AuthCommand, Response, AUTH_PROTOCOL, MAX_FRAME};
use serde_json::{json, Value};
use std::{
    io::{Read, Write},
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{net::UnixStream, sync::Semaphore, time::timeout};
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn identity_response(public_key: [u8; 32]) -> Value {
    json!({"public_key":public_key,"signature_algorithm":"ed25519","protocol":AUTH_PROTOCOL})
}

pub(crate) fn dispatch(auth: &mut Auth, command: AuthCommand) -> rustsimhub_auth::Result<Value> {
    use AuthCommand::*;
    Ok(match command {
        SubmitUpdateUpload { .. }
        | UpdateUploadStatus { .. }
        | DiscardUpdateUpload { .. }
        | UpdatePreferences { .. }
        | DeleteUpdateBackup { .. } => {
            return Err(rustsimhub_auth::Error::Forbidden);
        }
        AuthorizeUpdatePreview { token } => {
            auth.upload_session(&token)?;
            json!({"update_preview_authorized":true})
        }
        AuthCommand::UsageParticipationStatus { .. }
        | AuthCommand::UsageParticipationSet { .. }
        | AuthCommand::UsageParticipationRequest { .. }
        | AuthCommand::UsageStatsQuery { .. }
        | AuthCommand::NknStatus { .. }
        | AuthCommand::NknRequest { .. }
        | AuthCommand::SetNknEnabled { .. } => return Err(rustsimhub_auth::Error::Forbidden),
        command @ (RecoveryGrant { .. }
        | RecoveryRevoke { .. }
        | RecoveryKey { .. }
        | RecoveryRequest { .. }) => crate::recovery_authorization::dispatch(auth, command)?,
        BluetoothModeStatus { .. }
        | BluetoothModeSet { .. }
        | UsbShareStatus { .. }
        | UsbShareSet { .. } => {
            return Err(rustsimhub_auth::Error::Forbidden);
        }
        ConfigurationIndicator {
            token,
            view_id,
            active,
        } => crate::status_led::configuration(auth, &token, view_id, active)?,
        NotificationRead {
            token,
            entity,
            record_id,
        } => {
            match entity.as_str() {
                "sms" => {
                    auth.sms_detail(&token, record_id.clone())?;
                }
                "calls" => {
                    let detail = auth.call_detail(&token, record_id.clone())?;
                    if detail.modem_state != 7 {
                        return Err(rustsimhub_auth::Error::InvalidInput);
                    }
                }
                _ => return Err(rustsimhub_auth::Error::InvalidInput),
            }
            crate::status_led::read(&record_id, entity == "sms")?;
            json!({"ok":true})
        }
        SetOwnNumber { .. }
        | DeviceBadgeStatus { .. }
        | SetDeviceBadge { .. }
        | ChangeSimPin { .. }
        | UnblockSimPin { .. }
        | SetSimPinProtection { .. }
        | SimRecords { .. }
        | SimPinStatus { .. }
        | UnlockSimPin { .. }
        | SetSimPinAuto { .. }
        | PrepaidStatus { .. }
        | PrepaidConfigure { .. }
        | PrepaidReset { .. } => {
            return Err(rustsimhub_auth::Error::Forbidden);
        }
        SetupChallenge { .. }
        | SetupFinish { .. }
        | SetupOpenChallenge { .. }
        | SetupOpenFinish { .. }
        | PrepareSms { .. }
        | SubmitSms { .. }
        | SmsOperation { .. }
        | CallStatus { .. }
        | PrepareCall { .. }
        | SubmitCall { .. }
        | CallOperation { .. }
        | CancelPreparedCall { .. }
        | RenewCall { .. }
        | IssueMedia { .. }
        | CheckMediaLease { .. }
        | CheckMediaPreflight { .. }
        | HistorySources { .. }
        | HistoryPage { .. }
        | HistoryDetail { .. }
        | GrantHistory { .. }
        | RevokeHistory { .. } => return Err(rustsimhub_auth::Error::Forbidden),
        BindLegacy { .. }
        | BindLegacyChecked { .. }
        | RevokeLegacyChecked { .. }
        | RevokeLegacy { .. }
        | LegacyBindingStatus { .. }
        | LegacySession { .. }
        | LegacyRead { .. }
        | SipStatus { .. }
        | SipConfigure { .. }
        | SipEditAccounts { .. }
        | SipSetLines { .. }
        | SipAgent { .. }
        | AirsimStatus { .. }
        | AirsimConfigure { .. }
        | AirsimOpenPairing { .. }
        | NasOwnerChallenge { .. }
        | NasOwnerFinish { .. }
        | AirsimClosePairing { .. }
        | AirsimRevoke { .. }
        | AirsimPairing { .. }
        | AirsimControl { .. }
        | AirsimPoll { .. }
        | AirsimPcmOpen { .. }
        | AirsimPcmPulse { .. }
        | NasBluetooth { .. } => return Err(rustsimhub_auth::Error::Forbidden),
        WifiTrial { .. }
        | WifiBegin { .. }
        | WifiBeginHidden { .. }
        | WifiStatus { .. }
        | WifiRequest { .. }
        | WifiConfirm { .. }
        | WifiCancel { .. }
        | NetworkStatus { .. }
        | WifiNetworks { .. }
        | WifiScan { .. }
        | WifiProfiles { .. }
        | SetWifiPreference { .. }
        | WifiConnectStatus { .. }
        | SetupApStart { .. }
        | SetupApStatus { .. }
        | SetupApOperationStatus { .. }
        | SetupApCancel { .. }
        | SetupApScanBegin { .. }
        | SetupApScanStatus { .. }
        | SetupApScanCancel { .. }
        | SetupApWifiBegin { .. }
        | SetupApWifiStatus { .. }
        | SetupApWifiCancel { .. }
        | SetupApWifiConfirm { .. }
        | SetupApWifiCommitStatus { .. }
        | NetworkDiagnostics { .. }
        | ForwardingStatus { .. }
        | ForwardingRecover { .. }
        | SetForwardingEnabled { .. }
        | ForwardingConfigure { .. }
        | ForwardingRules { .. }
        | ForwardingRequest { .. }
        | ForwardingTest { .. }
        | ForwardingQuickTest { .. }
        | ForwardingTestRequest { .. }
        | ForwardingReceipts { .. }
        | ForwardingRecentReceipts { .. }
        | ForwardingLogPage { .. }
        | ForwardingLogClear { .. }
        | ForwardingPrune { .. }
        | ForwardingHistoryPrepare { .. }
        | ForwardingHistoryCommit { .. }
        | ForwardingHistoryCancel { .. }
        | ForwardingHistoryArchive { .. }
        | ForwardingHistoryRequest { .. }
        | DataRoamingStatus { .. }
        | PrepareDataRoaming { .. }
        | SetDataRoaming { .. }
        | PrepareMobileData { .. }
        | SetMobileData { .. }
        | SetNetworkPolicy { .. } => return Err(rustsimhub_auth::Error::Forbidden),
        Calls {
            token,
            after,
            limit,
        } => serde_json::to_value(auth.calls(&token, after, limit)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        CallsRecent {
            token,
            before,
            limit,
        } => {
            let mut page = serde_json::to_value(auth.calls_recent(&token, before, limit)?)
                .map_err(|_| rustsimhub_auth::Error::InvalidInput)?;
            crate::status_led::annotate_missed(&mut page);
            page["number_lookup_api"] = true.into();
            page
        }
        CallHistoryStatus { token } => serde_json::to_value(auth.call_history_status(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        DeleteCallHistory { token, call_ids } => {
            json!({"changed":auth.hide_calls(&token,call_ids)?})
        }
        ClearCallHistory {
            token,
            through,
            expected,
        } => json!({"changed":auth.clear_call_history(&token,through,expected)?}),
        CallNumbers {
            token,
            db_epoch,
            records,
        } => {
            let numbers = auth.call_numbers(&token, db_epoch.clone(), records)?;
            json!({"db_epoch":db_epoch, "records":numbers})
        }
        CallDetail { token, call_id } => serde_json::to_value(auth.call_detail(&token, call_id)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        CallEvents {
            token,
            after,
            limit,
        } => serde_json::to_value(auth.call_events(&token, after, limit)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        Identity {} => identity_response(auth.public_key()),
        Challenge { public_key } => serde_json::to_value(auth.login_challenge(public_key)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        Authenticate {
            challenge_id,
            signature,
        } => {
            let token = auth.login_finish(&challenge_id, &signature)?;
            json!({"token":token.expose(),"expires_in_seconds":rustsimhub_auth::SESSION_TTL.as_secs()})
        }
        SessionChallenge { token } => serde_json::to_value(auth.session_challenge(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        RenewSession {
            token,
            challenge_id,
            signature,
        } => {
            let next = auth.renew_session(&token, &challenge_id, &signature)?;
            json!({"renewed":true,"token":next.expose(),"expires_in_seconds":rustsimhub_auth::SESSION_TTL.as_secs(),"recent_owner_login_refreshed":false})
        }
        Health { token } => {
            auth.authorize(&token, Scope::StatusRead)?;
            json!({"ok":true,"mode":"authenticated_read_only","write_api":false})
        }
        Capabilities { token } => {
            auth.authorize(&token, Scope::StatusRead)?;
            json!({"probe":true})
        }
        LineStatus { token } => serde_json::to_value(auth.line_status(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        ProcessList { .. } | GnssStatus { .. } | DeviceHealth { .. } => {
            return Err(rustsimhub_auth::Error::Forbidden);
        }
        SystemStatus { token } => {
            auth.authorize(&token, Scope::StatusRead)?;
            let mut snapshot = crate::system_status::snapshot();
            if let Ok(activity) = auth.daily_activity(&token) {
                snapshot["daily_activity"] = activity;
            }
            snapshot
        }
        Inbox {
            token,
            after,
            limit,
        } => serde_json::to_value(auth.inbox(&token, after, limit)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        InboxRecent {
            token,
            before,
            limit,
        } => {
            let recent = auth.inbox_recent(&token, before, limit)?;
            let read = crate::status_led::sms_read_flags(&recent.messages);
            let mut value =
                serde_json::to_value(recent).map_err(|_| rustsimhub_auth::Error::InvalidInput)?;
            if let (Some(flags), Some(messages)) = (read, value["messages"].as_array_mut()) {
                for (message, read) in messages.iter_mut().zip(flags) {
                    message["read"] = read.into();
                }
            }
            value
        }
        SmsSearch { token, query } => serde_json::to_value(auth.sms_search(&token, query)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        SmsDetail { token, sms_id } => serde_json::to_value(auth.sms_detail(&token, sms_id)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        SmsManagementStatus { token } => {
            let available = auth.sms_management_available(&token)?;
            json!({"available":available,"otp_folder_api":true})
        }
        DeleteSms { token, sms_id } => {
            serde_json::to_value(auth.set_sms_deleted(&token, sms_id, true)?)
                .map_err(|_| rustsimhub_auth::Error::InvalidInput)?
        }
        RestoreSms { token, sms_id } => {
            serde_json::to_value(auth.set_sms_deleted(&token, sms_id, false)?)
                .map_err(|_| rustsimhub_auth::Error::InvalidInput)?
        }
        SetSmsDeletedBatch {
            token,
            sms_ids,
            deleted,
        } => {
            json!({"changed":auth.set_sms_deleted_batch(&token, sms_ids, deleted)?})
        }
        SmsFolderStatus { token } => serde_json::to_value(auth.sms_folder_status(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        ApplySmsFolder {
            token,
            version,
            head_seq,
            purge,
        } => {
            json!({"changed":auth.apply_sms_folder(&token, version, head_seq, purge)?})
        }
        SmsOtpStatus { token } => serde_json::to_value(auth.sms_otp_status(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        SmsOtpRecent {
            token,
            before,
            limit,
        } => serde_json::to_value(auth.sms_otp_recent(&token, before, limit)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        ApplySmsOtpFolder {
            token,
            version,
            head_seq,
            expected,
        } => {
            json!({"changed":auth.apply_sms_otp_folder(&token, version, head_seq, expected)?})
        }
        DeletedInbox {
            token,
            after,
            limit,
        } => serde_json::to_value(auth.deleted_inbox(&token, after, limit)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        DeletedSmsDetail { token, sms_id } => {
            serde_json::to_value(auth.deleted_sms_detail(&token, sms_id)?)
                .map_err(|_| rustsimhub_auth::Error::InvalidInput)?
        }
        InboxEvents {
            token,
            after,
            limit,
        } => serde_json::to_value(auth.inbox_events(&token, after, limit)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        OpenPairing { token } => {
            auth.open_pairing(&token)?;
            json!({"ok":true,"expires_in_seconds":300})
        }
        PendingPairings { token } => serde_json::to_value(auth.pending_pairings(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        Clients { token } => serde_json::to_value(auth.clients(&token)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        PairChallenge {
            public_key,
            kind,
            scopes,
        } => serde_json::to_value(auth.pairing_challenge(public_key, kind, &scopes)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        PairProof {
            challenge_id,
            signature,
        } => json!({"pairing_id":auth.pairing_finish(&challenge_id,&signature)?}),
        Approve {
            token,
            pairing_id,
            public_key,
            kind,
            scopes,
        } => serde_json::to_value(auth.approve(&token, &pairing_id, public_key, kind, &scopes)?)
            .map_err(|_| rustsimhub_auth::Error::InvalidInput)?,
        Revoke { token, public_key } => {
            auth.revoke(&token, public_key)?;
            json!({"ok":true})
        }
    })
}
#[derive(Clone, Default)]
pub(crate) struct Providers {
    // Captured from this Core's validated Auth instance before serving requests.
    // Sessions, credentials and owner setup availability must never be cached here.
    pub device_public_key: Option<[u8; 32]>,
    pub nkn: Option<crate::nkn_product::Controller>,
    pub local_participation: Option<Arc<Mutex<crate::nkn_product::participation::Service>>>,
    pub forwarding: Option<crate::forwarding::Controller>,
    pub setup: Option<Arc<Mutex<rustsimhub_auth::LocalSetup>>>,
    pub history: Option<Arc<Mutex<rustsimhub_compat::history::HistoryService>>>,
    pub compat: Option<Arc<Mutex<rustsimhub_compat::session::Authority>>>,
    pub sip: Option<crate::airsim::sip::Phones>,
    pub airsim: Option<crate::airsim::Controller>,
    pub nas_bluetooth: Option<crate::airsim::Controller>,
    pub update_upload: Option<Arc<crate::update_upload::Inbox>>,
    pub update_preferences: Option<std::path::PathBuf>,
    pub sim_pin: bool,
    pub sim_records: Option<crate::sim_retention::Reader>,
    pub number_file: Option<std::path::PathBuf>,
    pub device_badge_dir: Option<std::path::PathBuf>,
}
fn line_status_response(
    line: &rustsimhub_storage::LineView,
    owner: bool,
    metrics: Option<&crate::observer::Metrics>,
) -> rustsimhub_auth::Result<Value> {
    let mut value = serde_json::to_value(line).map_err(|_| rustsimhub_auth::Error::InvalidInput)?;
    if owner && line.status == rustsimhub_storage::LineStatus::Ready {
        if let Some(stats) = metrics.and_then(|m| m.lock().ok()) {
            if let Some((_, number)) = stats.own_number.as_ref().filter(|(id, _)| *id == line.line)
            {
                value["own_number"] = number.clone().into();
            }
            if let Some(radio) = stats
                .radio(line.line)
                .and_then(|radio| serde_json::to_value(radio).ok())
            {
                value["radio"] = radio;
                value["boot_stages"] = serde_json::json!(stats.boot_stages(line.line));
                value["ims"] = serde_json::json!(stats.ims.get(line.line, false));
            }
        }
    }
    Ok(value)
}

#[cfg(test)]
#[test]
fn line_status_radio_requires_an_owner_and_ready_matching_sim() {
    use rustsimhub_domain::LineEpoch;
    use rustsimhub_storage::{LineStatus, LineView};
    let (stats, _guard) = crate::observer::test_radio_stats(LineEpoch(7));
    let metrics = Arc::new(Mutex::new(stats));
    let mut line = LineView {
        line: LineEpoch(7),
        status: LineStatus::Ready,
    };
    let serialize =
        |line: &LineView, owner| line_status_response(line, owner, Some(&metrics)).unwrap();
    assert_eq!(
        serialize(&line, true)["radio"]["access_technologies"],
        json!(["lte"])
    );
    assert!(serialize(&line, false).get("radio").is_none());
    line.status = LineStatus::Unavailable;
    assert!(serialize(&line, true).get("radio").is_none());
    line.status = LineStatus::Ready;
    line.line = LineEpoch(8);
    assert!(serialize(&line, true).get("radio").is_none());
}

pub(crate) async fn handle(
    stream: &mut UnixStream,
    auth: Arc<Mutex<Auth>>,
    metrics: Option<crate::observer::Metrics>,
    sender: Option<crate::sender::Controller>,
    calls: Option<crate::calls::Controller>,
    providers: Providers,
) -> Result<()> {
    let Providers {
        device_public_key,
        nkn,
        local_participation,
        forwarding,
        setup,
        history,
        compat,
        sip,
        airsim,
        nas_bluetooth,
        update_upload,
        update_preferences,
        sim_pin,
        sim_records,
        number_file,
        device_badge_dir,
    } = providers;
    let body = zeroize::Zeroizing::new(timeout(Duration::from_secs(5), read_frame(stream)).await??);
    let mut request = parse_auth_request(&body)?;
    let airsim = if let AuthCommand::NasBluetooth { request: command } = request.command {
        request.command = *command;
        nas_bluetooth
    } else {
        airsim
    };
    if matches!(
        request.command,
        AuthCommand::SubmitUpdateUpload { .. }
            | AuthCommand::UpdateUploadStatus { .. }
            | AuthCommand::DiscardUpdateUpload { .. }
            | AuthCommand::DeleteUpdateBackup { .. }
    ) {
        return crate::update_upload::handle(stream, auth, update_upload, request).await;
    }
    if let AuthCommand::UpdatePreferences { token, set } = request.command {
        let result = tokio::task::spawn_blocking(move || {
            crate::update_preferences::handle(update_preferences.as_deref(), &auth, token, set)
        })
        .await?;
        let bytes = serde_json::to_vec(&Response {
            protocol: AUTH_PROTOCOL,
            id: request.id,
            result: result.unwrap_or_else(|error| json!({"error":error})),
        })?;
        timeout(Duration::from_secs(5), write_frame(stream, &bytes)).await??;
        return Ok(());
    }
    let identity_request = matches!(request.command, AuthCommand::Identity {});
    let setup_metadata = setup.clone();
    let calling_enabled = calls.as_ref().is_some_and(|c| c.controls());
    let calls_observed = calls.is_some();
    let messaging_enabled = sender.is_some();
    let history_enabled = history.is_some();
    let compat_enabled = compat.is_some();
    let nkn_api = nkn.is_some();
    let forwarding_config_api = forwarding.is_some();
    let forwarding_service_api = forwarding.as_ref().is_some_and(|c| c.service_management());
    let health = matches!(request.command, AuthCommand::Health { .. });
    let capabilities = matches!(request.command, AuthCommand::Capabilities { .. });
    let line_status = matches!(request.command, AuthCommand::LineStatus { .. });
    let sending = matches!(
        request.command,
        AuthCommand::PrepareSms { .. }
            | AuthCommand::SubmitSms { .. }
            | AuthCommand::SmsOperation { .. }
    );
    let list_read = matches!(
        request.command,
        AuthCommand::LineStatus { .. }
            | AuthCommand::InboxRecent { .. }
            | AuthCommand::SmsSearch { .. }
            | AuthCommand::SmsOtpRecent { .. }
            | AuthCommand::DeletedInbox { .. }
            | AuthCommand::CallsRecent { .. }
            | AuthCommand::CallNumbers { .. }
            | AuthCommand::CallDetail { .. }
            | AuthCommand::CallHistoryStatus { .. }
            | AuthCommand::CallStatus { .. }
            | AuthCommand::RenewCall { .. }
    );
    let call_history = matches!(
        request.command,
        AuthCommand::CallHistoryStatus { .. }
            | AuthCommand::CallNumbers { .. }
            | AuthCommand::DeleteCallHistory { .. }
            | AuthCommand::ClearCallHistory { .. }
    );
    let calling = matches!(
        request.command,
        AuthCommand::CallStatus { .. }
            | AuthCommand::PrepareCall { .. }
            | AuthCommand::SubmitCall { .. }
            | AuthCommand::CallOperation { .. }
            | AuthCommand::CancelPreparedCall { .. }
            | AuthCommand::RenewCall { .. }
            | AuthCommand::IssueMedia { .. }
            | AuthCommand::CheckMediaLease { .. }
            | AuthCommand::CheckMediaPreflight { .. }
    );
    let status_read = matches!(
        &request.command,
        AuthCommand::SystemStatus { .. }
            | AuthCommand::AuthorizeUpdatePreview { .. }
            | AuthCommand::ProcessList { .. }
            | AuthCommand::DeviceHealth { .. }
            | AuthCommand::GnssStatus { .. }
            | AuthCommand::NknStatus { .. }
            | AuthCommand::LineStatus { .. }
            | AuthCommand::NetworkDiagnostics { .. }
            | AuthCommand::DataRoamingStatus { .. }
    );
    let cellular_change = matches!(
        &request.command,
        AuthCommand::PrepareDataRoaming { .. }
            | AuthCommand::SetDataRoaming { .. }
            | AuthCommand::PrepareMobileData { .. }
            | AuthCommand::SetMobileData { .. }
    );
    let network_policy_change = matches!(&request.command, AuthCommand::SetNetworkPolicy { .. });
    let bluetooth_mode = matches!(
        request.command,
        AuthCommand::BluetoothModeStatus { .. } | AuthCommand::BluetoothModeSet { .. }
    );
    let prepaid = matches!(
        request.command,
        AuthCommand::PrepaidStatus { .. }
            | AuthCommand::PrepaidConfigure { .. }
            | AuthCommand::PrepaidReset { .. }
    );
    let usb_share = matches!(
        request.command,
        AuthCommand::UsbShareStatus { .. } | AuthCommand::UsbShareSet { .. }
    );
    // Contention is not a refusal. Keep the owner's draft on a busy response.
    // Internal SIP agent commands are deliberately outside this UI contract.
    let console_settings = matches!(
        request.command,
        AuthCommand::DeviceBadgeStatus { .. }
            | AuthCommand::SetDeviceBadge { .. }
            | AuthCommand::WifiProfiles { .. }
            | AuthCommand::SetWifiPreference { .. }
            | AuthCommand::SipStatus { .. }
            | AuthCommand::SipConfigure { .. }
            | AuthCommand::SipEditAccounts { .. }
            | AuthCommand::SipSetLines { .. }
    );
    let forwarding_command = matches!(
        request.command,
        AuthCommand::ForwardingStatus { .. }
            | AuthCommand::ForwardingRecover { .. }
            | AuthCommand::SetForwardingEnabled { .. }
            | AuthCommand::ForwardingConfigure { .. }
            | AuthCommand::ForwardingRules { .. }
            | AuthCommand::ForwardingRequest { .. }
            | AuthCommand::ForwardingTest { .. }
            | AuthCommand::ForwardingQuickTest { .. }
            | AuthCommand::ForwardingTestRequest { .. }
            | AuthCommand::ForwardingReceipts { .. }
            | AuthCommand::ForwardingRecentReceipts { .. }
            | AuthCommand::ForwardingLogPage { .. }
            | AuthCommand::ForwardingLogClear { .. }
            | AuthCommand::ForwardingPrune { .. }
            | AuthCommand::ForwardingHistoryPrepare { .. }
            | AuthCommand::ForwardingHistoryCommit { .. }
            | AuthCommand::ForwardingHistoryCancel { .. }
            | AuthCommand::ForwardingHistoryArchive { .. }
            | AuthCommand::ForwardingHistoryRequest { .. }
    );
    let sms_search = matches!(&request.command, AuthCommand::SmsSearch { .. });
    let sms_management = matches!(
        &request.command,
        AuthCommand::SmsFolderStatus { .. }
            | AuthCommand::ApplySmsFolder { .. }
            | AuthCommand::SmsOtpStatus { .. }
            | AuthCommand::ApplySmsOtpFolder { .. }
            | AuthCommand::SetSmsDeletedBatch { .. }
    );
    // This public read must not race try_lock() against a session or modem operation.
    // Keep the existing error path for poisoned state and the live setup check below.
    let result = if let (true, Some(key)) = (identity_request, device_public_key) {
        if auth.is_poisoned() {
            Err(rustsimhub_auth::Error::Forbidden)
        } else {
            Ok(identity_response(key))
        }
    } else if let AuthCommand::SimRecords {
        token,
        line,
        contacts,
        request,
    } = request.command
    {
        match sim_records {
            Some(reader) => reader.handle(&auth, &token, line, contacts, request).await,
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else if matches!(
        &request.command,
        AuthCommand::SimPinStatus { .. }
            | AuthCommand::ChangeSimPin { .. }
            | AuthCommand::UnblockSimPin { .. }
            | AuthCommand::SetSimPinProtection { .. }
            | AuthCommand::UnlockSimPin { .. }
            | AuthCommand::SetSimPinAuto { .. }
    ) {
        if sim_pin {
            tokio::task::spawn_blocking(move || crate::sim_pin::dispatch(&auth, request.command))
                .await?
        } else {
            Err(rustsimhub_auth::Error::Forbidden)
        }
    } else if matches!(
        request.command,
        AuthCommand::DeviceBadgeStatus { .. } | AuthCommand::SetDeviceBadge { .. }
    ) {
        tokio::task::spawn_blocking(move || {
            let dir = device_badge_dir.ok_or(rustsimhub_auth::Error::Forbidden)?;
            crate::device_badge::dispatch(&auth, &dir, request.command)
        })
        .await?
    } else if let AuthCommand::SetOwnNumber {
        token,
        line,
        number,
    } = request.command
    {
        tokio::task::spawn_blocking(move || {
            let mut auth = auth.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            auth.owner_session(&token)?;
            let path = number_file.ok_or(rustsimhub_auth::Error::Forbidden)?;
            let id =
                crate::own_number::card(&auth, line).ok_or(rustsimhub_auth::Error::InvalidInput)?;
            crate::own_number::set(&path, id, number)?;
            Ok(json!({"ok":true}))
        })
        .await?
    } else if let AuthCommand::LineStatus { token } = request.command {
        let metrics = metrics.clone();
        tokio::task::spawn_blocking(move || {
            let mut auth = auth.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            let line = auth.line_status(&token)?;
            let owner = auth.owner_session(&token).is_ok();
            let mut value = line_status_response(&line, owner, metrics.as_ref())?;
            value["sim_records"] = (owner
                && sim_records.is_some()
                && line.status == rustsimhub_storage::LineStatus::Ready)
                .into();
            if owner
                && line.status == rustsimhub_storage::LineStatus::Ready
                && value.get("own_number").is_none()
            {
                if let Some(path) = number_file {
                    if let Some(card) = crate::own_number::card(&auth, line.line.0) {
                        value["own_number_editable"] = true.into();
                        if let Ok(Some(number)) = crate::own_number::get(&path, &card) {
                            value["own_number"] = number.into();
                            value["own_number_manual"] = true.into();
                        }
                    }
                }
            }
            Ok(value)
        })
        .await?
    } else if let AuthCommand::GnssStatus { token } = request.command {
        crate::observer::gnss::authorized(auth.clone(), token, metrics.as_ref()).await
    } else if let AuthCommand::DeviceHealth {
        token,
        window_minutes,
    } = request.command
    {
        crate::device_health::authorized(auth.clone(), forwarding.clone(), token, window_minutes)
            .await
    } else if let AuthCommand::ProcessList { token } = request.command {
        tokio::task::spawn_blocking(move || {
            let owner = auth
                .try_lock()
                .map_err(|_| rustsimhub_auth::Error::Busy)?
                .owner_session(&token)?;
            let value = crate::system_status::processes().ok_or(rustsimhub_auth::Error::Busy)?;
            let owner_after = auth
                .try_lock()
                .map_err(|_| rustsimhub_auth::Error::Busy)?
                .owner_session(&token)?;
            if owner_after != owner {
                return Err(rustsimhub_auth::Error::Forbidden);
            }
            Ok(value)
        })
        .await?
    } else if usb_share {
        tokio::task::spawn_blocking(move || crate::usb_share::dispatch(&auth, request.command))
            .await?
    } else if let AuthCommand::BluetoothModeStatus { token } = request.command {
        tokio::task::spawn_blocking(move || crate::bluetooth_mode::status(&auth, &token)).await?
    } else if let AuthCommand::BluetoothModeSet {
        token,
        expected,
        mode,
    } = request.command
    {
        tokio::task::spawn_blocking(move || {
            crate::bluetooth_mode::set(&auth, &token, &expected, &mode)
        })
        .await?
    } else if prepaid {
        let fw = forwarding.clone();
        let command = request.command;
        tokio::task::spawn_blocking(move || {
            let mut a = auth.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            match command {
                AuthCommand::PrepaidStatus { token } => {
                    crate::prepaid::api_status(&mut a, &token, fw.as_ref())
                }
                AuthCommand::PrepaidConfigure { token, config } => {
                    crate::prepaid::api_configure(&mut a, &token, fw.as_ref(), config)
                }
                AuthCommand::PrepaidReset {
                    token,
                    request_id,
                    plan_expiry_date,
                    expected_sim_tag,
                    confirmation,
                } => crate::prepaid::api_reset(
                    &mut a,
                    &token,
                    fw.as_ref(),
                    request_id,
                    plan_expiry_date,
                    expected_sim_tag,
                    confirmation,
                ),
                _ => Err(rustsimhub_auth::Error::Forbidden),
            }
        })
        .await?
    } else if matches!(
        request.command,
        AuthCommand::SipStatus { .. }
            | AuthCommand::SipConfigure { .. }
            | AuthCommand::SipEditAccounts { .. }
            | AuthCommand::SipSetLines { .. }
            | AuthCommand::SipAgent { .. }
    ) {
        match sip {
            Some(phones) => {
                let auth = auth.clone();
                tokio::task::spawn_blocking(move || phones.run(&auth, request.command)).await?
            }
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else if matches!(
        request.command,
        AuthCommand::AirsimStatus { .. }
            | AuthCommand::AirsimConfigure { .. }
            | AuthCommand::AirsimOpenPairing { .. }
            | AuthCommand::NasOwnerChallenge { .. }
            | AuthCommand::NasOwnerFinish { .. }
            | AuthCommand::AirsimClosePairing { .. }
            | AuthCommand::AirsimRevoke { .. }
            | AuthCommand::AirsimPairing { .. }
            | AuthCommand::AirsimControl { .. }
            | AuthCommand::AirsimPoll { .. }
            | AuthCommand::AirsimPcmOpen { .. }
            | AuthCommand::AirsimPcmPulse { .. }
    ) {
        match airsim {
            Some(provider) => provider.request(auth.clone(), request.command).await,
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else if matches!(
        request.command,
        AuthCommand::UsageParticipationStatus { .. }
            | AuthCommand::UsageParticipationSet { .. }
            | AuthCommand::UsageParticipationRequest { .. }
            | AuthCommand::UsageStatsQuery { .. }
            | AuthCommand::NknStatus { .. }
            | AuthCommand::NknRequest { .. }
            | AuthCommand::SetNknEnabled { .. }
    ) {
        match nkn {
            Some(provider) => provider.request(auth.clone(), request.command).await,
            None if matches!(
                request.command,
                AuthCommand::UsageParticipationStatus { .. }
                    | AuthCommand::UsageParticipationSet { .. }
                    | AuthCommand::UsageParticipationRequest { .. }
            ) =>
            {
                tokio::task::spawn_blocking(move || {
                    let service = local_participation.ok_or(rustsimhub_auth::Error::Forbidden)?;
                    let service = service
                        .try_lock()
                        .map_err(|_| rustsimhub_auth::Error::Busy)?;
                    service.request(&auth, request.command)
                })
                .await?
            }
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else if matches!(
        request.command,
        AuthCommand::BindLegacy { .. }
            | AuthCommand::BindLegacyChecked { .. }
            | AuthCommand::RevokeLegacyChecked { .. }
            | AuthCommand::RevokeLegacy { .. }
            | AuthCommand::LegacyBindingStatus { .. }
            | AuthCommand::LegacySession { .. }
            | AuthCommand::LegacyRead { .. }
    ) {
        tokio::task::spawn_blocking(move || {
            let compat = compat.ok_or(rustsimhub_auth::Error::Forbidden)?;
            let mut a = auth.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            let mut gate = compat
                .try_lock()
                .map_err(|_| rustsimhub_auth::Error::Busy)?;
            crate::compat_api::dispatch(&mut a, &mut gate, request.command)
        })
        .await?
    } else if forwarding_command {
        match forwarding {
            Some(c) => c.request(auth.clone(), request.command).await,
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else if matches!(
        request.command,
        AuthCommand::HistorySources { .. }
            | AuthCommand::HistoryPage { .. }
            | AuthCommand::HistoryDetail { .. }
            | AuthCommand::GrantHistory { .. }
            | AuthCommand::RevokeHistory { .. }
    ) {
        tokio::task::spawn_blocking(move || {
            let history = history.ok_or(rustsimhub_auth::Error::Forbidden)?;
            let mut auth = auth.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            let mut history = history
                .try_lock()
                .map_err(|_| rustsimhub_auth::Error::Busy)?;
            crate::history_api::dispatch(&mut auth, &mut history, request.command)
        })
        .await?
    } else if matches!(
        request.command,
        AuthCommand::SetupChallenge { .. }
            | AuthCommand::SetupFinish { .. }
            | AuthCommand::SetupOpenChallenge { .. }
            | AuthCommand::SetupOpenFinish { .. }
    ) {
        let open = matches!(
            request.command,
            AuthCommand::SetupOpenChallenge { .. } | AuthCommand::SetupOpenFinish { .. }
        );

        tokio::task::spawn_blocking(move || {
            // The code-less claim exists only while the first-setup hotspot is up.
            if open && !crate::setup_ap_control::first_setup_ready() {
                return Err(rustsimhub_auth::Error::Forbidden);
            }
            let setup = setup.ok_or(rustsimhub_auth::Error::Forbidden)?;
            let mut auth = auth.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            let mut gate = setup.try_lock().map_err(|_| rustsimhub_auth::Error::Busy)?;
            match request.command {
                AuthCommand::SetupChallenge {
                    setup_code,
                    public_key,
                } => serde_json::to_value(gate.begin(&mut auth, &setup_code, public_key)?)
                    .map_err(|_| rustsimhub_auth::Error::InvalidInput),
                AuthCommand::SetupFinish {
                    setup_code,
                    challenge_id,
                    signature,
                } => {
                    gate.finish(&mut auth, &setup_code, &challenge_id, &signature)?;
                    Ok(json!({"ok":true,"owner_initialized":true}))
                }
                AuthCommand::SetupOpenChallenge { public_key } => {
                    serde_json::to_value(gate.begin_open(&mut auth, public_key)?)
                        .map_err(|_| rustsimhub_auth::Error::InvalidInput)
                }
                AuthCommand::SetupOpenFinish {
                    challenge_id,
                    signature,
                } => {
                    gate.finish_open(&mut auth, &challenge_id, &signature)?;
                    Ok(json!({"ok":true,"owner_initialized":true}))
                }
                _ => Err(rustsimhub_auth::Error::Forbidden),
            }
        })
        .await?
    } else if matches!(
        request.command,
        AuthCommand::NetworkDiagnostics { .. }
            | AuthCommand::SetNetworkPolicy { .. }
            | AuthCommand::DataRoamingStatus { .. }
            | AuthCommand::PrepareDataRoaming { .. }
            | AuthCommand::SetDataRoaming { .. }
            | AuthCommand::PrepareMobileData { .. }
            | AuthCommand::SetMobileData { .. }
    ) {
        crate::network_diagnostics::authorized(auth.clone(), request.command).await
    } else if let AuthCommand::NetworkStatus { token } = request.command {
        crate::network::authorized(auth.clone(), token).await
    } else if let AuthCommand::WifiNetworks { token } = request.command {
        crate::network::wifi::authorized(auth.clone(), token).await
    } else if let AuthCommand::WifiScan { token } = request.command {
        crate::network::wifi::scan(auth.clone(), token).await
    } else if matches!(
        request.command,
        AuthCommand::WifiProfiles { .. } | AuthCommand::SetWifiPreference { .. }
    ) {
        crate::network_trial::preferences::authorized(auth.clone(), request.command).await
    } else if matches!(
        request.command,
        AuthCommand::SetupApStart { .. }
            | AuthCommand::SetupApScanBegin { .. }
            | AuthCommand::SetupApScanStatus { .. }
            | AuthCommand::SetupApScanCancel { .. }
            | AuthCommand::SetupApStatus { .. }
            | AuthCommand::SetupApOperationStatus { .. }
            | AuthCommand::SetupApCancel { .. }
            | AuthCommand::SetupApWifiBegin { .. }
            | AuthCommand::SetupApWifiStatus { .. }
            | AuthCommand::SetupApWifiCancel { .. }
            | AuthCommand::SetupApWifiConfirm { .. }
            | AuthCommand::SetupApWifiCommitStatus { .. }
    ) {
        crate::setup_ap_control::authorized(auth.clone(), calls.clone(), request.command).await
    } else if let AuthCommand::WifiTrial {
        token,
        idempotency_key,
    } = request.command
    {
        crate::network_trial::authorized(auth.clone(), token, idempotency_key).await
    } else if matches!(
        request.command,
        AuthCommand::WifiBegin { .. }
            | AuthCommand::WifiBeginHidden { .. }
            | AuthCommand::WifiConnectStatus { .. }
            | AuthCommand::WifiStatus { .. }
            | AuthCommand::WifiRequest { .. }
            | AuthCommand::WifiConfirm { .. }
            | AuthCommand::WifiCancel { .. }
    ) {
        crate::network_trial::provision::authorized(auth.clone(), request.command).await
    } else if calling {
        let command = match &request.command {
            AuthCommand::PrepareCall { .. } => "prepare",
            AuthCommand::SubmitCall { .. } => "submit",
            AuthCommand::CallOperation { .. } => "receipt",
            _ => "observe",
        };
        match calls {
            Some(c) => c.request(request.command).await.map_err(|reason| {
                if command != "observe" {
                    eprintln!("core_call_request_unconfirmed stage={command} reason={reason}");
                }
                match reason {
                    "auth_busy" | "call_controller_busy" => rustsimhub_auth::Error::Busy,
                    _ => rustsimhub_auth::Error::Forbidden,
                }
            }),
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else if sending {
        match sender {
            Some(s) => s
                .request(request.command)
                .await
                .map_err(|_| rustsimhub_auth::Error::Forbidden),
            None => Err(rustsimhub_auth::Error::Forbidden),
        }
    } else {
        tokio::task::spawn_blocking(move || match auth.try_lock() {
            Ok(mut a) => dispatch(&mut a, request.command),
            Err(_) => Err(rustsimhub_auth::Error::Busy),
        })
        .await?
    };
    let result = match result {
        Ok(_) if capabilities => match probe().await {
            Ok(p) => {
                let mut value = serde_json::to_value(p)?;
                value["messaging_api"] = messaging_enabled.into();
                value["call_control_api"] = calling_enabled.into();
                value["nkn_status_api"] = nkn_api.into();
                value["nkn_control_api"] = nkn_api.into();
                value["forwarding_configuration_api"] = forwarding_config_api.into();
                value["forwarding_delivery_api"] = false.into();
                value["forwarding_service_management_api"] = forwarding_service_api.into();
                value["call_observer"] = calls_observed.into();
                value["saved_wifi_trial_api"] = crate::network_trial::enabled().into();
                value["wifi_provisioning_api"] = crate::network_trial::provision::enabled().into();
                value["wifi_request_api"] = crate::network_trial::provision::enabled().into();
                value["wifi_preferences_api"] = crate::network_trial::provision::enabled().into();
                value["wifi_hidden_provisioning_api"] =
                    crate::network_trial::provision::enabled().into();
                value
            }
            Err(_) => json!({"ok":false,"error":"modem_unavailable"}),
        },
        Ok(mut value) => {
            if identity_request {
                value["owner_setup_available"] = setup_metadata
                    .as_ref()
                    .is_some_and(|s| s.try_lock().is_ok_and(|g| g.available()))
                    .into();
            }
            if health && calling_enabled {
                let mode = if crate::network_trial::provision::enabled() {
                    "authenticated_platform"
                } else {
                    "authenticated_telephony"
                };
                value = json!({"ok":true,"mode":mode,"write_api":true,"media_available":false});
            } else if health && crate::network_trial::enabled() {
                value = json!({"ok":true,"mode":"authenticated_saved_wifi_trial","write_api":true,"saved_wifi_trial_api":true});
            } else if health && messaging_enabled {
                value = json!({"ok":true,"mode":"authenticated_messaging","write_api":true});
            }
            if health {
                value["nkn_status_api"] = nkn_api.into();
                value["nkn_control_api"] = nkn_api.into();
                value["messaging_api"] = messaging_enabled.into();
                value["call_control_api"] = calling_enabled.into();
                value["saved_wifi_trial_api"] = crate::network_trial::enabled().into();
                value["wifi_provisioning_api"] = crate::network_trial::provision::enabled().into();
                value["wifi_request_api"] = crate::network_trial::provision::enabled().into();
                value["wifi_preferences_api"] = crate::network_trial::provision::enabled().into();
                value["wifi_hidden_provisioning_api"] =
                    crate::network_trial::provision::enabled().into();
                value["history_read_api"] = history_enabled.into();
                value["legacy_read_api"] = compat_enabled.into();
                value["forwarding_configuration_api"] = forwarding_config_api.into();
                value["forwarding_delivery_api"] = false.into();
                value["forwarding_service_management_api"] = forwarding_service_api.into();
            }
            if let (true, Some(m)) = (line_status, metrics) {
                if let Ok(s) = m.lock() {
                    value["observer"] = serde_json::to_value(s.clone())?;
                }
            }
            value
        }
        Err(rustsimhub_auth::Error::Busy)
            if health
                || list_read
                || bluetooth_mode
                || usb_share
                || console_settings
                || status_read
                || prepaid
                || cellular_change
                || call_history
                || sms_management
                || calling
                || forwarding_command =>
        {
            json!({"ok":false,"error":"busy"})
        }
        Err(rustsimhub_auth::Error::RecordsChanged)
            if sms_management || call_history || sms_search =>
        {
            json!({"ok":false,"error":"records_changed"})
        }
        Err(rustsimhub_auth::Error::Expired)
            if bluetooth_mode
                || cellular_change
                || network_policy_change
                || usb_share
                || call_history =>
        {
            json!({"ok":false,"error":"owner_reauthentication_required"})
        }
        Err(_) => json!({"ok":false,"error":"denied"}),
    };
    let response = serde_json::to_vec(&Response {
        protocol: AUTH_PROTOCOL,
        id: request.id,
        result,
    })?;
    timeout(Duration::from_secs(5), write_frame(stream, &response)).await??;
    Ok(())
}
pub async fn serve(socket: &str, uid: u32, state: &str, identity: &str) -> Result<()> {
    serve_mode(socket, uid, state, identity, (false, false, 0)).await
}
pub async fn serve_media(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    media_socket: &str,
    media_uid: u32,
) -> Result<()> {
    serve_media_archive(socket, uid, state, identity, media_socket, media_uid, None).await
}
pub async fn serve_media_history(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    media_socket: &str,
    media_uid: u32,
    history: (&str, &str),
) -> Result<()> {
    serve_media_archive(
        socket,
        uid,
        state,
        identity,
        media_socket,
        media_uid,
        Some(history),
    )
    .await
}
async fn serve_media_archive(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    media_socket: &str,
    media_uid: u32,
    history: Option<(&str, &str)>,
) -> Result<()> {
    serve_media_bundle(
        socket,
        uid,
        state,
        identity,
        (media_socket, media_uid),
        history,
        None,
    )
    .await
}
pub async fn serve_media_bundle(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    media: (&str, u32),
    history: Option<(&str, &str)>,
    compat: Option<&str>,
) -> Result<()> {
    serve_bundle_options(
        socket,
        uid,
        state,
        identity,
        RuntimeExtras {
            forwarding_uid: None,
            forwarding_managed: false,
            media: Some(media),
            setup: None,
            history,
            compat,
        },
    )
    .await
}
pub async fn serve_device(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    media: (&str, u32),
    history: (&str, &str),
    local: (&str, &str, Option<u32>, bool),
) -> Result<()> {
    serve_bundle_options(
        socket,
        uid,
        state,
        identity,
        RuntimeExtras {
            forwarding_uid: local.2,
            forwarding_managed: local.3,
            media: Some(media),
            setup: Some(SetupMode::Device(local.1)),
            history: Some(history),
            compat: Some(local.0),
        },
    )
    .await
}
async fn serve_bundle_options(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    extras: RuntimeExtras<'_>,
) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    serve_inner_media(
        socket,
        uid,
        state,
        identity,
        (true, true, 2),
        extras,
        async move {
            tokio::select! {_=term.recv()=>{},_=interrupt.recv()=>{}}
        },
    )
    .await
}
pub async fn serve_observing(socket: &str, uid: u32, state: &str, identity: &str) -> Result<()> {
    serve_mode(socket, uid, state, identity, (true, false, 0)).await
}
pub async fn serve_observing_compat(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    compat: &str,
) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    serve_inner_media(
        socket,
        uid,
        state,
        identity,
        (true, false, 1),
        RuntimeExtras {
            compat: Some(compat),
            ..RuntimeExtras::default()
        },
        async move {
            tokio::select! {_=term.recv()=>{},_=interrupt.recv()=>{}}
        },
    )
    .await
}
pub async fn serve_setup(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    secret_file: &str,
) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    serve_inner_media(
        socket,
        uid,
        state,
        identity,
        (true, false, 1),
        RuntimeExtras {
            forwarding_uid: None,
            forwarding_managed: false,
            media: None,
            setup: Some(SetupMode::Explicit(secret_file)),
            history: None,
            compat: None,
        },
        async move {
            tokio::select! {_=term.recv()=>{},_=interrupt.recv()=>{}}
        },
    )
    .await
}
pub async fn serve_messaging(socket: &str, uid: u32, state: &str, identity: &str) -> Result<()> {
    serve_mode(socket, uid, state, identity, (true, true, 0)).await
}
pub async fn serve_history(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    archive: &str,
    access: &str,
) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    serve_inner_media(
        socket,
        uid,
        state,
        identity,
        (true, false, 1),
        RuntimeExtras {
            history: Some((archive, access)),
            ..RuntimeExtras::default()
        },
        async move {
            tokio::select! { _=term.recv()=>{}, _=interrupt.recv()=>{} }
        },
    )
    .await
}
pub async fn serve_calls(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    writes: bool,
) -> Result<()> {
    serve_mode(
        socket,
        uid,
        state,
        identity,
        (true, writes, if writes { 2 } else { 1 }),
    )
    .await
}
async fn serve_mode(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    (observing, messaging, call_mode): (bool, bool, u8),
) -> Result<()> {
    use tokio::signal::unix::{signal, SignalKind};
    let mut term = signal(SignalKind::terminate())?;
    let mut interrupt = signal(SignalKind::interrupt())?;
    serve_inner(
        socket,
        uid,
        state,
        identity,
        (observing, messaging, call_mode),
        async move {
            tokio::select! { _=term.recv()=>{},_=interrupt.recv()=>{} }
        },
    )
    .await
}
#[cfg(test)]
pub(crate) async fn serve_until(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    serve_inner(socket, uid, state, identity, (false, false, 0), stop).await
}
async fn serve_inner(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    (observing, messaging, call_mode): (bool, bool, u8),
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    serve_inner_media(
        socket,
        uid,
        state,
        identity,
        (observing, messaging, call_mode),
        RuntimeExtras::default(),
        stop,
    )
    .await
}
#[derive(Default)]
struct RuntimeExtras<'a> {
    forwarding_uid: Option<u32>,
    forwarding_managed: bool,
    media: Option<(&'a str, u32)>,
    setup: Option<SetupMode<'a>>,
    history: Option<(&'a str, &'a str)>,
    compat: Option<&'a str>,
}
enum SetupMode<'a> {
    Explicit(&'a str),
    Device(&'a str),
}
async fn serve_inner_media(
    socket: &str,
    uid: u32,
    state: &str,
    identity: &str,
    (observing, messaging, call_mode): (bool, bool, u8),
    extras: RuntimeExtras<'_>,
    stop: impl std::future::Future<Output = ()>,
) -> Result<()> {
    let forwarding_access = extras
        .forwarding_uid
        .map(|worker| crate::forwarding::ipc::Access::new(uid, worker))
        .transpose()?;
    if extras.forwarding_managed && forwarding_access.is_none() {
        return Err("forwarding management requires explicit worker UID routing".into());
    }
    let (state, identity) = (state.to_owned(), identity.to_owned());
    let forwarding_state = std::path::PathBuf::from(&state);
    let usb_nas_enabled = matches!(&extras.setup, Some(SetupMode::Device(_)));
    let update_upload = (observing && messaging && call_mode == 2)
        .then(crate::update_upload::Inbox::for_device)
        .flatten()
        .map(Arc::new);
    let setup_file = extras.setup.map(|mode| match mode {
        SetupMode::Explicit(path) => (false, path.to_owned()),
        SetupMode::Device(path) => (true, path.to_owned()),
    });
    let history_paths = extras.history.map(|(a, b)| (a.to_owned(), b.to_owned()));
    let compat_path = extras.compat.map(str::to_owned);
    let (store, auth, setup, history, compat) =
        tokio::task::spawn_blocking(move || -> rustsimhub_auth::Result<_> {
            #[cfg(feature = "product-providers-candidate")]
            let store = if crate::recovery_listener::active() {
                Store::open_recovery_execution(state)?
            } else {
                Store::open(state)?
            };
            #[cfg(not(feature = "product-providers-candidate"))]
            let store = Store::open(state)?;
            let auth = Auth::open(identity, store.handle())?;
            let setup = setup_file
                .map(|(device, path)| {
                    let gate = if device {
                        let path = std::path::Path::new(&path);
                        match rustsimhub_auth::LocalSetup::for_device(path, &auth)? {
                            Some(gate) => Some(gate),
                            // Owned device: first setup may still be needed until Wi-Fi is saved.
                            None => rustsimhub_auth::LocalSetup::for_owned_device(path, &auth)?,
                        }
                    } else {
                        let gate = rustsimhub_auth::LocalSetup::load(std::path::Path::new(&path))?;
                        gate.require_empty(&auth)?;
                        Some(gate)
                    };
                    Ok::<_, rustsimhub_auth::Error>(gate.map(|gate| Arc::new(Mutex::new(gate))))
                })
                .transpose()?
                .flatten();
            let history = history_paths
                .map(|(archive, access)| {
                    rustsimhub_compat::history::HistoryService::open(
                        std::path::Path::new(&archive),
                        std::path::Path::new(&access),
                        auth.public_key(),
                        &auth.durable_realm()?,
                    )
                    .map(|h| Arc::new(Mutex::new(h)))
                    .map_err(|_| rustsimhub_auth::Error::Forbidden)
                })
                .transpose()?;
            let compat = compat_path
                .map(|path| {
                    rustsimhub_compat::session::Authority::open(
                        std::path::Path::new(&path),
                        auth.public_key(),
                        &auth.durable_realm()?,
                    )
                    .map(|a| Arc::new(Mutex::new(a)))
                    .map_err(|_| rustsimhub_auth::Error::Forbidden)
                })
                .transpose()?;
            Ok((store, Arc::new(Mutex::new(auth)), setup, history, compat))
        })
        .await??;
    crate::status_led::initialize(store.handle()).await;
    let nkn = crate::nkn_product::construct(auth.clone(), &forwarding_state);
    // A local Owner can stop a separately installed check-in service even
    // when the optional Root provider is absent. Do not expose it to NKN.
    let local_participation = nkn.is_none().then(|| {
        Arc::new(Mutex::new(crate::nkn_product::participation::Service::new(
            Some(&forwarding_state),
        )))
    });
    // A passive Core-owned configuration handle, not a forwarding daemon.
    // SIM maintenance reads an existing queue only in production device mode.
    let forwarding = (observing && messaging && call_mode == 2).then(|| {
        let c = crate::forwarding::Controller::new(&forwarding_state, store.handle());
        if extras.forwarding_managed {
            c.with_service_management()
        } else {
            c
        }
    });
    let (listener, runtime) =
        crate::socket_runtime::SocketRuntime::bind(std::path::Path::new(socket))?;
    let limit = Arc::new(Semaphore::new(8));
    let observer_store = store.handle();
    let metrics = Arc::new(Mutex::new(crate::observer::Stats::default()));
    let observer_metrics = metrics.clone();
    let (publisher, bindings) = tokio::sync::watch::channel(None);
    let (boot, device_public_key) = {
        let a = auth.try_lock().map_err(|_| "startup auth busy")?;
        (a.observer_instance(), Some(a.public_key()))
    };
    let (call_controller, mut call_worker) = crate::calls::channel(
        auth.clone(),
        store.handle(),
        bindings.clone(),
        boot,
        call_mode == 2,
    );
    call_worker.media_enabled = extras.media.is_some();
    let (media_listener, media_runtime, media_uid) = match extras.media {
        Some((path, uid)) => {
            let (listener, runtime) = crate::media_ipc::bind(path)?;
            (Some(listener), Some(runtime), uid)
        }
        None => (None, None, 0),
    };
    let media_controller = call_controller.clone();
    let mut media_serving = Box::pin(async move {
        match media_listener {
            Some(l) => crate::media_ipc::serve(l, media_uid, media_controller).await,
            None => std::future::pending().await,
        }
    });
    let calls = (call_mode > 0).then_some(call_controller);
    crate::setup_ap_control::bind(auth.clone(), calls.clone(), setup.clone());
    let mut controlling = Box::pin(async move {
        if call_mode > 0 {
            call_worker.run().await
        } else {
            std::future::pending::<()>().await
        }
    });
    let reader = crate::sim_retention::Reader::new(bindings.clone());
    let mut sim_retention = Box::pin(crate::sim_retention::run(
        reader.clone(),
        auth.clone(),
        store.handle(),
        forwarding.clone().filter(|_| usb_nas_enabled),
    ));
    let (controller, worker) = crate::sender::channel(auth.clone(), store.handle(), bindings);
    let sender = messaging.then_some(controller);
    let gateway_calls = calls
        .clone()
        .map(|c| Arc::new(c) as Arc<dyn crate::airsim::CallPort>);
    // The AirSIM gateway stays disabled until a recent owner enables it. A
    // damaged state file leaves it unavailable instead of being overwritten.
    let sip = gateway_calls
        .clone()
        .and_then(|c| crate::airsim::sip::Phones::open(&forwarding_state, c).ok());
    let airsim = match crate::airsim::Controller::open(
        &forwarding_state,
        sender.clone(),
        gateway_calls.clone(),
    ) {
        Ok(controller) => Some(controller.with_metrics(metrics.clone())),
        Err(_) => {
            eprintln!("airsim gateway unavailable: private state could not be loaded");
            None
        }
    };
    let nas_bluetooth =
        match crate::airsim::Controller::open_nas(&forwarding_state, sender.clone(), gateway_calls)
        {
            Ok(controller) => Some(controller.with_metrics(metrics.clone())),
            Err(_) => {
                eprintln!("NasSimHub Bluetooth unavailable: private state could not be loaded");
                None
            }
        };
    let mut sending = Box::pin(async move {
        if messaging {
            worker.run().await
        } else {
            std::future::pending::<()>().await
        }
    });
    let observer_publisher = (messaging || call_mode > 0).then_some(publisher);
    let observer_context = if observing {
        let a = auth.try_lock().map_err(|_| "auth busy during startup")?;
        Some((a.observer_instance(), a.sim_fingerprinter()?))
    } else {
        None
    };
    let mut observer = Box::pin(async move {
        match observer_context {
            Some((instance, key)) => {
                crate::observer::run(
                    observer_store,
                    instance,
                    key,
                    observer_metrics,
                    observer_publisher,
                )
                .await
            }
            None => std::future::pending::<()>().await,
        }
    });
    let nkn_providers = Providers {
        device_public_key,
        nkn: nkn.clone(),
        local_participation: None,
        forwarding: forwarding.clone(),
        setup: setup.clone(),
        history: history.clone(),
        compat: compat.clone(),
        sip: None,
        airsim: None,
        nas_bluetooth: None,
        update_upload: None,
        update_preferences: None,
        sim_pin: false,
        sim_records: None,
        number_file: None,
        device_badge_dir: None,
    };
    let mut nkn_worker = Box::pin(crate::nkn_product::run(
        nkn.clone(),
        auth.clone(),
        Some(metrics.clone()),
        sender.clone(),
        calls.clone(),
        nkn_providers,
    ));
    #[cfg(feature = "product-providers-candidate")]
    let mut recovery_worker = Box::pin(crate::recovery_listener::run(auth.clone()));
    #[cfg(not(feature = "product-providers-candidate"))]
    let mut recovery_worker = Box::pin(std::future::pending::<()>());
    let health_alive = Arc::new(std::sync::atomic::AtomicBool::new(true));
    let health_sources = Arc::new(UpdateHealthSources {
        metrics: metrics.clone(),
        forwarding: forwarding.clone(),
        initialized: observing && messaging && call_mode == 2 && extras.media.is_some(),
        alive: health_alive.clone(),
    });
    let mut health = Box::pin(async {
        if UPDATE_HEALTH.load(std::sync::atomic::Ordering::Acquire) {
            rustsimhub_core::update_health::serve(auth.clone(), health_sources).await
        } else {
            std::future::pending().await
        }
    });
    let mut usb_nas = Box::pin(async {
        if usb_nas_enabled
            && crate::usb_nas::serve(auth.clone(), forwarding_state.clone())
                .await
                .is_err()
        {
            eprintln!("USB NAS binding service unavailable");
        }
        std::future::pending::<()>().await
    });
    let mut tasks = tokio::task::JoinSet::new();
    let mut indicator = Box::pin(crate::status_led::run(store.handle(), forwarding.clone()));
    let mut prepaid_scheduler = Box::pin(crate::prepaid::run(
        store.handle(),
        auth.clone(),
        forwarding.clone(),
    ));
    let mut health_sampler = Box::pin(crate::device_health::run());
    let mut opensource_notice_scheduler = Box::pin(crate::opensource_notice::run(
        forwarding_state.clone(),
        store.handle(),
        auth.clone(),
        forwarding.clone(),
    ));
    let update_preferences = forwarding_state.join(crate::update_preferences::FILE);
    let mut upload_cleanup = Box::pin(crate::update_upload::clean_finished_uploads(
        update_upload.clone(),
    ));
    let mut forwarding_recovery = Box::pin(async {
        if let Some(controller) = forwarding.clone() {
            controller.run_recovery(auth.clone()).await;
        }
        std::future::pending::<()>().await
    });
    tokio::pin!(stop);
    let result: Result<()> = loop {
        let accepted = tokio::select! {
            biased;
            _=&mut health=>break Err("candidate update health source stopped".into()),
            _=&mut nkn_worker=>break Err("candidate provider host stopped".into()),
            _=&mut recovery_worker=>break Err("candidate recovery host stopped".into()),
            _=&mut usb_nas=>unreachable!(),
            _=&mut forwarding_recovery=>unreachable!(),
            _=&mut sim_retention=>unreachable!(),
            _=&mut stop=>break Ok(()),
            _=&mut indicator=>break Err("indicator publisher stopped".into()),
            _=&mut prepaid_scheduler=>break Err("prepaid scheduler stopped".into()),
            _=&mut health_sampler=>break Err("device health sampler stopped".into()),
            _=&mut opensource_notice_scheduler=>break Err("opensource notice scheduler stopped".into()),
            _=&mut upload_cleanup=>break Err("update upload cleanup stopped".into()),
            _=&mut observer=>break Err("observer stopped".into()),
            _=&mut sending=>break Err("sender stopped".into()),
            _=&mut controlling=>break Err("call controller stopped".into()),
            _=&mut media_serving=>break Err("media authorizer stopped".into()),
            _=tasks.join_next(),if !tasks.is_empty()=>continue,
            accepted=listener.accept()=>accepted,
        };
        let (mut stream, _) = match accepted {
            Ok(s) => s,
            Err(e) => break Err(e.into()),
        };
        let route = match forwarding_access {
            Some(access) => match access.route(&stream) {
                Some(route) => route,
                None => continue,
            },
            None if stream.peer_cred().map(|c| c.uid()).ok() == Some(uid) => {
                crate::forwarding::ipc::Route::Browser
            }
            None => continue,
        };
        if tasks.len() >= 8 {
            continue;
        }
        let permit = match limit.clone().try_acquire_owned() {
            Ok(p) => p,
            Err(_) => continue,
        };
        let auth = auth.clone();
        let metrics = metrics.clone();
        let sender = sender.clone();
        let calls = calls.clone();
        let setup = setup.clone();
        let history = history.clone();
        let providers = Providers {
            device_public_key,
            nkn: nkn.clone(),
            local_participation: local_participation.clone(),
            forwarding: forwarding.clone(),
            setup,
            history,
            compat: compat.clone(),
            sip: sip.clone(),
            airsim: airsim.clone(),
            nas_bluetooth: nas_bluetooth.clone(),
            update_upload: update_upload.clone(),
            update_preferences: Some(update_preferences.clone()),
            sim_pin: observing,
            sim_records: (usb_nas_enabled && messaging && observing).then(|| reader.clone()),
            number_file: observing.then(|| forwarding_state.join("display-numbers.json")),
            device_badge_dir: observing.then(|| forwarding_state.clone()),
        };
        tasks.spawn(async move {
            if route == crate::forwarding::ipc::Route::Browser {
                let _ = timeout(
                    Duration::from_secs(15),
                    handle(&mut stream, auth, Some(metrics), sender, calls, providers),
                )
                .await;
            } else if let Some(controller) = providers.forwarding {
                let _ = timeout(
                    Duration::from_secs(15),
                    crate::forwarding::ipc::handle(&mut stream, auth, controller, route),
                )
                .await;
            }
            drop(permit);
        });
    };
    #[cfg(feature = "product-providers-candidate")]
    drop(recovery_worker);
    health_alive.store(false, std::sync::atomic::Ordering::Release);
    drop(health);
    drop(listener); // Stop admission before draining outstanding work.
    drop(sim_retention);
    drop(forwarding_recovery);
    drop(nkn_worker);
    crate::network_trial::provision::shutdown().await;
    crate::setup_ap_control::shutdown().await;
    drop(media_serving);
    drop(usb_nas);
    if let Some(c) = &calls {
        c.shutdown();
        let _ = timeout(Duration::from_secs(15), &mut controlling).await;
    }
    drop(observer);
    drop(sending);
    drop(controlling);
    drop(calls);
    drop(sender);
    if timeout(Duration::from_secs(16), async {
        while tasks.join_next().await.is_some() {}
    })
    .await
    .is_err()
    {
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
    // Outstanding blocking handlers may finish; Store processes queued jobs before closing.
    drop(auth);
    tokio::task::spawn_blocking(move || drop(store)).await?;
    drop(runtime); // Unlink only our inode, after the single writer has closed.
    drop(media_runtime);
    result
}
/// Explicit offline terminal provisioning; ordinary IPC still denies bootstrap.
pub fn provision(state: &str, identity: &str, key: &str) -> Result<()> {
    offline_owner(state, identity, key, false)
}
pub fn recover_owner(state: &str, identity: &str, key: &str) -> Result<()> {
    offline_owner(state, identity, key, true)
}
fn offline_owner(state: &str, identity: &str, key: &str, recover: bool) -> Result<()> {
    if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("invalid public key".into());
    }
    let mut public = [0u8; 32];
    for (index, b) in public.iter_mut().enumerate() {
        *b = u8::from_str_radix(&key[index * 2..index * 2 + 2], 16)
            .map_err(|_| "invalid public key")?;
    }
    let store = Store::open(state)?;
    let mut auth = Auth::open(identity, store.handle())?;
    let challenge = if recover {
        auth.recovery_challenge(public)?
    } else {
        auth.bootstrap_challenge(public)?
    };
    println!("{}", serde_json::to_string(&challenge)?);
    std::io::stdout().flush()?;
    let mut input = String::new();
    std::io::stdin().take(1025).read_to_string(&mut input)?;
    if input.len() > 1024 {
        return Err("proof too large".into());
    }
    let signature: Vec<u8> = serde_json::from_str(&input).map_err(|_| "invalid proof")?;
    if recover {
        auth.recovery_finish(&challenge.id, &signature)?;
    } else {
        auth.bootstrap_finish(&challenge.id, &signature)?;
    }
    println!(
        "{}",
        json!({"ok":true,"owner_initialized":!recover,"owner_recovered":recover})
    );
    Ok(())
}
pub fn backup_identity(identity: &str, backup: &str) -> Result<()> {
    Identity::load(identity)?.backup(backup)?;
    println!("{}", json!({"ok":true,"private_identity_backup":true}));
    Ok(())
}
/// Request JSON comes from bounded stdin; tokens are never command-line arguments.
pub async fn request(socket: &str) -> Result<()> {
    let mut body = Vec::new();
    std::io::stdin()
        .take((MAX_FRAME + 1) as u64)
        .read_to_end(&mut body)?;
    let req = parse_auth_request(&body)?;
    let mut stream = timeout(Duration::from_secs(5), UnixStream::connect(socket)).await??;
    timeout(Duration::from_secs(5), write_frame(&mut stream, &body)).await??;
    let result = timeout(Duration::from_secs(15), read_frame(&mut stream)).await??;
    let response: Response = serde_json::from_slice(&result)?;
    if response.protocol != AUTH_PROTOCOL || response.id != req.id {
        return Err("unexpected response".into());
    }
    println!("{}", serde_json::to_string(&response)?);
    Ok(())
}

#[cfg(test)]
mod tests;

// This flag is set only by the explicit leading process prefix, never by IPC.
static UPDATE_HEALTH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub(crate) fn enable_update_health() {
    UPDATE_HEALTH.store(true, std::sync::atomic::Ordering::Release);
}
struct UpdateHealthSources {
    metrics: crate::observer::Metrics,
    forwarding: Option<crate::forwarding::Controller>,
    initialized: bool,
    alive: Arc<std::sync::atomic::AtomicBool>,
}
impl rustsimhub_core::update_health::RuntimeSources for UpdateHealthSources {
    fn business_ready(&self) -> bool {
        self.initialized
            && self.alive.load(std::sync::atomic::Ordering::Acquire)
            && self
                .metrics
                .try_lock()
                .is_ok_and(|s| s.subscriptions && s.reconciliations > 0 && s.storage_errors == 0)
    }
    fn with_forwarder(
        &self,
        auth: &Auth,
        work: &mut dyn FnMut(
            rustsimhub_core::update_health::ForwarderLease,
        ) -> rustsimhub_core::update_health::Result<()>,
    ) -> rustsimhub_core::update_health::Result<()> {
        // Keep the complete directory stamps meaningful during the live
        // lease. Fail closed if persistence is already in progress.
        let _disk = crate::airsim::GATEWAY_DISK
            .try_lock()
            .map_err(|_| rustsimhub_core::update_health::Error::Busy)?;
        self.forwarding
            .as_ref()
            .ok_or(rustsimhub_core::update_health::Error::Source)?
            .health_locked(auth, work)
    }
}
