# Manual testing

What still has to be tried by a person. The automated tests cover the rest.

| Part | What | Needs | Finishes |
|---|---|---|---|
| [A](#a-automation) | Automation lanes | kitty, mouse, speakers | M16 |
| [U](#u-unison-tempo-sync-pink-noise-and-mod-slots) | Unison, tempo sync, pink noise, mod slots | stereo speakers or headphones, mouse | M17 |
| [V](#v-the-ride-cymbal) | The ride cymbal | speakers or headphones | M17 |
| [C](#c-the-crash-cymbal-and-the-new-snare) | The crash cymbal and the new snare | speakers or headphones, a slow laptop for the CPU figure and the preparation time | M17e |
| [D](#d-distortion-and-cabinet) | Distortion and cabinet | speakers or headphones, a slow laptop for the CPU figure | M17b |
| [G](#g-guitars-chorus-phaser-and-tremolo) | Guitars, chorus, phaser and tremolo | stereo speakers or headphones | M17b |
| [S](#s-your-own-sounds) | Your own sounds and effect chains | speakers or headphones, mouse | M17d |
| [N](#n-the-plucked-string) | The plucked string | kitty, speakers or headphones, a slow laptop for the CPU figure | M17c |
| [P](#p-playing-live) | Playing live | kitty, speakers | M14 |
| [R](#r-recording) | Recording | kitty, headphones | M14 |
| [X](#x-export) | Export | kitty, speakers | M14 |
| [T](#t-other-terminals) | Other terminals | GNOME Terminal, tmux, mouse, speakers | M13b (T2), M14 |
| [W](#w-the-window-version) | The window version | speakers or headphones, mouse, a slow laptop for the CPU figure | M18 |
| [K](#k-midi-keyboard) | MIDI keyboard | a MIDI keyboard, not WSL2 | M14 |

Already passed: help and autosave (M15) on 2026-12-24, effects on pads and synth sounds (M13b, part E) on 2026-12-25.

Each check says what to do and, after the arrow (→), what should happen. `?` in the program lists the keys of the screen you are on. If something fails, write down its number and what happened, and go on.

**Start:** in the repository, `git switch main && git pull && cargo build --release -p tui`, then `./target/release/synth`. The parts can be done on different days and in any order.

## A Automation

In kitty, without tmux. A new song. On the Arrangement `A` opens and closes the panel under the tracks, and `Esc` gives the keys back to the clips; on a knob of another screen `A` makes a lane for it.

1. [ ] **A1 A lane.** Give the track the Sub Pluck Bass sound and write a few notes in each of the four bars the new song loops. From the Instrument screen, add a lane for the filter cutoff → the Arrangement opens with a panel at the bottom: a flat line at the sound's cutoff, one point at the start, and an `A` beside the cutoff on the Instrument screen. Played, it sounds as before.
2. [ ] **A2 Opening slowly.** Make the filter cutoff low at the start and high at bar 4 → the line rises across the bars and the title shows the value at the cursor. Played, the bass opens smoothly, without steps or clicks, and starts closed again on every round.
3. [ ] **A3 Hold, off, delete.** Make the first point hold its value → it is drawn square, and the filter jumps at the next point instead of opening. Turn the lane off → the sound is that of the knob, and the lane and the `A` are dimmed. Turn it on again, delete a point, undo.
4. [ ] **A4 Turning an automated knob.** While the song plays, turn the cutoff on the Instrument screen → you hear your turn, a message says the lane takes over when you let go, and it does so about a second later. Stopped, the message says it takes over when playback starts.
5. [ ] **A5 Stop and seek.** Stop, and move the playhead to a place where the lane is open, then play notes on that track → they sound as the song does there. **Write down** if values that follow the playhead while stopped get in your way, for example the tail after a fade.
6. [ ] **A6 Fader and pan.** From the Mixer, add a fader lane and fade the bass in over two bars and out to -inf at the end. Add a pan lane that moves it from left to right → both are smooth and reach the ends, and after Stop the level is what the lane gives at the playhead (the fader on the Mixer keeps showing the knob).
7. [ ] **A7 Effects and sends.** Add a Filter effect with high resonance to the track and sweep its cutoff fast, and a Delay whose bypass the lane turns on for one bar; add a send to a reverb and raise it at the end → each does what the graph shows. **Write down** if the filter sweep sounds stepped or clicks.
8. [ ] **A8 Mouse.** In the graph, add a point, drag one in time and in height, delete one, and click a lane's name; scroll and zoom with the wheel over the panel → the point follows the pointer on the grid and stops at its neighbours, a drag sideways keeps the value, one undo takes back a whole drag, `Esc` during a drag cancels it, and no text gets selected.
9. [ ] **A9 Keeping it.** Remove an effect that has a lane and undo → the lane is back. Save, restart with the file, and `:export!` → the lanes look and sound the same, also in the WAV file.
10. [ ] **A10 Sizes.** Look at the panel, the lane names, the parameter list (`a` in the panel) and the help's mouse page at 100x30 and at your usual size → nothing is cut off or overlaps, and the CPU readout stays as it was.

## U Unison, tempo sync, pink noise and mod slots

The new rows are in the list on the Instrument screen, and the mod slots are on its Mod page (`m`). Start from a new song with the Sub Pluck Bass sound and a few notes in the loop, and have it playing while you change things.

1. [ ] **U1 A wide bass.** Make the bass wide with unison while it plays: a few copies on its oscillators, then more detune and more spread → it gets thick and moves out to both sides, and with the spread at 0 it is in the middle again. **Write down** if changing the copies, the detune or the spread clicks or steps in a way that disturbs you, also when a lane moves one of them.
2. [ ] **U2 Back to one.** Set the copies back to 1 on a held or long note → the sound is the one you started with, without a jump in loudness worth noting.
3. [ ] **U3 A wobble in time.** Make the filter wobble on eighth notes: let the LFO move the cutoff and give it a note length → the `Rate` row says `synced`, and the wobble sits on the beat. Change the tempo with `:bpm` while it plays → it follows at once and stays on the beat. Try a dotted and a triplet length.
4. [ ] **U4 Locked or restarting.** With `Retrigger` off, start playback from several places, and let the loop run round → the wobble is the same at the same place in the song, from any start and on every round. With a dotted length it need not be the same from bar to bar, and it jumps where the loop restarts. With it on → every note starts the wobble the same way.
5. [ ] **U5 Pink noise.** Add some noise to a sound and switch its colour to Pink and back → pink is darker and about as loud. Then do the same on a drum pad, the snare for example.
6. [ ] **U6 A heavy sound.** Play big long chords with 7 copies on every oscillator, then add more tracks of them → **write down** the CPU figure, and at what point the sound starts to break up, on the slow laptop in particular.
7. [ ] **U7 Keeping it.** After the checks below too: save, restart with the file, and `:export!` → the slots are as you left them, and the song and the WAV file sound as before you saved.
8. [ ] **U8 Sizes.** Look through the Sound list, the Mod page, its name lists and the help pages `instrument` and `matrix` at 100x30 and at your usual size → everything is readable and nothing is cut off or overlaps.
9. [ ] **U9 Hard notes brighter.** Give some notes of the bass a low velocity and others a high one. On the Mod page, make the cutoff follow the velocity → the hard notes get brighter than the soft ones, and the line under the table says what the slot does in words you understand. Turn the amount far the other way → the hard notes get darker.
10. [ ] **U10 A moving sound.** Make the sound sway slowly from one side to the other with LFO 2, then give LFO 2 a note length → it sways in time with the song, also after a new `:bpm`. Then let a second source scale the sway, the mod envelope with a slow attack for example → the sway grows during each note.
11. [ ] **U11 A drum by mouse.** On a drum pad, using only the mouse, make the mod envelope bend the pitch of the kick, and shape that envelope on the Sound page → you hear the bend, one undo takes back a whole drag, and the other pads sound as before. Then empty the slot and undo → it is back in one step.
12. [ ] **U12 An amount over time.** Let the amount of one slot grow over the four bars of the loop with a lane → the line under the table says the amount is automated, an `A` stands beside it, and you hear it grow on every round.
13. [ ] **U13 Without looking it up.** Set up one slot of your own choice in piano mode, while you play the sound → you can do it without leaving piano mode. **Write down** anything on the Mod page that you had to guess, or that is named in a way you did not expect.
14. [ ] **U14 The new sounds.** Load Wide Lead, Hollow Lead, Wobble Bass, Growl Bass, Drift Pad and Breath Pad from the sound list and play each in a song, next to the older ones → each is about as loud as the older ones. **Write down** which are too loud or too quiet, the two basses in particular.

## V The ride cymbal

The Drum Kit now has a Ride as its top row. Use a new song, because older songs keep their old kit.

1. [ ] **V1 In a beat.** Make a simple rock beat with kick and snare, and let the ride play eighth notes, harder on the beats → it sounds like one cymbal that keeps ringing, you hear the accents, and nothing clicks or breaks off. **Write down** if it is too loud or too soft beside the other drums.
2. [ ] **V2 Stopping it.** Stop the song while the ride rings, then start again at once → it ends quickly without a click, and the first hit sounds as it should.
3. [ ] **V3 On a synth track.** Choose the Ride sound for a synth track and play it in piano mode, soft and fast, also two keys at once → every key is the same cymbal, two keys at once still sound like one cymbal, and letting go does not stop it.
4. [ ] **V4 Its tone.** Make the ride darker, then brighter, with an effect on its own channel, and move it to one side → it does what you expect. **Write down** if you miss a setting on the sound itself.
5. [ ] **V5 The screens.** Look at the Ride pad's sound, its Mod page and the help page `instrument` → you can tell what acts on the sound and what does not.
6. [ ] **V6 Export and load.** Export a song that ends on a ride hit and play the file → the ride rings out as in the song. **Write down** the CPU figure with the beat playing, on the slow laptop in particular.

## C The crash cymbal and the new snare

The Drum Kit has a new Crash and a new Snare. Use a new song unless a step says otherwise, because older songs keep their old kit.

1. [ ] **C1 In a beat.** Make a rock beat with kick, snare and hi-hats and put crashes on some downbeats, one of them on the last step of the loop → it sounds like one cymbal that rings on over the loop point, and nothing clicks or breaks off. **Write down** if it is too loud or too soft beside the other drums.
2. [ ] **C2 A roll.** Hit the crash many times in quick succession, from a pattern and in piano mode → it builds up without jumping in level, cutting out or clicking. Very fast hits sound less natural than a real cymbal, which was accepted.
3. [ ] **C3 Soft to hard.** Program a row of crash hits from a very low to the highest velocity, far enough apart to hear each → they get louder and brighter from the softest to the hardest, without a sudden step.
4. [ ] **C4 Choke.** Put the crash in a choke group with a pad you do not otherwise use in the song, the open hi-hat for example, so that the Channel page names each on the other (a group of their own, such as 2). In a pattern, let the crash ring and hit that pad at the lowest velocity, then do the same by hand in piano mode, which hits harder → both times the crash stops short, the soft one about as a hand on the cymbal would. Move the pad out of the group while the song loops → from its next hit the crash rings on. Stop the song while it rings → it fades without a click. **Write down** whether the soft hit itself is too audible.
5. [ ] **C5 Right after loading.** Save a song that starts with a crash, restart with it and play at once, on the slow laptop in particular → playback never stutters. The first hits may sound different or be missing for a moment; from then on all are there. **Write down** how long that lasts and whether it bothers you.
6. [ ] **C6 Export.** With a 48 kHz audio device, export a song that ends on a crash with `:export 44100 FILE.wav` → the status line says `Preparing the crash` while the buffers for that rate are calculated and then counts up, and the file has every hit, ringing out as in the song. Then, on the slow laptop, run `:export! 44100 FILE.wav` and type `:export-cancel` while it prepares → it stops, and the old file is unchanged. A fast desktop prepares too quickly for this; cancelling during the percentage also leaves the old file.
7. [ ] **C7 The new snare.** Play it alone and in the beat, soft and hard → it sounds like the one you chose. **Write down** if it is too loud or too soft in a mix of your own.
8. [ ] **C8 An old song.** Open a song with drums that was saved before this change → its crash and snare sound as before, and it saves in the same file version. Then give one of its pads the new `Crash` from the sound list, and undo → the old sound is back.
9. [ ] **C9 The screens.** Look at the Crash pad's sound, its Mod page and the help page `instrument` at your usual size → it is clear that only velocity, pan and trim act on it.
10. [ ] **C10 Figures on the slow laptop.** With crashes on every eighth, **write down** the CPU figure and whether the sound breaks up. Then run `cargo test -p engine --release --test cpu_budget -- --ignored --nocapture crash_prepare` and, separately, the same with `reference_plus_crash` → **write down** the preparation times and the added load.

## D Distortion and cabinet

Start from a new song with a saw sound, for example Sub Pluck Bass or a lead, and a short riff in the loop, and have it playing while you change things. Put the effects on the sound's Channel page: a Drive first, then a Cabinet. The voicing of the speakers is not chosen yet, so **write down** what you would change in it rather than passing or failing it. The pedals and the amps are the sounds you chose.

1. [ ] **D1 An amp.** Play single notes and two notes together, low and high, through each of Overdrive, Distortion, Fuzz and OctaveFuzz, with little, much and the most drive, with and without the Cabinet → each mode distorts in its own way, more drive distorts more (at 3.6 and 27 dB they sound like your low and high choices), and nothing crackles, drops out or keeps sounding after Stop. Two things are built in: OctaveFuzz with little drive nearly vanishes on high notes (from the A two octaves above 220 Hz up), and Distortion with little drive leaves a soft, round bass note nearly clean. **Write down** if either bothers you.
2. [ ] **D2 Changing the mode.** Hold a long note and change the Drive's mode between all six, in both directions → no click and no gap. **Write down** which modes are clearly louder or quieter than Tanh.
3. [ ] **D3 The mode in a lane.** With the Drive on the track's strip on the Mixer instead, make a lane that moves its mode during the loop, faster than you would ever want → it follows without clicks, and ends on the mode the lane ends on.
4. [ ] **D4 The knobs.** Turn Drive, Tone, Output and Mix while a note sounds → smooth, without steps. **Write down** if mixing a pedal mode with the dry sound makes it hollow or thin.
5. [ ] **D5 Cabinets.** With a note sounding, go through the four cabinet types, move the mic position from the middle to the edge, and change the low resonance → no clicks, the edge is darker than the middle, and you can tell the types apart. **Write down** which you would use, and what is missing.
6. [ ] **D6 High notes.** Play high notes through Distortion and then through HardClip at the same drive → **write down** whether you hear false tones moving against the note in either.
7. [ ] **D7 The amps.** Without a Drive, give the Cabinet each of the three amps, each with the speakers you like for it, and play low and high notes, softly and hard, then compare with no amp → Clean, Crunch and Modern sound as the ones you chose, and none is much louder or quieter than the rest. **Write down** if one is.
8. [ ] **D8 A pedal into an amp.** Put a Distortion before the Cabinet, hold a note and go through all the amps, then turn the pedal's output down a few steps → no click and no gap when the amp changes. **Write down** whether an amp after a pedal is too saturated as it comes, and whether turning the pedal down gives the sound you chose.
9. [ ] **D9 Keeping it.** Save, restart with the file, and `:export!` → the effects are as you left them, and the song and the WAV file sound as before you saved.
10. [ ] **D10 The amp in a lane.** With the Cabinet on the track's strip on the Mixer, make a lane that moves its amp during the loop → it follows without clicks, and ends on the amp the lane ends on.
11. [ ] **D11 A heavy song.** Put a pedal mode and a Cabinet with the Modern amp on four tracks that play at once → **write down** the CPU figure and whether the sound breaks up, on the slow laptop in particular.
12. [ ] **D12 Sizes.** Look at the effect list, both effect editors and the help page `insert editor` at 100x30 and at your usual size → everything is readable and nothing is cut off or overlaps.

## G Guitars, chorus, phaser and tremolo

A new song with a few bars of chords or a riff in the loop, playing while you change things.

1. [ ] **G1 The guitars.** Give the track each of the four guitar sounds and play chords, single notes and long notes → each sounds as in the listening files, its effects are on the sound's Channel page, and none is much louder or quieter than the Saw Lead.
2. [ ] **G2 Coming and going.** While the riff plays, change between the guitars, a pad and a bass, and undo and redo that → no click, the pedals come and go with the sound, and the status line says so.
3. [ ] **G3 Your own pedals.** On a guitar change a pedal's knob or add an effect, then load a sound without effects → your effects stay and the status line says so. Then load another guitar → it replaces them, and one undo brings them back.
4. [ ] **G4 Chorus and phaser.** Put each on a clean sound and turn every knob while it sounds → smooth, without steps or clicks. **Write down** what you would change in the defaults.
5. [ ] **G5 Tremolo.** Try it with every shape, as a tremolo and as a pan, with much depth → the square shape does not click, and the pan goes evenly to both sides.
6. [ ] **G6 In time.** Sync each of the three to a note length, start playback in different places, and change the tempo → the movement always falls on the beat, and the Rate row says it is synced.
7. [ ] **G7 Keeping it.** Save, restart with the file, and `:export!` → the sounds, the effects and the WAV file are as before you saved.
8. [ ] **G8 Sizes.** Look at the sound list, the effect list and the three effect editors at 100x30 and at your usual size → everything is readable and nothing is cut off.

## S Your own sounds

`w` on the Instrument screen saves a sound, and the sound list (`p`) offers it in every song. On its Channel page `W` saves the effects alone, and `P` lists the saved ones. The files are in `~/.config/synth/presets/` and `~/.config/synth/chains/`.

1. [ ] **S1 Another song.** Make a sound you like, with a pedal, an amp and a changed filter, and save it under a name of your own. Quit, start a new song and load it there → it is in the list, marked `yours`, and sounds the same with its effects.
2. [ ] **S2 Saving over.** Change the sound and save it under the same name → you are asked first. Say no → you can give another name. Say yes → the list has the new one, and the song you saved earlier still sounds as it did.
3. [ ] **S3 A drum.** Save a snare you have changed, and load it onto a pad of another song → it sounds the same, the pad keeps its own name, and its level and pan stay as they were in that song.
4. [ ] **S4 Tidying up.** Rename one of your sounds and delete another → the list shows it at once, and deleting asks first. Try both on one of the program's own sounds → a message says why not.
5. [ ] **S5 Effects.** On a sound with effects of your own, load one of your sounds that was saved without any → the effects are gone and the status line says so. Undo → they are back.
6. [ ] **S6 A broken file.** Put a file with a few words of text and a name ending in `.ron` in the folder → it is listed as unreadable, `Enter` on it says why, and everything else works.
7. [ ] **S7 In use.** Save several sounds while you work, and find them again in the list with keys and mouse → **write down** if the name to begin with, the order of the list or the messages get in your way.
8. [ ] **S8 Effects alone.** Save the effects of a guitar from its Channel page, and put them on another instrument, a drum for example → that instrument gets those effects and keeps its own sound and level, and one undo takes them off. Rename and delete a saved chain.
9. [ ] **S9 Sizes.** Look at both lists, the name row and the question at 100x30 and at your usual size → everything is readable and nothing is cut off.

## N The plucked string

Clean String, Crunch String and Lead String are in the sound list. Use a new song with a few chords or a riff in the loop.

1. [ ] **N1 The three sounds.** Play chords and ringing single notes on the Clean String, a riff on the Crunch String, and long notes on the Lead String → each sounds like the one you chose, a held Lead note turns towards its octave, and none is much louder or quieter than the guitars.
2. [ ] **N2 Bends and slides.** On the Lead String, bend a note: hold it, play a higher one over it, then let go of the higher one; also slide between notes; try both in piano mode and in a pattern → the pitch glides without a new pick and without a burst of noise.
3. [ ] **N3 Palm mute.** Make a riff with muted and open parts, once with a lane on Palm mute and once with a second sound that has it turned up → the muted notes are short and dark, the open ones ring.
4. [ ] **N4 Your own string.** Change a string's knobs, save it under a name of your own, restart and load it in a new song → it sounds the same, with its effects. Also save and reopen the song.
5. [ ] **N5 Changing while playing.** While notes sound, change between string sounds and oscillator sounds, and undo and redo → no click and no stuck note. A note that still rings may lose its ringing when you go to an oscillator sound. **Write down** if that bothers you.
6. [ ] **N6 CPU.** Play big chords with a string on several tracks on the slow laptop → **write down** the CPU figure and whether the sound breaks up.

## P Playing live

In kitty, without tmux. Piano mode is `Ctrl-k`; the letter keys then play notes.

1. [ ] **P1 Held notes.** In piano mode, hold a note for a few seconds, then play a chord and let go of its keys one at a time → each note lasts exactly as long as its key is held, and there is no message about a kitty-capable terminal.
2. [ ] **P2 Octave.** Change the octave (`z` `x`) while holding a note → the held note does not change or hang, and the next one is in the new octave.
3. [ ] **P3 Drum pads.** Add a track with the Drum Kit and play it in piano mode → `a` `s` `d` `f` `g` `h` are kick, snare, closed hat, open hat, crash and ride, and the closed hat cuts the open one.
4. [ ] **P4 Losing the window.** Hold a note and switch to another window → the note ends. Come back → nothing hangs, and notes play as before.
5. [ ] **P5 Typing in piano mode.** Rename the pattern to `a[1]{2}@b` with `:name` → every character arrives and no note sounds. Open the help and the effect list on the Mixer, and move around in them → no note sounds. Close them → notes play again.
6. [ ] **P6 Playing along.** Make a one-bar pattern at 60 BPM with the same note on beats 1 and 3, start it, and hold that note yourself for a few rounds → your note never stops, also not where the loop restarts. Let go just after a song note has started → the song note still lasts its full length.
7. [ ] **P7 Insert mode, notes.** With the snap at 1/4, press `i` on the Pattern screen and play four notes → they are written one after the other, and you hear each. Hold `Shift` for all but the last note of a chord → its notes land on the same beat. `Backspace` → the last step is deleted.
8. [ ] **P8 Insert mode, drums.** The same on a drum track → hits are written in the rows of the pads you play.
9. [ ] **P9 Quantize.** Put a note off the beat with a finer snap, set the snap back to 1/4 and press `Q` → it moves onto the beat, and the others stay. Undo and redo work.

## R Recording

In kitty, without tmux. A new song at 120 BPM. `r` starts and stops recording, `Ctrl-t` changes the metronome.

1. [ ] **R1 Record and play back.** In piano mode, record a short melody → four count-in clicks with `COUNT`, then `●REC`. The notes appear in the grid, and on playback they come when and as long as you played them. None is missing, doubled or hanging.
2. [ ] **R2 Timing.** Record one note exactly on every click for two bars, then play it back with the metronome on → notes and clicks sound together. If the notes are always late, set a higher `:latency` than the one it shows, and if always early, a lower one, and record again. **Write down** what `:latency` showed, and the number that fits.
3. [ ] **R3 Count-in.** Make a drum track with a kick on beat 1 and record from the start → the first click of the count is higher, and the kick comes exactly one beat after the last one. `:countin 2` counts two bars, and `:countin 0` starts at once.
4. [ ] **R4 Metronome.** Turn it on while the song plays → easy to follow, not painfully loud. **Write down** if you want it louder or quieter. Turned off → no clicks, also not while recording.
5. [ ] **R5 Drums in rounds.** Loop one bar and record: the snare in the first round, hats in the second, an open hat in the third → each round plays back in the next one, and no hit sounds twice in the round you played it.
6. [ ] **R6 Undo by round.** Undo after R5 → each press takes away one round, the last one first. Redo brings them back.
7. [ ] **R7 Recording while it plays.** Start recording in the middle of a bar → it starts at once, without a count, and the music does not jump. `r` again → recording stops and the song plays on.

## X Export

With any saved song that has drums, for example the one from R.

1. [ ] **X1 Listen to the end.** Put a crash on the last step, turn the metronome on, export with `:export` and play the WAV file (`pw-play FILE.wav`) → it sounds like the song, without clicks, and the last crash rings out instead of being cut off.
2. [ ] **X2 Exporting again.** `:export` once more → it refuses, because the file exists. `:export!` replaces it. `:export loop one-bar.wav` with a one-bar loop → that bar and its tail.
3. [ ] **X3 Export while playing.** Make the song very long (`:bpm 20`, `:bars 64`, and copy the clip about ten times), start `:export!` and then playback → the progress rises, and the song plays without dropouts. `:q` refuses while the export runs. `:export-cancel` → it stops, and the old WAV file is unchanged. If you let it finish, the file takes about 1.5 GB.

## T Other terminals

1. [ ] **T1 GNOME Terminal, notes.** Turn on piano mode → a message says that held notes need a kitty-capable terminal. A tapped note ends by itself after about 0.7 seconds, and a held one goes on until shortly after you let go. `:gate 1500` makes tapped notes longer.
2. [ ] **T2 GNOME Terminal, mouse.** On the Channel page of a drum pad, do with the mouse what you did in kitty: switch pages and pads, add an effect and a send (the lists now take clicks and the wheel too), bypass and remove them, open and close the effect editor, and drag a bar of each kind → all works as in kitty, one undo takes back a whole drag, and no text gets selected.
3. [ ] **T3 tmux inside kitty.** Tap and hold notes in piano mode → as in T1. If notes last exactly as long as you hold them and no message appears, that is fine too: **write it down**.

## W The window version

Build it with `cargo build --release -p gui` and start it with `./target/release/synth-gui SONG`, on a copy of a song with a few tracks. It has all four screens; the keys are those of the terminal version.

1. [ ] **W1 The same song.** Play the song in the window and then in the terminal version → it sounds the same, and the playhead and meters follow the music smoothly.
2. [ ] **W2 Editing.** Move and resize clips, change the loop, draw an automation line, mix with faders and pans, and add an effect and change it; use the mouse for some and the keys for the rest → all of it is heard, and undo takes back one drag at a time. Save, open the song in the terminal version → everything is there. **Write down** where the mouse feels coarse.
   - Drag a fader, a pan, a bar and an automation point by a tiny amount → the value follows the pointer without steps, and a click on the cap changes nothing.
   - Resize notes and clips by their ends, also short ones → the pointer turns into a resize arrow where you can take the end, and the end is easy to find.
3. [ ] **W3 Playing with the keys.** Turn on piano mode → notes start without a disturbing delay and end when you let go, also in chords. Hold a note and switch to another window → it ends.
4. [ ] **W4 Out of sight.** While the song plays, minimise the window or cover it for a minute → the music goes on without dropouts, and the picture is right when you come back.
5. [ ] **W5 The window.** Under Wayland and, if you can, X11: move, resize and maximise it, make it very small, and use a scaled display → it has a bar with buttons (under GNOME on Wayland the bar has no text), the text is sharp, and nothing is cut off or overlaps. Too small, it says what it needs.
6. [ ] **W6 Closing.** Press the close button with unsaved changes → it stays open and says why. Save and press it again → it closes.
7. [ ] **W7 CPU.** On the slow laptop, play the song in the window and in the terminal version → no dropouts in either. **Write down** the CPU use of both programs, playing and stopped.

## K MIDI keyboard

1. [ ] **K1 Connect and play.** Start the program, then plug the keyboard in → `MIDI: (its name) connected`. Playing harder is louder, chords work, and notes last as long as you hold them. **Write down** whether the delay between key and sound disturbs you.
2. [ ] **K2 Tracks.** Select other tracks and play → you hear the selected track's sound. On a Drum Kit track, the drums are on C2, D2, F♯2, A♯2, C♯3 and D♯3 (middle C is C4).
3. [ ] **K3 Unplug.** Hold a key and pull the cable → the note ends within a second or two, and a message says it is disconnected. Plug it back in → it plays again.
4. [ ] **K4 Turn MIDI off.** Hold a key and type `:midi off` → the note ends and the keyboard is silent. `:midi on` → it plays again. Started with `--no-midi`, the program ignores the keyboard until `:midi on`.
5. [ ] **K5 Record.** Record a few bars, some notes softer and some harder → they come back as you played them, soft and hard. Then record one note on every click → on playback it is on the click. If not, change `:latency` as in R2 and **write down** the number.

## Cleaning up

Songs and WAV files are saved in the repository folder, unless you give another path. `git status` shows them as untracked files. Do not commit them, and delete those you do not want to keep.
