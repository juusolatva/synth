//! Mixer edits for the mirror test, described by plain numbers and resolved
//! against the project at the time they run (so any sequence is meaningful
//! and failed edits are simply refused).

use engine::effects::param_descs;
use project::dirty::{StripFlag, StripParam};
use project::edit::Edit;
use project::ids::{ReturnId, StripId, TrackId};
use project::model::{
    EffectKind, InsertModel, InstrumentRef, LimiterModel, Output, PanLaw, Project, ReturnModel,
    SendModel, StripModel, Track,
};
use proptest::prelude::*;

#[derive(Debug, Clone)]
pub(super) enum MixerAction {
    Param {
        t: u8,
        which: u8,
        v: f32,
    },
    Flag {
        t: u8,
        solo: bool,
        on: bool,
    },
    SoloSafe {
        t: u8,
        v: u8,
    },
    AddInsert {
        t: u8,
        filter: bool,
        at: u8,
    },
    RemoveInsert {
        t: u8,
        at: u8,
    },
    MoveInsert {
        t: u8,
        from: u8,
        to: u8,
    },
    InsertParam {
        t: u8,
        at: u8,
        key: u8,
        v: Option<f32>,
    },
    Bypass {
        t: u8,
        at: u8,
        on: bool,
    },
    AddSend {
        track: u8,
        ret: u8,
        level: f32,
        pre: bool,
    },
    RemoveSend {
        track: u8,
        at: u8,
    },
    AddReturn,
    RemoveReturn(u8),
    RenameReturn(u8),
    PanLaw(u8),
    Limiter {
        ceiling: f32,
        release: f32,
    },
    Output {
        track: u8,
        none: bool,
    },
    AddTrack,
    RemoveTrack(u8),
    SetStrip {
        track: u8,
        fader: f32,
    },
    SetMixer {
        fader: f32,
        law: u8,
        drop_return: bool,
    },
}

fn level() -> impl Strategy<Value = f32> {
    -70.0f32..8.0
}

pub(super) fn action() -> impl Strategy<Value = MixerAction> {
    use MixerAction as M;
    let idx = 0u8..8;
    prop_oneof![
        4 => (idx.clone(), 0u8..3, level()).prop_map(|(t, which, v)| M::Param { t, which, v }),
        2 => (idx.clone(), any::<bool>(), any::<bool>()).prop_map(|(t, solo, on)| M::Flag { t, solo, on }),
        1 => (idx.clone(), 0u8..3).prop_map(|(t, v)| M::SoloSafe { t, v }),
        3 => (idx.clone(), any::<bool>(), idx.clone()).prop_map(|(t, filter, at)| M::AddInsert { t, filter, at }),
        2 => (idx.clone(), idx.clone()).prop_map(|(t, at)| M::RemoveInsert { t, at }),
        2 => (idx.clone(), idx.clone(), idx.clone()).prop_map(|(t, from, to)| M::MoveInsert { t, from, to }),
        3 => (idx.clone(), idx.clone(), 0u8..16, prop::option::of(0.0f32..1.0))
            .prop_map(|(t, at, key, v)| M::InsertParam { t, at, key, v }),
        2 => (idx.clone(), idx.clone(), any::<bool>()).prop_map(|(t, at, on)| M::Bypass { t, at, on }),
        2 => (idx.clone(), idx.clone(), level(), any::<bool>())
            .prop_map(|(track, ret, level, pre)| M::AddSend { track, ret, level, pre }),
        1 => (idx.clone(), idx.clone()).prop_map(|(track, at)| M::RemoveSend { track, at }),
        2 => Just(M::AddReturn),
        1 => idx.clone().prop_map(M::RemoveReturn),
        1 => idx.clone().prop_map(M::RenameReturn),
        1 => (0u8..4).prop_map(M::PanLaw),
        1 => (-24.0f32..0.0, 1.0f32..2000.0).prop_map(|(ceiling, release)| M::Limiter { ceiling, release }),
        1 => (idx.clone(), any::<bool>()).prop_map(|(track, none)| M::Output { track, none }),
        2 => Just(M::AddTrack),
        1 => idx.clone().prop_map(M::RemoveTrack),
        1 => (idx.clone(), level()).prop_map(|(track, fader)| M::SetStrip { track, fader }),
        1 => (level(), 0u8..4, any::<bool>()).prop_map(|(fader, law, drop_return)| M::SetMixer { fader, law, drop_return }),
    ]
}

fn pick<T: Copy>(items: &[T], n: u8) -> Option<T> {
    (!items.is_empty()).then(|| items[usize::from(n) % items.len()])
}

