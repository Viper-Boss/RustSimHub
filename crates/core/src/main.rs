// SPDX-License-Identifier: AGPL-3.0-only
#![forbid(unsafe_code)]
use rustsimhub_domain::{CallLeases, LineEpoch, SmsOperation, SmsState};
use serde_json::json;

#[cfg(feature = "dev-fixtures")]
mod auth_check;
#[cfg(target_os = "linux")]
mod authenticated;
#[cfg(target_os = "linux")]
mod bluetooth_mode;
#[cfg(target_os = "linux")]
mod calls;
#[cfg(target_os = "linux")]
mod compat_api;
#[cfg(target_os = "linux")]
mod update_preferences;
mod update_upload;
#[cfg(target_os = "linux")]
mod usb_nas;
#[cfg(target_os = "linux")]
mod usb_nas_telemetry;
#[cfg(target_os = "linux")]
mod usb_share;
#[cfg(target_os = "linux")]
use rustsimhub_core::coordination;
#[cfg(target_os = "linux")]
mod device_badge;
#[cfg(target_os = "linux")]
mod device_health;
#[cfg(target_os = "linux")]
mod forwarding;
#[cfg(target_os = "linux")]
mod history_api;
#[cfg(feature = "dev-fixtures")]
mod inbox_check;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "linux")]
mod media_ipc;
#[cfg(target_os = "linux")]
mod network;
#[cfg(target_os = "linux")]
mod network_diagnostics;
#[cfg(all(target_os = "linux", feature = "nkn-session-candidate"))]
pub mod nkn_business;
#[cfg(all(target_os = "linux", feature = "nkn-session-candidate"))]
pub mod nkn_host;
#[cfg(all(target_os = "linux", feature = "root-provider-candidate"))]
pub mod nkn_listener;
#[cfg(target_os = "linux")]
mod nkn_product;
#[cfg(all(target_os = "linux", feature = "nkn-session-candidate"))]
pub mod nkn_transport;
#[cfg(all(test, target_os = "linux", feature = "nkn-session-candidate"))]
mod nkn_uid_tests;
#[cfg(all(target_os = "linux", feature = "product-providers-candidate"))]
mod recovery_listener;
#[cfg(target_os = "linux")]
mod resilience;
mod system_status;
#[cfg(target_os = "linux")]
use rustsimhub_core::network_trial;
#[cfg(target_os = "linux")]
mod airsim;
#[cfg(target_os = "linux")]
mod observer;
#[cfg(target_os = "linux")]
mod opensource_notice;
#[cfg(target_os = "linux")]
mod own_number;
mod prepaid;
#[cfg(target_os = "linux")]
mod recovery_authorization;
#[cfg(feature = "dev-fixtures")]
mod recovery_check;
#[cfg(all(test, target_os = "linux"))]
mod recovery_ipc_contract_tests;
#[cfg(target_os = "linux")]
mod sender;
#[cfg(target_os = "linux")]
mod setup_ap_control;
#[cfg(target_os = "linux")]
mod sim_pin;
#[cfg(target_os = "linux")]
mod sim_retention;
#[cfg(target_os = "linux")]
mod socket_runtime;
#[cfg(target_os = "linux")]
mod status_led;
#[cfg(feature = "dev-fixtures")]
mod storage_check;

