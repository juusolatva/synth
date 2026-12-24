# Manual testing

Everything that is built but still has to be tried by a person: effects on pads and synth sounds (M13b), playing live, recording and export (M14), and autosave and the help (M15). The checks are written to be done in one sitting, from top to bottom. The automated tests cover the rest.

| Part | What | Needs |
|---|---|---|
| [Setup](#setup) | build, terminal | |
| [H](#h-help) | Help (M15) | kitty, mouse |
| [A](#a-autosave-and-recovery) | Autosave and recovery (M15) | kitty |
| [E](#e-effects-on-pads-and-synth-sounds) | Effects on pads and synth sounds (M13b) | kitty, mouse, speakers |
| [P](#p-playing-live) | Playing live (M14) | kitty, speakers |
| [R](#r-recording) | Recording (M14) | kitty, speakers |
| [X](#x-export) | Export (M14) | kitty, speakers |
| [T](#t-other-terminals) | Other terminals (M13b, M14) | GNOME Terminal, tmux, mouse, speakers |
| [K](#k-midi-keyboard) | MIDI keyboard (M14) | a MIDI keyboard; can wait |
| [Results](#results) | what to write down, cleaning up | |

**How to read a step.** First what to do, then after the arrow (→) what should happen.

- `j` ×9 means: press `j` nine times.
- A line that starts with a colon, such as `:bpm 90`, is typed and ended with `Enter`.
- "Hold" means keep the key down.
- Capital letters matter: `K` is `Shift`+`k`.
- N stands for a number that can vary.
- Messages at the bottom disappear after a few seconds.

**If a step fails,** write down its number (for example `E4.3`) and what happened, and go on. Most checks start from a fresh state, so a failure rarely stops the rest. R and X build on each other.

## Setup

Use a computer with speakers or headphones. The slower the computer, the more E13 tells.

1. [ ] In the repository: `git switch main && git pull && cargo build --release -p tui` → it builds.
2. [ ] Open **kitty** (without tmux) at 100x30: `stty size` prints `30 100`. Larger also works, but the row numbers in part H are for exactly 100x30.
3. [ ] In **every** new terminal window, go to the repository first. The program is then `./target/release/synth`, and the test songs are saved in the repository folder ([Cleaning up](#cleaning-up) removes them).

## H Help

Passed on 2026-12-24, except H7, which is new: the pages now use the width of the window, section by section.

Start: `./target/release/synth`, a new song on the Pattern screen.

### H1 All pages (M15 B1)

1. [ ] `?` → a box with the title `Help: here (1/12)  row 1-26 of 26  tab:page j/k:scroll esc:close`.
2. [ ] `Tab` once per page → in this order: `global`, `pattern`, `arrangement`, `instrument`, `channel`, `mixer`, `insert editor`, `piano and insert`, `overlays`, `commands`, `mouse (12/12)`.
3. [ ] Look at the lines of each page, scrolling with `j` where there is more → no line is cut or ends in `…`. Only page 1 may cut lines.
4. [ ] On page 12: `Tab`, `Shift-Tab`, `l`, `h` → page 1, 12, 1, 12.
5. [ ] `q`; then `?` `Esc`; then `?` `?` → each closes the help, and it always opens on page 1. `q` does not quit the program.

### H2 The first page fits each screen (M15 B1)

For each row: press the keys, then `?`, read the page, then `Esc`. The question each time: does the page list what the keys do here?

1. [ ] `2` → groups `pattern`, `pattern (visual)`, `lane`, `global`, `mouse`.
2. [ ] `1` → `arrangement`, `global`, `mouse`.
3. [ ] `3` → `instrument`, `global`, `mouse`.
4. [ ] `4` → `mixer`, `global`, `mouse`.
5. [ ] `J` `a` `j` `Enter` `e` (adds a Filter and opens its editor) → `mixer editor` is first. Afterwards `Esc` closes the editor, and `u` removes the Filter.
6. [ ] `:track`, then `2`, `p`, `j` ×9, `Enter` (a drum track) → drum wording, such as `Toggle the hit` and `Top pad`.
7. [ ] `3`, `f` (the Channel page) → `channel` first, with `Add an effect` and `Mute the pad`, then `instrument`. Afterwards `f` and `2`.
8. [ ] `Ctrl-k` (piano mode) → `piano` is first. While the help is open, `j` scrolls and plays no note. Afterwards `Esc` leaves piano mode.
9. [ ] `i` (Insert mode) → `pattern (insert)` is first. Afterwards `Esc` leaves Insert mode.

### H3 Scrolling (M15 B2)

Window exactly 100x30.

1. [ ] `?` `Shift-Tab` → `Help: mouse (12/12)  row 1-26 of 44`.
2. [ ] `j` `j` `k` → `row 2-27`, `row 3-28`, `row 2-27`.
3. [ ] `g`, `Ctrl-d`, `Ctrl-u` → `row 1-26`, `row 14-39`, `row 1-26`.
4. [ ] `k` → stays at `row 1-26`.
5. [ ] `G`, then `j`, then `Ctrl-d` → `row 19-44 of 44`, and it stays there.
6. [ ] Mouse wheel one notch up, then far up, then far down → it moves 3 rows a notch and stops at both ends. A touchpad may send several notches.
7. [ ] Click inside and outside the box → nothing happens.

### H4 Resizing while it is open (M15 B2)

Go on from H3, scrolled to the end.

1. [ ] Make the window taller → more rows show, the title still ends with `44 of 44`, and there is no empty space below the last line.
2. [ ] Taller than about 50 rows → the whole page fits: `row 1-44 of 44`.
3. [ ] Back to 100x30 → the box shrinks and nothing is left over on the screen.
4. [ ] Smaller than 100x30 → `Terminal too small: ..., need 100x30.` Make it 100x30 again → the help is still open. `Esc` closes it.

### H5 Keys do what the help says (M15 B3)

1. [ ] `:new!`, `2`, `Enter`, `]` → "Velocity up": the status goes from `vel 100` to `vel 108`.
2. [ ] `K`, `J` → "Cursor up/down one octave": `C5`, then `C4`.
3. [ ] `z`, `Z` → "Zoom in/out": the title shows `zoom 60/col`, then `zoom 120/col`.
4. [ ] `1`, `d` → "Duplicate the clip": a second `Pattern 1` right after the first.
5. [ ] `4`, `-`, `=` → "Trim": `trim -1.0`, then `trim 0.0`.

### H6 Mouse gestures do what the help says (M15 B3)

1. [ ] `:new!`, `2`. Double-click an empty cell → a note is added.
2. [ ] Drag the note by its left part → it moves with the pointer.
3. [ ] Drag its right end → it gets longer.
4. [ ] Drag from an empty cell around the note → a rectangle, and the status starts with `VISUAL`. `Esc`.
5. [ ] Right-click the note → it is gone.
6. [ ] `Ctrl`+wheel, then `Alt`+wheel → zoom, then sideways scrolling.
7. [ ] `1`, then drag the `Pattern 1` clip one bar to the right → the status says `clip: Pattern 1 (bar 2.1, 4 bars)`.
8. [ ] Click bar 3 in the ruler (the row of bar numbers) → the position in the second line becomes `003.01.000`.
9. [ ] `4`, drag the fader mark `◆` of Track 1 down, then `u` → the `fader` value falls, then is back at `0.0`.
10. [ ] `:q!` → the program quits.

### H7 Wide windows (added after the first test)

1. [ ] In your usual window, about 190x40: `?`, then `Tab` through all pages → every page fits without scrolling, no line is cut, and each section (yellow heading) stays whole in one column. Short sections share a column.
2. [ ] On page 12, make the window narrower with the help open → the sections move into fewer columns, and scroll with `j` when they no longer fit. (Page 1 keeps its columns and cuts long lines instead.)

## A Autosave and recovery

Passed on 2026-12-24.

Use plain kitty windows. Under tmux, closing the window does not end the program.

`ls` is typed in the shell, not in the program: it lists files. The autosave of a song with a name lies next to the song, here in the repository folder; that of a song without one lies in `~/.local/state/synth`.

### A1 A saved song, window closed (M15 A1)

1. [ ] Window 1: `./target/release/synth`, `:w closed.song.ron`, `:bpm 90`, `Enter` (adds a note) → `90.0 BPM` in the second line, and a note at the cursor.
2. [ ] Wait 12 seconds. Window 2: `ls closed*` → `closed.song.ron` and one `closed.song.ron.autosave-...`.
3. [ ] Close window 1 with its close button, and confirm if kitty asks. In window 2: `./target/release/synth closed.song.ron` → a box `Unsaved changes found` that names `closed.song.ron` and `1 note`. The song behind it has `120.0 BPM`.
4. [ ] `Enter` → `90.0 BPM` and the note are back, with `Recovered: :w to save, :e! to go back to the saved song`.
5. [ ] `:w`, `q`, `ls closed*` → it quits, and the `.autosave-` file is gone.

### A2 A song that was never saved (M15 A2)

1. [ ] Open a new window 1: `./target/release/synth` with no name, `Enter` (adds a note), wait 12 seconds. Window 2: `ls ~/.local/state/synth` → one `untitled.song.ron.autosave-...`.
2. [ ] Close window 1. In window 2: `./target/release/synth` → the question, about an `untitled song`.
3. [ ] `Enter` → the note is back, with `Recovered: :w PATH to save`.
4. [ ] `:w never.song.ron`, `q`. `ls never*` → `never.song.ron`. `ls ~/.local/state/synth` → the autosave from step 1 is gone.

### A3 Two windows on one song (M15 A3)

1. [ ] Window 1: `./target/release/synth`, `:w two.song.ron`, `:bpm 100`, wait 12 seconds.
2. [ ] Window 2: `./target/release/synth two.song.ron` → **no** question, and `120.0 BPM`, the saved song.
3. [ ] Window 2: `:bpm 140`, wait 12 seconds. Window 3: `ls two*` → two `two.song.ron.autosave-...` files.
4. [ ] Close windows 1 and 2. Window 3: `./target/release/synth two.song.ron` → the question.
5. [ ] `Enter` → `140.0 BPM`, the newer one. `:w`, `q`.
6. [ ] `./target/release/synth two.song.ron` → it asks again, now about the other file.
7. [ ] `Enter` → `100.0 BPM`. `:w`, `q`, `ls two*` → no `.autosave-` file is left.

### A4 `Ctrl-c` keeps changes, `:q!` throws them away (M15 A4)

1. [ ] `./target/release/synth two.song.ron`, `:bpm 75`, then `Ctrl-c` at once → it quits, and the shell works normally.
2. [ ] `./target/release/synth two.song.ron` → the question. `Enter` → `75.0 BPM`.
3. [ ] `q` → it does not quit: `Unsaved changes: :w to save, :q! to quit without saving`.
4. [ ] `:q!`, then `./target/release/synth two.song.ron` → no question, and `100.0 BPM`. `q`.

## E Effects on pads and synth sounds

**Make the drum loop** (once):

1. [ ] `./target/release/synth`, `:track`, `2`, `p`, `j` ×9, `Enter` → an empty drum grid, cursor on `Kick`, step 1.
2. [ ] Kick: `Enter`, `l` ×8, `Enter`.
3. [ ] Snare: `k`, `H`, `l` ×4, `Enter`, `l` ×8, `Enter`.
4. [ ] Closed hi-hat: `k`, `H`, then eight times: `Enter` `l` `l`.
5. [ ] `Space` → kick on beats 1 and 3, snare on 2 and 4, a closed hat on every eighth. `Space` stops it.
6. [ ] `:w loop.song.ron` → `Saved loop.song.ron`.

**Reset** starts most checks below: `:e!`, then `2` `}` `3`. It loads the plain loop again and shows the Kick pad on the Instrument screen. So do not save until E12, and then under the other name given there. `K` goes to the next pad: Kick, Snare, Closed Hi-hat, Open Hi-hat, Crash. `J` goes back.

### E1 A reverb on the snare (M13b 1)

1. [ ] Reset, `K` → `pad Snare`.
2. [ ] `f` → the Channel page: `LEVEL`, `EFFECTS  0 of 4`, `+ add effect` and `SENDS`.
3. [ ] `i`, `j` ×4, `Enter` → a row `1 Reverb` with `on` and `x`.
4. [ ] `Enter` → its editor opens: Size, Damping, Width, Wet, Dry.
5. [ ] `a` → one snare hit with a reverb tail.
6. [ ] `e`, `u` → the editor closes, then the reverb is gone.

### E2 The effects change the snare and nothing else (M13b 2)

1. [ ] Reset, `K`, `f`. Reverb: `i`, `j` ×4, `Enter`. Compressor: `i`, `j` ×2, `Enter`. Then `<` → `1 Compressor`, `2 Reverb`.
2. [ ] `Enter`, `Enter`, `-36`, `Enter` → `Threshold` is `-36.0 dB`.
3. [ ] `j`, `Enter`, `8`, `Enter`; then `j` ×4, `Enter`, `6`, `Enter`; then `e` → `Ratio 8.0:1` and `Makeup 6.0 dB`, then the editor closes.
4. [ ] `Space` and listen → the snare has a tail and a squashed attack. Fails if the kick or the hats change.
5. [ ] While it plays: `b`, `b` (the compressor off and on), then `j`, `b`, `b` (the reverb off and on) → only the snare changes. `Space` stops.

### E3 One reverb shared by two pads (M13b 2)

1. [ ] Reset, `K`, `f`, `R` → `New return Reverb 1`.
2. [ ] `S`, `Enter`, `0` → a send row `Reverb 1  post  0.0 dB`.
3. [ ] `K` (Closed Hi-hat), `S`, `Enter`, `0` → the same row there.
4. [ ] `Space` and listen → the snare and the closed hat are in one room, and the kick is dry.
5. [ ] `J`, `x` → the snare is dry again, and the hat still has reverb. `Space` stops.

### E4 Level, pan and mute of one pad (M13b 3)

1. [ ] Reset, `K`, `f`, `Space`. Then `h` ×12 and `l` ×12 → only the snare gets quieter, then louder again.
2. [ ] `j`, `Enter`, `-100`, `Enter` → the snare is only on the left.
3. [ ] `Enter`, `100`, `Enter`, then `0` → only on the right, then in the centre.
4. [ ] `m` → `pad Snare  muted`: the snare is silent and the rest plays on.
5. [ ] `2`, `j` → in the grid the name `Snare` is clearly dimmer than the others.
6. [ ] `3`, `K`, `m` → the snare plays again. `Space` stops. If the header shows another pad than the Snare, use `K` or `J` to get there first.

### E5 No clicks while it plays (M13b 4)

Headphones are best. A change in loudness is fine. A tick, pop or gap that is not part of a drum hit fails.

1. [ ] Reset, `K`, `f`. Compressor: `i`, `j` ×2, `Enter`. Reverb: `i`, `j` ×4, `Enter`. `Space`.
2. [ ] `k` until `Level after effects` is selected, then hold `h`, then hold `l` → a smooth change.
3. [ ] `j` (pan), hold `h`, hold `l`, then `0` → a smooth change.
4. [ ] `j` until `1 Compressor` is selected, then `b` several times → no click.
5. [ ] `>` and `<` several times (swaps the two effects) → no click.
6. [ ] `i`, `j` ×5, `Enter` (adds a Drive), then `x` (removes it), a few times → no click. `Space` stops.

### E6 Tails after stop (M13b 4)

1. [ ] Reset, `K`, `f`, `i`, `j` ×4, `Enter`, `Enter`, `j` ×3, `Enter`, `80`, `Enter`, `e` → a Reverb with `Wet` at `80.0 %`.
2. [ ] `Space`, and `Space` again right after a snare hit → the reverb dies away by itself. It is not cut off and does not click.
3. [ ] `x`, `i`, `j` ×3, `Enter`, `Enter` → the editor of a Delay.
4. [ ] `j`, `Enter`, `70`, `Enter`, `j` ×2, `Enter`, `60`, `Enter`, `e` → `Feedback 70.0 %` and `Mix 60.0 %`.
5. [ ] `Space`, and `Space` again right after a snare hit → the echoes go on, get weaker and end.

### E7 A cut open hat with a reverb: your judgement (M13b 5)

1. [ ] Reset, `2`, `k` ×2, `l` ×4, `Enter`, `l` ×2, `Enter` → two closed hats are removed.
2. [ ] `k`, `H`, `l` ×4, `Enter` → a hit on `O Hat`, step 5. `Space` → it rings until the closed hat on step 9 cuts it. `Space` stops.
3. [ ] `3`, `f`, `i`, `j` ×4, `Enter`, `Enter` → `pad Open Hi-hat` with the editor of its Reverb.
4. [ ] `Enter`, `90`, `Enter`, `j` ×3, `Enter`, `80`, `Enter`, `e`, `Space` → the closed hat still cuts the hat, but its **reverb rings on**. It is built this way.
5. [ ] **Write down:** does that sound right, or should the closed hat also cut the reverb? `Space` stops.

### E8 Drive and delay on a synth sound (M13b 6)

1. [ ] `:e!`, `3`, `f` → the sound `Init` of `Track 1`, with `EFFECTS  0 of 4`.
2. [ ] `a`, then `i`, `j` ×5, `Enter`, `Enter`, `j`, `Enter`, `24`, `Enter`, `e`, `a` → first a clean note, then a clearly distorted one.
3. [ ] `4`, `h` ×3 → the strip `Track 1` is selected, and it has no insert.
4. [ ] `Enter`, `-24`, `Enter`, `3`, `a` → the **same distortion, only quieter**. Fails if the note turns clean, because then the drive would come after the track's fader.
5. [ ] `f`, `p`, `j` ×2, `Enter`, `f`, `a` → another sound, `Saw Lead`: the Drive is still listed, and you hear it.
6. [ ] `:e!`, `3`, `f`, `i`, `j` ×3, `Enter`, `Enter` → the editor of a Delay.
7. [ ] `Enter`, `600`, `Enter`, `j`, `Enter`, `60`, `Enter`, `j` ×2, `Enter`, `50`, `Enter`, `e`, `a` → a note with several echoes that get weaker.

### E9 Mouse: names, arrows, rows, adding (M13b 7)

Reset and `K` first.

1. [ ] Click `Channel` in the top border of the list, then `Sound`, then `Channel` → the page follows.
2. [ ] Click `<`, then `>` in the header → `pad Kick`, then `pad Snare`.
3. [ ] Click `+ add effect` → a list of effects opens. It takes only keys: `j` ×4, `Enter` → `1 Reverb`.
4. [ ] Click `+ add effect`, then `j` ×2, `Enter` → `2 Compressor`.
5. [ ] `R` (the first return has no mouse gesture) → `New return Reverb 1`, and a row `+ add send` appears. Click it, `Enter` → a send row `Reverb 1  post  -12.0 dB`.
6. [ ] Click `Pan after effects`, then `Level after effects` → the selection moves, and no value changes.

### E10 Mouse: switches and the editor (M13b 7)

Go on from E9.

1. [ ] Click `on` in the Reverb row, then `bypassed` → it switches each time.
2. [ ] Click `post` in the send row, then `pre` → it switches each time.
3. [ ] Click `x` in the Compressor row, then `u` → it goes, then comes back. The same with `x` in the send row.
4. [ ] Click `Mute` three times → selected, `on`, `off`.
5. [ ] Click `2 Compressor` twice → selected, then its editor opens.
6. [ ] Click `Ratio`, then `state` twice → `Ratio` is selected, then `bypassed`, then `on`.
7. [ ] Click `[x]` at the top right of the editor → it closes.

### E11 Mouse: dragging bars (M13b 7)

Go on from E10. After each drag, `u` must bring the old value back **in one step**.

1. [ ] `Space`, drag the bar of `Level after effects`, `u` → you hear only the snare change, without clicks.
2. [ ] Drag the bar of `Pan after effects`, `u`.
3. [ ] Drag the bar of the `Reverb 1` send, `u`.
4. [ ] Click `2 Compressor` until its editor opens, drag the bar of `Makeup`, `u`.
5. [ ] Click `Sound` → the editor closes and the Sound page shows. `Space` stops.

### E12 Undo, redo, save and restart (M13b 8)

1. [ ] Reset, `K`, `f`. Compressor: `i`, `j` ×2, `Enter`. Reverb: `i`, `j` ×4, `Enter`. Then `R`, `S`, `Enter`, `0` → two effects and a send.
2. [ ] `k` until `Level after effects` is selected, `Enter`, `-3`, `Enter`, `m` → `-3.0 dB` and muted.
3. [ ] `u` ×7 → each press takes back one change and names it. At the end the page is empty again.
4. [ ] `Ctrl-r` ×7 → everything is back.
5. [ ] `m` (sound on), `Space`, listen well, `Space`.
6. [ ] `:w effects.song.ron`, `q`, `./target/release/synth effects.song.ron`, `2` `}` `3` `K` `f` → no question, and the same effects, send and `-3.0 dB`.
7. [ ] `Space` → it sounds the same as before. `Space` stops. `:q!`.

### E13 CPU load with a reverb on every pad (M13b 9)

Do this on the slowest computer you have, with no other heavy programs running. If that is another computer, first do the Setup and **Make the drum loop** there.

1. [ ] `./target/release/synth loop.song.ron`, `2` `}`, `Space`. Watch `CPU  N%  xruns N` in the third line for 30 seconds → **write down** the highest CPU and the xruns.
2. [ ] `3`, `f`, then five times: `i`, `j` ×4, `Enter`, `K` → every pad has a reverb.
3. [ ] Watch for 60 seconds → **write down** the highest CPU, the xruns at the start and the end, and any crackling. Worrying: over 35%, or xruns that keep growing.
4. [ ] `Space`, `:q!`.

## P Playing live

In plain kitty. Start: `./target/release/synth`.

### P1 Keys sound while they are held (M14 A1)

1. [ ] `Ctrl-k` → `PIANO C4` at the bottom left, and **no** message about a kitty-capable terminal.
2. [ ] Hold `a` for 3 seconds, release → one steady note, which ends when you let go.
3. [ ] Hold `a`, add `d`, add `g`; release `a` and `d`; release `g` → a chord, then only the G, then silence.
4. [ ] `x`, tap `a`, `z`, tap `a` → one octave higher, then back.
5. [ ] Hold `a`, press `x` while you hold it, release `a`, then `z` → the note does not change or hang.

### P2 Drum pads (M14 A1)

1. [ ] `Esc`, `:track`, `p`, `j` ×9, `Enter`, `Ctrl-k` → the drum grid, `PIANO` at the bottom.
2. [ ] `a` `s` `d` `f` `g` → kick, snare, closed hat, open hat, crash.
3. [ ] `f`, then `d` right after it → the closed hat cuts the open one.
4. [ ] `h` and `w` → silence, since the kit has five pads.

### P3 Insert mode on drums (M14 A6)

1. [ ] `Esc`, `.` ×3 → `Snap 1/4`.
2. [ ] `i`, then `a` `d` `a` `d` → kick, closed hat, kick, closed hat are written on the four beats, and you hear each.
3. [ ] `Shift`+`a`, `Shift`+`f`, `g` → kick, open hat and crash together on beat 1.
4. [ ] `Backspace` → all three are deleted, and the cursor is back on beat 1.
5. [ ] `Esc`, `Space`, listen, `Space` → silence on beat 1, then hat, kick, hat.

### P4 A held note ends when the window loses focus (M14 A2)

1. [ ] `:new!`, `2`, `Ctrl-k`. Hold `a` and press `Alt+Tab` → the note ends.
2. [ ] Release everything and come back → silence. Hold `a` → it sounds again, as usual.
3. [ ] While you hold it, click another window → the note ends. Come back.

### P5 Typing while piano mode is on (M14 A3)

1. [ ] `:name a[1]{2}@b`, with `AltGr` for the brackets and `@` → every character arrives, no note sounds, and the pattern is now called `a[1]{2}@b`.
2. [ ] Hold `a` → it sounds until you let go.
3. [ ] `?`, `Tab`, `j`, `k`, `?` → the help works and no note sounds. Hold `a` → it sounds.
4. [ ] `4`, `Ctrl-a`, `j`, `j`, `Esc` → a list of effects opens, the marker moves, it closes, and no note sounds. Hold `a` → it sounds.
5. [ ] `Esc`, `2` → `NORMAL`.

### P6 Playing along on the same note (M14 A5)

1. [ ] `:new!`, `2`, `:bars 1`, `:bpm 60`, `.` ×3, then `i`, `a`, `Right`, `a`, `Esc` → two C notes, on beats 1 and 3.
2. [ ] `Ctrl-k`, `Space`, and hold `a` for at least three rounds → your note never stops, also not where the loop restarts. A new attack when a song note starts is normal.
3. [ ] Release `a` just after a song note has started → the song note still lasts its full beat.
4. [ ] Listen one more round, `Space`, `Esc` → the loop plays as before, and nothing hangs after stop.

### P7 Insert mode, `Q` and undo (M14 A6)

1. [ ] `:new!`, `2`, `:bars 1`, `:bpm 60`, `.` ×3, then `i`, `a` `d` `g` `d` → C E G E on the four beats, each heard as it is written.
2. [ ] `Shift`+`a`, `Shift`+`d`, `g` → a chord C E G on beat 1.
3. [ ] `k`, then `Backspace` → a high C is added on beat 2, then beat 2 is empty.
4. [ ] `,` ×3, `Right`, `d` → `Snap 1/16`, and an E a little after beat 2.
5. [ ] `.` ×3, `Esc`, `Q` → the E moves onto beat 2, with `Quantized 1 notes`. The others stay.
6. [ ] `u`, then `Ctrl-r` → off the beat again, then back on it.
7. [ ] `Space`, listen, `Space` → chord, E, G, E on the four beats. `:q!`.

## R Recording

In plain kitty. Headphones are best for R2. Start: `./target/release/synth`, then `:w take.song.ron`. The checks build on each other, so do them in order.

### R1 Record and play back (M14 B1, with piano mode)

1. [ ] `Ctrl-k`, `r` → red `●REC COUNT 4` counting down with four clicks, then `●REC` alone.
2. [ ] On the next eight clicks play `a` `s` `d` `f` `g` `f` `d` `s`, holding each about half a beat → you hear them, and they appear in the grid.
3. [ ] `r`, `Space` → `Recorded 8 notes`, and the song stops.
4. [ ] `Space`, listen to two bars, `Space` → the notes come back when and as long as you played them. Fails if one is missing, doubled or hanging.

### R2 Timing by ear (M14 B2, with piano mode)

1. [ ] `:latency` → `Latency: auto (N ms)`. **Write it down.**
2. [ ] `r`, then press `k` exactly on each click for two bars, `r`, `Space` → the high notes in the grid are on or very near the beat lines.
3. [ ] `Ctrl-t` → `Metronome: on` and `CLICK` in the second line. `Space`, listen to two bars, `Space` → the high notes sound together with the click.
4. [ ] If they are always late, try `:latency` with a higher number than in step 1; if always early, a lower one. `Esc`, `u`, `Ctrl-k` and record again to compare. **Write down** the number that fits, or that `auto` was right.
5. [ ] `Ctrl-t` ×2 → `Metronome: off`, then `Metronome: rec`. `Esc`, `u` → the high notes are gone.
6. [ ] `:latency 500`, `Ctrl-k`, `r`. After the count-in let one click pass, press `k` on the next three, then `r`, `Space` → the notes are one beat **earlier** than you played them, on the first three beats.
7. [ ] `Esc`, `u`, `:latency auto` → the three notes are gone.

### R3 Count-in (M14 B4)

1. [ ] `:track`, `2`, `p`, `j` ×9, `Enter`, `Enter` → a drum grid with a kick on step 1.
2. [ ] `1`, `L`, `]`, `2` → `LOOP[1.1-2.1]`, a loop of one bar.
3. [ ] `r`, listen, `Space` after a bar → four count-in clicks, the **first one higher**, then `●REC`, and the clicks go on. The first kick comes on the fifth click, exactly one beat after the fourth. Fails if there is a gap or a missing or doubled kick.
4. [ ] `:countin 2`, `r`, `Space` after the first kick → `COUNT 8` down to 1, with clicks 1 and 5 higher.
5. [ ] `:countin 0`, `r`, `Space` → no count: `●REC` and the kick start at once.
6. [ ] `:countin 1` → `Count-in: 1 bar`.

### R4 The metronome (M14 B3)

1. [ ] `Space` → the loop plays without a click.
2. [ ] `Ctrl-t` → `Metronome: on` and a click on every beat. Is it easy to follow over the song, without being painfully loud or distorted? **Write down** if you want it louder or quieter.
3. [ ] `Ctrl-t`, `Space` → `Metronome: off`, no click, stopped.
4. [ ] `r`, wait for about five beats, `Space` → `COUNT` shows, but there is no click at all.
5. [ ] `Ctrl-t` → `Metronome: rec`.

### R5 Drums in rounds (M14 B5)

One round is four clicks.

1. [ ] `Ctrl-k`, `r`, and wait until `COUNT` is gone: round 1 starts on the next click. Round 1: `s` on clicks 2 and 4 → the snare sounds as you play it.
2. [ ] Round 2: `d` on all four clicks → the snares of round 1 play by themselves.
3. [ ] Round 3: `f` on click 3 → the snares and hats play.
4. [ ] Listen to round 4, then `r`, `Space`, `Esc` → you heard all three layers, and `Recorded 7 notes`. Fails if a round is missing on the next one, or a hit sounds twice in the round you played it.

### R6 Undo one round at a time (M14 B6)

1. [ ] `u` ×3 → the open hat goes, then the hats, then the snares. The kick stays.
2. [ ] `Ctrl-r` ×3 → they come back in the opposite order.

### R7 Start and stop recording while it plays (M14 B7)

1. [ ] `Space`, `Ctrl-k`, `r` in the middle of a bar → `●REC` at once, without a count, and the music does not jump.
2. [ ] `g` twice, a few beats apart, then `r` → `Recorded 2 notes`, and the song **plays on**.
3. [ ] `r`, `g`, `Space` → recording and song both stop, with `Recorded 1 note`. A crash may ring out.
4. [ ] `Esc`, then `u` until the `Crash` row is empty: two or three times, once for each round that got a crash → the kick, snares and hats are still there.

## X Export

Go on from R7 in the same song.

### X1 Export and listen to the end (M14 B8)

1. [ ] `k` ×4, `H`, `l` ×15, `Enter` → a crash on the last step (`Crash step 16/16`).
2. [ ] `Ctrl-t` (the metronome on), `:w`, `:export` → `Exported take.wav (0:12, peak N dB)`. The length can differ a little.
3. [ ] In a second window: `pw-play take.wav`, or open it in any player → four bars: the drum bar four times, with your notes from R1 in the first two, and **no click**. Then the last crash rings out. Fails if it is cut off.
4. [ ] `Ctrl-t` ×2 → `Metronome: rec`.

### X2 Exporting again, and the options (M14 B8)

1. [ ] `:export` → `File exists (use :export! PATH to overwrite)`.
2. [ ] `:export!` → `Exported take.wav ...`.
3. [ ] `:export loop 16 44100 one-bar.wav` → `Exported one-bar.wav ...`. Second window: play it → one bar, then its tail.

### X3 Playing during an export, and cancelling it (M14 B8)

This makes the song very long. If you let it finish, the file takes about 1.5 GB.

1. [ ] Second window: `ls -l take.wav`, and note the size.
2. [ ] `1`, `k`, `Enter` → `Pattern 1` opens. Then `:bpm 20`, `:bars 64`, `1`, `d` ×10, `2` → a song of more than two hours.
3. [ ] `:export! 16 44100`, and at once `Space` → `Exporting N%` rises, and the song plays (slowly) without dropouts.
4. [ ] `:q` → it refuses: `Export running (:export-cancel, or :q! to quit)`.
5. [ ] `:export-cancel` → `Export cancelled`, and the song plays on. If the export was already finished, it has replaced `take.wav`: note the new size, then repeat from step 3 with `:export! 32`.
6. [ ] `:q!`. Second window: `ls -la` → `take.wav` still has the size you noted last, and there is no `.synth-save-` file.

## T Other terminals

### T1 GNOME Terminal: notes (M14 A4)

Open GNOME Terminal at 100x30, in the repository: `./target/release/synth`.

1. [ ] `Ctrl-k` → `PIANO C4` and `Held notes need a kitty-capable terminal: notes use :gate`.
2. [ ] Tap `a` → a note of about 0.7 seconds that ends by itself.
3. [ ] Hold `a` for 3 seconds → one unbroken note that ends shortly after you let go.
4. [ ] Hold `a`, `d` and `g` together → all start, but only the last one goes on.
5. [ ] `:gate 1500`, tap `a` → the note lasts about 1.5 seconds.
6. [ ] `Esc`, `:track`, `2`, `p`, `j` ×9, `Enter`, `Ctrl-k`, hold `a` → a fast row of short kicks. `Esc`, `:q!`.

### T2 GNOME Terminal: the mouse on the Channel page (M13b 7)

1. [ ] `./target/release/synth loop.song.ron`, then do E9, E10 and E11 again → the same results as in kitty, and no text gets selected. `:q!`.

### T3 tmux inside kitty: notes (M14 A4)

1. [ ] Make the kitty window at least 31 rows high, since tmux uses one. Then `tmux new -s synthtest`, `./target/release/synth`, `Ctrl-k` → the same message as in T1.
2. [ ] Tap `a`, then hold `a` for 3 seconds → a short note, then one unbroken note.
3. [ ] `Esc`, `:q!`, then `exit` → back in kitty, and typing works normally.

If notes last as long as you hold them, as in plain kitty, and no message appears, that is fine too: write it down.

## K MIDI keyboard

These wait until the keyboard is at hand. They need a computer with ALSA MIDI, so not WSL2.

### K1 Connect and play (M14 A7)

1. [ ] `./target/release/synth`, then plug the keyboard in → `MIDI: (its name) connected`, and `MIDI` in the third line.
2. [ ] `:midi` → its name.
3. [ ] Play softly, hard, and a chord → louder when you play harder, and notes last as long as you hold them.
4. [ ] `:track`, `p`, `j` ×2, `Enter`, and play → the new track's sound, `Saw Lead`.
5. [ ] `1`, `k`, and play → `Track 1` is selected, and its sound plays.
6. [ ] `:track`, `2`, `p`, `j` ×9, `Enter`, and play C2, D2, F♯2, A♯2, C♯3 (middle C is C4) → kick, snare, closed hat, open hat, crash.
7. [ ] Play fast notes and a rhythm → **write down** whether the delay between key and sound disturbs you.

### K2 Unplug and plug back (M14 A8)

Go on from K1. Make the window about 140 columns wide, or a long keyboard name pushes the end of the messages off the screen.

1. [ ] `1`, `k` until `Track 1` is selected. Hold a key and pull the cable → the note ends within a second or two, with `MIDI: (its name) disconnected`.
2. [ ] `:midi` → `MIDI: no devices`.
3. [ ] Plug it back in and play → `connected`, and notes start and stop normally.

### K3 Turning MIDI off (M14 A9)

Go on from K2, with the keyboard plugged in.

1. [ ] Hold a key and type `:midi off` → the note ends, with `MIDI is off (:midi on)`. The keyboard is now silent.
2. [ ] `:midi on`, and play → it sounds again.
3. [ ] `:q!`, `./target/release/synth --no-midi`, and play → silence. `:midi on`, wait 2 seconds, and play → it sounds. `:q!`.

### K4 Record from the keyboard (M14 B1, B2)

1. [ ] `./target/release/synth`, `r`, play two or three bars after the count-in, some notes softer and some harder, `r`, `Space`, `Space` → the notes come back as you played them, soft and hard. `Space` stops.
2. [ ] `u`, `Ctrl-t` (the metronome on), `r`, one key on every click for two bars, `r`, `Space`, `Space` → the notes sound on the click. If not, change `:latency` as in R2, and **write down** the number. `Space`, `:q!`.

## Results

Copy this, fill it in, and leave out what you did not do:

```text
Computer and audio device (third line of the screen):
Failed steps, and what happened:

E7   reverb of a cut open hat: right as it is / should be cut too
E13  CPU: plain N%, xruns N; with reverbs N%, xruns N to N; crackling yes/no
R2   latency: auto N ms; right / better with N ms
R4   click: right / louder / quieter
T1   GNOME Terminal message shown: yes/no
T3   tmux message shown: yes/no
K1   delay with the MIDI keyboard: fine / disturbing
K4   latency with the MIDI keyboard: N ms
```

When all checks of a milestone pass, it is marked done in `PLAN.md` and `README.md`: M13b needs part E and T2, M14 needs P, R, X, T1, T3 and K, and M15 needs H and A.

### Cleaning up

The tests save their songs and WAV files in the repository folder. Look at what is there first, then delete the files of these tests:

```sh
ls *.song.ron* *.wav
rm -f {closed,never,two,effects,loop,take}.song.ron* take.wav one-bar.wav
```

`~/.local/state/synth` holds only autosaves of songs that never got a name. If one is left, the program offers it at the next start without a file name, and `D` deletes it.
