//! The stall watchdog: a stream that dies without raising an error.

use super::fake_backend::Rig;
use super::recovery::three_tracks;

#[test]
fn stall_watchdog_waits_for_the_grace_period() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.fake.render = false;
    rig.run(4900);
    assert_eq!(rig.fake.closes(), 0, "before startup_grace_ms");
    rig.run_until(400, |r| r.fake.closes() == 1);
    assert!(rig.now >= 5000 && rig.now < 5100, "{}", rig.now);
}

#[test]
fn stall_watchdog_rebuilds_a_stream_that_stops() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.run(3000);
    rig.fake.render = false;
    rig.run(1900);
    assert_eq!(rig.fake.closes(), 0, "under stall_ms of silence");
    rig.run_until(300, |r| r.fake.closes() == 1);
    rig.fake.render = true;
    rig.run_until_rebuilt(2);
}

#[test]
fn a_stream_that_keeps_rendering_is_never_rebuilt() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.run(30_000);
    assert_eq!(rig.fake.closes(), 0);
}

#[test]
fn stall_watchdog_ignores_a_ui_clock_jump() {
    let mut rig = Rig::start(three_tracks(), []);
    rig.run(3000);
    rig.fake.render = false;
    rig.now += 10_000;
    rig.step();
    rig.run(2);
    assert_eq!(
        rig.fake.closes(),
        0,
        "a large gap says nothing about the stream"
    );
}
