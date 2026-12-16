// SPDX-License-Identifier: AGPL-3.0-only
#[cfg(target_os = "linux")]
#[path = "../usb_share.rs"]
mod usb_share;

#[cfg(target_os = "linux")]
fn main() -> std::io::Result<()> {
    usb_share::run()
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("USB sharing requires Linux");
    std::process::exit(1);
}
