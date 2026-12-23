// SPDX-License-Identifier: AGPL-3.0-only
//! A synthetic SIM behind a private D-Bus. It counts attempts like a real card,
//! so a wasted or repeated attempt fails the test.
use super::*;
use std::{
    os::unix::fs::PermissionsExt,
    process::{Child, Command, Stdio},
    sync::{Arc, Mutex},
};
use zbus::{connection::Builder, zvariant::Value as Variant, Connection};

const ROOT: &str = "/org/freedesktop/ModemManager1";
const CARD: &str = "/org/freedesktop/ModemManager1/SIM/0";
type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

#[derive(Clone)]
struct Card {
    iccid: &'static str,
    pin: String,
    puk: String,
    tries: u32,
    puk_tries: u32,
    protection: bool,
    lock: u32,
    state: i32,
    /// The card acts, but the reply is lost.
    lose_reply: bool,
    calls: Vec<&'static str>,
}
type Shared = Arc<Mutex<Card>>;

#[derive(Debug, zbus::DBusError)]
#[zbus(prefix = "org.freedesktop.ModemManager1.Error.MobileEquipment")]
enum Equipment {
    #[zbus(error)]
    ZBus(zbus::Error),
    IncorrectPassword(String),
    SimPuk(String),
    Unknown(String),
}

impl Card {
    fn check_pin(&mut self, pin: &str) -> std::result::Result<(), Equipment> {
        if self.tries == 0 {
            return Err(Equipment::SimPuk("synthetic".into()));
        }
        if pin == self.pin {
            self.tries = 3;
            return Ok(());
        }
        self.tries -= 1;
        if self.tries == 0 {
            (self.lock, self.state) = (PUK, LOCKED);
        }
        Err(Equipment::IncorrectPassword("synthetic".into()))
    }
    fn reply(&self) -> std::result::Result<(), Equipment> {
        if self.lose_reply {
            Err(Equipment::Unknown("synthetic".into()))
        } else {
            Ok(())
        }
    }
    fn power_cycle(&mut self) {
        (self.lock, self.state) = match (self.tries, self.protection) {
            (0, _) => (PUK, LOCKED),
            (_, true) => (PIN, LOCKED),
            _ => (3, 8),
        };
    }
}

struct Sim(Shared);
#[zbus::interface(name = "org.freedesktop.ModemManager1.Sim")]
impl Sim {
    #[zbus(property)]
    fn sim_identifier(&self) -> String {
        self.0.lock().unwrap().iccid.into()
    }
    fn send_pin(&self, pin: String) -> std::result::Result<(), Equipment> {
        let mut card = self.0.lock().unwrap();
        card.calls.push("pin");
        card.check_pin(&pin)?;
        (card.lock, card.state) = (3, 8);
        card.reply()
    }
    fn send_puk(&self, puk: String, pin: String) -> std::result::Result<(), Equipment> {
        let mut card = self.0.lock().unwrap();
        card.calls.push("puk");
        if puk != card.puk {
            card.puk_tries -= 1;
            return Err(Equipment::IncorrectPassword("synthetic".into()));
        }
        (card.pin, card.tries, card.puk_tries) = (pin, 3, 10);
        (card.lock, card.state) = (3, 8);
        card.reply()
    }
    fn change_pin(&self, old: String, new: String) -> std::result::Result<(), Equipment> {
        let mut card = self.0.lock().unwrap();
        card.calls.push("change");
        card.check_pin(&old)?;
        card.pin = new;
        card.reply()
    }
    fn enable_pin(&self, pin: String, enabled: bool) -> std::result::Result<(), Equipment> {
        let mut card = self.0.lock().unwrap();
        card.calls.push("protect");
        card.check_pin(&pin)?;
        card.protection = enabled;
        card.reply()
    }
}

struct Manager(Shared);
#[zbus::interface(name = "org.freedesktop.DBus.ObjectManager")]
impl Manager {
    fn get_managed_objects(&self) -> Objects {
        let card = self.0.lock().unwrap();
        let own = |v: Variant<'_>| v.try_to_owned().unwrap();
        let sim = OwnedObjectPath::try_from(CARD).unwrap();
        let retries = HashMap::from([(PIN, card.tries), (PUK, card.puk_tries)]);
        let modem = HashMap::from([
            ("Sim".to_owned(), own(sim.into_inner().into())),
            ("UnlockRequired".to_owned(), own(card.lock.into())),
            ("State".to_owned(), own(card.state.into())),
            ("UnlockRetries".to_owned(), own(retries.into())),
        ]);
        let locks = HashMap::from([(
            "EnabledFacilityLocks".to_owned(),
            own(u32::from(card.protection).into()),
        )]);
        HashMap::from([(
            OwnedObjectPath::try_from(format!("{ROOT}/Modem/0")).unwrap(),
            HashMap::from([
                (MODEM.to_owned(), modem),
                (format!("{MODEM}.Modem3gpp"), locks),
            ]),
        )])
    }
}

