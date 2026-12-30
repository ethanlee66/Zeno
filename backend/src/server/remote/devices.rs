//! Paired devices (`state/remote/devices.json`, only the SHA-256 of each token) and the one-time pairing offer
//! (memory only). An unreadable store authenticates nobody and is never overwritten.
use super::policy::Scope;
use crate::{base::{events, remote_config, util::{self, Lock, Result}}, server::hooks::constant_time_eq};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{HashMap, VecDeque},
    path::{Path, PathBuf},
    sync::{LazyLock, Mutex},
    time::{Duration, Instant},
};

pub const OFFER_TTL: Duration = Duration::from_secs(600);
pub const PUBLIC_OFFER_TTL: Duration = Duration::from_secs(300);
const MAX_IDLE_DAYS: i64 = 30;
const TOUCH_SECS: i64 = 5 * 60;
const PAIR_WINDOW: Duration = Duration::from_secs(60);
const PAIR_ATTEMPTS: usize = 10;
const MAX_NAME_CHARS: usize = 60;
const LOCK: &str = "remote-devices.lock";

#[derive(Clone, Serialize, Deserialize)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub scopes: Vec<Scope>,
    pub created_at: String,
    pub last_used_at: String,
    token_sha256: String,
}
impl Device {
    /// Seconds since the last use; `None` when the record's time cannot be trusted (unparsable or far in the future).
    fn idle_secs(&self) -> Option<i64> {
        let at = chrono::DateTime::parse_from_rfc3339(&self.last_used_at).ok()?;
        Some((chrono::Utc::now() - at.with_timezone(&chrono::Utc)).num_seconds()).filter(|s| *s > -86_400)
    }
    pub fn expired(&self) -> bool { self.idle_secs().is_none_or(|s| s > MAX_IDLE_DAYS * 86_400) }
    /// The record without its token hash.
    pub fn view(&self) -> Value {
        json!({"id": self.id, "name": self.name, "scopes": self.scopes, "created_at": self.created_at, "last_used_at": self.last_used_at, "expired": self.expired()})
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Store { devices: Vec<Device> }

fn path(root: &Path) -> PathBuf { root.join("state/remote/devices.json") }
fn load(root: &Path) -> Result<Store> { Ok(util::read_typed(&path(root))?.unwrap_or_default()) }
fn save(root: &Path, mut store: Store) -> Result<()> {
    store.devices.retain(|d| !d.expired());
    util::write_private_json(&path(root), &json!(store))
}
pub fn list(root: &Path) -> Result<Vec<Device>> { Ok(load(root)?.devices) }

fn random_hex(bytes: usize) -> Result<String> {
    let mut buf = vec![0u8; bytes];
    crate::base::platform::random_bytes(&mut buf)?;
    Ok(buf.iter().map(|b| format!("{b:02x}")).collect())
}
/// Sorted, unique, and always with `read`.
pub fn normalize_scopes(scopes: &[Scope]) -> Vec<Scope> { Scope::ALL.into_iter().filter(|s| *s == Scope::Read || scopes.contains(s)).collect() }

fn create(root: &Path, scopes: &[Scope], name: &str) -> Result<(Device, String)> {
    let (id, token) = (format!("dev_{}", random_hex(6)?), format!("zrt_{}", random_hex(32)?));
    let name = util::clip(name.chars().filter(|c| !c.is_control()).collect::<String>().trim(), MAX_NAME_CHARS - 1);
    let now = util::iso_now();
    let device = Device {
        id, name: if name.is_empty() { "Phone".into() } else { name }, scopes: normalize_scopes(scopes),
        created_at: now.clone(), last_used_at: now, token_sha256: util::sha256(&token, 64),
    };
    let _lock = Lock::acquire(root, LOCK)?;
    let mut store = load(root)?;
    store.devices.push(device.clone());
    save(root, store)?;
    Ok((device, token))
}

/// Records the use of `id`, at most every few minutes; `false` when it was revoked meanwhile.
fn touch(root: &Path, device: &Device) -> bool {
    if device.idle_secs().is_some_and(|s| s <= TOUCH_SECS) { return true; }
    let res = (|| -> Result<bool> {
        let _lock = Lock::acquire(root, LOCK)?;
        let mut store = load(root)?;
        let Some(d) = store.devices.iter_mut().find(|d| d.id == device.id && !d.expired()) else { return Ok(false) };
        d.last_used_at = util::iso_now();
        save(root, store)?;
        Ok(true)
    })();
    res.unwrap_or_else(|e| { events::log_error(root, &format!("remote device record not updated: {e}")); false })
}

/// The device a bearer token belongs to. Every record is compared, in constant time.
pub fn authenticate(root: &Path, token: &str) -> Option<Device> {
    let hash = util::sha256(token, 64);
    let mut found = None;
    for d in load(root).ok()?.devices {
        if constant_time_eq(d.token_sha256.as_bytes(), hash.as_bytes()) { found = Some(d); }
    }
    found.filter(|d| !d.expired() && touch(root, d))
}

/// Whether an open stream of this device may go on.
pub fn still_valid(root: &Path, id: &str) -> bool {
    remote_config::enabled(root) && load(root).is_ok_and(|s| s.devices.iter().any(|d| d.id == id && !d.expired() && touch(root, d)))
}

/// `false` when there is no such device.
pub fn revoke(root: &Path, id: &str) -> Result<bool> {
    let _lock = Lock::acquire(root, LOCK)?;
    let mut store = load(root)?;
    let before = store.devices.len();
    store.devices.retain(|d| d.id != id);
    let found = store.devices.len() < before;
    if found { save(root, store)?; }
    Ok(found)
}

pub fn revoke_all(root: &Path) -> Result<()> {
    let _lock = Lock::acquire(root, LOCK)?;
    let mut store = load(root)?;
    store.devices.clear();
    save(root, store)
}

struct Offer { secret_sha256: String, scopes: Vec<Scope>, expires: Instant }
/// One pairing offer per data root; never written to disk, so a restart voids it.
static OFFERS: LazyLock<Mutex<HashMap<PathBuf, Offer>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ATTEMPTS: LazyLock<Mutex<HashMap<PathBuf, VecDeque<Instant>>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Replaces any earlier offer and returns the secret, which exists nowhere else.
pub fn offer(root: &Path, scopes: &[Scope]) -> Result<String> { offer_for(root, scopes, OFFER_TTL) }
pub fn offer_for(root: &Path, scopes: &[Scope], ttl: Duration) -> Result<String> {
    let secret = random_hex(32)?;
    let offer = Offer { secret_sha256: util::sha256(&secret, 64), scopes: normalize_scopes(scopes), expires: Instant::now() + ttl };
    OFFERS.lock().unwrap_or_else(|e| e.into_inner()).insert(root.into(), offer);
    Ok(secret)
}
pub fn cancel_offer(root: &Path) { OFFERS.lock().unwrap_or_else(|e| e.into_inner()).remove(root); }
/// Seconds left and scopes of the open offer.
pub fn pending_offer(root: &Path) -> Option<(u64, Vec<Scope>)> {
    let offers = OFFERS.lock().unwrap_or_else(|e| e.into_inner());
    let o = offers.get(root)?;
    let left = o.expires.saturating_duration_since(Instant::now());
    (!left.is_zero()).then(|| (left.as_secs(), o.scopes.clone()))
}

#[derive(Debug, PartialEq)]
pub enum PairError { RateLimited, Invalid, Store(String) }

fn attempt_allowed(root: &Path) -> bool {
    let (mut all, now) = (ATTEMPTS.lock().unwrap_or_else(|e| e.into_inner()), Instant::now());
    let seen = all.entry(root.into()).or_default();
    while seen.front().is_some_and(|t| now.duration_since(*t) >= PAIR_WINDOW) { seen.pop_front(); }
    if seen.len() >= PAIR_ATTEMPTS { return false; }
    seen.push_back(now);
    true
}

/// Redeems the offer for a device token. The offer is taken before the device is written, so it works once at most;
/// a wrong secret leaves it open. The right one is never held up: otherwise anyone could keep the owner out with wrong
/// ones, which 256 bits make useless in any number.
pub fn pair(root: &Path, secret: &str, name: &str) -> std::result::Result<(Device, String), PairError> {
    let hash = util::sha256(secret, 64);
    let offer = {
        let mut offers = OFFERS.lock().unwrap_or_else(|e| e.into_inner());
        let fits = |o: &Offer| constant_time_eq(o.secret_sha256.as_bytes(), hash.as_bytes()) && Instant::now() < o.expires;
        if remote_config::enabled(root) && offers.get(root).is_some_and(fits) { offers.remove(root) } else { None }
    };
    let Some(offer) = offer else { return Err(if attempt_allowed(root) { PairError::Invalid } else { PairError::RateLimited }) };
    create(root, &offer.scopes, name).map_err(PairError::Store)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::server::remote::test_support::{enabled_root, paired};

    fn edit(root: &Path, f: impl FnOnce(&mut Value)) {
        let mut doc = util::read_json(&path(root));
        f(&mut doc["devices"][0]);
        util::write_json(&path(root), &doc).unwrap();
    }
    fn days_ago(days: i64) -> Value { json!((chrono::Local::now() - chrono::Duration::days(days)).to_rfc3339()) }

    #[test]
    fn tokens_are_stored_hashed_and_expire_when_idle() {
        let root = enabled_root();
        let r = root.path();
        let (d, token) = paired(r, &[Scope::Approve]);
        assert!(token.len() == 68 && token.starts_with("zrt_") && d.id.len() == 16);
        assert_eq!(d.scopes, [Scope::Read, Scope::Approve]);
        let text = util::read_text(&path(r)).unwrap();
        assert!(!text.contains(&token) && text.contains(&util::sha256(&token, 64)));
        assert!(d.view().get("token_sha256").is_none());
        #[cfg(unix)]
        { use std::os::unix::fs::PermissionsExt; assert_eq!(std::fs::metadata(path(r)).unwrap().permissions().mode() & 0o777, 0o600); }
        assert_eq!(authenticate(r, &token).map(|x| x.id), Some(d.id.clone()));
        for bad in ["", "zrt_", &token[4..], &format!("{token} "), &util::sha256(&token, 64)] { assert!(authenticate(r, bad).is_none(), "{bad}"); }
        // A recent use is not rewritten, an older one is; 30 idle days (or a bad time) end the pairing.
        let before = util::read_text(&path(r)).unwrap();
        assert!(authenticate(r, &token).is_some() && util::read_text(&path(r)).unwrap() == before);
        edit(r, |x| x["last_used_at"] = days_ago(29));
        assert!(authenticate(r, &token).is_some());
        assert!(list(r).unwrap()[0].idle_secs().unwrap() < 60);
        for bad in [days_ago(31), days_ago(-3), json!("yesterday"), json!("")] {
            edit(r, |x| x["last_used_at"] = bad.clone());
            assert!(authenticate(r, &token).is_none() && !still_valid(r, &d.id) && list(r).unwrap()[0].expired(), "{bad}");
        }
        // Expired records go with the next write.
        let (other, _) = paired(r, &[]);
        assert_eq!(list(r).unwrap().iter().map(|x| x.id.clone()).collect::<Vec<_>>(), std::slice::from_ref(&other.id));
        assert!(revoke(r, &other.id).unwrap() && !revoke(r, &other.id).unwrap() && !still_valid(r, &other.id));
    }

    #[test]
    fn a_stream_check_needs_the_feature_on() {
        let root = enabled_root();
        let (d, _) = paired(root.path(), &[]);
        assert!(still_valid(root.path(), &d.id) && !still_valid(root.path(), "dev_other"));
        std::fs::remove_file(remote_config::path(root.path())).unwrap();
        assert!(!still_valid(root.path(), &d.id));
    }

    #[test]
    fn a_corrupt_store_authenticates_nobody_and_is_kept() {
        let root = enabled_root();
        let r = root.path();
        let (d, token) = paired(r, &Scope::ALL);
        std::fs::write(path(r), "{\"devices\": [oops").unwrap();
        assert!(authenticate(r, &token).is_none() && !still_valid(r, &d.id) && revoke(r, &d.id).is_err() && list(r).is_err());
        let secret = offer(r, &[]).unwrap();
        assert!(matches!(pair(r, &secret, "x"), Err(PairError::Store(_))));
        assert_eq!(pair(r, &secret, "x").err(), Some(PairError::Invalid), "the offer stays used up");
        assert_eq!(util::read_text(&path(r)).unwrap(), "{\"devices\": [oops");
    }

    #[test]
    fn offers_are_single_use_replaceable_and_expire() {
        let root = enabled_root();
        let r = root.path();
        assert_eq!(pair(r, "", "x").err(), Some(PairError::Invalid), "no offer");
        let old = offer(r, &[]).unwrap();
        let secret = offer(r, &[Scope::Operate]).unwrap();
        assert_eq!(pair(r, &old, "x").err(), Some(PairError::Invalid), "replaced");
        assert!(pending_offer(r).is_some(), "a wrong secret does not use up the offer");
        let (d, _) = pair(r, &secret, &format!(" Fi\u{7}nd\n {}", "字".repeat(80))).unwrap();
        assert!(d.name.starts_with("Find ") && d.name.chars().count() == 60 && d.scopes == [Scope::Read, Scope::Operate], "{}", d.name);
        assert_eq!(pair(r, &secret, "x").err(), Some(PairError::Invalid), "used");
        let secret = offer_for(r, &[], Duration::ZERO).unwrap();
        assert!(pending_offer(r).is_none());
        assert_eq!(pair(r, &secret, "x").err(), Some(PairError::Invalid), "expired");
        let secret = offer(r, &[]).unwrap();
        cancel_offer(r);
        assert_eq!(pair(r, &secret, "x").err(), Some(PairError::Invalid), "cancelled");
        let secret = offer(r, &[]).unwrap();
        assert_eq!(pair(r, &secret, " \u{0} ").unwrap().0.name, "Phone");
    }

    #[test]
    fn concurrent_redemption_succeeds_exactly_once() {
        let root = enabled_root();
        let r = root.path();
        let secret = offer(r, &Scope::ALL).unwrap();
        let barrier = std::sync::Barrier::new(16);
        let results: Vec<_> = std::thread::scope(|sc| {
            let hs: Vec<_> = (0..16).map(|_| sc.spawn(|| { barrier.wait(); pair(r, &secret, "x").map(|_| ()) })).collect();
            hs.into_iter().map(|h| h.join().unwrap()).collect()
        });
        assert_eq!(results.iter().filter(|x| x.is_ok()).count(), 1, "{results:?}");
        assert_eq!(results.iter().filter(|x| **x == Err(PairError::RateLimited)).count(), 5);
        assert_eq!(list(r).unwrap().len(), 1);
    }

    #[test]
    fn wrong_secrets_are_limited_and_never_keep_the_right_one_out() {
        let root = enabled_root();
        let r = root.path();
        let secret = offer(r, &[]).unwrap();
        for _ in 0..10 { assert_eq!(pair(r, "guess", "x").err(), Some(PairError::Invalid)); }
        assert_eq!(pair(r, "guess", "x").err(), Some(PairError::RateLimited));
        assert!(pair(r, &secret, "x").is_ok());
        for t in ATTEMPTS.lock().unwrap().get_mut(r).unwrap() { *t = t.checked_sub(PAIR_WINDOW).expect("uptime over a minute"); }
        assert_eq!(pair(r, "guess", "x").err(), Some(PairError::Invalid));
    }
}
