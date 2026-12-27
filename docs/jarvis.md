# Jarvis voice control (desktop)

## Get started

1. Open **Settings → Jarvis** and choose **Speech recognition**. To work offline, select
   **Local · Whisper base**, click **Install Whisper base** while online (about 293 MB),
   and leave **Use OpenAI for unrecognized requests** off. Use **Verify and repair**
   if the model files are missing or damaged. Local recognition requires a build with
   the `whisper` feature, enabled by default in the desktop app.
2. Keep the default **Jarvis** / **Джарвис** or set **Wake name**. A custom name
   replaces the default and appears on the header button. Use up to four words and
   32 characters, with letters, digits, spaces, hyphens or straight apostrophes.
   **Reset name** restores the default.
3. Try **Test a phrase without making changes** with or without the wake name.
   The preview uses the local grammar. It neither records audio nor contacts a service.
   A match shows the intended actions. Timeline edits still require an active
   sequence, suitable clips and unlocked tracks.
4. Save with **OK**, click the top-right button and wait for **Listening**.
   Try “Jarvis, next frame” or «Джарвис, следующий кадр». With a custom name,
   say that name instead, for example «Алиса, следующий кадр».
5. Click the button again or say “Jarvis, stop listening” / «Джарвис, выключись».
   Listening starts off at every launch. Changing Jarvis preferences stops the current
   session. Click again to start with the new settings. Clearing **Enable Jarvis**
   also hides the button and blocks activation until re-enabled.

## Recognition and privacy

| Setting | What the app does while listening |
| --- | --- |
| Automatic (`auto`, default) | Uses ElevenLabs when an ElevenLabs key is available, otherwise local Whisper. It does not switch services after a connection error. |
| Local · Whisper base (`local`) | Recognizes microphone speech on this computer using the verified model cache. Language detection favors Russian and English. No API key is needed. |
| ElevenLabs · Scribe v2 Realtime (`eleven`) | Streams microphone audio to ElevenLabs. A server-detected pause of about 0.85 seconds ends a turn. This mode also supports spoken shake questions. |
| OpenAI · GPT Live Transcribe (`live`) | Streams detected speech to OpenAI and commits each turn after a pause. Completed transcripts are processed in speech order. |
| OpenAI · GPT Transcribe (`gpt`) or OpenAI · Whisper 1 (`whisper`) | Sends each detected phrase to OpenAI as an in-memory WAV after a pause. Both choices require a network connection. |

**The wake name is checked after transcription.** Cloud recognizers can receive speech
without the wake name. Use headphones to avoid accidental commands from timeline audio.
Local and OpenAI modes use about 0.9 seconds of quiet to end a phrase and cap each turn
at about 28 seconds. In local and file-based modes, wait for the result before speaking
again. A short buffer preserves follow-up speech. A backlog stops recognition. After a connection failure,
check the selected service, key and quota, then click the header button to reconnect.

The recognition setting controls the microphone. Batch clip/timeline transcription,
speech-protected cleanup, duplicate detection, online searches and Vertical Videos
can still use their own network services. Cloud requests can incur charges.

Stop listening before entering keys in **Settings → Jarvis**. Choose Automatic or
ElevenLabs to see the ElevenLabs field. The OpenAI field appears for OpenAI
recognition or optional interpretation and shares the key with Vertical Videos.
**OK** saves a replacement and **Cancel** discards the draft. On macOS, Keychain stores
the keys under `Smotri.Jarvis.ElevenLabs` and `Smotri.VerticalVideos.OpenAI`, account
`api-key`. ElevenLabs also checks the previous FilmCraft entry. Other desktop platforms
keep entered keys for the session. The app also accepts `ELEVENLABS_API_KEY` and
`OPENAI_API_KEY`. Projects, preferences and UI inspection exclude the key fields.

Microphone commands are processed in memory. The latest phrase may appear in status,
review and control-channel feedback. Avoid dictating secrets. Stopping clears pending
questions and suggestions and drops queued results. An upload already sent to a service
cannot be recalled.

## Finding and speaking commands

