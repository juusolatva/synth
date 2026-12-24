//! Clamping and checking shared by loading a file and applying edits.
//!
//! Two kinds of problem are handled differently. Out-of-range *numbers* are
//! clamped (NaN becomes the default), since they are easy to repair and a
//! hand-edited file should still open. *Structural* problems (duplicate ids,
//! dangling references, overlapping clips, ...) are reported by name and
//! not fixed. The one exception is a return's output: a return cannot be
//! key-only, so [`clamp_return_strip`] forces it to the master.

use std::collections::BTreeSet;

use crate::automation::{
    check_no_lanes, check_track_lanes, normalize_insert_lanes, normalize_track_lanes,
};
use crate::ids::{
    KitId, MAX_CHANNEL_INSERTS, MAX_INSERTS, MAX_RETURNS, MAX_TRACKS, NoteId, PatchId, PatternId,
    ReturnId, Slot, TrackId,
};
use crate::model::{
    Clip, InsertModel, InstrumentRef, KitSpec, LimiterModel, LoopRegion, MAX_CHOKE, MAX_PADS,
    MasterModel, Note, Output, Pattern, Project, ReturnModel, StripModel, TempoPoint, Track,
};
use crate::patch::PatchSpec;
use crate::routing::build_routing;
use crate::timing::{PPQ, Tick};

/// Largest tick value accepted anywhere (about 2^40, hours at any tempo).
/// Keeps tick arithmetic far away from `i64` overflow.
pub const MAX_TICK: Tick = 1 << 40;

/// Tempo limits in beats per minute.
pub const BPM_RANGE: (f32, f32) = (20.0, 999.0);

/// Highest fader and send level in dB (PLAN.md 5.2).
pub const FADER_MAX_DB: f32 = 6.0;

/// Lowest fader and send level in dB.
pub const FADER_MIN_DB: f32 = -120.0;

fn clamp_f32(v: f32, lo: f32, hi: f32, default: f32) -> f32 {
    if v.is_nan() { default } else { v.clamp(lo, hi) }
}

/// Clamps a tempo (NaN becomes 120).
#[must_use]
pub fn clamp_bpm(bpm: f32) -> f32 {
    clamp_f32(bpm, BPM_RANGE.0, BPM_RANGE.1, 120.0)
}

/// Clamps a pattern's length (`1..=MAX_TICK`) and swing (`0..=1`).
pub fn clamp_pattern_props(length: &mut Tick, swing: &mut f32) {
    *length = (*length).clamp(1, MAX_TICK);
    *swing = clamp_f32(*swing, 0.0, 1.0, 0.0);
}

/// Clamps a note: start `0..=MAX_TICK`, length `1..=MAX_TICK`, pitch `0..=127`, velocity `1..=127`.
pub fn clamp_note(n: &mut Note) {
    n.start = n.start.clamp(0, MAX_TICK);
    n.length = n.length.clamp(1, MAX_TICK);
    n.pitch = n.pitch.min(127);
    n.velocity = n.velocity.clamp(1, 127);
}

/// Clamps a kit's numbers (note and tune `0..=127`, choke `0..=8`) and sorts
/// its pads by note.
pub fn clamp_kit(kit: &mut KitSpec) {
    for pad in &mut kit.pads {
        pad.note = pad.note.min(127);
        pad.tune = pad.tune.min(127);
        pad.choke = pad.choke.min(MAX_CHOKE);
    }
    kit.pads.sort_by_key(|p| p.note);
}

/// Reports a kit without pads or with more than [`MAX_PADS`], two pads on one
/// note and pads naming a patch that is not in `patches`.
pub fn check_kit(kit: &KitSpec, patches: &BTreeSet<PatchId>, problems: &mut Vec<String>) {
    let owner = format!("kit \"{}\"", kit.name);
    if kit.pads.is_empty() || kit.pads.len() > MAX_PADS {
        problems.push(format!(
            "{owner}: {} pads, but a kit has 1 to {MAX_PADS}",
            kit.pads.len()
        ));
    }
    let mut notes = BTreeSet::new();
    for pad in &kit.pads {
        if !notes.insert(pad.note) {
            problems.push(format!("{owner}: two pads on note {}", pad.note));
        }
        if !patches.contains(&pad.patch()) {
            problems.push(format!(
                "{owner}: pad on note {} names missing patch {}",
                pad.note,
                pad.patch().0
            ));
        }
    }
}

