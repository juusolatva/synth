//! The help overlay (`?`): its pages, what is on them and how far the open one
//! is scrolled. The page "here" follows what has the keys now; the others list
//! a part of the keymap, the commands or the mouse, the same in every state.

use crate::ChannelRow;
use crate::action::Action;
use crate::app::App;
use crate::commands::COMMANDS;
use crate::insert;
use crate::key::KeyChord;
use crate::keymap::{Mode, Scope};
use crate::piano::{self, PlayMode};
use crate::pointer::{GESTURE_HELP, MOUSE_HELP};
use crate::roll_state::Viewport;
use crate::view::{HelpEntry, HelpGroup, HelpView};
use crate::window;

/// The most columns a page flows over. The page "here" may use them all at any
/// width and cuts what is too long; the others only as many as fit uncut.
const MAX_COLUMNS: usize = 3;
/// Blank cells at the right of each help column.
pub const HELP_GUTTER: u16 = 2;

/// What a page lists.
#[derive(Debug, Clone, Copy)]
enum Body {
    /// What works here and now, and the mouse.
    Here,
    /// Whole keymap tables.
    Tables(&'static [(Mode, Scope)]),
    /// The Sound page's table, and what its rows do not say.
    Instrument,
    /// The Channel page's table, and what its choke row does not say.
    Channel,
    /// The Mod page: its own table and the keys it shares with Sound.
    Matrix,
    /// The insert editor's tables, and what an effect's rows do not say.
    InsertEditor,
    /// The fixed layouts of the letter keys.
    PianoInsert,
    Commands,
    Mouse,
}

/// The pages in the order of the keys: name and contents.
const PAGES: [(&str, Body); 14] = [
    ("here", Body::Here),
    ("global", Body::Tables(&[(Mode::Normal, Scope::Global)])),
    (
        "pattern",
        Body::Tables(&[
            (Mode::Normal, Scope::Pattern),
            (Mode::Visual, Scope::Pattern),
            (Mode::Normal, Scope::Lane),
        ]),
    ),
    (
        "arrangement",
        Body::Tables(&[(Mode::Normal, Scope::Arrangement)]),
    ),
    (
        "automation",
        Body::Tables(&[(Mode::Normal, Scope::Automation)]),
    ),
    ("instrument", Body::Instrument),
    ("matrix", Body::Matrix),
    ("channel", Body::Channel),
    ("mixer", Body::Tables(&[(Mode::Normal, Scope::Mixer)])),
    ("insert editor", Body::InsertEditor),
    ("piano and insert", Body::PianoInsert),
    (
        "overlays",
        Body::Tables(&[
            (Mode::Normal, Scope::Picker),
            (Mode::Normal, Scope::Help),
            (Mode::Normal, Scope::Question),
            (Mode::Normal, Scope::Recover),
        ]),
    ),
    ("commands", Body::Commands),
    ("mouse", Body::Mouse),
];

/// The keys the title names: each action with the chord to show if it is
/// bound to it, and what they do.
type TitleKey = (&'static [(Action, &'static str)], &'static str);

const TITLE_KEYS: [TitleKey; 3] = [
    (&[(Action::HelpNextPage, "tab")], "page"),
    (&[(Action::HelpDown, "j"), (Action::HelpUp, "k")], "scroll"),
    (&[(Action::HelpToggle, "esc")], "close"),
];

/// The open help overlay: which page and how far down. Closing forgets it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct HelpState {
    pub page: usize,
    /// Rows above the first one shown.
    pub scroll: usize,
}

/// How the open page's lines lie in the overlay.
#[derive(Debug, Clone)]
struct Layout {
    /// The lines of each column, from the left.
    columns: Vec<usize>,
    visible: usize,
}

impl Layout {
    fn of(body: Body, groups: &[HelpGroup], viewport: &Viewport) -> Self {
        let columns = match body {
            Body::Here => MAX_COLUMNS,
            _ => columns_that_fit(groups, viewport.help_cols),
        };
        let visible = usize::from(viewport.help_rows);
        let fits = |shared: &Vec<usize>| tallest(shared) <= visible;
        // A group is broken only where whole ones would have to scroll, and
        // then over no more columns than it takes.
        let columns = Some(whole_groups(groups, columns))
            .filter(fits)
            .or_else(|| (1..columns).map(|n| share_out(groups, n)).find(fits))
            .unwrap_or_else(|| share_out(groups, columns));
        Self { columns, visible }
    }