Start the phrase with the wake name. Saying it alone arms the next final segment for
four seconds. The default name accepts common variants such as «джервис» and «жарвис».
Only final transcripts can execute. Ordinary transcripts over 512 characters or delayed
more than three seconds in the editor queue are ignored.

Say «Джарвис, команды» or “Jarvis, voice commands” to open the searchable reference.
Search by phrase or command ID and expand a result to see its alternatives. The counts
show distinct actions and unambiguous exact phrases in this build. Word order variants,
parameter combinations and chains can add more ways to say an action.

The registry uses available labels from all 12 interface catalogs independently of
the current interface language. These include English, Russian, Ukrainian, Spanish,
Brazilian Portuguese, French, German, Italian, Indonesian, Japanese, Korean and
Simplified Chinese. Coverage varies by translation. The conversational grammar and
multi-step examples focus on Russian and English.

- Use the exact button label or full menu path, for example “command Sequence Add Edit”,
  «нажми кнопку развернуть все дорожки», “press increase video tracks height” or
  “натисни копіювати”. An explicit button request is a single literal command.
  If a name is ambiguous, include its menu or panel.
- “Open project” opens a file picker. “Open the project panel” shows the panel.
  Try «открой панель история», “undock the effects panel” or “close the history panel”.
- Examples in other languages include “guarda el proyecto”, “ajoute un marqueur”,
  “nächstes Bild”, “クリップを分割” and “실행 취소”.

Only registered actions and supported parameters are available. File pickers, arbitrary
text entry and export settings still need manual input. Disabled actions report editor
errors. Save unsaved work before creating a new project or opening the demo. Most editor
edits are blocked while a dialog is open. “Close dialog” / «закрой диалог» discards
Preferences or a clip settings dialog. Use the other dialogs’ own Cancel buttons.

## Common commands

Prefix each example with the current wake name. “Cut” moves the selection to the
clipboard. “Split” cuts at the playhead.

| Task | Russian | English |
| --- | --- | --- |
| Select | выдели клип под курсором, следующий клип, выдели все, сними выделение | select clip at playhead, select next clip, select all, deselect all |
| Edit | разрежь, разрежь все дорожки, скопируй, вырежи, вставь со сдвигом, удали со сдвигом, отмени | split, split all tracks, copy, cut, paste insert, ripple delete, undo |
| Navigate | в начало, в конец, следующая склейка, следующий кадр, приблизь | go to start, go to end, next edit, next frame, zoom in |
| Mark | поставь вход, поставь выход, отметь клип, поставь маркер, следующий маркер | mark in, mark out, mark clip, add marker, next marker |
| Adjust | добавь переход, сгруппируй, настрой скорость, громче, выбери лезвие | add video transition, group, speed duration, louder, razor tool |
| Files | сохрани проект, импорт медиа, экспорт видео, экспорт кадра | save project, import media, export video, export frame |
| Playback and listening | играй, пауза, выключись | play, pause, stop listening |

### Numbers, time and tracks

Use explicit integer values and units for the following commands.

- «перейди на второй кадр» / “go to frame 2” means the second frame of the sequence.
  Spoken frames start at 1 (up to 100,000,000). The internal frame index starts at 0.
- «вперед на 10 кадров» / “forward 10 frames”, «назад пять кадров» / “back five frames”
  (1–10,000 frames).
- «перейди на 12 секунду» / “go to 12 seconds” (absolute position, 0–86,400 seconds).
- «скорость 50 процентов» / “speed 50 percent” (1–1,000%, including the spelling `50%`).
- «громче на 3 дб» / “louder 3 db”, «тише на три децибела» / “quieter three db” (1–24 dB).
- «заблокируй дорожку видео 1» / “lock track video one”; «разблокируй дорожку видео 1» /
  “unlock track video one”; «заглуши дорожку аудио 1» / “mute track audio one”;
  «включи дорожку аудио 1» / “unmute track audio one”. Tracks must already exist (1–99).