/// Clamps a clip: start and offset `0..=MAX_TICK`, length `1..=MAX_TICK`.
pub fn clamp_clip(c: &mut Clip) {
    c.start = c.start.clamp(0, MAX_TICK);
    c.length = c.length.clamp(1, MAX_TICK);
    c.offset = c.offset.clamp(0, MAX_TICK);
}

/// Clamps a trim in dB: -60..=24 (NaN becomes 0).
#[must_use]
pub fn clamp_trim_db(v: f32) -> f32 {
    clamp_f32(v, -60.0, 24.0, 0.0)
}

/// Clamps a fader in dB: -120..=6 (NaN becomes 0).
#[must_use]
pub fn clamp_fader_db(v: f32) -> f32 {
    clamp_f32(v, FADER_MIN_DB, FADER_MAX_DB, 0.0)
}

/// Clamps a pan: -1..=1 (NaN becomes centre).
#[must_use]
pub fn clamp_pan(v: f32) -> f32 {
    clamp_f32(v, -1.0, 1.0, 0.0)
}

/// Clamps a send level in dB: -120..=6 (NaN becomes off).
#[must_use]
pub fn clamp_send_db(v: f32) -> f32 {
    clamp_f32(v, FADER_MIN_DB, FADER_MAX_DB, FADER_MIN_DB)
}

/// Drops non-finite insert parameters and normalises the insert's lanes.
pub fn clamp_insert(ins: &mut InsertModel) {
    ins.params.retain(|_, v| v.is_finite());
    normalize_insert_lanes(ins);
}

/// Clamps a strip: trim -60..=24 dB, fader -120..=6 dB, pan -1..=1, send
/// level -120..=6 dB; non-finite insert parameters are dropped.
pub fn clamp_strip(s: &mut StripModel) {
    s.trim_db = clamp_trim_db(s.trim_db);
    s.fader_db = clamp_fader_db(s.fader_db);
    s.pan = clamp_pan(s.pan);
    for send in &mut s.sends {
        send.level_db = clamp_send_db(send.level_db);
    }
    s.inserts.iter_mut().for_each(clamp_insert);
}

/// Clamps a return's strip like [`clamp_strip`] and forces its output to master
/// (a return cannot be key-only). Sends are not touched: a return with sends is
/// a structural error, see [`check_return_rules`].
pub fn clamp_return_strip(s: &mut StripModel) {
    clamp_strip(s);
    s.output = Output::Master;
}

/// Clamps the master bus: fader -120..=6 dB, limiter ceiling -24..=0 dB,
/// release 1..=2000 ms.
pub fn clamp_master(m: &mut MasterModel) {
    m.fader_db = clamp_fader_db(m.fader_db);
    clamp_limiter(&mut m.limiter);
    m.inserts.iter_mut().for_each(clamp_insert);
}

/// Clamps the master limiter: ceiling -24..=0 dB, release 1..=2000 ms.
pub fn clamp_limiter(l: &mut LimiterModel) {
    let d = LimiterModel::default();
    l.ceiling_db = clamp_f32(l.ceiling_db, -24.0, 0.0, d.ceiling_db);
    l.release_ms = clamp_f32(l.release_ms, 1.0, 2000.0, d.release_ms);
}

/// Reports too many returns, returns that have sends (returns have none) and
/// automation lanes on a return.
pub fn check_return_rules(returns: &[ReturnModel], problems: &mut Vec<String>) {
    if returns.len() > MAX_RETURNS {
        problems.push(format!(
            "{} returns, but at most {MAX_RETURNS} are supported",
            returns.len()
        ));
    }
    for r in returns.iter().filter(|r| !r.strip.sends.is_empty()) {
        problems.push(format!("return \"{}\": returns cannot have sends", r.name));
    }
    for r in returns {
        let owner = format!("return \"{}\"", r.name);
        check_no_lanes(&owner, &r.strip.inserts, problems);
    }
}

