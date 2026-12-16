// SPDX-License-Identifier: AGPL-3.0-only
use crate::{Error, Result};
use rustsimhub_domain::{InboxCursor, LineEpoch};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use uuid::Uuid;
use zeroize::Zeroizing;

pub const MAX_TARGETS: usize = 8;
pub const MAX_RULES: usize = 32;
pub const MAX_PENDING: usize = 256;
pub const MAX_RECEIPTS: usize = 4096;

pub(crate) fn uuid(s: &str) -> bool {
    Uuid::parse_str(s).is_ok_and(|v| v.hyphenated().to_string() == s)
}
pub(crate) fn seq(s: &str) -> Result<i64> {
    s.parse::<i64>()
        .ok()
        .filter(|n| *n >= 0 && n.to_string() == s)
        .ok_or(Error::Invalid)
}
pub(crate) fn cursor(c: &InboxCursor, realm: &str) -> Result<i64> {
    if c.db_epoch != realm {
        return Err(Error::Stale);
    }
    seq(&c.seq)
}
fn text(s: &str, maximum: usize) -> bool {
    s.len() <= maximum && !s.contains('\0')
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Binding {
    pub device_key: [u8; 32],
    pub realm: String,
    pub owner_key: [u8; 32],
    pub owner_generation: u64,
}
impl Binding {
    pub fn validate(&self) -> Result<()> {
        if !uuid(&self.realm)
            || self.owner_generation == 0
            || self.device_key == [0; 32]
            || self.owner_key == [0; 32]
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

// Secrets never implement Debug or Clone; Debug on containing types is omitted.
pub struct Secret(Zeroizing<String>);
impl Secret {
    pub fn new(value: String) -> Self {
        Self(Zeroizing::new(value))
    }
    pub fn expose(&self) -> &str {
        &self.0
    }
}
impl Serialize for Secret {
    fn serialize<S: serde::Serializer>(&self, s: S) -> std::result::Result<S::Ok, S::Error> {
        self.expose().serialize(s)
    }
}
impl<'de> Deserialize<'de> for Secret {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        Ok(Self::new(String::deserialize(d)?))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Destination {
    Webhook {
        url: Secret,
        bearer: Option<Secret>,
    },
    Bark {
        server: String,
        key: Secret,
    },
    Telegram {
        bot_token: Secret,
        chat_id: Secret,
    },
    /// 钉钉群机器人；`secret` 为加签密钥（可选）。
    Dingtalk {
        access_token: Secret,
        secret: Option<Secret>,
    },
    /// 企业微信群机器人。
    Wecom {
        key: Secret,
    },
    /// 飞书群机器人；`secret` 为签名校验密钥（可选）。
    Feishu {
        hook: Secret,
        secret: Option<Secret>,
    },
    /// Server酱（sctapi.ftqq.com）。
    Serverchan {
        send_key: Secret,
    },
    Pushplus {
        token: Secret,
    },
    Gotify {
        server: String,
        token: Secret,
    },
    #[cfg(feature = "smtp-production-candidate")]
    Email {
        smtp_host: Secret,
        port: u16,
        tls: crate::smtp_candidate::EmailTls,
        username: Secret,
        password: Secret,
        mail_from: Secret,
        rcpt_to: Secret,
    },
}
/// Provider tokens are placed in URLs, so only an unreserved, bounded alphabet is accepted.
fn token(s: &str, maximum: usize) -> bool {
    !s.is_empty()
        && s.len() <= maximum
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.')
}
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}
fn base64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(bytes)
}
/// 钉钉加签：HMAC-SHA256(key=secret, "timestamp\nsecret")，Base64 后做 URL 编码。
pub(crate) fn dingtalk_sign(secret: &str, timestamp_ms: u128) -> String {
    base64(&hmac_sha256(
        secret.as_bytes(),
        format!("{timestamp_ms}\n{secret}").as_bytes(),
    ))
    .replace('+', "%2B")
    .replace('/', "%2F")
    .replace('=', "%3D")
}
/// 飞书签名：HMAC-SHA256(key="timestamp\nsecret", 空消息)，Base64。
pub(crate) fn feishu_sign(secret: &str, timestamp_s: u64) -> String {
    base64(&hmac_sha256(
        format!("{timestamp_s}\n{secret}").as_bytes(),
        b"",
    ))
}
fn unix_now() -> std::time::Duration {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
}
pub(crate) fn endpoint(url: &str) -> Result<()> {
    if url.len() > 2048
        || url.contains('#')
        || url.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(Error::Invalid);
    }
    let uri: http::Uri = url.parse().map_err(|_| Error::Invalid)?;
    let authority = uri.authority().ok_or(Error::Invalid)?;
    if uri.scheme_str() != Some("https")
        || authority.as_str().contains('@')
        || authority.host().is_empty()
    {
        return Err(Error::Invalid);
    }
    // http::Uri accepts an authority whose port does not fit u16; port_u16()
    // then returns None, which must NOT be mistaken for omitted port 443.
    let suffix = authority
        .as_str()
        .strip_prefix(authority.host())
        .ok_or(Error::Invalid)?;
    if !suffix.is_empty() {
        let port = suffix.strip_prefix(':').ok_or(Error::Invalid)?;
        if port.is_empty()
            || !port.bytes().all(|b| b.is_ascii_digit())
            || port.parse::<u16>().ok().is_none_or(|p| p == 0)
        {
            return Err(Error::Invalid);
        }
    }
    Ok(())
}
impl Destination {
    pub fn validate(&self) -> Result<()> {
        match self {
            #[cfg(feature = "smtp-production-candidate")]
            Self::Email {
                smtp_host,
                port,
                tls: _,
                username,
                password,
                mail_from,
                rcpt_to,
            } => {
                if *port != 465 {
                    return Err(Error::Invalid);
                }
                crate::email::EmailConfig::new(
                    Secret::new(smtp_host.expose().into()),
                    Secret::new(username.expose().into()),
                    Secret::new(password.expose().into()),
                    Secret::new(mail_from.expose().into()),
                    Secret::new(rcpt_to.expose().into()),
                )?;
            }
            Self::Webhook { url, bearer } => {
                endpoint(url.expose())?;
                if bearer.as_ref().is_some_and(|s| {
                    s.expose().is_empty()
                        || s.expose().len() > 2048
                        || !s.expose().bytes().all(|b| (33..=126).contains(&b))
                }) {
                    return Err(Error::Invalid);
                }
            }
            Self::Bark { server, key } => {
                endpoint(server)?;
                let uri: http::Uri = server.parse().map_err(|_| Error::Invalid)?;
                if uri.path() != "/"
                    || uri.query().is_some()
                    || key.expose().is_empty()
                    || !text(key.expose(), 256)
                {
                    return Err(Error::Invalid);
                }
            }
            Self::Dingtalk {
                access_token,
                secret,
            } => {
                if !token(access_token.expose(), 128)
                    || secret.as_ref().is_some_and(|s| !token(s.expose(), 128))
                {
                    return Err(Error::Invalid);
                }
            }
            Self::Feishu { hook, secret } => {
                if !token(hook.expose(), 128)
                    || secret.as_ref().is_some_and(|s| !token(s.expose(), 128))
                {
                    return Err(Error::Invalid);
                }
            }
            Self::Wecom { key: value }
            | Self::Serverchan { send_key: value }
            | Self::Pushplus { token: value } => {
                if !token(value.expose(), 128) {
                    return Err(Error::Invalid);
                }
            }
            Self::Gotify { server, token: t } => {
                endpoint(server)?;
                let uri: http::Uri = server.parse().map_err(|_| Error::Invalid)?;
                if uri.path() != "/" || uri.query().is_some() || !token(t.expose(), 128) {
                    return Err(Error::Invalid);
                }
            }
            Self::Telegram { bot_token, chat_id } => {
                let (number, secret) = bot_token.expose().split_once(':').ok_or(Error::Invalid)?;
                if number.is_empty()
                    || !number.bytes().all(|b| b.is_ascii_digit())
                    || secret.is_empty()
                    || !secret
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
                    || bot_token.expose().len() > 256
                    || chat_id.expose().is_empty()
                    || !text(chat_id.expose(), 128)
                {
                    return Err(Error::Invalid);
                }
            }
        }
        Ok(())
    }
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub id: String,
    pub destination: Destination,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Share {
    Notice,
    MaskedText,
    FullText,
    /// Dedicated, opt-in call event. Never matches an SMS or SMS history.
    MissedCall,
    AnsweredCall,
    RejectedCall,
    OutgoingCall,
}
impl Share {
    pub fn is_call(self) -> bool {
        self.call_title().is_some()
    }
    pub(crate) fn call_title(self) -> Option<&'static str> {
        match self {
            Self::MissedCall => Some("RustSimHub 未接来电"),
            Self::AnsweredCall => Some("RustSimHub 已接来电"),
            Self::RejectedCall => Some("RustSimHub 主动拒接"),
            Self::OutgoingCall => Some("RustSimHub 主动呼叫"),
            Self::Notice | Self::MaskedText | Self::FullText => None,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Rule {
    pub id: String,
    pub targets: Vec<String>,
    pub sender_equals: Option<String>,
    pub body_contains: Option<String>,
    pub line: Option<LineEpoch>,
    pub share: Share,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conditions: Option<crate::RuleConditions>,
}
#[derive(Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Policy {
    pub enabled: bool,
    pub targets: Vec<Target>,
    pub rules: Vec<Rule>,
}
/// Credential-free management response. Even URLs and chat IDs are omitted:
/// webhook query strings and provider destination names can contain secrets.
#[derive(Serialize)]
pub struct PolicyView {
    pub enabled: bool,
    pub targets: Vec<TargetView>,
    pub rules: Vec<Rule>,
}
#[derive(Serialize)]
pub struct TargetView {
    pub id: String,
    pub kind: &'static str,
    pub credentials_redacted: bool,
}
impl Policy {
    pub fn view(&self) -> PolicyView {
        PolicyView {
            enabled: self.enabled,
            targets: self
                .targets
                .iter()
                .map(|t| TargetView {
                    id: t.id.clone(),
                    kind: match t.destination {
                        Destination::Webhook { .. } => "webhook",
                        Destination::Bark { .. } => "bark",
                        Destination::Telegram { .. } => "telegram",
                        Destination::Dingtalk { .. } => "dingtalk",
                        Destination::Wecom { .. } => "wecom",
                        Destination::Feishu { .. } => "feishu",
                        Destination::Serverchan { .. } => "serverchan",
                        Destination::Pushplus { .. } => "pushplus",
                        Destination::Gotify { .. } => "gotify",
                        #[cfg(feature = "smtp-production-candidate")]
                        Destination::Email { .. } => "email",
                    },
                    credentials_redacted: true,
                })
                .collect(),
            rules: self.rules.clone(),
        }
    }
}
impl Policy {
    pub fn validate(&self) -> Result<()> {
        if self.targets.len() > MAX_TARGETS
            || self.rules.len() > MAX_RULES
            || self.enabled && (self.targets.is_empty() || self.rules.is_empty())
        {
            return Err(Error::Invalid);
        }
        let mut ids = HashSet::new();
        for target in &self.targets {
            if !uuid(&target.id) || !ids.insert(target.id.as_str()) {
                return Err(Error::Invalid);
            }
            target.destination.validate()?;
        }
        let mut rules = HashSet::new();
        let mut call_kinds = HashSet::new();
        for rule in &self.rules {
            if rule.share.is_call() && (!rule.call_only() || !call_kinds.insert(rule.share)) {
                return Err(Error::Invalid);
            }
            let mut seen = HashSet::new();
            if !uuid(&rule.id)
                || !rules.insert(&rule.id)
                || rule.targets.is_empty()
                || rule.targets.len() > MAX_TARGETS
                || rule
                    .targets
                    .iter()
                    .any(|id| !ids.contains(id.as_str()) || !seen.insert(id))
                || rule
                    .sender_equals
                    .as_ref()
                    .is_some_and(|s| s.is_empty() || !text(s, 256))
                || rule
                    .body_contains
                    .as_ref()
                    .is_some_and(|s| s.is_empty() || !text(s, 256))
                || rule.line.is_some_and(|l| l.0 == 0 || l.0 > i64::MAX as u64)
                || rule
                    .conditions
                    .as_ref()
                    .is_some_and(|c| c.validate().is_err())
            {
                return Err(Error::Invalid);
            }
        }
        if serde_json::to_vec(self)?.len() > 65536 {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}

// Trusted Core projection of a committed SMS or call. The entry point
// selects the event type; neither an SMS body nor a sender can select it.
pub struct Message {
    pub id: String,
    pub line: LineEpoch,
    pub sender: String,
    pub timestamp: String,
    pub body: String,
    pub duplicate_candidate: bool,
    pub binary: bool,
}
impl Message {
    pub fn validate(&self) -> Result<()> {
        if !uuid(&self.id)
            || self.line.0 == 0
            || self.line.0 > i64::MAX as u64
            || self.sender.len() > 256
            || self.timestamp.len() > 128
            || self.body.len() > 4096
        {
            return Err(Error::Invalid);
        }
        Ok(())
    }
}
impl Rule {
    pub fn extended(&self) -> bool {
        self.conditions.is_some() || self.share == Share::MaskedText || self.share.is_call()
    }
    fn call_only(&self) -> bool {
        self.share.is_call()
            && self.sender_equals.is_none()
            && self.body_contains.is_none()
            && self.line.is_none()
            && self.conditions.is_none()
    }
    pub fn matches(&self, m: &Message) -> bool {
        !self.share.is_call()
            && m.validate().is_ok()
            && !m.binary
            && !m.duplicate_candidate
            && self.sender_equals.as_ref().is_none_or(|s| s == &m.sender)
            && self
                .body_contains
                .as_ref()
                .is_none_or(|s| m.body.contains(s))
            && self.line.is_none_or(|l| l == m.line)
            && self
                .conditions
                .as_ref()
                .is_none_or(|c| c.matches(&m.body, &m.timestamp))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PreparedRequest {
    pub url: Secret,
    pub bearer: Option<Secret>,
    pub body: Secret,
    pub acknowledgement: Acknowledgement,
}
#[cfg(feature = "smtp-production-candidate")]
pub type PreparedDelivery = crate::smtp_candidate::PreparedDeliveryV1;
#[cfg(not(feature = "smtp-production-candidate"))]
pub type PreparedDelivery = PreparedRequest;
pub(crate) fn https_request(request: &PreparedDelivery) -> Option<&PreparedRequest> {
    #[cfg(feature = "smtp-production-candidate")]
    {
        if let PreparedDelivery::Https { request } = request {
            Some(request)
        } else {
            None
        }
    }
    #[cfg(not(feature = "smtp-production-candidate"))]
    {
        Some(request)
    }
}
#[derive(Debug, Clone, Copy, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Acknowledgement {
    Http2xx,
    Bark,
    Telegram,
    /// 钉钉、企业微信：`errcode == 0`。
    ErrcodeZero,
    /// 飞书（`code` 或旧 `StatusCode`）、Server酱：值为 0。
    CodeZero,
}
impl PreparedRequest {
    /// Bounded provider acknowledgement. No retry follows any return value.
    /// false after application bytes were sent means Unknown, NOT safe-to-retry.
    pub fn acknowledged(&self, status: u16, response: &[u8]) -> bool {
        if !(200..300).contains(&status) || response.len() > 8192 {
            return false;
        }
        match self.acknowledgement {
            Acknowledgement::Http2xx => true,
            Acknowledgement::Bark => serde_json::from_slice::<serde_json::Value>(response)
                .is_ok_and(|v| v["code"].as_u64() == Some(200)),
            Acknowledgement::Telegram => {
                serde_json::from_slice::<serde_json::Value>(response).is_ok_and(|v| v["ok"] == true)
            }
            Acknowledgement::ErrcodeZero => serde_json::from_slice::<serde_json::Value>(response)
                .is_ok_and(|v| v["errcode"].as_i64() == Some(0)),
            Acknowledgement::CodeZero => serde_json::from_slice::<serde_json::Value>(response)
                .is_ok_and(|v| {
                    v["code"].as_i64() == Some(0) || v["StatusCode"].as_i64() == Some(0)
                }),
        }
    }
}
pub fn prepare(
    target: &Target,
    rule: &Rule,
    m: &Message,
    delivery_id: &str,
) -> Result<PreparedDelivery> {
    #[cfg(feature = "smtp-production-candidate")]
    {
        prepare_with_date(
            target,
            rule,
            m,
            delivery_id,
            time::OffsetDateTime::now_utc(),
        )
    }
    #[cfg(not(feature = "smtp-production-candidate"))]
    {
        prepare_with_date(target, rule, m, delivery_id)
    }
}
pub(crate) fn prepare_with_date(
    target: &Target,
    rule: &Rule,
    m: &Message,
    delivery_id: &str,
    #[cfg(feature = "smtp-production-candidate")] header_date: time::OffsetDateTime,
) -> Result<PreparedDelivery> {
    if !rule.matches(m) {
        return Err(Error::Invalid);
    }
    prepare_delivery(
        target,
        rule,
        m,
        delivery_id,
        #[cfg(feature = "smtp-production-candidate")]
        header_date,
    )
}

/// Only the committed call stream may use this entry point.
#[cfg(any(target_os = "linux", test))]
pub(crate) fn prepare_call_notification(
    target: &Target,
    rule: &Rule,
    m: &Message,
    delivery_id: &str,
) -> Result<PreparedDelivery> {
    if !rule.call_only() {
        return Err(Error::Invalid);
    }
    prepare_delivery(
        target,
        rule,
        m,
        delivery_id,
        #[cfg(feature = "smtp-production-candidate")]
        time::OffsetDateTime::now_utc(),
    )
}

fn phone_number(sender: &str) -> Option<&str> {
    // Do not turn arbitrary caller-ID strings into links, group mentions or lines.
    let number = sender.trim();
    let digits = number.strip_prefix('+').unwrap_or(number);
    (!digits.is_empty() && digits.len() <= 32 && digits.bytes().all(|b| b.is_ascii_digit()))
        .then_some(number)
}

pub(crate) fn call_body(m: &Message, share: Share) -> Result<String> {
    if !m.body.is_empty() || m.binary || m.duplicate_candidate {
        return Err(Error::Invalid);
    }
    time::OffsetDateTime::parse(&m.timestamp, &time::format_description::well_known::Rfc3339)
        .map_err(|_| Error::Invalid)?;
    Ok(format!(
        "{}：{}\n时间：{}",
        if share == Share::OutgoingCall {
            "所拨号码"
        } else {
            "来电号码"
        },
        phone_number(&m.sender).unwrap_or("未知号码"),
        m.timestamp
    ))
}

fn prepare_delivery(
    target: &Target,
    rule: &Rule,
    m: &Message,
    delivery_id: &str,
    #[cfg(feature = "smtp-production-candidate")] header_date: time::OffsetDateTime,
) -> Result<PreparedDelivery> {
    m.validate()?;
    target.destination.validate()?;
    if !uuid(delivery_id)
        || !uuid(&target.id)
        || !uuid(&rule.id)
        || !rule.targets.contains(&target.id)
    {
        return Err(Error::Invalid);
    }
    #[cfg(feature = "smtp-production-candidate")]
    if matches!(target.destination, Destination::Email { .. }) {
        return crate::smtp_candidate::prepare_email(
            &target.destination,
            m,
            rule.share,
            delivery_id,
            header_date,
        );
    }
    let title = rule.share.call_title().unwrap_or(TITLE);
    let safe_body = match rule.share {
        Share::MissedCall | Share::AnsweredCall | Share::RejectedCall | Share::OutgoingCall => {
            call_body(m, rule.share)?
        }
        Share::FullText => m.body.clone(),
        Share::MaskedText => crate::masked_text(&m.body),
        Share::Notice => "收到一条新短信，请在 RustSimHub 查看。".into(),
    };
    let content = match rule.share {
        Share::FullText => format!("{}\n{}\n{}", m.sender, m.timestamp, safe_body),
        _ => safe_body.clone(),
    };
    let (url, bearer, body, ack) = match &target.destination {
        #[cfg(feature = "smtp-production-candidate")]
        Destination::Email { .. } => return Err(Error::Invalid),
        Destination::Webhook { url, bearer } => {
            let mut value = if rule.share.is_call() {
                serde_json::json!({"format":1,"event":rule.share,"delivery_id":delivery_id,
                    "call_id":m.id,"line":m.line,"number":phone_number(&m.sender),"timestamp":m.timestamp})
            } else {
                serde_json::json!({"format":1,"event":"sms_received","delivery_id":delivery_id,"message_id":m.id,"line":m.line,"notice":"new_sms"})
            };
            if rule.share == Share::FullText {
                value["sender"] = m.sender.clone().into();
                value["timestamp"] = m.timestamp.clone().into();
                value["text"] = m.body.clone().into();
            } else if rule.share == Share::MaskedText {
                value["text"] = safe_body.clone().into();
                value["redacted"] = true.into();
            }
            (
                url.expose().to_string(),
                bearer.as_ref().map(|v| Secret::new(v.expose().to_string())),
                value,
                Acknowledgement::Http2xx,
            )
        }
        Destination::Bark { server, key } => (
            format!("{}/push", server.trim_end_matches('/')),
            None,
            serde_json::json!({"device_key":key.expose(),"title":title,"body":content,"group":"RustSimHub"}),
            Acknowledgement::Bark,
        ),
        Destination::Telegram { bot_token, chat_id } => {
            // Telegram accepts at most 4096 text characters. Preserve the
            // complete bounded body rather than truncating it or retrying a
            // split message; omit the metadata prefix only when it won't fit.
            // Telegram's text field is also its title.
            let telegram;
            let content = if rule.share.is_call() {
                telegram = format!("{title}\n{content}");
                telegram.as_str()
            } else if content.encode_utf16().count() > 4096 {
                safe_body.as_str()
            } else {
                content.as_str()
            };
            (
                format!(
                    "https://api.telegram.org/bot{}/sendMessage",
                    bot_token.expose()
                ),
                None,
                serde_json::json!({"chat_id":chat_id.expose(),"text":content,"link_preview_options":{"is_disabled":true}}),
                Acknowledgement::Telegram,
            )
        }
        Destination::Dingtalk {
            access_token,
            secret,
        } => {
            let mut url = format!(
                "https://oapi.dingtalk.com/robot/send?access_token={}",
                access_token.expose()
            );
            if let Some(secret) = secret {
                let now = unix_now().as_millis();
                url.push_str(&format!(
                    "&timestamp={now}&sign={}",
                    dingtalk_sign(secret.expose(), now)
                ));
            }
            (
                url,
                None,
                serde_json::json!({"msgtype":"text","text":{"content":format!("{title}\n{content}")}}),
                Acknowledgement::ErrcodeZero,
            )
        }
        Destination::Wecom { key } => (
            format!(
                "https://qyapi.weixin.qq.com/cgi-bin/webhook/send?key={}",
                key.expose()
            ),
            None,
            serde_json::json!({"msgtype":"text","text":{"content":format!("{title}\n{content}")}}),
            Acknowledgement::ErrcodeZero,
        ),
        Destination::Feishu { hook, secret } => {
            let mut value = serde_json::json!({"msg_type":"text","content":{"text":format!("{title}\n{content}")}});
            if let Some(secret) = secret {
                let now = unix_now().as_secs();
                value["timestamp"] = now.to_string().into();
                value["sign"] = feishu_sign(secret.expose(), now).into();
            }
            (
                format!(
                    "https://open.feishu.cn/open-apis/bot/v2/hook/{}",
                    hook.expose()
                ),
                None,
                value,
                Acknowledgement::CodeZero,
            )
        }
        Destination::Serverchan { send_key } => (
            format!("https://sctapi.ftqq.com/{}.send", send_key.expose()),
            None,
            serde_json::json!({"title":title,"desp":content}),
            Acknowledgement::CodeZero,
        ),
        Destination::Pushplus { token } => (
            "https://www.pushplus.plus/send".to_string(),
            None,
            serde_json::json!({"token":token.expose(),"title":title,"content":content,"template":"txt"}),
            // PushPlus 与 Bark 相同：JSON `code == 200`。
            Acknowledgement::Bark,
        ),
        Destination::Gotify { server, token } => (
            format!(
                "{}/message?token={}",
                server.trim_end_matches('/'),
                token.expose()
            ),
            None,
            serde_json::json!({"title":title,"message":content,"priority":5}),
            Acknowledgement::Http2xx,
        ),
    };
    let request = PreparedRequest {
        url: Secret::new(url),
        bearer,
        body: Secret::new(serde_json::to_string(&body)?),
        acknowledgement: ack,
    };
    #[cfg(feature = "smtp-production-candidate")]
    {
        Ok(request.into())
    }
    #[cfg(not(feature = "smtp-production-candidate"))]
    {
        Ok(request)
    }
}

const TITLE: &str = "RustSimHub 新短信";
pub const SYNTHETIC_NOTICE: &str =
    "[RustSimHub 合成测试] 转发通道测试，不包含真实短信、号码或验证码。";

/// Uses the same validated destination and provider encoding, but never a
/// business-store message or a caller-supplied body/address.
pub fn prepare_test(
    target: &Target,
    request_id: &str,
    line: LineEpoch,
) -> Result<PreparedDelivery> {
    target.destination.validate()?;
    if !uuid(&target.id) || !uuid(request_id) {
        return Err(Error::Invalid);
    }
    let message = Message {
        id: request_id.into(),
        line,
        sender: "RustSimHub 合成测试".into(),
        timestamp: String::new(),
        body: SYNTHETIC_NOTICE.into(),
        duplicate_candidate: false,
        binary: false,
    };
    let rule = Rule {
        id: request_id.into(),
        targets: vec![target.id.clone()],
        sender_equals: None,
        body_contains: None,
        line: None,
        share: Share::FullText,
        conditions: None,
    };
    #[cfg(feature = "smtp-production-candidate")]
    if matches!(target.destination, Destination::Email { .. }) {
        return crate::smtp_candidate::prepare_email(
            &target.destination,
            &message,
            Share::FullText,
            request_id,
            time::OffsetDateTime::now_utc(),
        );
    }
    let mut delivery = prepare(target, &rule, &message, request_id)?;
    #[cfg(feature = "smtp-production-candidate")]
    let request = match &mut delivery {
        PreparedDelivery::Https { request } => request,
        _ => return Err(Error::Invalid),
    };
    #[cfg(not(feature = "smtp-production-candidate"))]
    let request = &mut delivery;
    let mut value: serde_json::Value = serde_json::from_str(request.body.expose())?;
    match target.destination {
        Destination::Webhook { .. } => {
            value = serde_json::json!({"format":1,"event":"forwarding_test","test":true,"delivery_id":request_id,"text":SYNTHETIC_NOTICE})
        }
        Destination::Bark { .. } => {
            value["title"] = "RustSimHub 合成测试".into();
            value["body"] = SYNTHETIC_NOTICE.into();
        }
        Destination::Telegram { .. } => value["text"] = SYNTHETIC_NOTICE.into(),
        // 这些通道的正文已由合成消息生成（发送方“RustSimHub 合成测试”加固定提示），无需改写。
        Destination::Dingtalk { .. }
        | Destination::Wecom { .. }
        | Destination::Feishu { .. }
        | Destination::Serverchan { .. }
        | Destination::Pushplus { .. }
        | Destination::Gotify { .. } => {}
        #[cfg(feature = "smtp-production-candidate")]
        Destination::Email { .. } => return Err(Error::Invalid),
    }
    request.body = Secret::new(serde_json::to_string(&value)?);
    Ok(delivery)
}

/// Prepare a metadata-only notice (e.g. prepaid SIM activation countdown) for an
/// existing forwarding target without altering SMS/call forwarding rules or scope.
pub fn prepare_notice(
    target: &Target,
    request_id: &str,
    title: &str,
    text: &str,
    event: &str,
    line: LineEpoch,
) -> Result<PreparedDelivery> {
    target.destination.validate()?;
    if !uuid(&target.id)
        || !uuid(request_id)
        || title.trim().is_empty()
        || title.len() > 128
        || text.trim().is_empty()
        || text.len() > 1024
        || event.trim().is_empty()
        || event.len() > 64
    {
        return Err(Error::Invalid);
    }
    let message = Message {
        id: request_id.into(),
        line,
        sender: title.into(),
        timestamp: String::new(),
        body: text.into(),
        duplicate_candidate: false,
        binary: false,
    };
    let rule = Rule {
        id: "00000000-0000-4000-8000-000000000297".into(),
        targets: vec![target.id.clone()],
        sender_equals: None,
        body_contains: None,
        line: None,
        share: Share::FullText,
        conditions: None,
    };
    #[cfg(feature = "smtp-production-candidate")]
    if matches!(target.destination, Destination::Email { .. }) {
        return crate::smtp_candidate::prepare_email(
            &target.destination,
            &message,
            Share::FullText,
            request_id,
            time::OffsetDateTime::now_utc(),
        );
    }
    let mut delivery = prepare(target, &rule, &message, request_id)?;
    #[cfg(feature = "smtp-production-candidate")]
    let request = match &mut delivery {
        PreparedDelivery::Https { request } => request,
        _ => return Err(Error::Invalid),
    };
    #[cfg(not(feature = "smtp-production-candidate"))]
    let request = &mut delivery;
    let mut value: serde_json::Value = serde_json::from_str(request.body.expose())?;
    match target.destination {
        Destination::Webhook { .. } => {
            value = serde_json::json!({"format":1,"event":event,"delivery_id":request_id,"title":title,"text":text});
        }
        Destination::Bark { .. } => {
            value["title"] = title.into();
            value["body"] = text.into();
        }
        Destination::Telegram { .. } => {
            value["text"] = format!("{title}\n{text}").into();
        }
        // Keep the robot keyword recommended by the channel editor for non-SMS notifications.
        Destination::Dingtalk { .. } | Destination::Wecom { .. } => {
            value["text"]["content"] = format!("RustSimHub {title}\n{text}").into();
        }
        Destination::Feishu { .. } => {
            value["content"]["text"] = format!("RustSimHub {title}\n{text}").into();
        }
        Destination::Serverchan { .. } => {
            value["title"] = title.into();
            value["desp"] = text.into();
        }
        Destination::Pushplus { .. } => {
            value["title"] = title.into();
            value["content"] = text.into();
        }
        Destination::Gotify { .. } => {
            value["title"] = title.into();
            value["message"] = text.into();
        }
        #[cfg(feature = "smtp-production-candidate")]
        Destination::Email { .. } => return Err(Error::Invalid),
    }
    request.body = Secret::new(serde_json::to_string(&value)?);
    Ok(delivery)
}

#[cfg(test)]
pub(crate) fn test_https(request: &PreparedDelivery) -> &PreparedRequest {
    https_request(request).expect("HTTPS fixture")
}
#[cfg(test)]
pub(crate) fn test_https_mut(request: &mut PreparedDelivery) -> &mut PreparedRequest {
    #[cfg(feature = "smtp-production-candidate")]
    {
        match request {
            crate::smtp_candidate::PreparedDeliveryV1::Https { request } => request,
            _ => panic!("HTTPS fixture"),
        }
    }
    #[cfg(not(feature = "smtp-production-candidate"))]
    {
        request
    }
}

#[cfg(test)]
mod channel_tests;