Use digits for long numbers. Many commands also accept number words and ordinals,
including “twenty five”, «двадцать пятый клип», “the 42nd clip” and «клип номер 10000».
The supported wording depends on the parameter. Use whole numbers for frames and clip
positions. Dictated timecodes and fractional clip numbers are unsupported.

## Command chains and review

Say the entire chain in one turn, with short pauses. Use “then”, “after that”,
«потом», «затем» or «после чего» to separate actions. Clear action boundaries
can also work without a connector. Try these in the phrase preview first.

- «Сдвинься на второй кадр, выдели второй клип, удали его, подвинь на его место третий».
- “Go to the second frame, select the second clip, delete it and move the third one in its place.”
- “Delete clip 2 V1 then move clip 3 in its place.”
- «Выдели второй клип, потом уменьши его масштаб на 20 процентов, после чего разрежь его пополам».
- “Select second clip then reduce scale by twenty five percent then split it in half.”

**Clip numbers refer to the original timeline.** In the first example, the original
third clip moves to the start of the deleted second clip. The replacement must be on
the same track and fit without overwriting another clip. Linked partners move with it.
A plain deletion leaves a vacancy. Ripple Delete closes the gap, so it cannot be followed
by “in its place”. Select or identify a new target after deletion. “Delete it, split it”
is rejected. Use a single request when addressing a clip by name.

Chains support navigation, selection, markers, deletion, reordering, duration, midpoint
splits, effects, numeric parameters, adjustment layers and explicit shake presets.
A target named in an effect step becomes the selection for subsequent pronouns.
A midpoint split keeps the first half selected and puts any extra frame in the second
half. Use separate requests for dialogs, asynchronous jobs, copy/paste, Undo, export
and choices that need clarification.

The local parser checks the entire request before execution. A chain can contain up to
16 engine steps, including implicit selections. A failed step rolls back the project and
editor selection. Successful project edits in the chain share one Undo. Ask for explicit
amounts, such as “decrease brightness by 20 percent”. A phrase like “a little darker”
has no defined amount.

### Confirmation and optional GPT interpretation

- **Confirm command chains** is off by default. Enable it to review locally understood
  chains before editing. A recognized single command can still run immediately.
- **Use OpenAI for unrecognized requests** is a separate opt-in, off by default.
  When the grammar cannot resolve an addressed request, the app may send its text
  to OpenAI for a proposed plan, even with local microphone recognition. The request
  includes the utterance and fixed action templates, without attaching recordings,
  project files or timeline state. Spoken names and other details in the utterance
  are part of the text. An OpenAI key is required.
- The model can suggest up to eight supported actions using numbered or selected clips
  and bounded integer values. The editor checks the result against its templates,
  local grammar and allowed timeline commands. **Every GPT suggestion requires approval**,
  including a single action. Check the displayed targets, order and values carefully.
- In **Review voice actions**, click **Confirm** / **Cancel** or say “confirm” /
  “cancel” or «подтверждаю» / «отмена» within 30 seconds. A change to the project,
  sequence, selection or playhead invalidates the proposal. Repeat the request in
  the new context. Turning listening off also clears the proposal.

## Ripple delete with overlapping synced layers

Jarvis uses the normal Ripple Delete first. If an unselected sync-locked layer
blocks it, it closes only the selected clips' tracks (or the selected gap's track).
Other tracks remain unchanged and their sync-lock settings are preserved. Linked
clips included in the selection move together. This fallback deliberately changes
timing relative to untouched layers; Undo restores the whole operation in one step.
It does not bypass locked target tracks. Other editor ripple operations retain their
existing sync-conflict checks.

## Contextual editing and batch transcription

Use the current wake name before these Russian or English phrases.

- «выдели клип» / “select clip”: clip at the playhead; selected track preferred, otherwise
  the highest video track with a clip there, or audio for audio-only sequences.
- «выдели второй клип на видео 2» / “select second clip on video 2”. Clip order is chronological,
  numbers start at 1. Use “audio” / «аудио» for audio tracks. Names: «выдели клип по имени Sunset».
  Ambiguous names fail. For numbered clips, specify the track or use the selected track
  of the requested kind, falling back to the first track. Clip ordinals range from 1 to 10,000.