/// Reports too many inserts and more than one send to the same return.
pub fn check_strip_limits(owner: &str, strip: &StripModel, problems: &mut Vec<String>) {
    check_insert_count(owner, &strip.inserts, problems);
    let mut seen = BTreeSet::new();
    for s in &strip.sends {
        if !seen.insert(s.to) {
            problems.push(format!("{owner}: two sends to return {}", s.to.0));
        }
    }
}

/// Reports more than [`MAX_INSERTS`] inserts.
pub fn check_insert_count(owner: &str, inserts: &[InsertModel], problems: &mut Vec<String>) {
    if inserts.len() > MAX_INSERTS {
        problems.push(format!(
            "{owner}: {} inserts, but at most {MAX_INSERTS} are supported",
            inserts.len()
        ));
    }
}

/// Gives every return a slot: one it already had in `old` (same id) if free,
/// otherwise the lowest free one. With an empty `old` that is file order.
/// Slots past [`MAX_RETURNS`] saturate (such a project is rejected anyway).
pub fn assign_return_slots(returns: &mut [ReturnModel], old: &[ReturnModel]) {
    let mut used = 0u16;
    let mut kept = vec![false; returns.len()];
    for (r, keep) in returns.iter_mut().zip(&mut kept) {
        let Some(o) = old.iter().find(|o| o.id == r.id) else {
            continue;
        };
        if usize::from(o.slot.0) < MAX_RETURNS && used & (1 << o.slot.0) == 0 {
            used |= 1 << o.slot.0;
            r.slot = o.slot;
            *keep = true;
        }
    }
    for (r, keep) in returns.iter_mut().zip(kept) {
        if keep {
            continue;
        }
        let free = (0..=u8::try_from(MAX_RETURNS - 1).unwrap_or(7)).find(|s| used & (1 << s) == 0);
        r.slot = Slot(free.unwrap_or(u8::MAX));
        used |= free.map_or(0, |s| 1 << s);
    }
}

/// True if every return already has its own slot below [`MAX_RETURNS`] (an
/// inverse edit carries the slots it had; callers building new returns leave
/// the default slot, which collides and is then reassigned).
#[must_use]
pub fn return_slots_usable(returns: &[ReturnModel]) -> bool {
    let mut used = 0u16;
    returns.iter().all(|r| {
        let bit = 1u16.checked_shl(u32::from(r.slot.0)).unwrap_or(0);
        let fresh = usize::from(r.slot.0) < MAX_RETURNS && used & bit == 0;
        used |= bit;
        fresh
    })
}

/// Checks a time signature: numerator 1..=32, denominator a power of two 1..=32.
#[must_use]
pub fn time_signature_ok(sig: (u8, u8)) -> bool {
    (1..=32).contains(&sig.0) && (1..=32).contains(&sig.1) && sig.1.is_power_of_two()
}

/// Checks a tempo list: non-empty, starting at tick 0, strictly increasing,
/// no tick above [`MAX_TICK`].
pub fn check_tempo(tempo: &[TempoPoint], problems: &mut Vec<String>) {
    match tempo.first() {
        None => problems.push("the tempo list is empty".to_string()),
        Some(first) if first.tick != 0 => problems.push(format!(
            "the tempo list must start at tick 0, not {}",
            first.tick
        )),
        Some(_) => {}
    }
    if let Some(p) = tempo.iter().find(|p| p.tick > MAX_TICK) {
        problems.push(format!(
            "tempo point at tick {} is beyond the largest supported tick {MAX_TICK}",
            p.tick
        ));
    }
    for w in tempo.windows(2) {
        if w[1].tick <= w[0].tick {
            problems.push(format!(
                "tempo points must be strictly increasing in tick ({} then {})",
                w[0].tick, w[1].tick
            ));
        }
    }
}

/// Checks a loop region: `end > start`.
pub fn check_loop(region: Option<&LoopRegion>, problems: &mut Vec<String>) {
    if let Some(r) = region
        && r.end <= r.start
    {
        problems.push(format!(
            "the loop region must end after it starts (start {}, end {})",
            r.start, r.end
        ));
    }
}