    fn total(&self) -> usize {
        tallest(&self.columns)
    }

    fn max_scroll(&self) -> usize {
        self.total().saturating_sub(self.visible)
    }
}

/// How many columns of `width` cells in all hold every line uncut.
fn columns_that_fit(groups: &[HelpGroup], width: u16) -> usize {
    let widest = groups.iter().map(HelpGroup::width).max().unwrap_or(0);
    let slot = widest + usize::from(HELP_GUTTER);
    (usize::from(width) / slot).clamp(1, MAX_COLUMNS)
}

/// The rows of the tallest of `columns`.
fn tallest(columns: &[usize]) -> usize {
    columns.iter().copied().max().unwrap_or(0)
}

/// The lines of each of at most `columns` columns, as low as they can be with
/// every group whole in one of them.
fn whole_groups(groups: &[HelpGroup], columns: usize) -> Vec<usize> {
    let sizes: Vec<usize> = groups.iter().map(|g| 1 + g.entries.len()).collect();
    let all: usize = sizes.iter().sum();
    (tallest(&sizes)..all)
        .map(|height| stack(&sizes, height))
        .find(|stacked| stacked.len() <= columns)
        .unwrap_or_else(|| vec![all])
}

/// Puts groups of `sizes` lines into columns of at most `height` lines, one
/// column after the other.
fn stack(sizes: &[usize], height: usize) -> Vec<usize> {
    let mut columns: Vec<usize> = Vec::new();
    for size in sizes {
        match columns.last_mut() {
            Some(column) if *column + size <= height => *column += size,
            _ => columns.push(*size),
        }
    }
    columns
}

/// The lines of each of at most `columns` columns, as even as they can be
/// without a heading at the foot of one.
fn share_out(groups: &[HelpGroup], columns: usize) -> Vec<usize> {
    let headings: Vec<bool> = groups
        .iter()
        .flat_map(|g| std::iter::once(true).chain(g.entries.iter().map(|_| false)))
        .collect();
    // A heading and its first entry need two lines.
    let even = headings.len().div_ceil(columns).max(2);
    (even..headings.len())
        .map(|height| fill(&headings, height))
        .find(|filled| filled.len() <= columns)
        .unwrap_or_else(|| vec![headings.len()])
}

/// Fills one column of `height` lines (at least 2) after the other. A heading that would be
/// the last line of a column starts the next one.
fn fill(headings: &[bool], height: usize) -> Vec<usize> {
    let mut columns = Vec::new();
    let mut rest = headings;
    while rest.len() > height {
        let taken = height - usize::from(rest[height - 1]);
        columns.push(taken);
        rest = &rest[taken..];
    }
    columns.push(rest.len());
    columns
}

impl App {
    /// The open help overlay as a frontend draws it.
    pub(crate) fn help_view(&self) -> Option<HelpView> {
        let state = self.ui.help?;
        let (name, body) = PAGES[state.page];
        let groups = self.help_page(body);
        let layout = Layout::of(body, &groups, &self.ui.viewport);
        Some(HelpView {
            page: name,
            number: state.page + 1,
            pages: PAGES.len(),
            first: state.scroll.min(layout.max_scroll()),
            rows: layout.visible,
            total: layout.total(),
            columns: layout.columns,
            keys: self.title_keys(),
            groups,
        })
    }

    /// `help.toggle`: opens on the first page, or closes.
    pub(crate) fn toggle_help(&mut self) {
        self.ui.help = match self.ui.help {
            Some(_) => None,
            None => Some(HelpState::default()),
        };
    }

