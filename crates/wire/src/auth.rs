// SPDX-License-Identifier: AGPL-3.0-only
use crate::MAX_FRAME;
use rustsimhub_policy::{Kind, Scope};
use serde::{Deserialize, Serialize};
pub const AUTH_PROTOCOL: u16 = 2;
#[derive(Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case", deny_unknown_fields)]
pub enum LegacyBindingExpectation {
    Absent {},
    Present { binding_epoch: String },
}
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NknOwner {
    ManualEngine,
    Remote,
    Statistics,
}
/// Only these three persistent Wi-Fi preferences may cross the owner API.
#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WifiPreference {
    Preferred,
    Normal,
    Backup,
}

/// Cosmetic label for this stick. Never used as a host name or a client identity.
#[derive(PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeviceBadge {
    pub name: String,
    pub color: String,
}

impl DeviceBadge {
    pub fn valid(&self) -> bool {
        if self.name.is_empty() {
            return self.color == "auto";
        }
        matches!(self.color.as_str(), "teal" | "sky" | "amber" | "coral" | "violet" | "slate")
            && self.name.trim() == self.name
            && self.name.chars().count() <= 16
            && self.name.chars().any(char::is_alphanumeric)
            && self.name.chars().all(|c| {
                c.is_ascii_alphanumeric()
                    || matches!(c, ' ' | '_' | '-' | '\u{00c0}'..='\u{00d6}' | '\u{00d8}'..='\u{00f6}'
                        | '\u{00f8}'..='\u{024f}' | '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}')
            })
    }

    pub fn valid_revision(revision: &str) -> bool {
        revision.len() == 32
            && revision
                .bytes()
                .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
    }
}

/// Only the device generates SIP passwords. An empty revision is valid
/// exclusively for enabling a previously disabled switchboard.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SipAccountChange {
    SetCount { count: u8 },
    ResetPassword { extension: u16 },
    ResetAll {},
}
impl SipAccountChange {
    pub fn valid(self, revision: &str) -> bool {
        if revision.is_empty() {
            return matches!(self, Self::SetCount { count: 1..=3 });
        }
        SipLine::valid_revision(revision)
            && match self {
                Self::SetCount { count } => count <= 3,
                Self::ResetPassword { extension } => (201..=203).contains(&extension),
                Self::ResetAll {} => true,
            }
    }
}

/// A desk phone's local display label and two independent call permissions.
/// Ids are explicit and ordered so an omitted entry cannot renumber phones.
#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SipLine {
    pub extension: u16,
    pub label: String,
    pub ring: bool,
    pub outbound: bool,
}

impl SipLine {
    fn valid_revision(revision: &str) -> bool {
        revision.len() == 32
            && revision
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    }
    pub fn valid_set(lines: &[Self], revision: &str) -> bool {
        Self::valid_revision(revision)
            && (1..=3).contains(&lines.len())
            && lines.iter().enumerate().all(|(index, line)| {
                line.extension == 201 + index as u16
                    && line.label.trim() == line.label
                    && line.label.chars().count() <= 12
                    && line
                        .label
                        .chars()
                        .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '-' | '_'))
            })
    }
}
// Deliberately no Debug: requests may contain session tokens.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuthRequest {
    pub protocol: u16,
    pub id: String,
    pub command: AuthCommand,
}
pub const UPDATE_BUNDLE_LIMIT: usize = 24 * 1024 * 1024 + 8192 + 76;
pub const UPDATE_INBOX_NAME: &str = "update-upload";
pub const UPDATE_INBOX_ACCEPTED: &str = "accepted";
pub const UPDATE_INBOX_HEADER_LIMIT: usize = 2048;
pub const UPDATE_RUN_PATH: &str = "/run/rustsimhub/web-update/current.json";
pub const UPDATE_RUN_LIMIT: usize = 2048;
pub const UPDATE_BACKUPS_PATH: &str = "/run/rustsimhub/web-update/backups.json";
pub const UPDATE_CLEANUP_PATH: &str = "/run/rustsimhub/web-update/cleanup.json";
/// Per list, so a full report stays inside `UPDATE_RUN_LIMIT`.
pub const UPDATE_CLEANUP_LIMIT: usize = 6;
pub const UPDATE_DELETE_BACKUP: &str = "delete-backup";

/// How new signed packages are fetched. Installing always needs the owner.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSettings {
    pub auto: bool,
    pub beta: bool,
    pub p2p: bool,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto: true,
            beta: false,
            p2p: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBackup {
    pub epoch: u64,
    pub manifest_sha256: String,
}