/// Reports clips on one track that overlap (touching is fine). `clips` need not be sorted.
pub fn check_overlaps(track_name: &str, clips: &[Clip], problems: &mut Vec<String>) {
    let mut spans: Vec<(Tick, Tick)> = clips
        .iter()
        .map(|c| (c.start, c.start.saturating_add(c.length)))
        .collect();
    spans.sort_unstable();
    for w in spans.windows(2) {
        if w[1].0 < w[0].1 {
            problems.push(format!(
                "track \"{track_name}\": clips at tick {} and {} overlap",
                w[0].0, w[1].0
            ));
        }
    }
}

fn check_duplicates<I: Ord + Copy + std::fmt::Display>(
    kind: &str,
    items: impl Iterator<Item = (I, String)>,
    problems: &mut Vec<String>,
) {
    let mut seen = BTreeSet::new();
    for (id, name) in items {
        if !seen.insert(id) {
            problems.push(format!("duplicate {kind} id {id} (\"{name}\")"));
        }
    }
}

pub fn check_strip_refs(
    owner: &str,
    strip: &StripModel,
    returns: &BTreeSet<ReturnId>,
    tracks: &BTreeSet<TrackId>,
    problems: &mut Vec<String>,
) {
    for s in &strip.sends {
        if !returns.contains(&s.to) {
            problems.push(format!("{owner}: send to missing return {}", s.to.0));
        }
    }
    check_inserts_refs(owner, &strip.inserts, tracks, problems);
}

pub fn check_inserts_refs(
    owner: &str,
    inserts: &[InsertModel],
    tracks: &BTreeSet<TrackId>,
    problems: &mut Vec<String>,
) {
    for sc in inserts.iter().filter_map(|i| i.sidechain.as_ref()) {
        if !tracks.contains(&sc.track) {
            problems.push(format!(
                "{owner}: sidechain names missing track {}",
                sc.track.0
            ));
        }
    }
}

/// Clamps every number, sorts notes, assigns session ids and slots,
/// recomputes `next_id`, and collects structural problems. Returns
/// `Err(problems)` (non-empty) if any were found; the project is then
/// still normalised but must not be used.
///
/// Used on load. Session ids are assigned sequentially from 1.
pub fn validate_and_normalize(p: &mut Project) -> Result<(), Vec<String>> {
    let mut problems = Vec::new();
    normalize_numbers(p);
    assign_slots(p);
    check_structure(p, &mut problems);
    // After the checks, so a default entry for a missing patch is reported.
    p.channels
        .retain(|_, strip| *strip != StripModel::default());
    assign_session_state(p);
    if problems.is_empty() {
        Ok(())
    } else {
        Err(problems)
    }
}

fn normalize_numbers(p: &mut Project) {
    // Edits keep patches and patterns sorted by id and clips sorted by start,
    // so an edit and its inverse restore the same order.
    p.patches.sort_by_key(|x| x.id);
    p.patches.iter_mut().for_each(PatchSpec::clamp_params);
    p.drum_kits.sort_by_key(|x| x.id);
    p.drum_kits.iter_mut().for_each(clamp_kit);
    p.patterns.sort_by_key(|x| x.id);
    for pt in &mut p.timing.tempo {
        pt.bpm = clamp_bpm(pt.bpm);
        // Keeps tick arithmetic in `tempo_segments` clear of i64 overflow. Points that
        // collide after clamping are then reported as not strictly increasing.
        pt.tick = pt.tick.min(MAX_TICK);
    }
    if let Some(r) = &mut p.loop_region {
        r.start = r.start.clamp(0, MAX_TICK);
        r.end = r.end.clamp(0, MAX_TICK);
    }
    for pat in &mut p.patterns {
        clamp_pattern_props(&mut pat.length, &mut pat.swing);
        pat.notes.iter_mut().for_each(clamp_note);
        pat.sort_notes();
    }
    for t in &mut p.tracks {
        t.clips.iter_mut().for_each(clamp_clip);
        t.clips.sort_by_key(|c| c.start);
        clamp_strip(&mut t.strip);
        normalize_track_lanes(&mut t.automation);
    }
    for r in &mut p.mixer.returns {
        clamp_return_strip(&mut r.strip);
    }
    clamp_master(&mut p.mixer.master);
    p.channels.values_mut().for_each(clamp_strip);
}