    /// The paging and scrolling actions; nothing while the help is closed.
    pub(crate) fn help_action(&mut self, action: Action) {
        let half = ((self.ui.viewport.help_rows / 2) as isize).max(1);
        match action {
            Action::HelpNextPage => self.turn_help_page(1),
            Action::HelpPrevPage => self.turn_help_page(PAGES.len() - 1),
            Action::HelpDown => self.scroll_help(1),
            Action::HelpUp => self.scroll_help(-1),
            Action::HelpHalfDown => self.scroll_help(half),
            Action::HelpHalfUp => self.scroll_help(-half),
            Action::HelpTop => self.scroll_help(isize::MIN),
            Action::HelpBottom => self.scroll_help(isize::MAX),
            _ => {}
        }
    }

    /// `by` pages on, around the end; a page opens at its top.
    fn turn_help_page(&mut self, by: usize) {
        if let Some(state) = &mut self.ui.help {
            *state = HelpState {
                page: (state.page + by) % PAGES.len(),
                scroll: 0,
            };
        }
    }

    /// Scrolls the open page by `rows` (negative: up), as far as it goes.
    pub(crate) fn scroll_help(&mut self, rows: isize) {
        let Some((state, layout)) = self.ui.help.zip(self.help_layout()) else {
            return;
        };
        let max = layout.max_scroll();
        let scroll = state.scroll.min(max).saturating_add_signed(rows).min(max);
        self.ui.help = Some(HelpState { scroll, ..state });
    }

    /// Brings the scroll back inside the page, after a resize.
    pub(crate) fn clamp_help(&mut self) {
        self.scroll_help(0);
    }

    fn help_layout(&self) -> Option<Layout> {
        let (_, body) = PAGES[self.ui.help?.page];
        let groups = self.help_page(body);
        Some(Layout::of(body, &groups, &self.ui.viewport))
    }

    fn help_page(&self, body: Body) -> Vec<HelpGroup> {
        let mut groups = self.help_rows(body);
        if self.ui.in_window {
            window::reword(&mut groups);
        }
        groups
    }

    fn help_rows(&self, body: Body) -> Vec<HelpGroup> {
        match body {
            Body::Here => self.here_groups(),
            Body::Tables(tables) => self.table_groups(tables),
            Body::Instrument => self.instrument_page(),
            Body::Matrix => self.matrix_page(),
            Body::Channel => self.channel_page(),
            Body::InsertEditor => self.insert_editor_page(),
            Body::PianoInsert => vec![piano::help_group(), insert::help_group()],
            Body::Commands => vec![command_group()],
            Body::Mouse => mouse_page(),
        }
    }

    /// Whole tables, as they are bound: nothing is left out for the current
    /// state, and the tables of the Channel and Mod pages have their own texts.
    fn table_groups(&self, tables: &[(Mode, Scope)]) -> Vec<HelpGroup> {
        tables
            .iter()
            .map(|&(mode, scope)| HelpGroup {
                scope,
                mode,
                entries: entries(self.keymap.bindings(mode, scope), |action| {
                    let own = match scope {
                        Scope::Channel => channel_description(action),
                        Scope::Matrix => matrix_description(action),
                        _ => None,
                    };
                    own.unwrap_or_else(|| action.description())
                }),
            })
            .collect()
    }

    fn instrument_page(&self) -> Vec<HelpGroup> {
        let mut groups = self.table_groups(&[(Mode::Normal, Scope::Instrument)]);
        add_notes(&mut groups, &INSTRUMENT_NOTES);
        groups
    }

    fn channel_page(&self) -> Vec<HelpGroup> {
        let mut groups = self.table_groups(&[(Mode::Normal, Scope::Channel)]);
        add_notes(&mut groups, &CHANNEL_NOTES);
        groups
    }

    fn insert_editor_page(&self) -> Vec<HelpGroup> {
        let mut groups = self.table_groups(&INSERT_EDITOR_TABLES);
        add_notes(&mut groups, &INSERT_NOTES);
        groups
    }