impl UpdateBackup {
    pub fn valid(&self) -> bool {
        self.epoch > 0 && source_valid(&self.manifest_sha256)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBackups {
    pub format: u8,
    pub current: UpdateBackup,
    pub backups: Vec<UpdateBackup>,
}

impl UpdateBackups {
    pub fn valid(&self) -> bool {
        let mut newer = &self.current;
        self.format == 1
            && self.current.valid()
            && self.backups.len() <= 2
            && self.backups.iter().all(|backup| {
                let valid = backup.valid()
                    && backup.epoch < newer.epoch
                    && backup.manifest_sha256 != self.current.manifest_sha256
                    && backup.manifest_sha256 != newer.manifest_sha256;
                newer = backup;
                valid
            })
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateSlot {
    pub version: UpdateBackup,
    pub bytes: u64,
}

/// What the updater may remove by itself and what it leaves alone. Published
/// apart from `UpdateBackups` so either side can be upgraded first.
#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateCleanup {
    pub format: u8,
    pub current: UpdateBackup,
    /// Oldest backup, replaced once the next version is confirmed.
    pub rotates_out: Option<UpdateSlot>,
    pub reclaimable: Vec<UpdateSlot>,
    /// Signed old slots outside the cleanup scope. Only the Owner removes them.
    pub unlisted: Vec<UpdateSlot>,
    /// Slots left out of either list, including unrecognized directories.
    pub omitted: u16,
}

impl UpdateCleanup {
    pub fn valid(&self) -> bool {
        let slots = || {
            self.rotates_out
                .iter()
                .chain(&self.reclaimable)
                .chain(&self.unlisted)
        };
        let mut seen = std::collections::HashSet::from([&self.current.manifest_sha256]);
        self.format == 1
            && self.current.valid()
            && self.reclaimable.len() <= UPDATE_CLEANUP_LIMIT
            && self.unlisted.len() <= UPDATE_CLEANUP_LIMIT
            && slots()
                .all(|slot| slot.version.valid() && seen.insert(&slot.version.manifest_sha256))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateBackupDeletion {
    pub current: UpdateBackup,
    pub backup: UpdateBackup,
    pub expires_unix_secs: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UpdateRunPhase {
    Running,
    Confirmed,
    Restored,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateRunRecord {
    pub format: u8,
    pub request_id: String,
    pub manifest_sha256: String,
    pub epoch: u64,
    pub baseline_sha256: String,
    pub active_timers: [bool; 2],
    pub phase: UpdateRunPhase,
}

impl UpdateRunRecord {
    pub fn valid(&self) -> bool {
        self.format == 1
            && self.epoch > 0
            && UpdateUpload::valid_reference(&self.request_id, &self.manifest_sha256)
            && source_valid(&self.baseline_sha256)
            && self.baseline_sha256 != self.manifest_sha256
    }

    pub fn matches(&self, upload: &UpdateUpload) -> bool {
        self.request_id == upload.request_id
            && self.manifest_sha256 == upload.manifest_sha256
            && self.epoch == upload.epoch
    }
}

pub const UPDATE_MANAGE_SCOPE: u16 = 1 << Scope::UpdateManage as u8;

#[derive(Debug, PartialEq, Eq, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUploadBinding {
    pub realm: String,
    pub owner_key: [u8; 32],
    pub generation: u64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUploadRecord {
    pub format: u8,
    pub binding: UpdateUploadBinding,
    pub upload: UpdateUpload,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateUpload {
    pub request_id: String,
    pub manifest_sha256: String,
    pub bundle_sha256: String,
    pub epoch: u64,
    pub length: u32,
}

impl UpdateUpload {
    pub fn valid_reference(request_id: &str, manifest: &str) -> bool {
        canonical_uuid(request_id) && source_valid(manifest)
    }

    pub fn valid(&self) -> bool {
        Self::valid_reference(&self.request_id, &self.manifest_sha256)
            && source_valid(&self.bundle_sha256)
            && self.epoch > 0
            && (1..=UPDATE_BUNDLE_LIMIT).contains(&(self.length as usize))
    }
}

pub use rustsimhub_domain::usb_dns::UsbShareDns;

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UsbShareExpected {
    pub enabled: bool,
    pub dns: UsbShareDns,
    #[serde(default)]
    pub apply_unconfirmed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum SimRecord {
    Slots {
        offset: u16,
    },
    DeleteSlot {
        index: u16,
        revision: String,
    },
    List {
        offset: u16,
    },
    Edit {
        index: u32,
        revision: String,
        number: String,
        text: String,
    },
    Delete {
        index: u32,
        revision: String,
    },
}
impl SimRecord {
    pub fn valid(&self, contacts: bool) -> bool {
        let check = |i: u32, r: &str| {
            (!contacts || (1..=254).contains(&i))
                && r.len() == 64
                && r.bytes().all(|b| b.is_ascii_hexdigit())
        };
        match self {
            Self::Slots { offset } => !contacts && *offset < 254,
            Self::DeleteSlot { index, revision } => {
                !contacts && (1..=254).contains(index) && check((*index).into(), revision)
            }
            Self::List { offset } => *offset < if contacts { 254 } else { 4096 },
            Self::Delete { index, revision } => check(*index, revision),
            Self::Edit {
                index,
                revision,
                number,
                text,
            } => {
                let digits = number.strip_prefix('+').unwrap_or(number);
                check(*index, revision)
                    && (1..=20).contains(&digits.len())
                    && digits.bytes().all(|b| b.is_ascii_digit())
                    && if contacts {
                        text.len() <= 120 && !text.chars().any(char::is_control)
                    } else {
                        !text.trim().is_empty() && text.len() <= 1600 && !text.contains('\0')
                    }
            }
        }
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum AuthCommand {
    SimRecords {
        token: String,
        line: u64,
        contacts: bool,
        request: SimRecord,
    },
    UsageParticipationStatus {
        token: String,
    },
    UsageParticipationSet {
        token: String,
        enabled: bool,
        disclosure_version: Option<u16>,
        expected_generation: String,
        expected_core_instance: String,
        request_id: String,
    },
    UsageParticipationRequest {
        token: String,
        request_id: String,
    },
    UsageStatsQuery {
        token: String,
        window: String,
    },
    SubmitUpdateUpload {
        token: String,
        upload: UpdateUpload,
    },
    UpdateUploadStatus {
        token: String,
    },
    DiscardUpdateUpload {
        token: String,
        request_id: String,
    },
    DeleteUpdateBackup {
        token: String,
        backup: UpdateBackup,
    },
    AuthorizeUpdatePreview {
        token: String,
    },
    /// Without a token this only reads. Edge needs the choice before anyone has
    /// signed in, and never passes a tokenless request on from a browser.
    UpdatePreferences {
        token: Option<String>,
        set: Option<UpdateSettings>,
    },
    NknStatus {
        token: String,
    },
    NknRequest {
        token: String,
        request_id: String,
        expected_core_instance: String,
    },
    SetNknEnabled {
        token: String,
        owner: NknOwner,
        enabled: bool,
        expected_revision: String,
        expected_core_instance: String,
        request_id: String,
    },
    RecoveryGrant {
        token: String,
        public_key: [u8; 32],
        max_trial_ms: u32,
        expected_generation: String,
        request_id: String,
    },
    RecoveryRevoke {
        token: String,
        public_key: [u8; 32],
        expected_generation: String,
        request_id: String,
    },
    RecoveryKey {
        token: String,
        public_key: [u8; 32],
    },
    RecoveryRequest {
        token: String,
        request_id: String,
    },
    Identity {},
    ForwardingStatus {
        token: String,
    },
    ForwardingRecover {
        token: String,
        expected_generation: u64,
    },
    SetForwardingEnabled {
        token: String,
        expected_generation: u64,
        request_id: String,
        enabled: bool,
    },
    ForwardingConfigure {
        token: String,
        expected_generation: u64,
        request_id: String,
        // Bounded by MAX_FRAME here, then decoded and validated by Core.
        // No Debug implementation: this object can contain target credentials.
        policy: serde_json::Value,
    },
    ForwardingRules {
        token: String,
    },
    ForwardingRequest {
        token: String,
        request_id: String,
    },
    ForwardingTest {
        token: String,
        expected_generation: u64,
        request_id: String,
        target_id: String,
    },
    ForwardingQuickTest {
        token: String,
        expected_generation: u64,
        request_id: String,
        target_id: String,
    },
    ForwardingTestRequest {
        token: String,
        request_id: String,
    },
    ForwardingReceipts {
        token: String,
        after: String,
        limit: usize,
    },
    ForwardingRecentReceipts {
        token: String,
        before: Option<String>,
        limit: usize,
    },
    ForwardingLogPage {
        token: String,
        before: Option<String>,
        limit: usize,
        filter: serde_json::Value,
    },
    ForwardingLogClear {
        token: String,
        through: String,
        only: Option<String>,
        filter: serde_json::Value,
    },
    ForwardingPrune {
        token: String,
        generation: u64,
        through: String,
    },
    ForwardingHistoryPrepare {
        token: String,
        expected_generation: u64,
        request_id: String,
        range: serde_json::Value,
    },
    ForwardingHistoryCommit {
        token: String,
        expected_generation: u64,
        request_id: String,
        confirmation_id: String,
        accept_full_text: bool,
    },
    ForwardingHistoryCancel {
        token: String,
        request_id: String,
        confirmation_id: String,
    },
    ForwardingHistoryArchive {
        token: String,
        expected_generation: u64,
        request_id: String,
        confirmation_id: String,
    },
    ForwardingHistoryRequest {
        token: String,
        request_id: String,
    },
    ConfigurationIndicator {
        token: String,
        view_id: String,
        active: bool,
    },
    NotificationRead {
        token: String,
        entity: String,
        record_id: String,
    },
    PrepaidStatus {
        token: String,
    },
    PrepaidConfigure {
        token: String,
        config: serde_json::Value,
    },
    PrepaidReset {
        token: String,
        request_id: String,
        #[serde(default)]
        plan_expiry_date: Option<String>,
        #[serde(default)]
        expected_sim_tag: Option<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        confirmation: Option<String>,
    },
    BindLegacy {
        token: String,
        core_id: String,
        public_key: [u8; 32],
        expected_generation: u64,
        scopes: Vec<Scope>,
    },
    BindLegacyChecked {
        token: String,
        core_id: String,
        public_key: [u8; 32],
        expected_generation: u64,
        scopes: Vec<Scope>,
        expected_binding: LegacyBindingExpectation,
    },
    RevokeLegacyChecked {
        token: String,
        core_id: String,
        expected_binding_epoch: String,
    },
    RevokeLegacy {
        token: String,
        core_id: String,
    },
    /// Read back an existing alias after an unconfirmed management request.
    /// This does not create a NAS principal, mapping or session.
    LegacyBindingStatus {
        token: String,
        core_id: String,
    },
    LegacySession {
        core_id: String,
        device_id: String,
        binding_epoch: String,
        timestamp: String,
        nonce: String,
        signature: String,
        device_proof: String,
        body: Vec<u8>,
    },
    LegacyRead {
        token: String,
        entity: rustsimhub_domain::NasEntity,
        after: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
        record_id: Option<String>,
    },
    SetupChallenge {
        setup_code: String,
        public_key: [u8; 32],
    },
    SetupFinish {
        setup_code: String,
        challenge_id: String,
        signature: Vec<u8>,
    },
    /// First Owner claim without the setup code; Core allows it only while the
    /// first-setup AP is Ready (the claimant is on the device's own hotspot).
    SetupOpenChallenge {
        public_key: [u8; 32],
    },
    SetupOpenFinish {
        challenge_id: String,
        signature: Vec<u8>,
    },
    Challenge {
        public_key: [u8; 32],
    },
    Authenticate {
        challenge_id: String,
        signature: Vec<u8>,
    },
    SessionChallenge {
        token: String,
    },
    RenewSession {
        token: String,
        challenge_id: String,
        signature: Vec<u8>,
    },
    Health {
        token: String,
    },
    Capabilities {
        token: String,
    },
    SimPinStatus {
        token: String,
    },
    UnlockSimPin {
        token: String,
        ticket: String,
        pin: String,
    },
    SetSimPinAuto {
        token: String,
        ticket: String,
        pin: Option<String>,
    },
    UnblockSimPin {
        token: String,
        ticket: String,
        puk: String,
        new_pin: String,
    },
    ChangeSimPin {
        token: String,
        ticket: String,
        pin: String,
        new_pin: String,
    },
    SetSimPinProtection {
        token: String,
        ticket: String,
        pin: String,
        enabled: bool,
    },
    SetOwnNumber {
        token: String,
        line: u64,
        number: Option<String>,
    },
    DeviceBadgeStatus {
        token: String,
    },
    SetDeviceBadge {
        token: String,
        revision: String,
        badge: DeviceBadge,
    },
    LineStatus {
        token: String,
    },
    SystemStatus {
        token: String,
    },
    /// Owner only. Checks and notices as fixed codes, with an optional trend.
    DeviceHealth {
        token: String,
        #[serde(default)]
        window_minutes: Option<u16>,
    },
    GnssStatus {
        token: String,
    },
    ProcessList {
        token: String,
    },
    NetworkStatus {
        token: String,
    },
    WifiNetworks {
        token: String,
    },
    WifiScan {
        token: String,
    },
    WifiProfiles {
        token: String,
    },
    SetWifiPreference {
        token: String,
        profile_id: String,
        revision: String,
        preference: WifiPreference,
    },
    SetupApStatus {
        token: String,
    },
    SetupApOperationStatus {
        token: String,
        request_key_sha256: String,
    },
    SetupApStart {
        token: String,
        idempotency_key: String,
    },
    SetupApCancel {
        token: String,
        operation_id: String,
    },
    SetupApWifiBegin {
        token: String,
        operation_id: String,
        trial_id: String,
        ssid: String,
        passphrase: String,
    },
    SetupApScanBegin {
        token: String,
        operation_id: String,
        scan_id: String,
    },
    SetupApScanStatus {
        token: String,
        operation_id: String,
        scan_id: String,
    },
    SetupApScanCancel {
        token: String,
        operation_id: String,
        scan_id: String,
    },
    SetupApWifiStatus {
        token: String,
        operation_id: String,
        trial_id: String,
    },
    SetupApWifiCancel {
        token: String,
        operation_id: String,
        trial_id: String,
    },
    SetupApWifiConfirm {
        token: String,
        operation_id: String,
        trial_id: String,
        commit_id: String,
        ssid: String,
        passphrase: String,
    },
    SetupApWifiCommitStatus {
        token: String,
        operation_id: String,
        commit_id: String,
    },
    NetworkDiagnostics {
        token: String,
    },
    DataRoamingStatus {
        token: String,
    },
    PrepareDataRoaming {
        token: String,
    },
    SetDataRoaming {
        token: String,
        enabled: bool,
        confirmation: Option<String>,
    },
    PrepareMobileData {
        token: String,
        version: String,
    },
    SetMobileData {
        token: String,
        enabled: bool,
        version: String,
        confirmation: Option<String>,
    },
    SetNetworkPolicy {
        token: String,
        request_id: String,
        enabled: bool,
        limit_bytes: u64,
        reset_day: u8,
        #[serde(default)]
        acknowledge_meter_gap: bool,
    },
    WifiTrial {
        token: String,
        idempotency_key: String,
    },
    WifiBegin {
        token: String,
        idempotency_key: String,
        ssid: String,
        passphrase: String,
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        save_when_ready: bool,
    },
    WifiConnectStatus {
        token: String,
        idempotency_key: String,
    },
    // Explicit opt-in: hidden infrastructure networks can require directed probes.
    WifiBeginHidden {
        token: String,
        idempotency_key: String,
        ssid: String,
        passphrase: String,
    },
    WifiStatus {
        token: String,
        trial_id: String,
    },
    WifiRequest {
        token: String,
        idempotency_key: String,
    },
    WifiConfirm {
        token: String,
        trial_id: String,
    },
    WifiCancel {
        token: String,
        trial_id: String,
    },
    PrepareSms {
        token: String,
        line_epoch: u64,
        idempotency_key: String,
        recipient: String,
        text: String,
    },
    SubmitSms {
        token: String,
        operation_id: String,
    },
    SmsOperation {
        token: String,
        operation_id: String,
    },
    Inbox {
        token: String,
        after: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    SmsSearch {
        token: String,
        query: rustsimhub_domain::sms_search::SmsQuery,
    },
    InboxRecent {
        token: String,
        before: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    SmsDetail {
        token: String,
        sms_id: String,
    },
    SmsManagementStatus {
        token: String,
    },
    DeleteSms {
        token: String,
        sms_id: String,
    },
    RestoreSms {
        token: String,
        sms_id: String,
    },
    SetSmsDeletedBatch {
        token: String,
        sms_ids: Vec<String>,
        deleted: bool,
    },
    SmsFolderStatus {
        token: String,
    },
    ApplySmsFolder {
        token: String,
        version: rustsimhub_domain::InboxCursor,
        head_seq: String,
        purge: bool,
    },
    SmsOtpStatus {
        token: String,
    },
    SmsOtpRecent {
        token: String,
        before: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    ApplySmsOtpFolder {
        token: String,
        version: rustsimhub_domain::InboxCursor,
        head_seq: String,
        expected: u64,
    },
    DeletedInbox {
        token: String,
        after: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    DeletedSmsDetail {
        token: String,
        sms_id: String,
    },
    InboxEvents {
        token: String,
        after: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    HistorySources {
        token: String,
    },
    HistoryPage {
        token: String,
        source: String,
        entity: rustsimhub_domain::HistoryEntity,
        after: Option<rustsimhub_domain::HistoryCursor>,
        limit: usize,
    },
    HistoryDetail {
        token: String,
        source: String,
        entity: rustsimhub_domain::HistoryEntity,
        record_id: String,
    },
    GrantHistory {
        token: String,
        public_key: [u8; 32],
        expected_generation: u64,
        source: String,
        legacy_user: Option<String>,
        entities: Vec<rustsimhub_domain::HistoryEntity>,
    },
    RevokeHistory {
        token: String,
        public_key: [u8; 32],
        source: String,
    },
    Calls {
        token: String,
        after: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    CallsRecent {
        token: String,
        before: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    CallHistoryStatus {
        token: String,
    },
    DeleteCallHistory {
        token: String,
        call_ids: Vec<String>,
    },
    ClearCallHistory {
        token: String,
        through: rustsimhub_domain::InboxCursor,
        expected: usize,
    },
    CallNumbers {
        token: String,
        db_epoch: String,
        records: Vec<rustsimhub_domain::CallReference>,
    },
    CallDetail {
        token: String,
        call_id: String,
    },
    CallEvents {
        token: String,
        after: Option<rustsimhub_domain::InboxCursor>,
        limit: usize,
    },
    CallStatus {
        token: String,
    },
    PrepareCall {
        token: String,
        line_epoch: u64,
        idempotency_key: String,
        action: rustsimhub_domain::CallAction,
        call_id: Option<String>,
        payload: String,
    },
    SubmitCall {
        token: String,
        operation_id: String,
        lease: Option<rustsimhub_domain::CallLease>,
        urgent: bool,
    },
    CallOperation {
        token: String,
        operation_id: String,
    },
    CancelPreparedCall {
        token: String,
        operation_id: String,
    },
    CheckMediaPreflight {
        token: String,
    },
    RenewCall {
        token: String,
        lease: rustsimhub_domain::CallLease,
    },
    IssueMedia {
        token: String,
        lease: rustsimhub_domain::CallLease,
        peer_key: [u8; 32],
    },
    CheckMediaLease {
        token: String,
        lease: rustsimhub_domain::CallLease,
    },
    OpenPairing {
        token: String,
    },
    /// AirSIM gateway management (owner).
    BluetoothModeStatus {
        token: String,
    },
    UsbShareStatus {
        token: String,
    },
    UsbShareSet {
        token: String,
        enabled: bool,
        dns: UsbShareDns,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        expected: Option<UsbShareExpected>,
    },
    BluetoothModeSet {
        token: String,
        expected: String,
        mode: String,
    },
    SipStatus {
        token: String,
    },
    SipConfigure {
        token: String,
        count: u8,
    },
    SipEditAccounts {
        token: String,
        revision: String,
        change: SipAccountChange,
    },
    SipSetLines {
        token: String,
        revision: String,
        lines: Vec<SipLine>,
    },
    /// Private local Edge IPC. Never exposed to HTTP or remote transports.
    SipAgent {
        generation: String,
        address: String,
        registered: u8,
        extension: u16,
        action: String,
        call: String,
        value: String,
    },
    AirsimStatus {
        token: String,
    },
    AirsimConfigure {
        token: String,
        enabled: bool,
        pcm_rate: u32,
    },
    AirsimOpenPairing {
        token: String,
    },
    NasOwnerChallenge {
        public_key: [u8; 32],
        channel: [u8; 32],
    },
    NasOwnerFinish {
        challenge_id: String,
        signature: Vec<u8>,
        channel: [u8; 32],
    },
    AirsimClosePairing {
        token: String,
    },
    AirsimRevoke {
        token: String,
        pairing_id: String,
    },
    /// A plain request received by Edge on the AirSIM pairing port. It carries
    /// no bearer: the app proves itself with the pairing code.
    AirsimPairing {
        method: String,
        target: String,
        body: String,
        peer: String,
    },
    /// A request received on the AirSIM control port; Core verifies the
    /// app's HMAC headers against its stored pairings.
    AirsimControl {
        method: String,
        target: String,
        version: Option<String>,
        timestamp: Option<String>,
        nonce: Option<String>,
        signature: Option<String>,
        body: String,
        peer: String,
    },
    /// Continues a held AirSIM long poll.
    AirsimPoll {
        ticket: String,
    },
    /// Edge-only: Core authenticates the app's signed PCM preface.
    AirsimPcmOpen {
        preface: String,
        peer: String,
    },
    /// Edge-only liveness/cleanup, using an opaque, non-persistent capability.
    AirsimPcmPulse {
        ticket: String,
        close: bool,
    },
    /// Selects the independent NasSimHub Bluetooth credentials and sessions.
    NasBluetooth {
        request: Box<AuthCommand>,
    },
    PendingPairings {
        token: String,
    },
    Clients {
        token: String,
    },
    PairChallenge {
        public_key: [u8; 32],
        kind: Kind,
        scopes: Vec<Scope>,
    },
    PairProof {
        challenge_id: String,
        signature: Vec<u8>,
    },
    Approve {
        token: String,
        pairing_id: String,
        public_key: [u8; 32],
        kind: Kind,
        scopes: Vec<Scope>,
    },
    Revoke {
        token: String,
        public_key: [u8; 32],
    },
}
/// Largest AirSIM request body Edge may forward; the frame limit is 64 KiB.
pub const AIRSIM_MAX_BODY: usize = 16 * 1024;
fn airsim_request_valid(method: &str, target: &str, body: &str, peer: &str) -> bool {
    matches!(method, "GET" | "POST")
        && target.starts_with('/')
        && target.len() <= 512
        && target.bytes().all(|b| b.is_ascii_graphic())
        && body.len() <= AIRSIM_MAX_BODY
        && peer.parse::<std::net::IpAddr>().is_ok()
}
pub fn parse_auth_request(body: &[u8]) -> std::io::Result<AuthRequest> {
    let invalid = || {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "invalid authenticated request",
        )
    };
    if body.is_empty() || body.len() > MAX_FRAME {
        return Err(invalid());
    }
    let text = std::str::from_utf8(body).map_err(|_| invalid())?;
    let req: AuthRequest = serde_json::from_str(text).map_err(|_| invalid())?;
    if req.protocol != AUTH_PROTOCOL || !crate::valid_request_id(&req.id) {
        return Err(invalid());
    }
    let command = match &req.command {
        AuthCommand::NasBluetooth { request }
            if matches!(
                request.as_ref(),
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
            ) =>
        {
            request.as_ref()
        }
        AuthCommand::NasBluetooth { .. } => return Err(invalid()),
        command => command,
    };
    match command {
        AuthCommand::UsageParticipationStatus { token } if !source_valid(token) => {
            return Err(invalid());
        }
        AuthCommand::UsageParticipationSet {
            token,
            enabled,
            disclosure_version,
            expected_generation,
            expected_core_instance,
            request_id,
        } => {
            if !source_valid(token)
                || !canonical_generation(expected_generation)
                || !source_valid(expected_core_instance)
                || !canonical_uuid(request_id)
                || (*enabled && *disclosure_version != Some(1))
                || (!*enabled && disclosure_version.is_some())
            {
                return Err(invalid());
            }
        }
        AuthCommand::UsageParticipationRequest { token, request_id } => {
            if !source_valid(token) || !canonical_uuid(request_id) {
                return Err(invalid());
            }
        }
        AuthCommand::UsageStatsQuery { token, window } => {
            if !source_valid(token) || !matches!(window.as_str(), "24h" | "30d" | "90d") {
                return Err(invalid());
            }
        }
        AuthCommand::SubmitUpdateUpload { token, upload }
            if !source_valid(token) || !upload.valid() =>
        {
            return Err(invalid());
        }
        AuthCommand::DiscardUpdateUpload { token, request_id }
            if !source_valid(token) || !canonical_uuid(request_id) =>
        {
            return Err(invalid());
        }
        AuthCommand::UpdatePreferences { token, set }
            if token
                .as_ref()
                .map_or(set.is_some(), |token| !source_valid(token)) =>
        {
            return Err(invalid());
        }
        AuthCommand::UpdateUploadStatus { token } if !source_valid(token) => {
            return Err(invalid());
        }
        AuthCommand::DeleteUpdateBackup { token, backup }
            if !source_valid(token) || !backup.valid() =>
        {
            return Err(invalid());
        }
        AuthCommand::NknStatus { token } | AuthCommand::AuthorizeUpdatePreview { token }
            if !source_valid(token) =>
        {
            return Err(invalid());
        }
        AuthCommand::NknRequest {
            token,
            request_id,
            expected_core_instance,
        } => {
            if !source_valid(token)
                || !canonical_uuid(request_id)
                || !source_valid(expected_core_instance)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetNknEnabled {
            token,
            expected_revision,
            expected_core_instance,
            request_id,
            ..
        } => {
            if !source_valid(token)
                || !canonical_generation(expected_revision)
                || !source_valid(expected_core_instance)
                || !canonical_uuid(request_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::RecoveryGrant {
            token,
            max_trial_ms,
            expected_generation,
            request_id,
            ..
        } => {
            if token.len() != 64
                || !(1..=40000).contains(max_trial_ms)
                || !canonical_generation(expected_generation)
                || !canonical_uuid(request_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::RecoveryRevoke {
            token,
            expected_generation,
            request_id,
            ..
        } => {
            if token.len() != 64
                || !canonical_generation(expected_generation)
                || !canonical_uuid(request_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::RecoveryKey { token, .. } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::RecoveryRequest { token, request_id } => {
            if token.len() != 64 || !canonical_uuid(request_id) {
                return Err(invalid());
            }
        }
        AuthCommand::SetForwardingEnabled {
            token,
            expected_generation,
            request_id,
            ..
        } => {
            if token.len() != 64
                || *expected_generation >= i64::MAX as u64
                || !canonical_uuid(request_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingStatus { token } | AuthCommand::ForwardingRules { token } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingRecover {
            token,
            expected_generation,
        } => {
            if token.len() != 64
                || *expected_generation == 0
                || *expected_generation > i64::MAX as u64
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingRequest { token, request_id }
        | AuthCommand::ForwardingHistoryRequest { token, request_id }
        | AuthCommand::ForwardingTestRequest { token, request_id } => {
            if token.len() != 64 || !canonical_uuid(request_id) {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingTest {
            token,
            expected_generation,
            request_id,
            target_id,
        }
        | AuthCommand::ForwardingQuickTest {
            token,
            expected_generation,
            request_id,
            target_id,
        } => {
            if token.len() != 64
                || *expected_generation == 0
                || *expected_generation > i64::MAX as u64
                || !canonical_uuid(request_id)
                || !canonical_uuid(target_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingConfigure {
            token,
            expected_generation,
            request_id,
            policy,
        } => {
            if token.len() != 64
                || *expected_generation >= i64::MAX as u64
                || !canonical_uuid(request_id)
                || !policy.is_object()
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingHistoryPrepare {
            token,
            expected_generation,
            request_id,
            range,
        } => {
            if token.len() != 64
                || *expected_generation == 0
                || *expected_generation > i64::MAX as u64
                || !canonical_uuid(request_id)
                || !range.is_object()
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingHistoryCommit {
            token,
            expected_generation,
            request_id,
            confirmation_id,
            ..
        }
        | AuthCommand::ForwardingHistoryArchive {
            token,
            expected_generation,
            request_id,
            confirmation_id,
        } => {
            if token.len() != 64
                || *expected_generation == 0
                || *expected_generation > i64::MAX as u64
                || !canonical_uuid(request_id)
                || !canonical_uuid(confirmation_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingHistoryCancel {
            token,
            request_id,
            confirmation_id,
        } => {
            if token.len() != 64 || !canonical_uuid(request_id) || !canonical_uuid(confirmation_id)
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingReceipts {
            token,
            after,
            limit,
        } => {
            if token.len() != 64 || !decimal_sequence(after) || !(1..=32).contains(limit) {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingRecentReceipts {
            token,
            before,
            limit,
        } => {
            if token.len() != 64
                || before
                    .as_ref()
                    .is_some_and(|seq| seq == "0" || !decimal_sequence(seq))
                || !(1..=32).contains(limit)
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingLogPage {
            token,
            before,
            limit,
            filter,
        } => {
            if token.len() != 64
                || before
                    .as_ref()
                    .is_some_and(|seq| seq == "0" || !decimal_sequence(seq))
                || !(1..=32).contains(limit)
                || !filter.is_object()
                || filter.to_string().len() > 256
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingLogClear {
            token,
            through,
            only,
            filter,
        } => {
            if token.len() != 64
                || !decimal_sequence(through)
                || through == "0"
                || only
                    .as_ref()
                    .is_some_and(|seq| seq == "0" || !decimal_sequence(seq))
                || !filter.is_object()
                || filter.to_string().len() > 256
            {
                return Err(invalid());
            }
        }
        AuthCommand::ForwardingPrune {
            token,
            generation,
            through,
        } => {
            if token.len() != 64
                || *generation == 0
                || *generation > i64::MAX as u64
                || !decimal_sequence(through)
            {
                return Err(invalid());
            }
        }
        AuthCommand::NotificationRead {
            token,
            entity,
            record_id,
        } => {
            if token.len() != 64
                || !matches!(entity.as_str(), "sms" | "calls")
                || record_id.len() != 36
                || !record_id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b'-')
            {
                return Err(invalid());
            }
        }
        AuthCommand::ConfigurationIndicator { token, view_id, .. } => {
            if token.len() != 64
                || view_id.len() != 36
                || !view_id.bytes().all(|b| b.is_ascii_hexdigit() || b == b'-')
            {
                return Err(invalid());
            }
        }
        AuthCommand::PrepaidStatus { token } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::PrepaidConfigure { token, config } => {
            if token.len() != 64 || !config.is_object() {
                return Err(invalid());
            }
        }
        AuthCommand::PrepaidReset {
            token,
            request_id,
            plan_expiry_date,
            expected_sim_tag,
            confirmation,
        } => {
            if token.len() != 64
                || request_id.len() != 36
                || !request_id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b'-')
                || plan_expiry_date.as_ref().is_some_and(|d| {
                    d.len() != 10 || !d.bytes().all(|b| b.is_ascii_digit() || b == b'-')
                })
                || confirmation
                    .as_ref()
                    .is_some_and(|s| s.is_empty() || s.len() > 64)
                || expected_sim_tag
                    .as_ref()
                    .is_some_and(|t| t.len() != 8 || !t.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(invalid());
            }
        }
        AuthCommand::BindLegacy {
            token,
            core_id,
            expected_generation,
            scopes,
            ..
        }
        | AuthCommand::BindLegacyChecked {
            token,
            core_id,
            expected_generation,
            scopes,
            ..
        } => {
            if token.len() != 64
                || !legacy_id(core_id)
                || *expected_generation == 0
                || *expected_generation > i64::MAX as u64
                || scopes.is_empty()
                || scopes.len() > 3
            {
                return Err(invalid());
            }
            if let AuthCommand::BindLegacyChecked {
                expected_binding: LegacyBindingExpectation::Present { binding_epoch },
                ..
            } = &req.command
            {
                if !source_valid(binding_epoch) {
                    return Err(invalid());
                }
            }
        }
        AuthCommand::RevokeLegacyChecked {
            token,
            core_id,
            expected_binding_epoch,
        } => {
            if token.len() != 64 || !legacy_id(core_id) || !source_valid(expected_binding_epoch) {
                return Err(invalid());
            }
        }
        AuthCommand::RevokeLegacy { token, core_id }
        | AuthCommand::LegacyBindingStatus { token, core_id } => {
            if token.len() != 64 || !legacy_id(core_id) {
                return Err(invalid());
            }
        }
        AuthCommand::LegacySession {
            core_id,
            device_id,
            binding_epoch,
            timestamp,
            nonce,
            signature,
            device_proof,
            body,
        } => {
            if !legacy_id(core_id)
                || device_id.len() > 64
                || device_id.is_empty()
                || !source_valid(binding_epoch)
                || timestamp.is_empty()
                || timestamp.len() > 64
                || nonce.is_empty()
                || nonce.len() > 128
                || signature.len() != 88
                || device_proof.len() != 88
                || body.len() > 8192
            {
                return Err(invalid());
            }
        }
        AuthCommand::LegacyRead {
            token,
            entity,
            after,
            limit,
            record_id,
        } => {
            if token.len() != 64
                || !(1..=16).contains(limit)
                || after.as_ref().is_some_and(|c| {
                    c.db_epoch.len() != 36
                        || c.seq.is_empty()
                        || c.seq.len() > 20
                        || !c.seq.bytes().all(|b| b.is_ascii_digit())
                })
                || record_id
                    .as_ref()
                    .is_some_and(|v| v.is_empty() || v.len() > 128)
                || (*entity == rustsimhub_domain::NasEntity::SmsDetail) != record_id.is_some()
            {
                return Err(invalid());
            }
        }
        AuthCommand::HistorySources { token } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::HistoryPage {
            token,
            source,
            limit,
            after,
            ..
        } => {
            if token.len() != 64
                || !source_valid(source)
                || !(1..=16).contains(limit)
                || after.as_ref().is_some_and(|c| {
                    c.archive_epoch.len() != 64
                        || c.audience.len() != 64
                        || !source_valid(&c.source)
                        || c.after.is_empty()
                        || c.after.len() > 19
                        || !c.after.bytes().all(|b| b.is_ascii_digit())
                })
            {
                return Err(invalid());
            }
        }
        AuthCommand::HistoryDetail {
            token,
            source,
            record_id,
            ..
        } => {
            if token.len() != 64
                || !source_valid(source)
                || record_id.is_empty()
                || record_id.len() > 19
                || !record_id.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(invalid());
            }
        }
        AuthCommand::GrantHistory {
            token,
            source,
            expected_generation,
            legacy_user,
            entities,
            ..
        } => {
            if token.len() != 64
                || !source_valid(source)
                || *expected_generation == 0
                || *expected_generation > i64::MAX as u64
                || entities.is_empty()
                || entities.len() > 3
                || legacy_user.as_ref().is_some_and(|u| {
                    u.is_empty() || u.len() > 128 || u.chars().any(char::is_control)
                })
            {
                return Err(invalid());
            }
        }
        AuthCommand::RevokeHistory { token, source, .. } => {
            if token.len() != 64 || !source_valid(source) {
                return Err(invalid());
            }
        }
        AuthCommand::SetupChallenge { setup_code, .. }
        | AuthCommand::SetupFinish { setup_code, .. } => {
            if setup_code.len() != 64
                || !setup_code
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(invalid());
            }
            let invalid_finish = matches!(&req.command,AuthCommand::SetupFinish {challenge_id,signature,..} if challenge_id.len()!=64 || !challenge_id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) || signature.len()!=64);
            if invalid_finish {
                return Err(invalid());
            }
        }
        AuthCommand::SetupOpenChallenge { .. } => {}
        AuthCommand::SetupOpenFinish {
            challenge_id,
            signature,
        } => {
            if challenge_id.len() != 64
                || !challenge_id
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
                || signature.len() != 64
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetNetworkPolicy {
            token,
            request_id,
            limit_bytes,
            reset_day,
            ..
        } => {
            if token.len() != 64
                || request_id.len() != 36
                || !request_id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b'-')
                || !(1..=100 * 1024 * 1024 * 1024 * 1024u64).contains(limit_bytes)
                || !(1..=31).contains(reset_day)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApStart {
            token,
            idempotency_key,
        } => {
            if token.len() != 64
                || idempotency_key.is_empty()
                || idempotency_key.len() > 128
                || idempotency_key.chars().any(char::is_control)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApOperationStatus {
            token,
            request_key_sha256,
        } => {
            if token.len() != 64
                || request_key_sha256.len() != 64
                || !request_key_sha256
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApCancel {
            token,
            operation_id,
        } => {
            if token.len() != 64
                || operation_id.len() != 36
                || !operation_id
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() || b == b'-')
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApWifiConfirm {
            token,
            operation_id,
            trial_id,
            commit_id,
            ssid,
            passphrase,
        } => {
            if token.len() != 64
                || !canonical_uuid(operation_id)
                || !canonical_uuid(trial_id)
                || !canonical_uuid(commit_id)
                || !crate::wifi_credentials_valid(ssid, passphrase)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApWifiCommitStatus {
            token,
            operation_id,
            commit_id,
        } => {
            if token.len() != 64 || !canonical_uuid(operation_id) || !canonical_uuid(commit_id) {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApWifiBegin {
            token,
            operation_id,
            trial_id,
            ssid,
            passphrase,
        } => {
            if token.len() != 64
                || !canonical_uuid(operation_id)
                || !canonical_uuid(trial_id)
                || !crate::wifi_credentials_valid(ssid, passphrase)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApScanBegin {
            token,
            operation_id,
            scan_id,
        }
        | AuthCommand::SetupApScanStatus {
            token,
            operation_id,
            scan_id,
        }
        | AuthCommand::SetupApScanCancel {
            token,
            operation_id,
            scan_id,
        } => {
            if token.len() != 64 || !canonical_uuid(operation_id) || !canonical_uuid(scan_id) {
                return Err(invalid());
            }
        }
        AuthCommand::SetupApWifiStatus {
            token,
            operation_id,
            trial_id,
        }
        | AuthCommand::SetupApWifiCancel {
            token,
            operation_id,
            trial_id,
        } => {
            if token.len() != 64 || !canonical_uuid(operation_id) || !canonical_uuid(trial_id) {
                return Err(invalid());
            }
        }
        AuthCommand::WifiBegin {
            token,
            idempotency_key,
            ssid,
            passphrase,
            ..
        }
        | AuthCommand::WifiBeginHidden {
            token,
            idempotency_key,
            ssid,
            passphrase,
        } => {
            if token.len() != 64
                || !wifi_credentials_valid(ssid, passphrase)
                || idempotency_key.is_empty()
                || idempotency_key.len() > 128
                || idempotency_key.chars().any(char::is_control)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetWifiPreference {
            token,
            profile_id,
            revision,
            ..
        } => {
            if token.len() != 64 || !source_valid(profile_id) || !source_valid(revision) {
                return Err(invalid());
            }
        }
        AuthCommand::WifiStatus { token, trial_id }
        | AuthCommand::WifiConfirm { token, trial_id }
        | AuthCommand::WifiCancel { token, trial_id } => {
            if token.len() != 64 || !source_valid(trial_id) {
                return Err(invalid());
            }
        }
        AuthCommand::WifiTrial {
            token,
            idempotency_key,
        }
        | AuthCommand::WifiRequest {
            token,
            idempotency_key,
        }
        | AuthCommand::WifiConnectStatus {
            token,
            idempotency_key,
        } => {
            if token.len() != 64
                || idempotency_key.is_empty()
                || idempotency_key.len() > 128
                || idempotency_key.chars().any(char::is_control)
            {
                return Err(invalid());
            }
        }
        AuthCommand::Calls { token, limit, .. }
        | AuthCommand::CallsRecent { token, limit, .. }
        | AuthCommand::CallEvents { token, limit, .. } => {
            if token.len() != 64 || !(1..=32).contains(limit) {
                return Err(invalid());
            }
        }
        AuthCommand::CallHistoryStatus { token } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::DeleteCallHistory { token, call_ids } => {
            if token.len() != 64
                || !(1..=32).contains(&call_ids.len())
                || !call_ids.iter().all(|id| canonical_uuid(id))
            {
                return Err(invalid());
            }
        }
        AuthCommand::ClearCallHistory {
            token,
            through,
            expected,
        } => {
            if token.len() != 64
                || *expected == 0
                || !canonical_uuid(&through.db_epoch)
                || !decimal_sequence(&through.seq)
            {
                return Err(invalid());
            }
        }
        AuthCommand::CallNumbers {
            token,
            db_epoch,
            records,
        } => {
            if !lowercase_hex(token, 64)
                || !canonical_uuid(db_epoch)
                || !(1..=16).contains(&records.len())
                || records.iter().enumerate().any(|(i, r)| {
                    !canonical_uuid(&r.id)
                        || !(1..=i64::MAX as u64).contains(&r.line.0)
                        || records[..i].iter().any(|old| old.id == r.id)
                })
            {
                return Err(invalid());
            }
        }
        AuthCommand::CallDetail { token, call_id } => {
            if token.len() != 64 || call_id.len() != 36 {
                return Err(invalid());
            }
        }
        AuthCommand::CallStatus { token } | AuthCommand::CheckMediaPreflight { token } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::CallOperation {
            token,
            operation_id,
        }
        | AuthCommand::CancelPreparedCall {
            token,
            operation_id,
        }
        | AuthCommand::SubmitCall {
            token,
            operation_id,
            ..
        } => {
            if token.len() != 64 || operation_id.len() != 36 {
                return Err(invalid());
            }
        }
        AuthCommand::RenewCall { token, lease }
        | AuthCommand::IssueMedia { token, lease, .. }
        | AuthCommand::CheckMediaLease { token, lease } => {
            if token.len() != 64
                || lease.call_id.len() != 36
                || lease.boot.len() != 64
                || lease.line.0 == 0
                || lease.generation == 0
                || lease.expires_in_seconds > 30
            {
                return Err(invalid());
            }
        }
        AuthCommand::PrepareCall {
            token,
            line_epoch,
            idempotency_key,
            call_id,
            payload,
            ..
        } => {
            if token.len() != 64
                || *line_epoch == 0
                || *line_epoch > i64::MAX as u64
                || idempotency_key.is_empty()
                || idempotency_key.len() > 128
                || call_id.as_ref().is_some_and(|c| c.len() != 36)
                || payload.len() > 32
            {
                return Err(invalid());
            }
        }

        AuthCommand::PrepareSms {
            token,
            line_epoch,
            idempotency_key,
            recipient,
            text,
        } => {
            if token.len() != 64
                || *line_epoch == 0
                || *line_epoch > i64::MAX as u64
                || idempotency_key.is_empty()
                || idempotency_key.len() > 128
                || !(3..=32).contains(&recipient.len())
                || text.is_empty()
                || text.len() > 4096
                || text.contains('\0')
            {
                return Err(invalid());
            }
        }
        AuthCommand::SubmitSms {
            token,
            operation_id,
        }
        | AuthCommand::SmsOperation {
            token,
            operation_id,
        } => {
            if token.len() != 64 || operation_id.len() != 36 {
                return Err(invalid());
            }
        }
        AuthCommand::RenewSession {
            token,
            challenge_id,
            signature,
        } => {
            let hex = |value: &str| {
                value.len() == 64
                    && value
                        .bytes()
                        .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            };
            if !hex(token) || !hex(challenge_id) || signature.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::SessionChallenge { token } => {
            if token.len() != 64
                || !token
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            {
                return Err(invalid());
            }
        }
        AuthCommand::NasOwnerFinish {
            challenge_id,
            signature,
            ..
        }
        | AuthCommand::Authenticate {
            challenge_id,
            signature,
        }
        | AuthCommand::PairProof {
            challenge_id,
            signature,
        } => {
            if challenge_id.len() != 64 || signature.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::SimRecords {
            token,
            line,
            contacts,
            request,
        } => {
            if token.len() != 64 || *line == 0 || !request.valid(*contacts) {
                return Err(invalid());
            }
        }
        AuthCommand::Health { token }
        | AuthCommand::Capabilities { token }
        | AuthCommand::LineStatus { token }
        | AuthCommand::SimPinStatus { token }
        | AuthCommand::SetOwnNumber { token, .. }
        | AuthCommand::DeviceBadgeStatus { token }
        | AuthCommand::ChangeSimPin { token, .. }
        | AuthCommand::UnblockSimPin { token, .. }
        | AuthCommand::SetSimPinProtection { token, .. }
        | AuthCommand::UnlockSimPin { token, .. }
        | AuthCommand::SetSimPinAuto { token, .. }
        | AuthCommand::SystemStatus { token }
        | AuthCommand::DeviceHealth { token, .. }
        | AuthCommand::GnssStatus { token }
        | AuthCommand::ProcessList { token }
        | AuthCommand::DataRoamingStatus { token }
        | AuthCommand::PrepareDataRoaming { token }
        | AuthCommand::NetworkStatus { token }
        | AuthCommand::WifiNetworks { token }
        | AuthCommand::WifiScan { token }
        | AuthCommand::WifiProfiles { token }
        | AuthCommand::SetupApStatus { token }
        | AuthCommand::NetworkDiagnostics { token }
        | AuthCommand::SmsManagementStatus { token }
        | AuthCommand::SmsFolderStatus { token }
        | AuthCommand::OpenPairing { token }
        | AuthCommand::BluetoothModeStatus { token }
        | AuthCommand::UsbShareStatus { token }
        | AuthCommand::UsbShareSet { token, .. }
        | AuthCommand::SipStatus { token }
        | AuthCommand::AirsimStatus { token }
        | AuthCommand::AirsimOpenPairing { token }
        | AuthCommand::AirsimClosePairing { token }
        | AuthCommand::PendingPairings { token }
        | AuthCommand::Clients { token }
        | AuthCommand::Revoke { token, .. } => {
            if token.len() != 64 {
                return Err(invalid());
            }
        }
        AuthCommand::SetDeviceBadge {
            token,
            revision,
            badge,
        } => {
            if token.len() != 64 || !DeviceBadge::valid_revision(revision) || !badge.valid() {
                return Err(invalid());
            }
        }
        AuthCommand::SipConfigure { token, count } => {
            if token.len() != 64 || *count > 3 {
                return Err(invalid());
            }
        }
        AuthCommand::SipEditAccounts {
            token,
            revision,
            change,
        } => {
            if token.len() != 64 || !change.valid(revision) {
                return Err(invalid());
            }
        }
        AuthCommand::SipSetLines {
            token,
            revision,
            lines,
        } => {
            if token.len() != 64 || !SipLine::valid_set(lines, revision) {
                return Err(invalid());
            }
        }
        AuthCommand::SipAgent {
            generation,
            address,
            registered,
            extension,
            action,
            call,
            value,
        } => {
            if generation.len() > 32
                || address.len() > 15
                || *registered > 7
                || !matches!(extension, 0 | 201..=203)
                || call.len() > 128
                || value.len() > 21
                || !matches!(
                    action.as_str(),
                    "poll" | "dial" | "answer" | "hangup" | "digit" | "media" | "check"
                )
            {
                return Err(invalid());
            }
        }
        AuthCommand::BluetoothModeSet {
            token,
            expected,
            mode,
        } => {
            if token.len() != 64
                || !matches!(expected.as_str(), "airsim" | "nassimhub")
                || !matches!(mode.as_str(), "airsim" | "nassimhub")
            {
                return Err(invalid());
            }
        }
        AuthCommand::AirsimConfigure {
            token, pcm_rate, ..
        } => {
            if token.len() != 64 || !matches!(pcm_rate, 8_000 | 16_000) {
                return Err(invalid());
            }
        }
        AuthCommand::AirsimRevoke { token, pairing_id } => {
            if token.len() != 64
                || pairing_id.len() != 24
                || !pairing_id.bytes().all(|b| b.is_ascii_hexdigit())
            {
                return Err(invalid());
            }
        }
        AuthCommand::AirsimPairing {
            method,
            target,
            body,
            peer,
        } => {
            if !airsim_request_valid(method, target, body, peer) {
                return Err(invalid());
            }
        }
        AuthCommand::AirsimControl {
            method,
            target,
            version,
            timestamp,
            nonce,
            signature,
            body,
            peer,
        } => {
            if !airsim_request_valid(method, target, body, peer)
                || [version, timestamp, nonce, signature]
                    .into_iter()
                    .flatten()
                    .any(|h| h.len() > 256 || !h.bytes().all(|b| b.is_ascii_graphic()))
            {
                return Err(invalid());
            }
        }
        AuthCommand::AirsimPcmOpen { preface, peer } => {
            if preface.is_empty()
                || preface.len() > 1024
                || !preface.ends_with('\n')
                || !preface[..preface.len() - 1]
                    .bytes()
                    .all(|b| b.is_ascii_graphic() || b == b' ')
                || peer.len() > 45
                || peer.parse::<std::net::IpAddr>().is_err()
            {
                return Err(invalid());
            }
        }
        AuthCommand::AirsimPoll { ticket } | AuthCommand::AirsimPcmPulse { ticket, .. } => {
            if ticket.len() != 32 || !ticket.bytes().all(|b| b.is_ascii_hexdigit()) {
                return Err(invalid());
            }
        }
        AuthCommand::Approve {
            token,
            pairing_id,
            scopes,
            ..
        } => {
            if token.len() != 64 || pairing_id.len() != 64 || scopes.len() > 10 {
                return Err(invalid());
            }
        }
        AuthCommand::PairChallenge { scopes, .. } if scopes.len() > 10 => return Err(invalid()),
        AuthCommand::Inbox { token, limit, .. }
        | AuthCommand::InboxRecent { token, limit, .. }
        | AuthCommand::InboxEvents { token, limit, .. }
        | AuthCommand::DeletedInbox { token, limit, .. } => {
            if token.len() != 64 || !(1..=32).contains(limit) {
                return Err(invalid());
            }
        }
        AuthCommand::SetDataRoaming {
            token,
            enabled,
            confirmation,
        } => {
            if token.len() != 64
                || *enabled != confirmation.is_some()
                || confirmation
                    .as_ref()
                    .is_some_and(|v| v.len() != 32 || !v.bytes().all(|b| b.is_ascii_hexdigit()))
            {
                return Err(invalid());
            }
        }
        AuthCommand::PrepareMobileData { token, version }
            if !lowercase_hex(token, 64) || !lowercase_hex(version, 64) =>
        {
            return Err(invalid());
        }
        AuthCommand::SetMobileData {
            token,
            enabled,
            version,
            confirmation,
        } => {
            if !lowercase_hex(token, 64)
                || !lowercase_hex(version, 64)
                || *enabled != confirmation.is_some()
                || confirmation
                    .as_ref()
                    .is_some_and(|code| !lowercase_hex(code, 32))
            {
                return Err(invalid());
            }
        }
        AuthCommand::SmsSearch { token, query } => {
            if !lowercase_hex(token, 64)
                || !query.valid()
                || query
                    .before
                    .as_ref()
                    .is_some_and(|c| !canonical_uuid(&c.db_epoch) || !canonical_generation(&c.seq))
                || query
                    .visibility_seq
                    .as_deref()
                    .is_some_and(|seq| !canonical_generation(seq))
            {
                return Err(invalid());
            }
        }
        AuthCommand::SmsOtpStatus { token } if token.len() != 64 => return Err(invalid()),
        AuthCommand::SmsOtpRecent {
            token,
            before,
            limit,
        } => {
            if token.len() != 64
                || !(1..=32).contains(limit)
                || before.as_ref().is_some_and(|cursor| {
                    !canonical_uuid(&cursor.db_epoch) || !canonical_generation(&cursor.seq)
                })
            {
                return Err(invalid());
            }
        }
        AuthCommand::ApplySmsOtpFolder {
            token,
            version,
            head_seq,
            expected,
        } => {
            if token.len() != 64
                || !canonical_uuid(&version.db_epoch)
                || !canonical_generation(&version.seq)
                || !canonical_generation(head_seq)
                || *expected == 0
                || *expected >= i64::MAX as u64
            {
                return Err(invalid());
            }
        }
        AuthCommand::SetSmsDeletedBatch { token, sms_ids, .. } => {
            if token.len() != 64
                || !(1..=32).contains(&sms_ids.len())
                || !sms_ids.iter().all(|id| canonical_uuid(id))
            {
                return Err(invalid());
            }
        }
        AuthCommand::ApplySmsFolder {
            token,
            version,
            head_seq,
            ..
        } => {
            if token.len() != 64
                || !canonical_uuid(&version.db_epoch)
                || !canonical_generation(&version.seq)
                || !canonical_generation(head_seq)
            {
                return Err(invalid());
            }
        }
        AuthCommand::SmsDetail { token, sms_id }
        | AuthCommand::DeleteSms { token, sms_id }
        | AuthCommand::RestoreSms { token, sms_id }
        | AuthCommand::DeletedSmsDetail { token, sms_id }
            if token.len() != 64 || sms_id.len() != 36 =>
        {
            return Err(invalid());
        }
        _ => {}
    }
    Ok(req)
}

fn canonical_generation(value: &str) -> bool {
    value.len() <= 19
        && value
            .parse::<u64>()
            .is_ok_and(|v| v < i64::MAX as u64 && v.to_string() == value)
}
fn canonical_uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if [8, 13, 18, 23].contains(&i) {
                b == b'-'
            } else {
                b.is_ascii_digit() || (b'a'..=b'f').contains(&b)
            }
        })
}
fn decimal_sequence(value: &str) -> bool {
    value
        .parse::<i64>()
        .is_ok_and(|n| n >= 0 && n.to_string() == value)
}
fn legacy_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 128
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}
fn source_valid(source: &str) -> bool {
    lowercase_hex(source, 64)
}
fn lowercase_hex(value: &str, len: usize) -> bool {
    value.len() == len
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
pub fn wifi_credentials_valid(ssid: &str, passphrase: &str) -> bool {
    !ssid.is_empty()
        && ssid.len() <= 32
        && !ssid.chars().any(char::is_control)
        && ((8..=63).contains(&passphrase.len())
            && passphrase.bytes().all(|b| (0x20..=0x7e).contains(&b))
            || passphrase.len() == 64 && passphrase.bytes().all(|b| b.is_ascii_hexdigit()))
}
pub const LEGACY_QUERY_MAX_BYTES: usize = 4096;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LegacyQuery {
    pub entity: rustsimhub_domain::NasEntity,
    pub after: Option<rustsimhub_domain::InboxCursor>,
    pub limit: usize,
    pub record_id: Option<String>,
}

fn legacy_query_valid(
    entity: &rustsimhub_domain::NasEntity,
    after: &Option<rustsimhub_domain::InboxCursor>,
    limit: &usize,
    record_id: &Option<String>,
) -> bool {
    (1..=16).contains(limit)
        && after.as_ref().is_none_or(|c| {
            c.db_epoch.len() == 36
                && !c.seq.is_empty()
                && c.seq.len() <= 20
                && c.seq.bytes().all(|b| b.is_ascii_digit())
        })
        && record_id
            .as_ref()
            .is_none_or(|v| !v.is_empty() && v.len() <= 128)
        && (*entity == rustsimhub_domain::NasEntity::SmsDetail) == record_id.is_some()
}

pub fn parse_legacy_query(body: &[u8]) -> std::io::Result<LegacyQuery> {
    let invalid = || std::io::Error::new(std::io::ErrorKind::InvalidData, "invalid legacy query");
    if body.is_empty() || body.len() > LEGACY_QUERY_MAX_BYTES {
        return Err(invalid());
    }
    let text = std::str::from_utf8(body).map_err(|_| invalid())?;
    let query: LegacyQuery = serde_json::from_str(text).map_err(|_| invalid())?;
    if !legacy_query_valid(&query.entity, &query.after, &query.limit, &query.record_id) {
        return Err(invalid());
    }
    Ok(query)
}

#[cfg(test)]
mod tests {
    #[test]
    fn legacy_query_validates_bounds_and_utf8() {
        let parse = |raw: &[u8]| super::parse_legacy_query(raw).is_ok();
        assert!(parse(
            br#"{"entity":"sms","after":null,"limit":1,"record_id":null}"#
        ));
        assert!(!parse(&[]));
        assert!(!parse(&[b' '; super::LEGACY_QUERY_MAX_BYTES + 1]));
        assert!(!parse(&[0xff]));
        assert!(!parse(
            br#"{"entity":"sms","after":null,"limit":0,"record_id":null}"#
        ));
        assert!(!parse(
            br#"{"entity":"sms_detail","after":null,"limit":1,"record_id":null}"#
        ));
    }
    #[test]
    fn authenticated_request_ids_are_bounded_printable_and_nonblank() {
        let parse = |id: &str| {
            let body = serde_json::json!({"protocol":2,"id":id,"command":{"op":"identity"}});
            super::parse_auth_request(&serde_json::to_vec(&body).unwrap()).is_ok()
        };
        assert!(parse(&"a".repeat(128)));
        for bad in ["", "   ", "request\nid", "\0", &"b".repeat(129)] {
            assert!(!parse(bad));
        }
    }

    #[test]
    fn mobile_data_requires_exact_version_and_opening_confirmation() {
        let version = "b".repeat(64);
        let token = "a".repeat(64);
        let parse = |command: serde_json::Value| {
            let frame = serde_json::json!({"protocol":2,"id":"network","command":command});
            super::parse_auth_request(&serde_json::to_vec(&frame).unwrap()).is_ok()
        };
        let prepare =
            serde_json::json!({"op":"prepare_mobile_data","token":token,"version":version});
        assert!(parse(prepare.clone()));
        for invalid in [
            serde_json::json!("B".repeat(64)),
            serde_json::json!("f".repeat(63)),
            serde_json::Value::Null,
        ] {
            let mut request = prepare.clone();
            request["version"] = invalid;
            assert!(!parse(request));
        }
        let close = serde_json::json!({"op":"set_mobile_data","token":token,
            "version":version,"enabled":false,"confirmation":null});
        assert!(parse(close.clone()));
        let mut open = close;
        open["enabled"] = serde_json::json!(true);
        assert!(!parse(open.clone()));
        open["confirmation"] = serde_json::json!("c".repeat(32));
        assert!(parse(open.clone()));
        open["enabled"] = serde_json::json!(false);
        assert!(!parse(open));
    }

    #[test]
    fn update_backup_deletion_accepts_only_an_epoch_and_signed_manifest_digest() {
        let valid = serde_json::json!({"protocol":2,"id":"backup","command":{
            "op":"delete_update_backup","token":"a".repeat(64),
            "backup":{"epoch":117,"manifest_sha256":"b".repeat(64)}
        }});
        let parse = |value: &serde_json::Value| {
            super::parse_auth_request(&serde_json::to_vec(value).unwrap()).is_ok()
        };
        assert!(parse(&valid));
        for (field, value) in [
            ("epoch", serde_json::json!(0)),
            ("manifest_sha256", serde_json::json!("../versions")),
            ("path", serde_json::json!("/opt")),
        ] {
            let mut invalid = valid.clone();
            invalid["command"]["backup"][field] = value;
            assert!(!parse(&invalid));
        }
    }

    #[test]
    fn setup_ap_commands_are_finite_and_cannot_supply_root_authority_or_settings() {
        for op in ["setup_ap_status", "setup_ap_start", "setup_ap_cancel"] {
            let mut value = serde_json::json!({"protocol":2,"id":"ap","command":{"op":op,"token":"a".repeat(64)}});
            if op == "setup_ap_start" {
                value["command"]["idempotency_key"] = "once".into();
            }
            if op == "setup_ap_cancel" {
                value["command"]["operation_id"] = "00000000-0000-4000-8000-000000000001".into();
            }
            assert!(super::parse_auth_request(&serde_json::to_vec(&value).unwrap()).is_ok());
            for (key, extra) in [
                ("uid", serde_json::json!(0)),
                ("interface", serde_json::json!("other")),
                ("nonce", serde_json::json!("b".repeat(64))),
                ("window_seconds", serde_json::json!(999999)),
                ("passphrase", serde_json::json!("unsafe")),
            ] {
                let mut bad = value.clone();
                bad["command"][key] = extra;
                assert!(super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
            }
        }
    }
    #[test]
    fn sip_account_edits_are_bounded_and_reject_supplied_passwords() {
        use serde_json::{json, Value};
        let parse = |revision: &str, change: Value| {
            let request = json!({"protocol":2,"id":"sip","command":{"op":"sip_edit_accounts",
                "token":"a".repeat(64),"revision":revision,"change":change}});
            parse_auth_request(&serde_json::to_vec(&request).unwrap()).is_ok()
        };
        let rev = &"1".repeat(32);
        for count in 0..=3 {
            assert!(parse(rev, json!({"action":"set_count","count":count})));
            assert_eq!(
                parse("", json!({"action":"set_count","count":count})),
                count != 0
            );
        }
        for extension in 201..=203 {
            let edit = json!({"action":"reset_password","extension":extension});
            assert!(parse(rev, edit.clone()));
            assert!(!parse("", edit));
        }
        assert!(parse(rev, json!({"action":"reset_all"})));
        assert!(!parse("X", json!({"action":"reset_all"})));
        for bad in [
            json!({"action":"set_count","count":4}),
            json!({"action":"reset_password","extension":200}),
            json!({"action":"reset_password","extension":204}),
            json!({"action":"reset_all","extension":202}),
            json!({"action":"reset_password","extension":201,"password":"bad"}),
        ] {
            assert!(!parse(rev, bad));
        }
    }
    #[test]
    fn sip_lines_are_ordered_bounded_and_never_carry_secrets() {
        use serde_json::{json, Value};
        let command = json!({"protocol":2,"id":"sip","command":{
            "op":"sip_set_lines","token":"a".repeat(64),"revision":"1".repeat(32),
            "lines":[{"extension":201,"label":"客厅","ring":true,"outbound":false},
                     {"extension":202,"label":"","ring":false,"outbound":true}]}});
        let parse = |v: &Value| parse_auth_request(&serde_json::to_vec(v).unwrap()).is_ok();
        assert!(parse(&command));
        for (key, value) in [
            ("label", json!("\n")),
            ("label", json!("a".repeat(13))),
            ("label", json!("\u{202e}spoof")),
            ("extension", json!(201)),
            ("extension", json!(204)),
            ("ring", json!(1)),
            ("outbound", json!("true")),
            ("password", json!("hidden")),
        ] {
            let mut bad = command.clone();
            bad["command"]["lines"][1][key] = value;
            assert!(!parse(&bad));
        }
        for (key, value) in [
            ("token", json!("bad")),
            ("revision", json!("Z".repeat(32))),
            ("lines", json!([])),
            ("lines", json!(null)),
        ] {
            let mut bad = command.clone();
            bad["command"][key] = value;
            assert!(!parse(&bad));
        }
    }

    #[test]
    fn wifi_preference_binds_one_revision_and_does_not_accept_settings() {
        let read = serde_json::json!({"protocol":2,"id":"wifi","command":{"op":"wifi_profiles","token":"a".repeat(64)}});
        let write = serde_json::json!({"protocol":2,"id":"wifi","command":{
            "op":"set_wifi_preference","token":"a".repeat(64),"profile_id":"c".repeat(64),
            "revision":"b".repeat(64),"preference":"preferred"}});
        let parse = |v: &serde_json::Value| {
            super::parse_auth_request(&serde_json::to_vec(v).unwrap()).is_ok()
        };
        assert!(parse(&read) && parse(&write));
        for preference in ["normal", "backup"] {
            let mut v = write.clone();
            v["command"]["preference"] = preference.into();
            assert!(parse(&v));
        }
        for v in [&read, &write] {
            for (key, value) in [
                ("token", serde_json::json!("short")),
                ("profile_id", serde_json::json!("/Settings/1")),
                ("revision", serde_json::json!("F".repeat(64))),
                ("preference", serde_json::json!(999)),
                ("preference", serde_json::json!("disable")),
                ("settings", serde_json::json!({})),
                ("passphrase", serde_json::json!("not-allowed")),
                ("activate", serde_json::json!(true)),
            ] {
                let mut bad = v.clone();
                bad["command"][key] = value;
                assert!(!parse(&bad));
            }
        }
    }
    #[test]
    fn wifi_catalogue_cannot_request_scan_select_devices_or_read_secrets() {
        let valid = serde_json::json!({"protocol":2,"id":"wifi","command":{"op":"wifi_networks","token":"a".repeat(64)}});
        assert!(super::parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (key, value) in [
            ("token", serde_json::json!("short")),
            ("scan", serde_json::json!(true)),
            ("device", serde_json::json!("/foreign/1")),
            ("secrets", serde_json::json!(true)),
        ] {
            let mut bad = valid.clone();
            bad["command"][key] = value;
            assert!(super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
    }
    #[test]
    fn checked_legacy_management_requires_explicit_finite_binding_expectations() {
        let valid = serde_json::json!({"protocol":2,"id":"nas-checked","command":{
            "op":"bind_legacy_checked","token":"a".repeat(64),"core_id":"nas-1", "public_key":vec![2;32],
            "expected_generation":1,"scopes":["status.read"],"expected_binding":{"state":"absent"}}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        let mut present = valid.clone();
        present["command"]["expected_binding"] =
            serde_json::json!({"state":"present","binding_epoch":"b".repeat(64)});
        assert!(parse_auth_request(&serde_json::to_vec(&present).unwrap()).is_ok());
        for expected in [
            serde_json::Value::Null,
            serde_json::json!({"state":"any"}),
            serde_json::json!({"state":"absent","binding_epoch":"b".repeat(64)}),
            serde_json::json!({"state":"present","binding_epoch":"B".repeat(64)}),
            serde_json::json!({"state":"present","binding_epoch":"short"}),
        ] {
            let mut bad = valid.clone();
            bad["command"]["expected_binding"] = expected;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        let mut missing = valid;
        missing["command"]
            .as_object_mut()
            .unwrap()
            .remove("expected_binding");
        assert!(parse_auth_request(&serde_json::to_vec(&missing).unwrap()).is_err());
        for epoch in ["b".repeat(64), "bad".into(), "B".repeat(64)] {
            let command = serde_json::json!({"protocol":2,"id":"revoke","command":{"op":"revoke_legacy_checked","token":"a".repeat(64),"core_id":"nas-1","expected_binding_epoch":epoch}});
            assert_eq!(
                parse_auth_request(&serde_json::to_vec(&command).unwrap()).is_ok(),
                epoch == "b".repeat(64)
            );
        }
    }
    #[test]
    fn legacy_binding_status_is_a_bounded_read_without_write_parameters() {
        let valid = serde_json::json!({"protocol":2,"id":"binding-query","command":{
            "op":"legacy_binding_status","token":"a".repeat(64),"core_id":"nas-approved_1"}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (field, value) in [
            ("token", serde_json::json!("short")),
            ("core_id", serde_json::json!("")),
            ("core_id", serde_json::json!("a".repeat(129))),
            ("core_id", serde_json::json!("../aliases")),
            ("core_id", serde_json::json!("nas\nother")),
            ("public_key", serde_json::json!(vec![0; 32])),
            ("scopes", serde_json::json!(["sms.send"])),
            ("owner", serde_json::json!(true)),
            ("bind_if_missing", serde_json::json!(true)),
        ] {
            let mut bad = valid.clone();
            bad["command"][field] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
    }
    #[test]
    fn call_number_lookup_rejects_ambiguous_batches() {
        use serde_json::json;
        let id = "11111111-1111-4111-8111-111111111111";
        let row = json!({"id": id, "line":1});
        let parses = |records: serde_json::Value| {
            let data = json!({"protocol":2,"id":"numbers","command":{
                "op":"call_numbers","token":"a".repeat(64),"db_epoch":id,"records":records}});
            super::parse_auth_request(&serde_json::to_vec(&data).unwrap()).is_ok()
        };
        assert!(parses(json!([row])));
        assert!(!parses(json!([])));
        assert!(!parses(json!([row, row])));
        assert!(!parses(json!([{"id":id,"line":0}])));
        assert!(!parses(json!([{"id":id,"line":1,"hidden":true}])));
        let mut batch: Vec<_> = (0..16)
            .map(|i| json!({"id":format!("11111111-1111-4111-8111-{i:012}"),"line":1}))
            .collect();
        assert!(parses(json!(batch)));
        batch.push(row);
        assert!(!parses(json!(batch)));
    }

    #[test]
    fn sms_search_bounds_and_pairs_cursors_without_accepting_private_identifiers() {
        use serde_json::json;
        let valid = json!({"protocol":2,"id":"search","command":{
            "op":"sms_search","token":"b".repeat(64),"query":{"term":"还款🚀".repeat(21),"field":"any"}
        }});
        let parses = |v: &serde_json::Value| {
            super::parse_auth_request(&serde_json::to_vec(v).unwrap()).is_ok()
        };
        assert!(parses(&valid));
        let cursor = json!({"seq":"9","db_epoch":"11111111-1111-4111-8111-111111111111"});
        let mut next = valid.clone();
        next["command"]["query"]["before"] = cursor.clone();
        next["command"]["query"]["visibility_seq"] = json!("0");
        next["command"]["query"]["current_line"] = json!(3);
        assert!(parses(&next));
        for (key, value) in [
            ("term", json!(" ")),
            ("term", json!("a\nb")),
            ("term", json!("界".repeat(65))),
            ("field", json!("all")),
            ("current_line", json!(0)),
            ("current_line", json!(-1)),
            ("before", cursor),
            ("visibility_seq", json!("1")),
            ("sim_fingerprint", json!("a")),
            ("include_deleted", json!(true)),
            ("limit", json!(99)),
            ("pattern", json!(".*")),
        ] {
            let mut bad = valid.clone();
            bad["command"]["query"][key] = value;
            assert!(!parses(&bad));
        }
        for seq in ["0", "01", "-1", "9223372036854775808"] {
            let mut bad = next.clone();
            bad["command"]["query"]["before"]["seq"] = json!(seq);
            assert!(!parses(&bad));
        }
        next["command"]["token"] = json!("Z".repeat(64));
        assert!(!parses(&next));
    }
    #[test]
    fn sim_records_reject_raw_paths_actions_and_weak_revisions() {
        use serde_json::json;
        let request = json!({"action":"edit","index":2,"number":"+12345","revision":"e".repeat(64),"text":"Testing"});
        let valid = |value| {
            super::parse_auth_request(&serde_json::to_vec(&json!({"protocol":2,"id":"sim","command":{"op":"sim_records","line":7,"token":"b".repeat(64),"contacts":true,"request":value}})).unwrap()).is_ok()
        };
        assert!(valid(request.clone()));
        for (k, v) in [
            ("index", json!(0)),
            ("index", json!(255)),
            ("number", json!("1;2")),
            ("text", json!("A\nB")),
            ("revision", json!("old")),
            ("action", json!("send")),
            ("path", json!("path")),
        ] {
            let mut bad = request.clone();
            bad[k] = v;
            assert!(!valid(bad));
        }
    }
    #[test]
    fn sms_management_is_bounded_and_cannot_override_owner_or_modem_actions() {
        for op in ["delete_sms", "restore_sms", "deleted_sms_detail"] {
            let valid = serde_json::json!({"protocol":2,"id":"trash","command":{"op":op,"token":"a".repeat(64),"sms_id":"11111111-1111-4111-8111-111111111111"}});
            assert!(super::parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
            for (key, value) in [
                ("token", serde_json::json!("short")),
                ("sms_id", serde_json::json!("../path")),
                ("owner", serde_json::json!(true)),
                ("delete_from_sim", serde_json::json!(true)),
            ] {
                let mut bad = valid.clone();
                bad["command"][key] = value;
                assert!(super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
            }
        }
        for limit in [0, 33] {
            let bad = serde_json::json!({"protocol":2,"id":"trash","command":{"op":"deleted_inbox","token":"a".repeat(64),"after":null,"limit":limit}});
            assert!(super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
    }
    #[test]
    fn recent_lists_are_bounded_and_refuse_extra_controls() {
        for op in ["inbox_recent", "calls_recent"] {
            let good = serde_json::json!({"protocol":2,"id":"recent","command":{"op":op,"token":"a".repeat(64),"before":null,"limit":16}});
            assert!(
                super::parse_auth_request(&serde_json::to_vec(&good).unwrap()).is_ok(),
                "{op}"
            );
            for limit in [0, 33] {
                let bad = serde_json::json!({"protocol":2,"id":"recent","command":{"op":op,"token":"a".repeat(64),"before":null,"limit":limit}});
                assert!(
                    super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err(),
                    "{op} {limit}"
                );
            }
            for bad in [
                serde_json::json!({"protocol":2,"id":"recent","command":{"op":op,"token":"short","before":null,"limit":16}}),
                serde_json::json!({"protocol":2,"id":"recent","command":{"op":op,"token":"a".repeat(64),"before":null,"limit":16,"number":true}}),
                serde_json::json!({"protocol":2,"id":"recent","command":{"op":op,"before":null,"limit":16}}),
            ] {
                assert!(
                    super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err(),
                    "{op} {bad}"
                );
            }
        }
    }

    #[test]
    fn airsim_commands_are_bounded_and_owner_ones_need_a_token() {
        let token = "a".repeat(64);
        let wrap = |command: serde_json::Value| {
            super::parse_auth_request(
                &serde_json::to_vec(
                    &serde_json::json!({"protocol":2,"id":"airsim","command":command}),
                )
                .unwrap(),
            )
        };
        let control = |patch: &dyn Fn(&mut serde_json::Value)| {
            let mut v = serde_json::json!({"op":"airsim_control","method":"GET","target":"/v1/health",
                "version":"1","timestamp":"1793600000","nonce":"nonce-abc","signature":"sig","body":"","peer":"192.168.1.20"});
            patch(&mut v);
            wrap(v)
        };
        assert!(control(&|_| {}).is_ok());
        assert!(control(&|v| v["version"] = serde_json::Value::Null).is_ok());
        assert!(control(&|v| v["method"] = "DELETE".into()).is_err());
        assert!(control(&|v| v["target"] = "v1/health".into()).is_err());
        assert!(control(&|v| v["target"] = "/a b".into()).is_err());
        assert!(control(&|v| v["target"] = format!("/{}", "a".repeat(512)).into()).is_err());
        assert!(control(&|v| v["peer"] = "not-an-address".into()).is_err());
        assert!(control(&|v| v["nonce"] = "a b".into()).is_err());
        assert!(control(&|v| v["signature"] = "s".repeat(257).into()).is_err());
        assert!(control(&|v| v["body"] = "x".repeat(super::AIRSIM_MAX_BODY + 1).into()).is_err());
        assert!(control(&|v| v["token"] = "a".repeat(64).into()).is_err());
        assert!(wrap(serde_json::json!({"op":"airsim_pairing","method":"POST","target":"/pair/v1/claim","body":"{}","peer":"fe80::1"})).is_ok());
        assert!(wrap(serde_json::json!({"op":"airsim_poll","ticket":"0".repeat(32)})).is_ok());
        assert!(wrap(serde_json::json!({"op":"airsim_poll","ticket":"zz"})).is_err());
        for op in [
            "airsim_status",
            "airsim_open_pairing",
            "airsim_close_pairing",
        ] {
            assert!(
                wrap(serde_json::json!({"op":op,"token":token})).is_ok(),
                "{op}"
            );
            assert!(
                wrap(serde_json::json!({"op":op,"token":"short"})).is_err(),
                "{op}"
            );
            assert!(wrap(serde_json::json!({"op":op})).is_err(), "{op}");
        }
        for rate in [8000, 16000] {
            assert!(wrap(serde_json::json!({"op":"airsim_configure","token":token,"enabled":true,"pcm_rate":rate})).is_ok());
        }
        assert!(wrap(serde_json::json!({"op":"airsim_configure","token":token,"enabled":true,"pcm_rate":44100})).is_err());
        assert!(wrap(
            serde_json::json!({"op":"airsim_revoke","token":token,"pairing_id":"0".repeat(24)})
        )
        .is_ok());
        assert!(
            wrap(serde_json::json!({"op":"airsim_revoke","token":token,"pairing_id":"../x"}))
                .is_err()
        );
    }

    #[test]
    fn indicator_commands_refuse_paths_extra_controls_and_missing_authority() {
        for command in [
            serde_json::json!({"op":"configuration_indicator","token":"a".repeat(64),"view_id":"11111111-1111-4111-8111-111111111111","active":true}),
            serde_json::json!({"op":"notification_read","token":"a".repeat(64),"entity":"sms","record_id":"11111111-1111-4111-8111-111111111111"}),
        ] {
            let valid = serde_json::json!({"protocol":2,"id":"indicator","command":command});
            assert!(super::parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
            for (field, value) in [
                ("path", serde_json::json!("/sys/class/leds/red:")),
                ("token", serde_json::json!("short")),
                ("color", serde_json::json!("red")),
            ] {
                let mut bad = valid.clone();
                bad["command"][field] = value;
                assert!(super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
            }
        }
        let bad = serde_json::json!({"protocol":2,"id":"indicator","command":{"op":"notification_read","token":"a".repeat(64),"entity":"principals","record_id":"11111111-1111-4111-8111-111111111111"}});
        assert!(super::parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    use super::*;
    #[test]
    fn wifi_request_is_bounded_read_only_and_has_no_replay_credentials() {
        let valid = serde_json::json!({"protocol":2,"id":"receipt","command":{"op":"wifi_request","token":"a".repeat(64),"idempotency_key":"once"}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (k, v) in [
            ("idempotency_key", serde_json::json!("")),
            ("idempotency_key", serde_json::json!("x".repeat(129))),
            ("token", serde_json::json!("short")),
            ("ssid", serde_json::json!("secret")),
            ("confirm", serde_json::json!(true)),
            ("path", serde_json::json!("/tmp/other")),
        ] {
            let mut bad = valid.clone();
            bad["command"][k] = v;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
    }
    #[test]
    fn hidden_wifi_is_explicit_bounded_and_does_not_change_legacy_commands() {
        for op in ["wifi_begin", "wifi_begin_hidden"] {
            let valid = serde_json::json!({"protocol":2,"id":"usb-hidden","command":{"op":op,"token":"a".repeat(64),"idempotency_key":"once","ssid":"合成USB网络","passphrase":"synthetic-pass"}});
            let parsed = parse_auth_request(&serde_json::to_vec(&valid).unwrap()).unwrap();
            assert_eq!(
                matches!(parsed.command, AuthCommand::WifiBeginHidden { .. }),
                op == "wifi_begin_hidden"
            );
            let encoded = serde_json::to_value(&parsed).unwrap();
            assert_eq!(encoded["command"]["op"], op);
            assert!(encoded["command"].get("hidden").is_none());
            for (field, value) in [
                ("ssid", serde_json::json!("")),
                ("ssid", serde_json::json!("中".repeat(11))),
                ("ssid", serde_json::json!("bad\u{0}ssid")),
                ("passphrase", serde_json::json!("short")),
                ("idempotency_key", serde_json::json!("bad\nkey")),
                ("token", serde_json::json!("short")),
                ("hidden", serde_json::json!(true)),
                ("interface", serde_json::json!("wwan0")),
                ("mode", serde_json::json!("ap")),
                ("path", serde_json::json!("/tmp/arbitrary")),
                ("timeout", serde_json::json!(3600)),
            ] {
                let mut bad = valid.clone();
                bad["command"][field] = value;
                assert!(
                    parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err(),
                    "{op}: {field}"
                );
            }
        }
    }
    #[test]
    fn wifi_provisioning_bounds_credentials_and_rejects_network_overrides() {
        let valid = serde_json::json!({"protocol":2,"id":"wifi","command":{"op":"wifi_begin","token":"a".repeat(64),"idempotency_key":"once","ssid":"synthetic","passphrase":"synthetic-pass"}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (field, value) in [
            ("ssid", serde_json::json!("中".repeat(11))),
            ("ssid", serde_json::json!("nul\u{0}ssid")),
            ("passphrase", serde_json::json!("short")),
            ("passphrase", serde_json::json!("x".repeat(64))),
            ("type", serde_json::json!("gsm")),
            ("mode", serde_json::json!("ap")),
            ("interface", serde_json::json!("wwan0")),
            ("timeout", serde_json::json!(0)),
        ] {
            let mut request = valid.clone();
            request["command"][field] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&request).unwrap()).is_err());
        }
        assert!(wifi_credentials_valid(
            "中".repeat(10).as_str(),
            &"A".repeat(64)
        ));
    }
    #[test]
    fn history_commands_reject_remote_identity_overrides_and_unbounded_queries() {
        let valid = serde_json::json!({"protocol":2,"id":"history","command":{"op":"history_page","token":"a".repeat(64),"source":"b".repeat(64),"entity":"sms","after":null,"limit":16}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (field, value) in [
            ("limit", serde_json::json!(17)),
            ("source", serde_json::json!("../private")),
            ("entity", serde_json::json!("principals")),
            ("legacy_user", serde_json::json!("injected")),
            ("public_key", serde_json::json!(vec![0; 32])),
        ] {
            let mut v = valid.clone();
            v["command"][field] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&v).unwrap()).is_err());
        }
        let grant = serde_json::json!({"protocol":2,"id":"grant","command":{"op":"grant_history","token":"a".repeat(64),"public_key":vec![7;32],"expected_generation":1,"source":"b".repeat(64),"legacy_user":"legacy_user_a","entities":["sms"]}});
        assert!(parse_auth_request(&serde_json::to_vec(&grant).unwrap()).is_ok());
        for (field, value) in [
            ("expected_generation", serde_json::json!(0)),
            ("legacy_user", serde_json::json!("nul\u{0}user")),
            ("kind", serde_json::json!("owner")),
            ("entities", serde_json::json!([])),
        ] {
            let mut v = grant.clone();
            v["command"][field] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&v).unwrap()).is_err());
        }
    }
    #[test]
    fn outgoing_requests_reject_identity_injection_and_invalid_private_payloads() {
        let command = serde_json::json!({"op":"prepare_sms","token":"a".repeat(64),"line_epoch":2,"idempotency_key":"a","recipient":"+12025550123","text":"synthetic"});
        let mut request = serde_json::json!({"protocol":2,"id":"a","command":command});
        assert!(parse_auth_request(&serde_json::to_vec(&request).unwrap()).is_ok());
        request["command"]["client_id"] = "injected".into();
        assert!(parse_auth_request(&serde_json::to_vec(&request).unwrap()).is_err());
        request["command"]
            .as_object_mut()
            .unwrap()
            .remove("client_id");
        for text in [String::new(), "x".repeat(4097), "nul\0text".to_owned()] {
            request["command"]["text"] = text.into();
            assert!(parse_auth_request(&serde_json::to_vec(&request).unwrap()).is_err());
        }
    }
    #[test]
    fn roles_unknown_scopes_bootstrap_and_missing_tokens_fail_closed() {
        for value in [
            r#"{"protocol":2,"id":"a","command":{"op":"identity","role":"owner"}}"#,
            r#"{"protocol":2,"id":"a","command":{"op":"health"}}"#,
            r#"{"protocol":2,"id":"a","command":{"op":"bootstrap_owner"}}"#,
            r#"{"protocol":1,"id":"a","command":{"op":"identity"}}"#,
        ] {
            assert!(parse_auth_request(value.as_bytes()).is_err());
        }
        let key = vec![0; 32];
        let invalid = serde_json::json!({"protocol":2,"id":"a","command":{"op":"pair_challenge","public_key":key,"kind":"nas","scopes":["everything"]}});
        assert!(parse_auth_request(&serde_json::to_vec(&invalid).unwrap()).is_err());
    }
    #[test]
    fn continuation_requires_bound_bearer_nonce_and_exact_signature_shape() {
        let valid = serde_json::json!({"protocol":2,"id":"renew","command":{"op":"renew_session","token":"a".repeat(64),"challenge_id":"b".repeat(64),"signature":vec![0;64]}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (key, value) in [
            ("token", serde_json::json!("x".repeat(64))),
            ("challenge_id", serde_json::json!("x".repeat(64))),
            ("signature", serde_json::json!(vec![0; 63])),
            ("authenticated", serde_json::json!(0)),
        ] {
            let mut v = valid.clone();
            v["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&v).unwrap()).is_err());
        }
    }
    #[test]
    fn gnss_status_only_accepts_a_token() {
        let request = serde_json::json!({
            "protocol":2,"id":"gd","command":{"op":"gnss_status","token":"a".repeat(64)}
        });
        let parse =
            |value: &serde_json::Value| parse_auth_request(&serde_json::to_vec(value).unwrap());
        assert!(matches!(
            parse(&request).unwrap().command,
            AuthCommand::GnssStatus { .. }
        ));
        for (key, value) in [
            ("token", serde_json::json!("")),
            ("enabled", serde_json::json!(true)),
            ("path", serde_json::json!("modem")),
        ] {
            let mut invalid = request.clone();
            invalid["command"][key] = value;
            assert!(parse(&invalid).is_err());
        }
    }

    #[test]
    fn network_settings_reject_paths_invalid_limits_and_missing_authority() {
        let valid = serde_json::json!({"protocol":2,"id":"network","command":{"op":"set_network_policy","token":"a".repeat(64),"request_id":"11111111-1111-4111-8111-111111111111","enabled":true,"limit_bytes":1000000,"reset_day":31}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (key, value) in [
            ("token", serde_json::json!("")),
            ("request_id", serde_json::json!("../policy")),
            ("limit_bytes", serde_json::json!(0)),
            ("reset_day", serde_json::json!(32)),
            ("path", serde_json::json!("/etc/passwd")),
            ("operator", serde_json::json!("injected")),
        ] {
            let mut v = valid.clone();
            v["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&v).unwrap()).is_err());
        }
        assert!(parse_auth_request(
            br#"{"protocol":2,"id":"n","command":{"op":"network_diagnostics"}}"#
        )
        .is_err());
    }

    #[test]
    fn ap_station_commands_bind_canonical_ids_and_cannot_supply_root_authority() {
        let valid = serde_json::json!({"protocol":2,"id":"ap-station","command":{"op":"setup_ap_wifi_begin","token":"a".repeat(64),"operation_id":"11111111-1111-4111-8111-111111111111","trial_id":"22222222-2222-4222-8222-222222222222","ssid":"synthetic","passphrase":"synthetic-password"}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (key, value) in [
            ("operation_id", serde_json::json!("../pending")),
            ("trial_id", serde_json::json!("not-a-uuid")),
            ("ssid", serde_json::json!("中".repeat(11))),
            ("passphrase", serde_json::json!("short")),
            ("token", serde_json::json!("")),
            ("owner_generation", serde_json::json!(1)),
            ("interface", serde_json::json!("wwan0")),
            ("settings", serde_json::json!({"apn":"injected"})),
            ("path", serde_json::json!("/etc/passwd")),
        ] {
            let mut bad = valid.clone();
            bad["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        for op in ["setup_ap_wifi_status", "setup_ap_wifi_cancel"] {
            let mut c = valid.clone();
            c["command"].as_object_mut().unwrap().remove("ssid");
            c["command"].as_object_mut().unwrap().remove("passphrase");
            c["command"]["op"] = op.into();
            assert!(parse_auth_request(&serde_json::to_vec(&c).unwrap()).is_ok());
            c["command"]["trial_id"] = "../other".into();
            assert!(parse_auth_request(&serde_json::to_vec(&c).unwrap()).is_err());
        }
    }

    #[test]
    fn ap_rescan_commands_are_owner_token_and_canonical_ids_only() {
        for op in [
            "setup_ap_scan_begin",
            "setup_ap_scan_status",
            "setup_ap_scan_cancel",
        ] {
            let good = serde_json::json!({"protocol":2,"id":"scan","command":{"op":op,"token":"a".repeat(64),
                "operation_id":"11111111-1111-4111-8111-111111111111","scan_id":"22222222-2222-4222-8222-222222222222"}});
            assert!(parse_auth_request(&serde_json::to_vec(&good).unwrap()).is_ok());
            for (key, value) in [
                ("scan_id", serde_json::json!("../scan")),
                ("operation_id", serde_json::json!("wrong")),
                ("token", serde_json::json!("")),
                ("binding", serde_json::json!({})),
                ("interface", serde_json::json!("wlan0")),
                ("ssid", serde_json::json!("synthetic")),
                ("deadline_uptime_ms", serde_json::json!(1)),
            ] {
                let mut bad = good.clone();
                bad["command"][key] = value;
                assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
            }
        }
    }
    #[test]
    fn ap_confirmation_and_status_reject_credential_changes_and_authority_injection() {
        let valid = serde_json::json!({"protocol":2,"id":"confirm","command":{"op":"setup_ap_wifi_confirm","token":"a".repeat(64),"operation_id":"11111111-1111-4111-8111-111111111111","trial_id":"22222222-2222-4222-8222-222222222222","commit_id":"33333333-3333-4333-8333-333333333333","ssid":"synthetic","passphrase":"synthetic-password"}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (key, value) in [
            ("commit_id", serde_json::json!("../else")),
            ("trial_id", serde_json::json!("short")),
            ("passphrase", serde_json::json!("weak")),
            ("owner_generation", serde_json::json!(1)),
            ("settings", serde_json::json!({})),
            ("path", serde_json::json!("/etc/profile")),
        ] {
            let mut bad = valid.clone();
            bad["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        let mut status = valid;
        status["command"]["op"] = "setup_ap_wifi_commit_status".into();
        for key in ["trial_id", "ssid", "passphrase"] {
            status["command"].as_object_mut().unwrap().remove(key);
        }
        assert!(parse_auth_request(&serde_json::to_vec(&status).unwrap()).is_ok());
        status["command"]["commit_id"] = "../no".into();
        assert!(parse_auth_request(&serde_json::to_vec(&status).unwrap()).is_err());
    }
    #[test]
    fn open_setup_claim_has_no_code_or_token_and_rejects_malformed_finish() {
        let challenge = serde_json::json!({"protocol":2,"id":"open","command":{"op":"setup_open_challenge","public_key":vec![1;32]}});
        assert!(parse_auth_request(&serde_json::to_vec(&challenge).unwrap()).is_ok());
        let mut bad = challenge.clone();
        bad["command"]["setup_code"] = "0".repeat(64).into();
        assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        let good = serde_json::json!({"protocol":2,"id":"open","command":{"op":"setup_open_finish","challenge_id":"a".repeat(64),"signature":vec![0;64]}});
        assert!(parse_auth_request(&serde_json::to_vec(&good).unwrap()).is_ok());
        for (key, value) in [
            ("challenge_id", serde_json::json!("A".repeat(64))),
            ("challenge_id", serde_json::json!("../x")),
            ("signature", serde_json::json!(vec![0; 63])),
        ] {
            let mut bad = good.clone();
            bad["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
    }
    #[test]
    fn ap_read_only_lookup_rejects_paths_uppercase_and_extra_fields() {
        let good = serde_json::json!({"protocol":2,"id":"lookup","command":{"op":"setup_ap_operation_status","token":"a".repeat(64),"request_key_sha256":"b".repeat(64)}});
        assert!(parse_auth_request(&serde_json::to_vec(&good).unwrap()).is_ok());
        for v in ["../pending".to_owned(), "B".repeat(64), "a".repeat(63)] {
            let mut bad = good.clone();
            bad["command"]["request_key_sha256"] = v.into();
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        let mut bad = good;
        bad["command"]["path"] = "/etc/profile".into();
        assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
    }
    #[test]
    fn historical_forwarding_commands_reject_unsafe_identifiers_generations_and_authority_overrides(
    ) {
        let valid = serde_json::json!({"protocol":2,"id":"history","command":{"op":"forwarding_history_prepare","token":"a".repeat(64),"expected_generation":1,"request_id":"11111111-1111-4111-8111-111111111111","range":{"after":null,"limit":16,"targets":["22222222-2222-4222-8222-222222222222"]}}});
        assert!(parse_auth_request(&serde_json::to_vec(&valid).unwrap()).is_ok());
        for (key, value) in [
            ("request_id", serde_json::json!("../outbox")),
            ("expected_generation", serde_json::json!(0)),
            ("owner_generation", serde_json::json!(1)),
            ("path", serde_json::json!("/run/worker")),
        ] {
            let mut bad = valid.clone();
            bad["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&bad).unwrap()).is_err());
        }
        let mut commit = valid.clone();
        commit["command"]["op"] = "forwarding_history_commit".into();
        commit["command"].as_object_mut().unwrap().remove("range");
        assert!(parse_auth_request(&serde_json::to_vec(&commit).unwrap()).is_err());
        commit["command"]["accept_full_text"] = false.into();
        assert!(parse_auth_request(&serde_json::to_vec(&commit).unwrap()).is_err());
        commit["command"]["confirmation_id"] = "33333333-3333-4333-8333-333333333333".into();
        assert!(parse_auth_request(&serde_json::to_vec(&commit).unwrap()).is_ok());
        for op in ["forwarding_history_cancel", "forwarding_history_request"] {
            let mut command = commit.clone();
            command["command"]["op"] = op.into();
            command["command"]
                .as_object_mut()
                .unwrap()
                .remove("expected_generation");
            command["command"]
                .as_object_mut()
                .unwrap()
                .remove("accept_full_text");
            if op == "forwarding_history_request" {
                command["command"]
                    .as_object_mut()
                    .unwrap()
                    .remove("confirmation_id");
            }
            assert!(parse_auth_request(&serde_json::to_vec(&command).unwrap()).is_ok());
        }
        let mut archive = commit;
        archive["command"]["op"] = "forwarding_history_archive".into();
        archive["command"]
            .as_object_mut()
            .unwrap()
            .remove("accept_full_text");
        assert!(parse_auth_request(&serde_json::to_vec(&archive).unwrap()).is_ok());
    }
}

#[cfg(test)]
mod nkn_candidate_tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn participation_requires_disclosure_and_exact_context_without_paths_or_keys() {
        let original = json!({"protocol":2,"id":"consent","command":{"op":"usage_participation_set","token":"a".repeat(64),"enabled":true,"disclosure_version":1,"expected_generation":"0","expected_core_instance":"b".repeat(64),"request_id":"11111111-1111-4111-8111-111111111111"}});
        assert!(parse_auth_request(&serde_json::to_vec(&original).unwrap()).is_ok());
        for (key, value) in [
            ("disclosure_version", json!(null)),
            ("disclosure_version", json!(2)),
            ("enabled", json!(false)),
            ("expected_generation", json!(0)),
            ("expected_generation", json!("00")),
            ("expected_core_instance", json!("other")),
            ("seed", json!("private")),
            ("directory", json!("/tmp/other")),
            ("request_id", json!("not-an-id")),
        ] {
            let mut changed = original.clone();
            changed["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&changed).unwrap()).is_err());
        }
        let mut off = original;
        off["command"]["enabled"] = false.into();
        off["command"]["disclosure_version"] = serde_json::Value::Null;
        assert!(parse_auth_request(&serde_json::to_vec(&off).unwrap()).is_ok());
    }
    #[test]
    fn usage_query_accepts_only_fixed_windows_without_endpoint_or_key_fields() {
        let original = json!({"protocol":2,"id":"usage","command":{"op":"usage_stats_query","token":"a".repeat(64),"window":"24h"}});
        for window in ["24h", "30d", "90d"] {
            let mut value = original.clone();
            value["command"]["window"] = json!(window);
            assert!(parse_auth_request(&serde_json::to_vec(&value).unwrap()).is_ok());
        }
        for (key, value) in [
            ("window", json!("1h")),
            ("window", json!(24)),
            ("token", json!("missing")),
            ("url", json!("https://example.com")),
            ("topic", json!("other-app")),
            ("seed", json!([1, 2, 3])),
            ("enabled", json!(true)),
        ] {
            let mut changed = original.clone();
            changed["command"][key] = value;
            assert!(parse_auth_request(&serde_json::to_vec(&changed).unwrap()).is_err());
        }
    }
    #[test]
    fn nkn_control_has_finite_reference_and_exact_context_cas_without_root_claims() {
        let value = json!({"protocol":2,"id":"nkn","command":{"op":"set_nkn_enabled","token":"a".repeat(64),"owner":"remote","enabled":true,"expected_revision":"0","expected_core_instance":"b".repeat(64),"request_id":"11111111-1111-4111-8111-111111111111"}});
        assert!(parse_auth_request(&serde_json::to_vec(&value).unwrap()).is_ok());
        for (key, v) in [
            ("owner", json!("root")),
            ("owner", json!("arbitrary_service")),
            ("expected_revision", json!(0)),
            ("expected_revision", json!("00")),
            ("expected_revision", json!("18446744073709551616")),
            ("expected_core_instance", json!("claimed-current-core")),
            ("enabled", json!(1)),
            ("request_id", json!("../chosen")),
            ("root", json!(true)),
            ("pid", json!(123)),
        ] {
            let mut changed = value.clone();
            changed["command"][key] = v;
            assert!(parse_auth_request(&serde_json::to_vec(&changed).unwrap()).is_err());
        }
    }
}