/// Tracks, returns, then master.
fn strips(p: &Project) -> Vec<StripId> {
    let tracks = p.tracks.iter().map(|t| StripId::Track(t.id));
    let returns = p.mixer.returns.iter().map(|r| StripId::Return(r.id));
    tracks.chain(returns).chain([StripId::Master]).collect()
}

fn inserts_of(p: &Project, id: StripId) -> &[InsertModel] {
    match id {
        StripId::Track(t) => p
            .tracks
            .iter()
            .find(|x| x.id == t)
            .map_or(&[], |x| &x.strip.inserts),
        StripId::Return(r) => p
            .mixer
            .returns
            .iter()
            .find(|x| x.id == r)
            .map_or(&[], |x| &x.strip.inserts),
        StripId::Master => &p.mixer.master.inserts,
    }
}

fn track_ids(p: &Project) -> Vec<TrackId> {
    p.tracks.iter().map(|t| t.id).collect()
}

fn law(n: u8) -> PanLaw {
    [
        PanLaw::Zero,
        PanLaw::Minus3dB,
        PanLaw::Minus4_5dB,
        PanLaw::Minus6dB,
    ][usize::from(n) % 4]
}

fn insert_model(filter: bool) -> InsertModel {
    InsertModel {
        kind: if filter {
            EffectKind::Filter
        } else {
            EffectKind::Eq
        },
        ..InsertModel::default()
    }
}

fn param_edit(p: &Project, t: u8, which: u8, v: f32) -> Option<Edit> {
    let param = [StripParam::FaderDb, StripParam::TrimDb, StripParam::Pan][usize::from(which) % 3];
    let value = if param == StripParam::Pan {
        v / 40.0
    } else {
        v
    };
    Some(Edit::SetStripParam {
        target: pick(&strips(p), t)?,
        param,
        value,
    })
}

fn flag_edit(p: &Project, t: u8, solo: bool, on: bool) -> Option<Edit> {
    let flag = if solo {
        StripFlag::Solo
    } else {
        StripFlag::Mute
    };
    Some(Edit::SetStripFlag {
        target: pick(&strips(p), t)?,
        flag,
        value: on,
    })
}

fn insert_param_edit(p: &Project, (t, at): (u8, u8), key: u8, v: Option<f32>) -> Option<Edit> {
    let target = pick(&strips(p), t)?;
    let index = usize::from(at) % inserts_of(p, target).len().max(1);
    let kind = inserts_of(p, target).get(index)?.kind;
    let descs = param_descs(kind);
    let d = descs.get(usize::from(key) % descs.len().max(1))?;
    let value = v.map(|v| d.min + v * (d.max - d.min));
    Some(Edit::SetInsertParam {
        target,
        index,
        key: d.key.to_owned(),
        value,
    })
}

fn insert_edit(p: &Project, a: &MixerAction) -> Option<Edit> {
    use MixerAction as M;
    let at_of = |t: u8, at: u8, extra: usize| {
        let target = pick(&strips(p), t)?;
        let n = inserts_of(p, target).len() + extra;
        (n > 0).then(|| (target, usize::from(at) % n))
    };
    match *a {
        M::AddInsert { t, filter, at } => {
            let (target, index) = at_of(t, at, 1)?;
            Some(Edit::AddInsert {
                target,
                index,
                insert: insert_model(filter),
            })
        }
        M::RemoveInsert { t, at } => {
            let (target, index) = at_of(t, at, 0)?;
            Some(Edit::RemoveInsert { target, index })
        }
        M::MoveInsert { t, from, to } => {
            let (target, from) = at_of(t, from, 0)?;
            let n = inserts_of(p, target).len();
            Some(Edit::MoveInsert {
                target,
                from,
                to: usize::from(to) % n,
            })
        }
        M::InsertParam { t, at, key, v } => insert_param_edit(p, (t, at), key, v),
        M::Bypass { t, at, on } => {
            let (target, index) = at_of(t, at, 0)?;
            Some(Edit::SetInsertBypass {
                target,
                index,
                bypass: on,
            })
        }
        _ => None,
    }
}

fn send_edit(p: &Project, a: &MixerAction) -> Option<Edit> {
    use MixerAction as M;
    match *a {
        M::AddSend {
            track,
            ret,
            level,
            pre,
        } => {
            let to = pick(
                &p.mixer.returns.iter().map(|r| r.id).collect::<Vec<_>>(),
                ret,
            )?;
            let send = SendModel {
                to,
                level_db: level,
                pre_fader: pre,
            };
            Some(Edit::AddSend {
                track: pick(&track_ids(p), track)?,
                index: 0,
                send,
            })
        }
        M::RemoveSend { track, at } => {
            let track = pick(&track_ids(p), track)?;
            let n = p.tracks.iter().find(|t| t.id == track)?.strip.sends.len();
            (n > 0).then(|| Edit::RemoveSend {
                track,
                index: usize::from(at) % n,
            })
        }
        _ => None,
    }
}