    fn matrix_page(&self) -> Vec<HelpGroup> {
        let mut groups = self.table_groups(&[(Mode::Normal, Scope::Matrix)]);
        add_notes(&mut groups, &MATRIX_NOTES);
        let mut shared = self.keymap.bindings(Mode::Normal, Scope::Instrument);
        let text = |action| matrix_description(action).or_else(|| kept_description(action));
        shared.retain(|(_, action)| text(*action).is_some());
        groups.push(HelpGroup {
            scope: Scope::Instrument,
            mode: Mode::Normal,
            entries: entries(shared, |action| text(action).unwrap_or_default()),
        });
        groups
    }

    /// The bindings of the current screen and of the global scope; the Pattern
    /// screen also lists its Visual-mode and velocity-lane bindings after its
    /// Normal ones, and the Channel page the Instrument keys it keeps.
    fn here_groups(&self) -> Vec<HelpGroup> {
        let screen = self.help_screen_scopes();
        let mut tables: Vec<_> = screen.iter().map(|s| (Mode::Normal, *s)).collect();
        if screen == [Scope::Pattern] {
            tables.push((Mode::Visual, Scope::Pattern));
            tables.push((Mode::Normal, Scope::Lane));
        }
        tables.push((Mode::Normal, Scope::Global));
        // The keys of a mode that takes the letters come first, so they are
        // seen without scrolling.
        let play = match self.ui.play_mode {
            PlayMode::Off => None,
            PlayMode::Piano => Some(piano::help_group()),
            PlayMode::Insert => Some(insert::help_group()),
        };
        let bound = tables.into_iter().filter_map(|(mode, scope)| {
            let entries = self.here_entries(mode, scope);
            (!entries.is_empty()).then_some(HelpGroup {
                scope,
                mode,
                entries,
            })
        });
        play.into_iter()
            .chain(bound)
            .chain([mouse_group()])
            .collect()
    }

    /// The bindings of one table that work now. Global chords the screen scope
    /// rebinds are left out: they do not work there.
    fn here_entries(&self, mode: Mode, scope: Scope) -> Vec<HelpEntry> {
        let mut bindings = self.keymap.bindings(mode, scope);
        bindings.retain(|(chord, action)| {
            !self.shadowed_by_screen(mode, scope, *chord) && !self.inert_here(scope, *action)
        });
        entries(bindings, |action| self.here_description(scope, action))
    }

