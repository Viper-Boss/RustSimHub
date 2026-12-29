// SPDX-License-Identifier: AGPL-3.0-only
//! Timed integration of cached network state, bounded hint leases and real frame delays.
use super::*;

#[test]
fn combined_timeline_obeys_current_network_expiry_and_interruptions() {
    use Color::*;
    let mut policy = Policy::default();
    let start = Instant::now();
    let mut cached = Snapshot::new(Inputs::default(), start);
    let mut now = 0u64;
    let mut last = None;
    let mut changes = Vec::new();
    while now <= 60_200 {
        // A cached connectivity bit never suffices without the corresponding link.
        if now <= 10_000 && now.is_multiple_of(2_000) || now == 42_000 {
            cached = Snapshot::new(
                Inputs {
                    wifi_connected: now >= 2_000,
                    wifi_internet: true,
                    cellular_connected: (4_000..8_000).contains(&now),
                    cellular_internet: true,
                    error: now == 6_000,
                    ..Inputs::default()
                },
                start + Duration::from_millis(now),
            );
        }
        let hint = BusinessInput {
            expires_ms: 18_000,
            configuring: true,
            ..Default::default()
        };
        let notice = BusinessInput {
            expires_ms: 27_000,
            unread_sms: true,
            missed_calls: true,
            ..Default::default()
        };
        let business = match now {
            12_000..20_000 => Some(hint),
            20_000..30_000 => Some(notice),
            _ => None,
        };
        let update = match now {
            28_000..34_000 => Some(UpdateInput {
                expires_ms: 31_000,
                available: true,
                upgrading: false,
            }),
            34_000..40_000 => Some(UpdateInput {
                expires_ms: 38_000,
                available: false,
                upgrading: true,
            }),
            _ => None,
        };
        let mut s = cached.current(start + Duration::from_millis(now));
        apply_hints(&mut s, now, business, update);
        let count = match now {
            0..44_000 => 0,
            44_000..55_000 => 1 + (now - 44_000) / 200,
            _ => 0,
        };
        let color = policy.frame(s, now, Some(count));
        if last != Some(color) {
            changes.push((now, color));
            last = Some(color);
        }
        now += frame_delay(s, color, Duration::from_millis(200 - now % 200)).as_millis() as u64;
    }
    assert_eq!(
        changes,
        [
            (0, Yellow),
            (2_000, Blue),
            (4_000, Green),
            (6_000, Red),
            (8_000, Blue),
            (12_000, White),
            (14_000, Off),
            (18_000, Blue),
            (20_000, Red),
            (20_280, Off),
            (20_300, Yellow),
            (20_580, Off),
            (20_600, Purple),
            (20_880, Off),
            (20_900, Red),
            (21_180, Off),
            (21_200, Yellow),
            (21_480, Off),
            (21_500, Purple),
            (21_780, Off),
            (21_800, Blue),
            (30_000, Purple),
            (30_200, Blue),
            (34_000, Off),
            (36_000, Purple),
            (38_000, Blue),
            (40_000, Red),
            (42_000, Blue),
            (44_000, Cyan),
            (44_120, Blue),
            (49_000, Cyan),
            (49_120, Blue),
            (54_000, Cyan),
            (54_120, Blue)
        ]
    );
}