fn self_check() -> Result<(), Box<dyn std::error::Error>> {
    let mut calls = CallLeases::new("self-check".into(), LineEpoch(1));
    let grant = calls
        .acquire("mock-client".into(), 0, false)
        .map_err(|_| "lease failure")?;
    calls
        .validate(&grant, "mock-client", 1)
        .map_err(|_| "validation failure")?;
    let mut sms = SmsOperation::prepare("mock-request".into(), LineEpoch(1));
    sms.begin_submit(LineEpoch(1))
        .map_err(|_| "SMS transition failure")?;
    sms.recover_uncertain();
    if sms.state() != SmsState::Unknown {
        return Err("SMS recovery failure".into());
    }
    println!(
        "{}",
        json!({"ok":true,"backend":"policy-self-check","protocol":1,"hardware_mutations":false})
    );
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        // Never include raw D-Bus payloads or private request values in logs.
        eprintln!("rustsimhub-core: {error}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    #[cfg(target_os = "linux")]
    if args == ["--sim-pin-broker"] {
        return crate::sim_pin::root().map_err(|_| "SIM PIN broker failed".into());
    }
    #[cfg(target_os = "linux")]
    if args == ["--usb-nas-serial"] {
        return Ok(usb_nas::relay()?);
    }
    // These finite commands must precede ALL activation prefixes. Never infer
    // a mode/schema/path from caller JSON, and never open the normal Store.
    if args
        .first()
        .is_some_and(|s| s == "--product-runtime-compatibility")
    {
        if args.len() != 2 {
            return Err("invalid product metadata arguments".into());
        }
        match rustsimhub_core::runtime_compatibility::metadata(&args[1]) {
            Ok(value) => {
                println!("{value}");
                return Ok(());
            }
            Err(error) => {
                eprintln!("rustsimhub-core: {error}");
                std::process::exit(4);
            }
        }
    }
    if args.first().is_some_and(|s| {
        s == "--migrate-product-recovery-child" || s == "--inspect-product-recovery-upgrade"
    }) {
        if args.len() != 1 {
            return Err("invalid fixed product recovery command".into());
        }
        #[cfg(all(target_os = "linux", feature = "recovery-execution"))]
        {
            if args[0] == "--migrate-product-recovery-child" {
                rustsimhub_core::product_recovery_child::child()
                    .map_err(|_| "product recovery child denied")?;
            } else {
                if rustix::process::geteuid().as_raw() != 0 {
                    return Err("product recovery inspection requires Root".into());
                }
                println!(
                    "{}",
                    rustsimhub_core::product_recovery_child::inspect()
                        .map_err(|_| "product recovery inspection unavailable")?
                );
            }
            return Ok(());
        }
        #[cfg(not(all(target_os = "linux", feature = "recovery-execution")))]
        {
            return Err("product recovery maintenance is not compiled".into());
        }
    }

    #[cfg(target_os = "linux")]
    if args.first().is_some_and(|mode| {
        matches!(
            mode.as_str(),
            "--serve-device-forwarding-managed-setup-ap" | "--serve-device-forwarding-managed"
        )
    }) && std::env::var_os("RUSTSIMHUB_WEB_UPDATE_HEALTH").as_deref()
        == Some(std::ffi::OsStr::new("1"))
    {
        authenticated::enable_update_health();
    }

    let args = if args
        .first()
        .is_some_and(|a| a == "--enable-update-health-candidate")
    {
        #[cfg(target_os = "linux")]
        {
            if args
                .iter()
                .skip(1)
                .find(|a| !a.starts_with("--enable-"))
                .is_none_or(|a| !a.starts_with("--serve-device") && a != "--build-info")
            {
                return Err("update health requires a device business mode".into());
            }
            authenticated::enable_update_health();
            args.into_iter().skip(1).collect::<Vec<_>>()
        }
        #[cfg(not(target_os = "linux"))]
        {
            return Err("update health requires Linux".into());
        }
    } else {
        args
    };
    let args = if args
        .first()
        .is_some_and(|s| s == "--enable-product-providers-candidate")
    {
        #[cfg(feature = "product-providers-candidate")]
        {
            nkn_product::activate_explicit();
            args.into_iter().skip(1).collect::<Vec<_>>()
        }
        #[cfg(not(feature = "product-providers-candidate"))]
        {
            return Err("product providers candidate is not compiled".into());
        }
    } else {
        args
    };
    let args = if args
        .first()
        .is_some_and(|s| s == "--enable-secure-recovery-candidate")
    {
        #[cfg(feature = "product-providers-candidate")]
        {
            recovery_listener::activate();
            args.into_iter().skip(1).collect::<Vec<_>>()
        }
        #[cfg(not(feature = "product-providers-candidate"))]
        {
            return Err("secure recovery candidate is not compiled".into());
        }
    } else {
        args
    };
    if args == ["--build-info"] {
        println!(
            "{}",
            json!({"component":"core","target_arch":std::env::consts::ARCH,"source_archive_sha256":rustsimhub_wire::build_source_sha256(),"development_fixtures":cfg!(feature="dev-fixtures"),"database_schema":6,"update_health_protocol":1,"update_health_default_enabled":false,"setup_ap_installation_contract":rustsimhub_wire::setup_ap_installation_contract(),"service_launch":{"format":1,"modes":["device","forwarding_managed","setup_ap"]},"forwarding_runtime_contract":rustsimhub_forwarder::runtime_compatibility()})
        );
        return Ok(());
    }
    if args == ["--self-check"] {
        return self_check();
    }
    #[cfg(feature = "dev-fixtures")]
    if let [command, directory] = args.as_slice() {
        match command.as_str() {
            "--storage-check" => return storage_check::check(directory),
            "--storage-crash-fixture" => return storage_check::crash(directory),
            "--storage-recover-fixture" => return storage_check::recover(directory),
            "--auth-check" => return auth_check::check(directory),
            "--auth-reopen-fixture" => return auth_check::reopen(directory),
            "--recovery-prepare-fixture" => return recovery_check::prepare(directory),
            "--recovery-verify-fixture" => return recovery_check::verify(directory),
            "--inbox-prepare-fixture" => return inbox_check::prepare(directory),
            "--inbox-verify-fixture" => return inbox_check::verify(directory),
            _ => {}
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let [command, state, identity, setup] = args.as_slice() {
            if [
                "--prepare-device-setup",
                "--prepare-device-ap",
                "--prepare-device-ap-binding",
            ]
            .contains(&command.as_str())
            {
                if command != "--prepare-device-setup" && rustix::process::geteuid().as_raw() == 0 {
                    return Err("AP binding preparation must run as Core".into());
                }
                let store = rustsimhub_storage::Store::open(state)?;
                let auth = rustsimhub_auth::Auth::open(identity, store.handle())?;
                if command == "--prepare-device-ap-binding" {
                    rustsimhub_auth::LocalSetup::prepare_device_ap_binding(
                        std::path::Path::new(setup),
                        &auth,
                    )?;
                } else if command == "--prepare-device-ap" {
                    rustsimhub_auth::LocalSetup::prepare_device_ap(
                        std::path::Path::new(setup),
                        &auth,
                    )?;
                } else {
                    rustsimhub_auth::LocalSetup::prepare_device_code(
                        std::path::Path::new(setup),
                        &auth,
                    )?;
                }
                let public = auth
                    .public_key()
                    .iter()
                    .map(|b| format!("{b:02x}"))
                    .collect::<String>();
                println!(
                    "{}",
                    json!({"setup_code_prepared":command!="--prepare-device-ap-binding","device_binding_prepared":command!="--prepare-device-setup","device_public_key_hex":public,"setup_code_disclosed":false,"window_opened":false})
                );
                return Ok(());
            }
        }
        if let [command, state, identity, key] = args.as_slice() {
            if command == "--provision-owner" {
                return authenticated::provision(state, identity, key);
            }
            if command == "--recover-owner" {
                return authenticated::recover_owner(state, identity, key);
            }
        }
        if let [command, identity, backup] = args.as_slice() {
            if command == "--backup-identity" {
                return authenticated::backup_identity(identity, backup);
            }
        }
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?;
        #[cfg(feature = "dev-fixtures")]
        if let [command, socket, edge, worker, state, identity] = args.as_slice() {
            if command == "--forwarding-ipc-fixture" {
                return runtime.block_on(forwarding::ipc::fixture::run(
                    socket,
                    edge.parse()?,
                    worker.parse()?,
                    state,
                    identity,
                    None,
                    None,
                ));
            }
        }
        #[cfg(feature = "dev-fixtures")]
        if let [command, socket, edge, worker, state, identity, target] = args.as_slice() {
            if command == "--forwarding-ipc-fixture" {
                return runtime.block_on(forwarding::ipc::fixture::run(
                    socket,
                    edge.parse()?,
                    worker.parse()?,
                    state,
                    identity,
                    Some(target),
                    None,
                ));
            }
        }
        #[cfg(feature = "dev-fixtures")]
        if let [command, socket, edge, worker, state, identity, target, management] =
            args.as_slice()
        {
            if command == "--forwarding-service-fixture" {
                return runtime.block_on(forwarding::ipc::fixture::run(
                    socket,
                    edge.parse()?,
                    worker.parse()?,
                    state,
                    identity,
                    Some(target),
                    Some(std::path::Path::new(management)),
                ));
            }
        }
        match args.as_slice() {
            [command, path, uid, state, identity, media_path, media_uid, archive, access, compat, journal, setup, worker_uid, ap_input, ap_output, ap_journal]
                if command == "--serve-device-forwarding-managed-setup-ap" =>
            {
                forwarding::ipc::Access::new(uid.parse()?, worker_uid.parse()?)?;
                setup_ap_control::enable(
                    std::path::Path::new(ap_input),
                    std::path::Path::new(ap_output),
                    std::path::Path::new(ap_journal),
                )?;
                network_trial::provision::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve_device(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    (archive, access),
                    (compat, setup, Some(worker_uid.parse()?), true),
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, archive, access, compat, journal, setup, ap_input, ap_output, ap_journal]
                if command == "--serve-device-setup-ap" =>
            {
                setup_ap_control::enable(
                    std::path::Path::new(ap_input),
                    std::path::Path::new(ap_output),
                    std::path::Path::new(ap_journal),
                )?;
                network_trial::provision::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve_device(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    (archive, access),
                    (compat, setup, None, false),
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, archive, access, compat, journal, setup, worker_uid]
                if command == "--serve-device-forwarding"
                    || command == "--serve-device-forwarding-managed" =>
            {
                forwarding::ipc::Access::new(uid.parse()?, worker_uid.parse()?)?;
                network_trial::provision::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve_device(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    (archive, access),
                    (
                        compat,
                        setup,
                        Some(worker_uid.parse()?),
                        command == "--serve-device-forwarding-managed",
                    ),
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, archive, access, compat, journal, setup]
                if command == "--serve-device" =>
            {
                network_trial::provision::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve_device(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    (archive, access),
                    (compat, setup, None, false),
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, archive, access, compat, journal]
                if command == "--serve-platform" =>
            {
                network_trial::provision::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve_media_bundle(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    Some((archive, access)),
                    Some(compat),
                ));
            }
            [command, path, uid, state, identity, compat]
                if command == "--serve-observing-compat" =>
            {
                return runtime.block_on(authenticated::serve_observing_compat(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    compat,
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, compat]
                if command == "--serve-media-compat" =>
            {
                return runtime.block_on(authenticated::serve_media_bundle(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    None,
                    Some(compat),
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, archive, access, compat]
                if command == "--serve-media-all" =>
            {
                return runtime.block_on(authenticated::serve_media_bundle(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    (media_path, media_uid.parse()?),
                    Some((archive, access)),
                    Some(compat),
                ));
            }
            [command, path, uid, state, identity, media_path, media_uid, archive, access]
                if command == "--serve-media-history" =>
            {
                return runtime.block_on(authenticated::serve_media_history(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    media_path,
                    media_uid.parse()?,
                    (archive, access),
                ));
            }
            #[cfg(feature = "dev-fixtures")]
            [command, path, uid, state, identity, journal]
                if command == "--serve-network-fault-trials" =>
            {
                network_trial::enable_fault(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve(path, uid.parse()?, state, identity));
            }
            [command, path, uid, state, identity, journal]
                if command == "--serve-network-provisioning" =>
            {
                network_trial::provision::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve(path, uid.parse()?, state, identity));
            }
            [command, path, uid, state, identity, journal]
                if command == "--serve-network-trials" =>
            {
                network_trial::enable(std::path::Path::new(journal))?;
                return runtime.block_on(authenticated::serve(path, uid.parse()?, state, identity));
            }
            [command, path, uid, state, identity, media_path, media_uid]
                if command == "--serve-media-authorizing" =>
            {
                return runtime.block_on(authenticated::serve_media(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    media_path,
                    media_uid.parse()?,
                ));
            }
            #[cfg(feature = "dev-fixtures")]
            [command, directory, socket] if command == "--auth-ipc-fixture" => {
                return runtime.block_on(auth_check::ipc(directory, socket));
            }
            [probe] if probe == "--probe" => return runtime.block_on(linux::probe_and_print()),
            [serve, path, uid] if serve == "--serve-readonly" => {
                return runtime.block_on(linux::serve(path, uid.parse()?));
            }
            [request, path, command] if request == "--request" => {
                return runtime.block_on(linux::request(path, command));
            }
            [command, path, uid, state, identity] if command == "--serve-authenticated" => {
                return runtime.block_on(authenticated::serve(path, uid.parse()?, state, identity));
            }
            [command, path, uid, state, identity] if command == "--serve-observing" => {
                return runtime.block_on(authenticated::serve_observing(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                ));
            }
            [command, path, uid, state, identity, secret_file]
                if command == "--serve-local-setup" =>
            {
                return runtime.block_on(authenticated::serve_setup(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    secret_file,
                ));
            }
            [command, path, uid, state, identity] if command == "--serve-messaging" => {
                return runtime.block_on(authenticated::serve_messaging(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                ));
            }
            [command, path, uid, state, identity, archive, access]
                if command == "--serve-history" =>
            {
                return runtime.block_on(authenticated::serve_history(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    archive,
                    access,
                ));
            }
            [command, path, uid, state, identity]
                if command == "--serve-call-observing" || command == "--serve-telephony" =>
            {
                return runtime.block_on(authenticated::serve_calls(
                    path,
                    uid.parse()?,
                    state,
                    identity,
                    command == "--serve-telephony",
                ));
            }
            [command, path] if command == "--request-auth" => {
                return runtime.block_on(authenticated::request(path));
            }
            [command, path, uid] if command == "--request-forwarding" => {
                return runtime.block_on(forwarding::ipc::cli(path, uid.parse()?));
            }
            _ => {}
        }
    }
    Err("usage: --self-check | --probe (Linux) | --serve-readonly SOCKET ALLOWED_UID | --request SOCKET health|capabilities | --serve-authenticated SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR | --serve-observing SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR | --serve-messaging SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR | --serve-call-observing SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR | --serve-telephony SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR | --serve-media-authorizing SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR MEDIA_SOCKET MEDIA_UID | --serve-history SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR ARCHIVE_DIR ACCESS_DIR | --serve-media-history SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR MEDIA_SOCKET MEDIA_UID ARCHIVE_DIR ACCESS_DIR | --serve-observing-compat SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR COMPAT_DIR | --serve-media-compat SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR MEDIA_SOCKET MEDIA_UID COMPAT_DIR | --serve-media-all SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR MEDIA_SOCKET MEDIA_UID ARCHIVE_DIR ACCESS_DIR COMPAT_DIR | --serve-platform SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR MEDIA_SOCKET MEDIA_UID ARCHIVE_DIR ACCESS_DIR COMPAT_DIR NETWORK_JOURNAL | --serve-device SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR MEDIA_SOCKET MEDIA_UID ARCHIVE_DIR ACCESS_DIR COMPAT_DIR NETWORK_JOURNAL PRIVATE_SETUP_DIR | --serve-local-setup SOCKET ALLOWED_UID STATE_DIR IDENTITY_DIR PRIVATE_CODE_FILE | --request-auth SOCKET (JSON stdin) | --provision-owner STATE_DIR IDENTITY_DIR CLIENT_PUBLIC_KEY_HEX | --recover-owner STATE_DIR IDENTITY_DIR CLIENT_PUBLIC_KEY_HEX | --backup-identity IDENTITY_DIR PRIVATE_BACKUP_DIR; development fixture commands require dev-fixtures".into())
}