    /// The action's description, or what it does on a drum track instead.
    fn here_description(&self, scope: Scope, action: Action) -> &'static str {
        if let Some(text) = self.page_description(scope, action) {
            return text;
        }
        match (scope, action) {
            (Scope::Instrument, Action::CursorOctaveUp) if self.edited_kit().is_some() => {
                "Next pad"
            }
            (Scope::Instrument, Action::CursorOctaveDown) if self.edited_kit().is_some() => {
                "Previous pad"
            }
            (_, Action::PickerOpen) if self.edited_kit().is_some() => "Choose the pad's sound",
            (Scope::Pattern, _) if self.edited_kit().is_some() => drum_description(action),
            _ => action.description(),
        }
    }

    /// What an Instrument key does on a page beside Sound, if it differs.
    fn page_description(&self, scope: Scope, action: Action) -> Option<&'static str> {
        let channel =
            matches!(scope, Scope::Channel | Scope::Instrument) && self.channel_patch().is_some();
        if channel && let Some(text) = self.channel_row_description(action) {
            return Some(text);
        }
        let matrix = matches!(scope, Scope::Matrix | Scope::Instrument)
            && self.shows_page(crate::view::InstPage::Mod);
        matrix.then(|| matrix_description(action)).flatten()
    }

    /// What a key does on the selected row of the Channel page. "here" has no
    /// notes, so on the Choke group row the value keys name it, briefly enough
    /// for its columns at 100x30.
    fn channel_row_description(&self, action: Action) -> Option<&'static str> {
        let on_choke = self
            .channel_patch()
            .is_some_and(|patch| self.channel_row(patch) == ChannelRow::Choke);
        on_choke
            .then(|| choke_description(action))
            .flatten()
            .or_else(|| channel_description(action))
    }

    /// The scopes that take the keys before Global, the first one first: an
    /// open insert editor's (it replaces the screen's table), the two of a
    /// page of the Instrument screen beside Sound, else the screen's.
    fn help_screen_scopes(&self) -> Vec<Scope> {
        if let Some(page) = self.help_page_scopes() {
            page
        } else if self.ui.screen == crate::Screen::Mixer && self.ui.mixer.editor.is_some() {
            vec![Scope::MixerEditor]
        } else if self.auto_focused() {
            vec![Scope::Automation]
        } else {
            vec![self.ui.screen.scope()]
        }
    }

    /// Those of the Channel page, of its editor, or of the Mod page.
    fn help_page_scopes(&self) -> Option<Vec<Scope>> {
        if self.channel_patch().is_some() {
            Some(if self.ui.instrument.channel.editor.is_some() {
                vec![Scope::MixerEditor, Scope::ChannelEditor]
            } else {
                vec![Scope::Channel, Scope::Instrument]
            })
        } else {
            self.shows_page(crate::view::InstPage::Mod)
                .then(|| vec![Scope::Matrix, Scope::Instrument])
        }
    }

    /// A chord that a scope in front of this one binds too.
    fn shadowed_by_screen(&self, mode: Mode, scope: Scope, chord: KeyChord) -> bool {
        let screen = self.help_screen_scopes();
        let before = match screen.iter().position(|s| *s == scope) {
            Some(at) => &screen[..at],
            None if scope == Scope::Global => &screen[..],
            None => &[],
        };
        self.keymap.lookup(mode, before, chord).is_some()
    }

    /// What a channel has not: the sidechain key of the shared editor table,
    /// and automation.
    fn inert_here(&self, scope: Scope, action: Action) -> bool {
        let editor = scope == Scope::MixerEditor && action == Action::MixerSidechain;
        self.channel_patch().is_some() && (editor || action == Action::AutoKnob)
    }

    /// `tab:page j/k:scroll esc:close`, with the chords of the keymap.
    fn title_keys(&self) -> String {
        let hints: Vec<String> = TITLE_KEYS
            .iter()
            .filter_map(|(actions, label)| {
                let chords: Option<Vec<String>> = actions
                    .iter()
                    .map(|&(action, preferred)| self.help_chord(action, preferred))
                    .collect();
                Some(format!("{}:{label}", chords?.join("/")))
            })
            .collect();
        hints.join(" ")
    }

    /// `preferred` if the help's table binds it to `action`, else another
    /// chord that runs it.
    fn help_chord(&self, action: Action, preferred: &str) -> Option<String> {
        let mut chords: Vec<String> = self
            .keymap
            .bindings(Mode::Normal, Scope::Help)
            .into_iter()
            .filter(|(_, a)| *a == action)
            .map(|(chord, _)| chord.to_string())
            .collect();
        chords.sort_by_key(|chord| chord != preferred);
        chords.into_iter().next()
    }
}

/// The chords of one action on one line; `bindings` are sorted by action.
fn entries(
    bindings: Vec<(KeyChord, Action)>,
    describe: impl Fn(Action) -> &'static str,
) -> Vec<HelpEntry> {
    let mut entries: Vec<HelpEntry> = Vec::new();
    for (chord, action) in bindings {
        match entries.last_mut() {
            Some(last) if last.action == action => {
                last.chords.push('/');
                last.chords.push_str(&chord.to_string());
            }
            _ => entries.push(HelpEntry {
                chords: chord.to_string(),
                action,
                description: describe(action),
            }),
        }
    }
    entries
}

/// A group of rows that no key binding stands behind.
pub(crate) fn text_group(
    scope: Scope,
    mode: Mode,
    rows: impl IntoIterator<Item = (&'static str, &'static str)>,
) -> HelpGroup {
    let entries = rows
        .into_iter()
        .map(|(chords, description)| HelpEntry {
            chords: chords.to_owned(),
            action: Action::Noop,
            description,
        })
        .collect();
    HelpGroup {
        scope,
        mode,
        entries,
    }
}

fn command_group() -> HelpGroup {
    text_group(Scope::Commands, Mode::Normal, COMMANDS.iter().copied())
}

fn mouse_group() -> HelpGroup {
    text_group(Scope::Mouse, Mode::Normal, MOUSE_HELP.iter().copied())
}

