//! Helpers shared by the pointer tests of the screens (M12b): the render
//! probe, the terminal sizes and a viewport that carries the body rectangle.
//! The tests here check that the geometry app-core inverts is the geometry
//! the renderer draws, by finding glyphs in the rendered buffer.

use super::tests::{render_buffer, rows};
use super::{MIN_HEIGHT, MIN_WIDTH, viewport};
use app_core::{App, MixerView, ViewSnapshot, Viewport};
use ratatui::buffer::{Buffer, Cell};
use ratatui::layout::Rect;

/// Rows above the Mixer's block: transport (3) and tabs (1).
pub(super) const BODY_Y: u16 = 4;

/// A terminal size.
#[derive(Clone, Copy)]
pub(super) struct Size {
    pub(super) w: u16,
    pub(super) h: u16,
}
pub(super) const T100: Size = Size {
    w: MIN_WIDTH,
    h: MIN_HEIGHT,
};
pub(super) const T120: Size = Size { w: 120, h: 36 };

/// Cell access by strip index (`None` is the master) and offsets in the strip.
pub(super) struct Probe {
    pub(super) view: ViewSnapshot,
    pub(super) buffer: Buffer,
}

impl Probe {
    pub(super) fn new(app: &App, size: Size) -> Self {
        Self::of(app.view(), size)
    }

    pub(super) fn of(view: ViewSnapshot, size: Size) -> Self {
        let buffer = render_buffer(&view, size.w, size.h);
        Self { view, buffer }
    }

    pub(super) fn mixer(&self) -> &MixerView {
        self.view.mixer.as_ref().unwrap()
    }

    pub(super) fn xy(&self, strip: Option<usize>, col: u16, row: u16) -> (u16, u16) {
        let l = &self.mixer().layout;
        let x = match strip {
            Some(i) => l.first_strip_x + u16::try_from(i).unwrap() * l.strip_pitch,
            None => l.master_x,
        };
        (l.origin.0 + x + col, BODY_Y + l.origin.1 + row)
    }

    pub(super) fn cell(&self, strip: Option<usize>, col: u16, row: u16) -> &Cell {
        let (x, y) = self.xy(strip, col, row);
        &self.buffer[(x, y)]
    }

    /// The first bar row of the meter block (under the clip row).
    pub(super) fn bars_top(&self) -> u16 {
        self.mixer().layout.rows.meter_top + 1
    }

    pub(super) fn rows(&self) -> Vec<String> {
        rows(&self.buffer)
    }
}

/// The viewport of a `size` terminal as the frontend reports it, body
/// rectangle included (`Viewport::default()` has a zero-sized body).
pub(super) fn viewport_for(size: Size) -> Viewport {
    viewport(Rect::new(0, 0, size.w, size.h))
}

#[cfg(test)]
mod tests {
    use super::*;
    use app_core::MixerHit;
    use app_core::{ArrGeom, ClipPart, KeyChord, Target, fader_cap_row, hit_arr, hit_mixer};

    fn app_on(size: Size, screen_key: &str) -> App {
        let mut app = App::new();
        app.set_viewport(viewport_for(size));
        app.dispatch_key(screen_key.parse::<KeyChord>().unwrap());
        app
    }

    /// Every cell of the buffer whose symbol is `symbol`.
    fn cells_with(buffer: &Buffer, symbol: &str) -> Vec<(u16, u16)> {
        let area = buffer.area;
        (area.y..area.bottom())
            .flat_map(|y| (area.x..area.right()).map(move |x| (x, y)))
            .filter(|&(x, y)| buffer[(x, y)].symbol() == symbol)
            .collect()
    }

    /// Where `needle` starts in the rendered rows.
    fn find_text(buffer: &Buffer, needle: &str) -> (u16, u16) {
        let found = rows(buffer)
            .iter()
            .enumerate()
            .find_map(|(y, row)| Some((row.find(needle)?, y)));
        let (x, y) = found.unwrap_or_else(|| panic!("{needle} not drawn"));
        (u16::try_from(x).unwrap(), u16::try_from(y).unwrap())
    }

    #[test]
    fn viewport_for_carries_the_body_below_transport_and_tabs() {
        for size in [T100, T120] {
            let v = viewport_for(size);
            assert_eq!(
                (v.body.x, v.body.y, v.body.w, v.body.h),
                (0, BODY_Y, size.w, size.h - BODY_Y - 1)
            );
        }
    }

    #[test]
    fn rendered_fader_caps_hit_their_strips() {
        for size in [T100, T120] {
            let probe = Probe::new(&app_on(size, "4"), size);
            let body = viewport_for(size).body;
            let mixer: &MixerView = probe.mixer();
            let caps = cells_with(&probe.buffer, "\u{25c6}");
            assert_eq!(caps.len(), 2, "one track and the master");
            for cell in caps {
                let Some(Target::Mixer { strip, hit }) = hit_mixer(body, mixer, cell) else {
                    panic!("cap at {cell:?} is not a mixer target");
                };
                let shown = [&mixer.strips[0], &mixer.master];
                let strip_view = shown.iter().find(|s| s.id == strip).unwrap();
                let rows = strip_view.meter.rows;
                assert_eq!(
                    hit,
                    MixerHit::Fader(fader_cap_row(strip_view.fader_fill, rows))
                );
            }
        }
    }

    #[test]
    fn rendered_clip_and_header_hit_their_track() {
        for size in [T100, T120] {
            let probe = Probe::new(&app_on(size, "1"), size);
            let geom = ArrGeom::new(viewport_for(size).body);
            let arr = probe.view.arrangement.as_ref().unwrap();
            let clip = hit_arr(&geom, arr, find_text(&probe.buffer, "Pattern 1"));
            assert!(
                matches!(
                    clip,
                    Some(Target::ArrClip {
                        row: 0,
                        part: ClipPart::Body,
                        ..
                    })
                ),
                "{clip:?}"
            );
            let header = hit_arr(&geom, arr, find_text(&probe.buffer, "1 Track 1"));
            assert_eq!(header, Some(Target::ArrHeader { row: 0 }));
        }
    }
}