fn check_timing(p: &Project, problems: &mut Vec<String>) {
    if p.timing.ppq != PPQ {
        problems.push(format!(
            "ppq is {} but this app only supports {PPQ}",
            p.timing.ppq
        ));
    }
    if !time_signature_ok(p.timing.time_signature) {
        let (n, d) = p.timing.time_signature;
        problems.push(format!(
            "time signature {n}/{d} is not valid (numerator 1..=32, denominator a power of two 1..=32)"
        ));
    }
    check_tempo(&p.timing.tempo, problems);
    check_loop(p.loop_region.as_ref(), problems);
}

/// `u32::MAX` is reserved: `next_id` saturates there, so it would never move past it.
fn check_reserved_ids(p: &Project, problems: &mut Vec<String>) {
    let ids = p
        .tracks
        .iter()
        .map(|t| ("track", t.id.0))
        .chain(p.patterns.iter().map(|x| ("pattern", x.id.0)))
        .chain(p.patches.iter().map(|x| ("patch", x.id.0)))
        .chain(p.drum_kits.iter().map(|x| ("kit", x.id.0)))
        .chain(p.mixer.returns.iter().map(|x| ("return", x.id.0)))
        .chain(
            p.tracks
                .iter()
                .flat_map(Track::lane_returns)
                .map(|r| ("return", r.0)),
        );
    for (kind, id) in ids.filter(|&(_, id)| id == u32::MAX) {
        problems.push(format!("{kind} id {id} is reserved"));
    }
}

fn check_all_duplicates(p: &Project, problems: &mut Vec<String>) {
    check_duplicates(
        "track",
        p.tracks.iter().map(|t| (t.id.0, t.name.clone())),
        problems,
    );
    check_duplicates(
        "pattern",
        p.patterns.iter().map(|t| (t.id.0, t.name.clone())),
        problems,
    );
    check_duplicates(
        "patch",
        p.patches.iter().map(|t| (t.id.0, t.name.clone())),
        problems,
    );
    check_duplicates(
        "kit",
        p.drum_kits.iter().map(|t| (t.id.0, t.name.clone())),
        problems,
    );
    check_duplicates(
        "return",
        p.mixer.returns.iter().map(|t| (t.id.0, t.name.clone())),
        problems,
    );
}

fn check_structure(p: &Project, problems: &mut Vec<String>) {
    check_timing(p, problems);
    if p.tracks.len() > MAX_TRACKS {
        problems.push(format!(
            "{} tracks, but at most {MAX_TRACKS} are supported",
            p.tracks.len()
        ));
    }
    check_all_duplicates(p, problems);
    check_reserved_ids(p, problems);

    let patterns: BTreeSet<PatternId> = p.patterns.iter().map(|x| x.id).collect();
    let patches: BTreeSet<PatchId> = p.patches.iter().map(|x| x.id).collect();
    let returns: BTreeSet<ReturnId> = p.mixer.returns.iter().map(|x| x.id).collect();
    let tracks: BTreeSet<TrackId> = p.tracks.iter().map(|x| x.id).collect();

    for kit in &p.drum_kits {
        check_kit(kit, &patches, problems);
    }
    let kits: BTreeSet<KitId> = p.drum_kits.iter().map(|x| x.id).collect();

    for t in &p.tracks {
        let owner = format!("track \"{}\"", t.name);
        check_track_instrument(t, (&patches, &kits), problems);
        for c in &t.clips {
            if !patterns.contains(&c.pattern) {
                problems.push(format!(
                    "{owner}: clip at tick {} names missing pattern {}",
                    c.start, c.pattern.0
                ));
            }
        }
        check_overlaps(&t.name, &t.clips, problems);
        check_strip_refs(&owner, &t.strip, &returns, &tracks, problems);
        check_strip_limits(&owner, &t.strip, problems);
        let lanes = (&t.automation, t.strip.inserts.as_slice());
        check_track_lanes(&owner, lanes, problems);
    }
    for r in &p.mixer.returns {
        let owner = format!("return \"{}\"", r.name);
        check_strip_refs(&owner, &r.strip, &returns, &tracks, problems);
        check_strip_limits(&owner, &r.strip, problems);
    }
    check_return_rules(&p.mixer.returns, problems);
    check_inserts_refs("master", &p.mixer.master.inserts, &tracks, problems);
    check_insert_count("master", &p.mixer.master.inserts, problems);
    check_no_lanes("master", &p.mixer.master.inserts, problems);
    check_channels(p, (&patches, &returns, &tracks), problems);
    check_routing(p, problems);
}