/// The mouse's switches and wheel, then the gestures of each screen.
fn mouse_page() -> Vec<HelpGroup> {
    let screens = GESTURE_HELP
        .iter()
        .map(|&(scope, rows)| text_group(scope, Mode::Normal, rows.iter().copied()));
    std::iter::once(mouse_group()).chain(screens).collect()
}

/// Rows of the named pages that no key stands behind.
const INSTRUMENT_NOTES: [(&str, &str); 6] = [
    ("Ride, Crash", "only velocity, pan and trim"),
    ("Cymbal tone", "use an EQ on the Channel page"),
    ("Bend, slide", "String: overlap notes with Glide"),
    ("Bend, slide", "set Legato on and Voices to 1"),
    ("Unison", "more voices, more work: costs CPU"),
    ("Uni spread", "and big chords cost the most"),
];
const CHANNEL_NOTES: [(&str, &str); 3] = [
    ("Choke group", "a hit cuts the group's others"),
    ("Choke group", "h l step it, 0 is none"),
    ("Choke group", "Enter types a number, 0 to 8"),
];
const MATRIX_NOTES: [(&str, &str); 4] = [
    ("a slot", "From moves To by the Amount"),
    ("Scaled by", "a second source scales the move"),
    ("piano mode", "up/down slot, left/right change"),
    ("piano mode", "[ ] column, bksp clears"),
];

/// The insert editor's two tables: in the Mixer and on the Channel page.
const INSERT_EDITOR_TABLES: [(Mode, Scope); 2] = [
    (Mode::Normal, Scope::MixerEditor),
    (Mode::Normal, Scope::ChannelEditor),
];
const INSERT_NOTES: [(&str, &str); 7] = [
    ("Drive", "the four pedals oversample"),
    ("Drive", "Tanh and HardClip do not"),
    ("Cabinet", "a guitar speaker, from filters"),
    ("Cabinet", "place it after a Drive"),
    ("Cabinet", "Amp is off until you pick one"),
    ("Sync", "a note length replaces the Rate"),
    ("Tremolo", "Mode Pan moves left and right"),
];

/// Puts `notes` after the entries of the first of `groups`.
fn add_notes(groups: &mut [HelpGroup], notes: &[(&'static str, &'static str)]) {
    if let Some(first) = groups.first_mut() {
        let rows = text_group(first.scope, first.mode, notes.iter().copied());
        first.entries.extend(rows.entries);
    }
}

/// What a key of the Mod page, its own or one of the Sound page, does there.
fn matrix_description(action: Action) -> Option<&'static str> {
    Some(match action {
        Action::ParamNext => "Next slot",
        Action::ParamPrev => "Previous slot",
        Action::ParamCoarseUp => "Next choice, more amount",
        Action::ParamCoarseDown => "Previous choice, less",
        Action::ParamFineUp => "Fine step up",
        Action::ParamFineDown => "Fine step down",
        Action::ParamDefault => "Cell to its default",
        Action::ParamEnterValue => "Pick a name or type %",
        Action::AutoKnob => "Automate the amount",
        Action::InstrumentAudition => "Audition",
        Action::InstrumentModPage => "Back to Sound",
        Action::InstrumentPage => "Channel page",
        Action::ModColumnPrev => "Previous column",
        Action::ModColumnNext => "Next column",
        Action::ModClear => "Clear the slot",
        _ => return None,
    })
}

/// The other Sound keys that work on the Mod page. Only its named page needs
/// these texts: "here" has its own for a drum track.
fn kept_description(action: Action) -> Option<&'static str> {
    Some(match action {
        Action::CursorOctaveUp => "Next pad or octave up",
        Action::CursorOctaveDown => "Previous pad or octave",
        Action::PickerOpen => "Choose the sound",
        Action::SoundSave => "Save the sound as...",
        Action::PatternPrev => "Previous pattern",
        Action::PatternNext => "Next pattern",
        _ => return None,
    })
}