- «перейди к следующему клипу» / “go to next clip”; previous / «предыдущему».
- «сдвинь таймлайн влево на 10 кадров» / “move playhead left by 10 frames”. This moves the playhead.
- «добавь черно белый эффект» / “add black and white”. Effect registry names and available Russian
  translations also work. Selection is preferred; with none selected, the clip at the playhead is used.
- «добавь ударный шейк» / “add hit shake”: a 280 ms decaying hit at the playhead. «сделай шейк как в EDIT» /
  “add EDIT shake” adds brief brightness flicker and ripple. «добавь тряску камеры» /
  “add handheld shake” applies layered smooth noise for the whole clip. A seed is stored per application.
- «уменьши scale на 20 процентов» / “decrease scale by 20 percent”: subtract 20 percentage points from the existing scale.
  «понизь яркость на 20 процентов» reduces brightness by 20 points; opacity also uses points.
- «смени метод наложения на screen» / “set blend mode to screen”.
- «выбери эффект camera shake» / “select effect camera shake”.
- «установи параметр frequency на 2 в эффекте camera shake» /
  “set parameter frequency to 2 in effect camera shake”. Omit the effect to use the selected effect.
  Numeric, angle, choice and boolean parameters are supported. Use “minus” / «минус» for signs,
  “point” / «точка» for spoken decimals. Points, colours, curves, paths and arbitrary text still use UI.

### Batch transcription and pause removal

«расшифруй клип» / “transcribe clip” renders the selected clip's linked audio; «расшифруй таймлайн» /
“transcribe timeline” renders the sequence audio mix, including effects and routing, to mono 16 kHz.
These commands and the voice pause-removal workflow send rendered project audio to ElevenLabs **scribe_v2** for word timestamps
and automatic language detection, even when microphone recognition runs locally. They require
an ElevenLabs key. The batch job reads project audio independently of microphone capture.
Two hours is the maximum per analysis; cancellation is checked while rendering and after the HTTP
request (a pending upload may take up to its ten-minute timeout to finish).

A dated WAV and JSON are saved in `Transcripts` beside the project (application data for unsaved
projects). JSON includes timeline-relative millisecond word times and the exact tick transcript.
The WAV is imported into the project with its attached transcript and a dated audio-only sequence.
Open that sequence and the Text → Transcript tab to read and navigate its words. The working
sequence stays open after analysis. Original files are never modified.
The archive records the timeline **at analysis time**, not a live transcript that follows later edits.

«удали паузы учитывая все слои» / “remove pauses all layers” only removes sustained quiet gaps
outside recognized speech; music or sound effects keep a gap. «удали паузы везде только голос» /
“remove pauses everywhere voice only” ignores non-speech outside the speech boundary neighbourhood.
Use «удали паузы в голосе в клипе» / “remove pauses in clip voice only” to restrict the time span to
one selected clip. Speech timestamps are protected by 100 ms pre-roll and 160 ms release; waveform
activity extends protected regions. Gaps shorter than 400 ms are kept; an additional 40 ms is retained
at gap edges, cuts snap inward to frames. New audio edges receive independent 5 ms gain fades.

Pause removal ripples **all tracks within that time span**, keeping linked video and audio aligned;
locked tracks cause refusal. It is one Undo step, including transcript import. Each job snapshots the
project and refuses to apply if it changed during analysis; the dated archive remains available.
This is conservative energy-based editing, not source separation or a guarantee that every quiet
syllable was recognized. Listen to the result and use «отменить» / “undo” as needed.

### Numeric edits, duration and order

Spoken scale increases/decreases use percentage points: 120% minus 20 becomes
100%. “Сделай 100%” sets scale to 100%; “сделай 10%” sets it to 10%. Unqualified
“сделай ниже/выше на 20” refers to scale; name brightness or opacity to change
those instead. The low-level `voice.parameter` API still offers an explicit
`percent` operation for multiplicative changes.

