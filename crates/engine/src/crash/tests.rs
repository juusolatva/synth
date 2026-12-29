use super::*;

/// Rates of their own, so that no other test shares these banks.
const ALONE: u32 = 11_025;
const GONE: u32 = 11_026;
const HELD: u32 = 11_027;
const BUSY: u32 = 11_028;

#[test]
fn a_rate_has_one_bank_while_it_is_held() {
    let first = bank(ALONE);
    assert!(Arc::ptr_eq(&first, &bank(ALONE)));
    assert_eq!((first.rate(), first.ready()), (ALONE, 0));
    assert!(!Arc::ptr_eq(&first, &bank(GONE)));
    let weak = Arc::downgrade(&first);
    drop(first);
    assert!(
        weak.upgrade().is_none(),
        "the registry holds no bank itself"
    );
}

#[test]
fn a_lookup_holds_no_bank_of_another_rate() {
    let [held, busy] = [HELD, BUSY].map(bank);
    let done = AtomicBool::new(false);
    let most = thread::scope(|scope| {
        scope.spawn(|| {
            while !done.load(Ordering::Relaxed) {
                assert!(Arc::ptr_eq(&busy, &bank(BUSY)));
            }
        });
        let counts = (0..2_000_000).map(|_| Arc::strong_count(&held));
        let most = counts.max();
        done.store(true, Ordering::Relaxed);
        most
    });
    assert_eq!(most, Some(1));
}

#[test]
fn slots_are_filled_in_the_order_of_their_numbers() {
    let order: Vec<usize> = Variation::ALL
        .iter()
        .flat_map(|&v| Strength::ALL.map(|s| slot_of(s, v)))
        .collect();
    assert_eq!(order, (0..SLOTS).collect::<Vec<_>>());
    let bank = CrashBank::private(48_000);
    bank.fill(SLOTS);
    assert_eq!(bank.ready(), 0);
    bank.put(1, vec![[1.0, 1.0]]);
    bank.fill(1);
    assert_eq!(bank.slot(1), Some(&[[1.0, 1.0]][..]));
    assert_eq!(bank.ready(), 1);
}

#[test]
fn a_dropped_bank_stops_its_worker() {
    let bank = CrashBank::private(48_000);
    let weak = Arc::downgrade(&bank);
    drop(bank);
    // Returns at once: nothing is left to calculate.
    fill_all(&weak);
}