/// What a key of the Channel page does there.
fn channel_description(action: Action) -> Option<&'static str> {
    Some(match action {
        Action::ParamNext => "Next row",
        Action::ParamPrev => "Previous row",
        Action::ParamCoarseUp => "Level/pan/send up",
        Action::ParamCoarseDown => "Level/pan/send down",
        Action::ParamFineUp => "Fine step up",
        Action::ParamFineDown => "Fine step down",
        Action::ParamDefault => "0 dB / centre",
        Action::ParamEnterValue => "Type, edit, add, mute",
        Action::MixerEdit => "Edit the effect",
        Action::MixerRemove => "Remove effect / send",
        Action::MixerBypass => "Bypass the effect",
        Action::MixerMoveEarlier => "Move effect up",
        Action::MixerMoveLater => "Move effect down",
        Action::MixerMute => "Mute the pad",
        Action::MixerAlt => "Send pre / post",
        Action::MixerAddReturn => "New reverb return",
        _ => return None,
    })
}

/// What a value key does on the Choke group row.
fn choke_description(action: Action) -> Option<&'static str> {
    Some(match action {
        Action::ParamCoarseUp | Action::ParamFineUp => "Choke group up",
        Action::ParamCoarseDown | Action::ParamFineDown => "Choke group down",
        Action::ParamDefault => "No choke group",
        Action::ParamEnterValue => "Type a choke group",
        _ => return None,
    })
}

/// What an action of the Pattern screen does in the drum grid.
fn drum_description(action: Action) -> &'static str {
    match action {
        Action::CursorOctaveUp => "Top pad",
        Action::CursorOctaveDown => "Bottom pad",
        Action::NoteToggle => "Toggle the hit",
        Action::NoteShorter | Action::NoteLonger => "No length for drum hits",
        _ => action.description(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Groups of so many lines each, headings included.
    fn groups(lines: &[usize]) -> Vec<HelpGroup> {
        lines
            .iter()
            .map(|&n| text_group(Scope::Mouse, Mode::Normal, vec![("key", "text"); n - 1]))
            .collect()
    }

    #[test]
    fn a_heading_at_the_foot_of_a_column_starts_the_next_one() {
        for (lines, columns, shared) in [
            (vec![8], 2, vec![4, 4]),
            // The second heading is line 4, the foot of an even first column.
            (vec![3, 5], 2, vec![5, 3]),
            (vec![3, 6], 2, vec![5, 4]),
            (vec![3, 3, 3], 3, vec![3, 3, 3]),
            (vec![3, 3, 3], 1, vec![9]),
            (vec![2], 3, vec![2]),
            (vec![], 3, vec![0]),
        ] {
            assert_eq!(share_out(&groups(&lines), columns), shared, "{lines:?}");
        }
    }

    #[test]
    fn whole_groups_share_columns_that_are_as_low_as_they_can_be() {
        for (lines, columns, shared) in [
            (vec![32, 6, 6, 26, 8], 3, vec![32, 12, 34]),
            (vec![32, 6, 6], 3, vec![32, 12]),
            (vec![7, 7], 3, vec![7, 7]),
            (vec![7, 7], 1, vec![14]),
            (vec![26], 3, vec![26]),
            (vec![], 3, vec![0]),
        ] {
            assert_eq!(whole_groups(&groups(&lines), columns), shared, "{lines:?}");
        }
    }

    #[test]
    fn a_group_is_broken_only_to_save_scrolling_and_over_few_columns() {
        for (lines, rows, shared) in [
            (vec![32, 6, 6, 26, 8], 34, vec![32, 12, 34]),
            (vec![32, 6, 6, 26, 8], 33, vec![26, 26, 26]),
            (vec![31], 31, vec![31]),
            (vec![31], 26, vec![16, 15]),
            (vec![31], 12, vec![11, 11, 9]),
            // Too long for the overlay either way: as little to scroll as can be.
            (vec![31], 5, vec![11, 11, 9]),
        ] {
            let viewport = Viewport {
                help_rows: rows,
                ..Viewport::default()
            };
            let layout = Layout::of(Body::Here, &groups(&lines), &viewport);
            assert_eq!(layout.columns, shared, "{lines:?} in {rows} rows");
        }
    }
}