“Разрежь второй клип по центру” splits at its midpoint on the frame grid and
includes linked audio. “Сделай две секунды второго клипа” trims its end to two
seconds (nearest frame), including linked audio; it leaves subsequent clip positions
unchanged. An impossible extension fails atomically instead of silently using a
different duration.

“Передвинь второй клип на первое место”, “третий клип сделай вторым”, and
“move third clip to second position” reorder clips on the targeted track. Ordinals
refer to chronological order. Linked audio follows; existing gap durations are
retained. Locked partners or an audio overwrite cause the whole operation to be
rolled back. “Добавь маркер под названием удар” and “поставь маркер на 10 секунд”
add named or timed timeline markers; next/previous/delete marker commands remain
available. Each edit can be undone in one step.

## Spoken clarifications

«Джарвис, добавь шейк» / “Jarvis, add shake” (also «добавь здесь тряску») offers three presets.

1. Hit shake / ударный.
2. EDIT with flash / EDIT со вспышкой.
3. Handheld / живая камера с рук.

The numbered choices appear in the status line in every mode. In ElevenLabs mode,
the app also speaks the short question using the configured ElevenLabs key. Reply with
a number or preset name, with or without the wake name. Try «давай второй», «E1»,
«со вспышкой», «с рук» or “choose option two”. «Повтори вопрос» / “repeat question”
repeats the prompt. «Отмена» / “cancel” abandons it. Naming the preset in the initial
request skips the question.

Shake choices have no 30-second approval timer. The question stays open until answered,
cancelled or replaced by another addressed command. Changing the project, sequence,
selection or playhead invalidates the choice. Stopping Jarvis clears it. If speech
synthesis fails, the text remains available.

In ElevenLabs mode, microphone capture continues while the question is spoken. An answer
interrupts playback. The app filters exact echoes of the question from transcripts.
Speaker output can still mask the reply.

Automation uses `jarvis.askShake {target?}` and `jarvis.choose {choice:0|1|2}`.
Control indices start at zero and spoken numbers start at one.

### Adjustment layers and short shake accents

“Создай/создать/добавь корректирующий слой” and “create/add adjustment layer”
create and place a real adjustment source at the playhead. It ends at the selected
video clip's end (or the clip under the playhead), with a five-second fallback.
Placement reuses an unlocked, enabled empty span above all overlapping video clips
or creates a new upper video track. Existing clips and audio are not overwritten.

Hit/EDIT presets now default to a short adjustment overlay (about 280 ms, snapped to
sequence frames and bounded by the target clip). Their envelope settles in 260 ms.
“На сам клип” / “directly on clip” applies the accent to the clip instead. Handheld
remains a full-clip effect; “корректирующим слоем” / “as adjustment layer” instead
creates an overlay covering the selected video span. These are effects, never
transitions; creation, placement and effects are one Undo operation.

## Rhythmic auto edit

Select timeline video clips and music/audio clips, then say “Jarvis, edit”,
“Jarvis, make an edit”, «Джарвис, сделай эдит» or «Джарвис, сделай монтаж под музыку».
`voice.autoEdit {}` analyzes the selected music locally. The configured microphone
recognizer handles the spoken request.

The selected audible audio is rendered to a stereo 48 kHz WAV in `Jarvis Edits`
beside the saved project (or the application data folder). Spectral-flux attacks
use a local threshold; the existing tempo/beat tracker provides a rhythm grid,
with strong off-beat fills allowed. Weak/absent rhythmic content produces an error.
The resulting dated `Jarvis Edit` sequence opens automatically. Its continuous
music covers the selected audio range, and video alternates between source items.
Short source clips are reused from varying offsets within their selected trims.
When only one source item is available, repeated shots of that item are unavoidable.

Beat accents add separate Transform zoom, decaying camera shake, occasional
brightness flashes and glow. Existing source framing/effects are copied; the
original sequence stays intact. One Undo removes the generated project additions.
The rendered WAV remains on disk. Cancellation is available through Jobs; changing
the project, active sequence or selection during analysis prevents application.

