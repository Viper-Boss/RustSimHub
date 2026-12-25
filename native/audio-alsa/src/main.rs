// SPDX-License-Identifier: AGPL-3.0-only
#![forbid(unsafe_code)]
mod authorized;
mod control_socket;
mod pcm_link;
mod rtc_lan;
mod trusted;
mod worker;
fn main() {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    if args == ["--prepare-routes"] {
        match rustsimhub_audio_alsa::prepare_routes() {
            Ok(changed) => println!("audio_routes ready=7 changed={changed} pcm_opened=false"),
            Err(reason) => {
                eprintln!("platform audio routes failed: {reason}");
                std::process::exit(1);
            }
        }
        return;
    }
    if let [command, config] = args.as_slice() {
        #[cfg(feature = "turn-relay")]
        if command == "--check-remote-relay" {
            let result = rtc_lan::read(std::path::Path::new(config), 24_576)
                .and_then(|bytes| rustsimhub_audio_alsa::remote_worker::check(&bytes));
            match result {
                Ok(()) => println!("remote_relay reachable=true session=false pcm_opened=false"),
                Err(reason) => {
                    eprintln!("remote relay check failed: {reason}");
                    std::process::exit(1);
                }
            }
            return;
        }
        #[cfg(feature = "turn-relay")]
        if command == "--serve-remote-worker" {
            let result = rtc_lan::read(std::path::Path::new(config), 24_576)
                .and_then(|bytes| rustsimhub_audio_alsa::remote_worker::run(&bytes));
            if let Err(reason) = result {
                eprintln!("remote media worker stopped: {reason}");
                std::process::exit(1);
            }
            return;
        }
        if command == "--serve-worker" {
            if let Err(reason) = worker::run(config) {
                eprintln!("media worker stopped: {reason}");
                std::process::exit(1);
            }
            return;
        }
        #[cfg(feature = "turn-relay")]
        if command == "--rtc-relay-peer" {
            if let Err(reason) = rtc_lan::relay(config) {
                eprintln!("relay media stopped: {reason}");
                std::process::exit(1);
            }
            return;
        }
        if command == "--rtc-lan-peer" {
            if let Err(reason) = rtc_lan::run(config) {
                eprintln!("LAN media stopped: {reason}");
                std::process::exit(1);
            }
            return;
        }
    }
    if args == ["--rtc-self-check"] {
        match rustsimhub_audio_alsa::rtc::self_check() {
            Ok(value) => println!("{value}"),
            Err(_) => {
                eprintln!("synthetic encrypted transport check failed");
                std::process::exit(1);
            }
        }
        return;
    }
    if args == ["--codec-self-check"] {
        match rustsimhub_audio_alsa::codec::self_check() {
            Ok(value) => println!("{value}"),
            Err(_) => {
                eprintln!("synthetic codec check failed");
                std::process::exit(1);
            }
        }
        return;
    }
    if args == ["--build-info"] {
        #[allow(unused_mut)] // Only the optional build adds to the fixed set.
        let mut info = serde_json::json!({"source_archive_sha256":rustsimhub_media::build_source_sha256(),"local_media_worker_supported":true,"platform_audio_routes_supported":true});
        #[cfg(feature = "turn-relay")]
        {
            info["remote_relay_supported"] = true.into();
        }
        println!("{info}");
        return;
    }
    if let [command, socket, uid, credentials, seconds] = args.as_slice() {
        if command == "--watch-authorized" || command == "--duplex-authorized" {
            let result = uid
                .parse()
                .ok()
                .zip(seconds.parse().ok())
                .ok_or("invalid arguments")
                .and_then(|(uid, seconds)| {
                    authorized::run(
                        socket,
                        uid,
                        credentials,
                        seconds,
                        command == "--duplex-authorized",
                    )
                });
            if let Err(reason) = result {
                eprintln!("audio stopped: {reason}");
                std::process::exit(1);
            }
            return;
        }
    }
    if args != ["--probe-readonly"] {
        eprintln!("usage: rustsimhub-audio-alsa --probe-readonly");
        std::process::exit(2);
    }
    match rustsimhub_audio_alsa::probe() {
        Ok(p) => println!(
            "profile_matches={} routes_on={}/7 pcm_opened=false mixer_written=false",
            p.profile_matches,
            p.routes_on.iter().filter(|v| **v).count()
        ),
        Err(stage) => {
            eprintln!("audio profile unavailable: {stage:?}");
            std::process::exit(1);
        }
    }
}
