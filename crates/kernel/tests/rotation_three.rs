//! 7-5 §10 (block G): three devices of one person do random things — sign, swap their person's card, ask for their
//! own key of the later lock — while the table's three steps come in order at random moments: `test-dup` in use, the
//! first generation only verified, the first generation retired. After every signature: a reader with the drill switch
//! on takes it; a reader that knows the first generation only takes it in the first step and says `tooNew` from the
//! second on (for a device that has its later key); the same signature with its `also` torn off is `badSignature`
//! where the later key signed beside. Kept apart from `sync_three.rs` (the workspace's journal; another session's file).
//!
//! Eight seeds of 200 actions (`ROT_SEEDS` / `ROT_STEPS`; about half a minute), the long run with `--ignored`; `ROT_SEED=<n>` runs that one alone. The drill switch is
//! set for this thread only, so the first-generation reader is the same program with it off. Temporary folders and an
//! in-memory keychain only.

use onedesk_formats::keys::{self, drill};
use onedesk_formats::seal::{self, SealFile};
use onedesk_formats::{Reason, Signing};
use onedesk_kernel::person::Store;
use onedesk_kernel::secrets::SecretStoreHandle;

/// A small, fixed random number generator (xorshift64*), so a seed always does the same.
struct Rng(u64);

impl Rng {
    fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n.max(1) as u64) as usize
    }
    fn chance(&mut self, percent: u64) -> bool {
        self.next() % 100 < percent
    }
}

const LATER: &str = "test-dup";

fn env_or(name: &str, d: u64) -> u64 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(d)
}

/// What a reader makes of a block: the algorithms that signed, or why not.
fn read(block: &SealFile, drill_on: bool) -> Result<Vec<String>, Reason> {
    if drill_on {
        drill::enable_here();
    } else {
        drill::disable_here();
    }
    let out = match seal::verify_block(block, b"content", "publish", &|_| None) {
        Signing::Valid { by: Some(by), .. } => Ok(by.algs),
        Signing::Invalid { why } => Err(why),
        other => panic!("{other:?}"),
    };
    drill::enable_here();
    out
}

/// Whether the device's own view of its certificate lists its key of the later lock.
fn has_later(s: &Store) -> bool {
    let cur = s.current().unwrap();
    let p = s.me().unwrap();
    p.devices.get(&cur.device.device).is_some_and(|(c, _)| c.sign_keys().unwrap().iter().any(|k| keys::alg_of(k) == LATER))
}

/// One seed; how far the table went (0–3).
fn run(seed: u64, steps: u64) -> u8 {
    drill::enable_here();
    let mut rng = Rng::new(seed);
    let dir = tempfile::tempdir().unwrap();
    let ds: Vec<Store> = (0..3).map(|i| Store::new(dir.path().join(format!("d{i}")), SecretStoreHandle::memory().0)).collect();
    ds[0].create("Li", "", "d0", None, &[]).unwrap();
    for (i, d) in ds.iter().enumerate().skip(1) {
        let (req, check) = d.pair_request("123456", &format!("d{i}")).unwrap();
        let p = ds[0].admit(&req, &check).unwrap();
        d.join_with_card(&p).unwrap();
    }
    // 0: before the table moves; 1: test-dup in use; 2: ed25519 only verified; 3: ed25519 retired.
    let mut step = 0u8;
    let mut signed = 0;
    for n in 0..steps {
        let i = rng.below(3);
        let at = format!("seed {seed}, action {n}, step {step}, device d{i}");
        match rng.below(10) {
            // The table moves on, in order.
            0 if step < 3 && rng.chance(30) => {
                step += 1;
                if step == 1 {
                    ds[0].follow_table(&["ed25519", LATER]).unwrap();
                }
            }
            // A device asks for its later key; the custodian admits it, and the card comes back to it.
            1 | 2 if step >= 1 && i != 0 && !has_later(&ds[i]) => {
                let ask = ds[i].later_key_request(LATER).unwrap();
                let p = ds[0].admit_later_key(&ask).unwrap();
                if rng.chance(70) {
                    ds[i].merge_own(&p).unwrap();
                }
            }
            // Two devices swap their person's card.
            3 | 4 => {
                let j = (i + 1 + rng.below(2)) % 3;
                let p = ds[j].me().unwrap();
                ds[i].merge_own(&p).unwrap();
            }
            // A device signs.
            _ => {
                let later = has_later(&ds[i]);
                let block = seal::make_block(&ds[i].sealer_as(None, "publish", step < 2).unwrap(), b"content", true).unwrap();
                signed += 1;
                let want: Vec<String> = match (later, step >= 2) {
                    (false, _) => vec!["ed25519".into()],
                    (true, false) => vec!["ed25519".into(), LATER.into()],
                    (true, true) => vec![LATER.into()],
                };
                assert_eq!(read(&block, true).as_ref(), Ok(&want), "{at}: the new program");
                // The first-generation reader: takes the first step's, the later lock alone is too new for it.
                match read(&block, false) {
                    Ok(algs) => assert!(!(later && step >= 2) && algs == ["ed25519"], "{at}: {algs:?}"),
                    Err(why) => assert!(later && step >= 2 && why.is_too_new(), "{at}: {why:?}"),
                }
                // Torn off: the new program says so.
                if !block.also.is_empty() {
                    let mut torn = block.clone();
                    torn.also.clear();
                    assert_eq!(read(&torn, true), Err(Reason::BadSignature), "{at}: also torn off");
                }
                // Retired: what only the first generation signed counts only with a proof from before (the kernel's
                // `unproven`, `evidence.rs`); a device with its later key no longer signs that way.
                if step == 3 && later {
                    assert_eq!(keys::alg_of(&block.signature), LATER, "{at}");
                }
            }
        }
    }
    // In the end, after swapping everything: the same person everywhere, the later root key on every device.
    for _ in 0..2 {
        for i in 0..3 {
            for j in 0..3 {
                if i != j {
                    let p = ds[j].me().unwrap();
                    ds[i].merge_own(&p).unwrap();
                }
            }
        }
    }
    let views: Vec<_> = ds.iter().map(|d| d.me().unwrap()).collect();
    for v in &views[1..] {
        assert_eq!(v.root_keys, views[0].root_keys, "seed {seed}");
        assert_eq!(v.devices.keys().collect::<Vec<_>>(), views[0].devices.keys().collect::<Vec<_>>(), "seed {seed}");
    }
    if step >= 1 {
        assert_eq!(views[0].root_keys.iter().map(|k| keys::alg_of(&k.key)).collect::<Vec<_>>(), [LATER], "seed {seed}");
    }
    assert!(signed > 0, "seed {seed}");
    step
}

#[test]
fn three_devices_change_locks_at_random_moments() {
    if let Ok(s) = std::env::var("ROT_SEED") {
        run(s.parse().unwrap(), env_or("ROT_STEPS", 200));
        return;
    }
    let reached: Vec<u8> = (1..=env_or("ROT_SEEDS", 8)).map(|seed| run(seed, env_or("ROT_STEPS", 200))).collect();
    assert!(reached.contains(&3), "some seed goes through all three steps: {reached:?}");
}

#[test]
#[ignore]
fn three_devices_change_locks_at_random_moments_long() {
    for seed in 1..=200 {
        run(seed, 1_000);
    }
}