Initial limits: 2–180 seconds of selected audio, at most 100 video and 100 audio
clips, forward clips without frame holds or animated time remapping, maximum 1200
output shots. Gaps in the selected audio range are preserved. Selection is literal:
linked source audio included in the selection participates in the mix, so deselect
it if only the music should be heard. Cut timing follows attacks/tempo, not semantic
understanding of the footage or lyrics. Complex effect dialogs remain editable by hand.

## Manual cleanup of selected clips

Timeline clip context menu → **Remove Silence…** / **Remove Duplicate Takes…**, in a
separate group after Replace With Clip From Source Monitor. These tools do not require voice mode.

Silence analysis is local by default. Configure the peak threshold (-80 to -10 dBFS), minimum
removed duration and padding (at least 40 ms). Automatic threshold estimation uses the low/high
10 ms peak distributions; it is a signal estimate, not an AI model. Optional Scribe v2 protection
marks recognized words and extra margins as uncuttable. Analysis shows the measured levels and
proposed cut count; OK applies all cuts as one undoable edit. Silence below a chosen threshold
cannot reliably be distinguished from extremely quiet speech without reviewing/listening or
using speech protection.

Duplicate review uses Scribe v2 and segments takes at pauses longer than 450 ms, rather than
transcription punctuation. **Take similarity** is adjustable from 50 to 100% (default 80%).
Case, punctuation and Russian е/ё differences are ignored. The percentage is
`100 × (1 − word edit distance / longer word count)`; insertions, omissions and replacements
count as edits, and word order matters. Every pair in a group must meet the threshold, and the
panel displays the group's minimum match. At 100%, normalized words must match exactly.
This is textual similarity, not semantic paraphrase detection: even similar phrases can have
different meanings. Three normalized words are required; takes over 100 words are not grouped.

After analysis, **Recalculate matches** applies a changed percentage to the cached, safely bounded
takes without another ElevenLabs request or any project edit. Choosing a take is disabled until
results match the slider. Once a take has been deleted, changing the threshold requires a new
analysis, so already accepted choices cannot accidentally be regrouped. Matching has a bounded
work budget; an oversized comparison returns an actionable error and preserves existing results. Phrase bounds expand
100–350 ms toward quiet audio windows, snap to frames, and may not swallow neighboring transcript
words. Unsafe bounds are omitted. Each group lists its takes: Preview plays the corresponding
current timeline interval while the editor remains available; Keep ripple-deletes the other
takes immediately, advances to the next group, and creates one Undo step. Remaining review times
are remapped after each choice. No take is automatically selected for deletion.

Selected clips always include linked partners, even with Linked Selection off. Only affected tracks
ripple; unrelated tracks/captions are untouched. Cuts overlapping unselected clips on affected tracks
are rejected. 5 ms gain envelopes soften audio joins without replacing existing volume automation.
Analysis is tied to an exact project/sequence snapshot; outside edits or Undo invalidate the review.
Reset Analysis cancels pending analysis but preserves already accepted edits (Undo remains available).

Commands: `audioCleanup.analyze` (`similarityPercent`: 50–100), `.regroup` (`similarityPercent`), `.inspect`, `.apply`, `.preview`, `.cancel`;
UI commands: `audioCleanup.openSilence`, `audioCleanup.openDuplicates`. Both open ordinary dockable panels (Window → Silence Removal / Duplicate Takes), not modal dialogs. Analysis uses the selection when Analyze is pressed. Timeline editing remains available; project edits invalidate old results.
Engine regression tests cover waveform margins/quiet speech, duplicate grouping, local
analysis without a transcriber, linked A/V, untouched unrelated tracks, remapped review times,
Undo and invalid inputs. Live API and UI validation is recorded separately in local QA logs.

## SoundPad and docked workflow commands

See [SoundPad](soundpad.md) for Russian and English search, preview and import phrases.
Try «найди звук удар», “preview sound two” or “import sound 2 into project”. Preview
never imports automatically. During playback and for three seconds afterward, use an
addressed stop command. Other voice edits are held during this interval.