struct Bench {
    bus: Child,
    directory: tempfile::TempDir,
    card: Shared,
    client: Connection,
    _service: Connection,
    tickets: Tickets,
}
impl Drop for Bench {
    fn drop(&mut self) {
        let _ = self.bus.kill();
        let _ = self.bus.wait();
    }
}
impl Bench {
    async fn new(protection: bool) -> Self {
        let directory = tempfile::tempdir().unwrap();
        std::fs::set_permissions(directory.path(), std::fs::Permissions::from_mode(0o700)).unwrap();
        let address = format!("unix:path={}/bus", directory.path().display());
        let bus = Command::new("dbus-daemon")
            .args(["--session", "--nofork", "--nopidfile"])
            .arg(format!("--address={address}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .expect("private dbus-daemon required");
        let mut card = Card {
            iccid: "8986000000000000001",
            pin: "1234".into(),
            puk: "12345678".into(),
            tries: 3,
            puk_tries: 10,
            protection,
            lock: 0,
            state: 0,
            lose_reply: false,
            calls: vec![],
        };
        card.power_cycle();
        let card = Arc::new(Mutex::new(card));
        let connect = async {
            loop {
                if let Ok(client) = Builder::address(address.as_str()).unwrap().build().await {
                    break client;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        };
        let client = tokio::time::timeout(Duration::from_secs(5), connect)
            .await
            .unwrap();
        let service = Builder::address(address.as_str())
            .unwrap()
            .serve_at(ROOT, Manager(card.clone()))
            .unwrap()
            .serve_at(CARD, Sim(card.clone()))
            .unwrap()
            .name(MM)
            .unwrap()
            .build()
            .await
            .unwrap();
        Self {
            bus,
            directory,
            card,
            client,
            _service: service,
            tickets: Tickets::default(),
        }
    }
    fn profile(&self) -> PathBuf {
        self.directory.path().join("profile.json")
    }
    async fn send(&mut self, line: &str) -> Value {
        let profile = self.profile();
        command_on(&self.client, line, &profile, &mut self.tickets)
            .await
            .unwrap()
    }
    /// Read the state, then act on that view, as the page does.
    async fn act(&mut self, action: &str, codes: &str) -> Value {
        let view = self.send("S").await;
        self.send(&format!(
            "{action} {}{codes}",
            view["ticket"].as_str().unwrap()
        ))
        .await
    }
    async fn boot(&mut self, boot: &str) {
        self.card.lock().unwrap().power_cycle();
        let profile = self.profile();
        let Ok(Some(raw)) = read_saved(&profile) else {
            return;
        };
        let Ok(saved) = serde_json::from_slice::<Saved<'_>>(&raw) else {
            return;
        };
        if !saved.pending && saved.boot != boot {
            let _ = auto_unlock_on(&self.client, &profile, boot, saved).await;
        }
    }
    fn calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut self.card.lock().unwrap().calls)
    }
    fn tries(&self) -> (u32, u32) {
        let card = self.card.lock().unwrap();
        (card.tries, card.puk_tries)
    }
}

#[tokio::test]
async fn protection_change_wrong_pin_and_puk_follow_the_cards_own_counts() {
    let mut b = Bench::new(false).await;
    let ok = json!({"ok":true});
    assert_eq!(b.act("E", " 1234").await, ok);
    let view = b.send("S").await;
    assert_eq!(
        (&view["state"], &view["protection"]),
        (&json!("unlocked"), &json!(true))
    );
    assert_eq!(b.act("C", " 1234 5678").await, ok);
    b.card.lock().unwrap().power_cycle();
    assert_eq!(b.send("S").await["state"], "pin");
    // The old PIN is now wrong. The refusal is definite and the count drops once.
    assert_eq!(b.act("U", " 1234").await["error"], "code_refused");
    let view = b.send("S").await;
    assert_eq!(
        (&view["state"], &view["retries"]),
        (&json!("pin"), &json!(2))
    );
    for _ in 0..2 {
        assert_eq!(b.act("U", " 0000").await["error"], "code_refused");
    }
    let view = b.send("S").await;
    assert_eq!(
        (&view["state"], &view["retries"]),
        (&json!("puk"), &json!(0))
    );
    // No further PIN attempt reaches a blocked card.
    b.calls();
    assert_eq!(b.act("U", " 5678").await["error"], "sim_state_changed");
    assert!(b.calls().is_empty());
    assert_eq!(b.act("P", " 87654321 4321").await["error"], "code_refused");
    assert_eq!(b.tries(), (0, 9));
    assert_eq!(b.act("P", " 12345678 4321").await, ok);
    assert_eq!(b.send("S").await["state"], "unlocked");
    assert_eq!(b.act("F", " 4321").await, ok);
    b.card.lock().unwrap().power_cycle();
    assert_eq!(b.send("S").await["state"], "unlocked");
}

#[tokio::test]
async fn automatic_unlock_tries_once_and_only_with_attempts_to_spare() {
    let mut b = Bench::new(true).await;
    assert_eq!(b.act("U", " 1234").await["ok"], true);
    assert_eq!(b.act("A", " 1234").await["ok"], true);
    assert_eq!(b.send("S").await["auto"], "on");
    b.calls();
    b.boot("one").await;
    assert_eq!(b.send("S").await["state"], "unlocked");
    // A modem restart in the same boot does not spend another attempt.
    b.boot("one").await;
    assert_eq!(b.calls(), ["pin"]);
    // The PIN was changed in another phone: one wrong attempt, then paused.
    b.card.lock().unwrap().pin = "9999".into();
    for boot in ["two", "three", "four"] {
        b.boot(boot).await;
    }
    assert_eq!(b.calls(), ["pin"]);
    assert_eq!(b.tries(), (2, 10));
    assert_eq!(b.send("S").await["auto"], "paused");
    // Someone else already used an attempt: automatic unlocking stays out of it.
    assert_eq!(b.act("U", " 9999").await["ok"], true);
    assert_eq!(b.act("D", "").await["ok"], true);
    assert_eq!(b.act("A", " 9999").await["ok"], true);
    b.card.lock().unwrap().tries = 2;
    b.calls();
    b.boot("five").await;
    assert!(b.calls().is_empty());
}

#[tokio::test]
async fn a_different_card_never_receives_the_saved_pin_or_an_earlier_request() {
    let mut b = Bench::new(true).await;
    b.act("U", " 1234").await;
    b.act("A", " 1234").await;
    let stale = b.send("S").await["ticket"].as_str().unwrap().to_owned();
    b.card.lock().unwrap().iccid = "8986000000000000002";
    b.calls();
    let reply = b.send(&format!("C {stale} 1234 5678")).await;
    assert_eq!(reply["error"], "sim_state_changed");
    b.boot("one").await;
    assert!(b.calls().is_empty());
    assert_eq!(b.send("S").await["auto"], "other_sim");
    // Changing this card's PIN keeps the record saved for the first card.
    assert_eq!(b.act("U", " 1234").await["ok"], true);
    assert_eq!(b.act("C", " 1234 5678").await["ok"], true);
    b.card.lock().unwrap().iccid = "8986000000000000001";
    assert_eq!(b.send("S").await["auto"], "on");
}

#[tokio::test]
async fn a_lost_reply_is_unknown_and_registration_changes_do_not_block_the_owner() {
    let mut b = Bench::new(true).await;
    b.act("U", " 1234").await;
    b.act("A", " 1234").await;
    b.card.lock().unwrap().lose_reply = true;
    // The card did change its PIN. The old one must not be tried at next boot.
    assert_eq!(
        b.act("C", " 1234 5678").await["error"],
        "unlock_unconfirmed"
    );
    b.card.lock().unwrap().lose_reply = false;
    assert_eq!(b.send("S").await["auto"], "off");
    b.calls();
    b.boot("one").await;
    assert!(b.calls().is_empty());
    assert_eq!(b.act("U", " 5678").await["ok"], true);
    // Losing coverage between reading and submitting is not a different card,
    // but the same view is still good for one submission only.
    let ticket = b.send("S").await["ticket"].as_str().unwrap().to_owned();
    b.card.lock().unwrap().state = 7;
    let line = format!("C {ticket} 5678 1234");
    assert_eq!(b.send(&line).await["ok"], true);
    assert_eq!(b.send(&line).await["error"], "sim_state_changed");
}

#[tokio::test]
async fn a_damaged_record_is_never_used_and_does_not_block_unlocking() {
    let mut b = Bench::new(true).await;
    for damaged in [b"{".as_slice(), b"", b"{\"card\":[]}"] {
        let _ = std::fs::remove_file(b.profile());
        rustsimhub_auth::write_private_new(&b.profile(), damaged).unwrap();
        b.calls();
        b.boot("one").await;
        assert!(b.calls().is_empty());
        let view = b.send("S").await;
        assert_eq!(
            (&view["state"], &view["auto"]),
            (&json!("pin"), &json!("damaged"))
        );
        assert_eq!(b.act("U", " 1234").await["ok"], true);
        assert_eq!(b.act("D", "").await["ok"], true);
        assert_eq!(b.send("S").await["auto"], "off");
    }
}