fn new_return(p: &Project) -> Option<ReturnModel> {
    let slot = p.free_return_slot()?;
    let id = ReturnId(p.next_id);
    Some(ReturnModel {
        id,
        name: format!("Return {}", slot.0 + 1),
        strip: StripModel::default(),
        slot,
    })
}

fn new_track(p: &Project) -> Option<Track> {
    Some(Track {
        id: TrackId(p.next_id),
        name: "Added".into(),
        instrument: InstrumentRef::Synth(p.patches.first()?.id),
        slot: p.free_slot()?,
        ..Track::default()
    })
}

fn structure_edit(p: &Project, a: &MixerAction) -> Option<Edit> {
    use MixerAction as M;
    let returns: Vec<ReturnId> = p.mixer.returns.iter().map(|r| r.id).collect();
    match *a {
        M::AddReturn => Some(Edit::AddReturn {
            index: p.mixer.returns.len(),
            ret: new_return(p)?,
        }),
        M::RemoveReturn(n) => Some(Edit::RemoveReturn {
            id: pick(&returns, n)?,
        }),
        M::RenameReturn(n) => Some(Edit::SetReturnName {
            id: pick(&returns, n)?,
            name: format!("R{n}"),
        }),
        M::AddTrack => Some(Edit::AddTrack {
            index: p.tracks.len(),
            track: new_track(p)?,
        }),
        M::RemoveTrack(n) => Some(Edit::RemoveTrack {
            id: pick(&track_ids(p), n)?,
        }),
        M::Output { track, none } => {
            let output = if none { Output::None } else { Output::Master };
            Some(Edit::SetOutput {
                track: pick(&track_ids(p), track)?,
                output,
            })
        }
        _ => None,
    }
}

fn whole_edit(p: &Project, a: &MixerAction) -> Option<Edit> {
    use MixerAction as M;
    match *a {
        M::SetStrip { track, fader } => {
            let t = p
                .tracks
                .iter()
                .find(|t| Some(t.id) == pick(&track_ids(p), track))?;
            let strip = StripModel {
                fader_db: fader,
                ..t.strip.clone()
            };
            Some(Edit::SetStrip { track: t.id, strip })
        }
        M::SetMixer {
            fader,
            law: l,
            drop_return,
        } => {
            let mut mixer = p.mixer.clone();
            mixer.pan_law = law(l);
            mixer.master.fader_db = fader;
            if drop_return {
                mixer.returns.pop();
            }
            Some(Edit::SetMixer { mixer })
        }
        _ => None,
    }
}

/// The edit `a` means in the project `p`, if it means anything there.
pub(super) fn resolve(p: &Project, a: &MixerAction) -> Option<Edit> {
    use MixerAction as M;
    match *a {
        M::Param { t, which, v } => param_edit(p, t, which, v),
        M::Flag { t, solo, on } => flag_edit(p, t, solo, on),
        M::SoloSafe { t, v } => Some(Edit::SetSoloSafe {
            target: pick(&strips(p), t)?,
            value: [None, Some(false), Some(true)][usize::from(v) % 3],
        }),
        M::PanLaw(n) => Some(Edit::SetPanLaw { law: law(n) }),
        M::Limiter { ceiling, release } => Some(Edit::SetMasterLimiter {
            limiter: LimiterModel {
                ceiling_db: ceiling,
                release_ms: release,
            },
        }),
        M::AddInsert { .. }
        | M::RemoveInsert { .. }
        | M::MoveInsert { .. }
        | M::InsertParam { .. }
        | M::Bypass { .. } => insert_edit(p, a),
        M::AddSend { .. } | M::RemoveSend { .. } => send_edit(p, a),
        M::SetStrip { .. } | M::SetMixer { .. } => whole_edit(p, a),
        _ => structure_edit(p, a),
    }
}

/// A group of actions, resolved one after the other against the start state.
pub(super) fn resolve_group(p: &Project, actions: &[MixerAction]) -> Option<Edit> {
    let edits: Vec<Edit> = actions.iter().filter_map(|a| resolve(p, a)).collect();
    (!edits.is_empty()).then_some(Edit::Group(edits))
}