Vertical-video analysis, selection, creation and batch export use the same commands
and current panel options as manual controls. Duplicate take choices specify both
take and group numbers. Issue search, preview, file-picker and asynchronous workflow
commands separately.

## Shaker and manual Beat Edit

Effects → Video Effects → Transform → **Shaker** applies the same effect used by
Jarvis shake commands and Beat Edit accents. Presets are **Hit**, **EDIT Flash**,
and **Handheld**. Amount, rotation, zoom, frequency, complexity, motion blur,
flash/flicker, ripple and random seed remain editable. Mirror Edges avoids exposed
black borders. Changing a preset resets its tuning values/curves, while preserving
Hit Mode, Hit Trigger keys, strength, seed and edge mode.

Without **Hit Mode**, motion continues across the clip. With Hit Mode on, enable
animation for **Hit Trigger** using the stopwatch, then add a diamond key at each
wanted hit. Each key starts an independent decaying shake (280 ms by default);
its value controls that hit's strength. No trigger keys means no shake. Duration
uses effect/media time, so retiming the clip also retimes the hits. Rendering is
deterministic in preview and export. Old Camera Shake effects remain supported.

«Джарвис, поставь ключ удара» / “Jarvis, add shaker hit” enables Hit Mode and adds
one trigger key to the selected clip's Shaker at the playhead. «Включи хит режим» /
“shaker hit mode on”, «пресет шейкера эдит» / “shaker preset edit” change its settings.
«Добавь эдит шейк» creates a short Shaker adjustment layer; «добавь тряску с рук»
uses continuous Shaker on the target clip. Legacy EDT recognition is retained for
older commands; the displayed preset name is EDIT.

Timeline clip right-click → **Эдит / Beat Edit**, below the silence and duplicate
commands, invokes the same `voice.autoEdit` command as Jarvis. Select video clips
and music/audio first. It creates a separate beat-cut sequence, preserves originals,
and can be undone in one step; missing selection inputs produce an actionable error.

## Automation and testing

- `jarvis.toggle {}` switches listening on or off. `app.settings.jarvis {}`
  opens preferences. `jarvis.settings` is an alias.
- `jarvis.install {}` starts the local model download or verification.
- `jarvis.preview {"text":"delete clip 2 v1 then move clip 3 in its place"}`
  takes a phrase **without** the wake name and returns the local command ID and
  parameters. It does not execute the command, open a microphone or request GPT.
- `prefs.set` accepts `jarvis.enabled`, `jarvis.provider`, `jarvis.wakeName`,
  `jarvis.verifyChains` and `jarvis.interpret`. Use the provider IDs in the table above.
- The `jarvis` object in `ui.inspect` includes `active`, `ready`, `feedback`,
  `speaking` and `awaitingChoice`. The latter refers to the shake question.
- Widget IDs include `header.jarvis`, `settings.category.jarvis`,
  `settings.jarvis.wakeName`, `settings.jarvis.provider`, `jarvis.probe`,
  `jarvis.commandSearch`, `jarvis.confirm`, `jarvis.reject`, `settings.ok` and
  `settings.cancel`. Keep credentials out of automation transcripts.

The UI and grammar live in `crates/ui-egui/src/jarvis.rs` and its modules.
`apps/filmcraft/src/jarvis.rs` and its modules handle microphone input, recognition
and optional interpretation. `crates/engine/src/voice_edit.rs` validates and runs chains.

The optional `FILMCRAFT_JARVIS_SPEECH_FIXTURES` test reads a JSON array with at least
25 rows containing `spoken`, `transcript` and `expected`. The ignored offline recognition
test uses an installed Whisper base model and `FILMCRAFT_JARVIS_PCM` pointing to mono
16 kHz signed 16-bit little-endian PCM. Use synthetic or authorized audio.

Earlier checks on 2026-10-24 exercised the original Scribe path using synthetic Russian
and English speech, a separate demo project, editing and Undo comparisons, shake choices,
batch transcription and Beat Edit export. Those checks predate the new provider choices,
custom wake name and GPT review. Test recognition with the intended input device,
network and language before using it on a live project.