/// Reports a channel of a missing patch, with too many inserts or a bad send,
/// or with a field a channel does not have.
fn check_channels(
    p: &Project,
    (patches, returns, tracks): (&BTreeSet<PatchId>, &BTreeSet<ReturnId>, &BTreeSet<TrackId>),
    problems: &mut Vec<String>,
) {
    for (patch, strip) in &p.channels {
        let owner = format!("channel of patch {}", patch.0);
        if !patches.contains(patch) {
            problems.push(format!("{owner}: the patch is missing"));
        }
        if strip.inserts.len() > MAX_CHANNEL_INSERTS {
            problems.push(format!(
                "{owner}: {} inserts, but at most {MAX_CHANNEL_INSERTS} are supported",
                strip.inserts.len()
            ));
        }
        check_strip_refs(&owner, strip, returns, tracks, problems);
        check_strip_limits(&owner, strip, problems);
        check_channel_fields(&owner, strip, problems);
    }
}

/// Reports the fields that must stay at their defaults on a channel.
fn check_channel_fields(owner: &str, strip: &StripModel, problems: &mut Vec<String>) {
    let unused = [
        ("trim_db", strip.trim_db != 0.0),
        ("output", strip.output != Output::Master),
        ("solo", strip.solo),
        ("solo_safe", strip.solo_safe.is_some()),
        (
            "an insert sidechain",
            strip.inserts.iter().any(|i| i.sidechain.is_some()),
        ),
        (
            "an automation lane",
            strip.inserts.iter().any(|i| !i.automation.is_empty()),
        ),
    ];
    for (name, set) in unused {
        if set {
            problems.push(format!("{owner}: a channel cannot set {name}"));
        }
    }
}

/// Reports a track whose instrument names a missing patch or kit.
fn check_track_instrument(
    track: &Track,
    (patches, kits): (&BTreeSet<PatchId>, &BTreeSet<KitId>),
    problems: &mut Vec<String>,
) {
    let (kind, id, found) = match track.instrument {
        InstrumentRef::Synth(id) => ("patch", id.0, patches.contains(&id)),
        InstrumentRef::DrumKit(id) => ("kit", id.0, kits.contains(&id)),
    };
    if !found {
        problems.push(format!(
            "track \"{}\": instrument names missing {kind} {id}",
            track.name
        ));
    }
}

/// Runs the routing build and reports its error, unless the project is
/// already over the track or return limits (slots would be meaningless).
fn check_routing(p: &Project, problems: &mut Vec<String>) {
    if p.tracks.len() > MAX_TRACKS || p.mixer.returns.len() > MAX_RETURNS {
        return;
    }
    if let Err(e) = build_routing(p) {
        problems.push(e.to_string());
    }
}

/// Tracks get slots in track order, returns in file order. Done before the
/// structure check, which builds the routing table from slots.
fn assign_slots(p: &mut Project) {
    for (i, t) in p.tracks.iter_mut().enumerate() {
        t.slot = Slot(u8::try_from(i).unwrap_or(u8::MAX));
    }
    assign_return_slots(&mut p.mixer.returns, &[]);
}

fn assign_session_state(p: &mut Project) {
    let mut next = 1u64;
    for pat in &mut p.patterns {
        for n in &mut pat.notes {
            n.id = NoteId(next);
            next += 1;
        }
    }
    for t in &mut p.tracks {
        for c in &mut t.clips {
            c.id = crate::ids::ClipId(next);
            next += 1;
        }
    }
    p.next_session_id = next;
    p.recompute_next_id();
}

/// Returns the pattern with `id`, if any.
#[must_use]
pub fn find_pattern(p: &Project, id: PatternId) -> Option<&Pattern> {
    p.patterns.iter().find(|x| x.id == id)
}
