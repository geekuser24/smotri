# Jarvis voice control (desktop)

## Get started

1. Open **Settings → Jarvis → Speech recognition** and choose **Local · TinyASR**.
   New installations start with this choice. Existing preferences keep their provider,
   including **Automatic**. Click **Install TinyASR** while online (39.22 MB) and wait
   for **TinyASR is installed**. If you already installed it for media transcription,
   you can use it immediately. Leave **Interpret unrecognized phrases with AI** off
   for offline commands.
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

If a model fails verification, click **Verify and repair** or **Install TinyASR**.
Both actions check the local files and download only missing or damaged ones.
To use Whisper instead, select **Local · Whisper base** and click **Install Whisper
base** (about 293 MB). Both local recognizers require the desktop app's default
`whisper` build feature.

## What you see while speaking

The outline of the header button pulses when the microphone detects sound. The
status bar at the bottom of the editor temporarily replaces tool hints with
**Listening…**, live words when available, then the request and its result.
Long phrases scroll within the line, leaving room for export progress. Click the
line to clear it. Hiding the status bar also hides live dictation. Check the
reply before repeating a command.
The outline indicates audio activity. Wait for the reply to see whether Jarvis
understood the request.

Say the name and action together, e.g. “Jarvis, stop playback” or «Джарвис,
открой окно эффектов». You can also pause after the name for up to four seconds.
The parser ignores stray speech punctuation and quotation marks, while preserving
negations and rejecting ambiguous signed or fractional clip numbers. Only final
speech can trigger a command.

- **TinyASR** processes speech locally as you talk. It checks the language again
  during longer commands, so even the beginning of a draft can change. A pause ends
  the turn. Jarvis waits for the final phrase before acting on any part of it.
- **ElevenLabs** and **OpenAI Live** show partial transcripts as the service returns
  them. Words can change while you are speaking.
- **Local Whisper** can show drafts for longer phrases. If a draft takes too long,
  Jarvis skips further drafts for that session to prioritize final recognition.
- **GPT Transcribe** and **Whisper 1** wait for a pause and show the final phrase.

Drafts can appear before the wake name is detected. They stay out of status history
and UI inspection. Only a final transcript can trigger an action or an AI request.

## Recognition and privacy

| Setting | What the app does while listening |
| --- | --- |
| Local · TinyASR (`tinyasr`, default) | Detects Russian, English or Ukrainian for each microphone turn on this computer. Works offline after installation, even with a saved cloud key. |
| Automatic (`auto`) | Uses ElevenLabs when an ElevenLabs key is available, otherwise local Whisper base. It does not switch services after a connection error. |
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

**Settings → Jarvis** controls the microphone. Choose the [transcription service](transcripts.md#choosing-a-service)
separately in **Settings → Media Analysis & Transcription**. That setting applies to project
audio, including clip and timeline transcripts, speech protection, duplicate takes and the
audio step of Vertical Videos. To keep both audio sources local with a single download,
choose **Local · TinyASR** in both places. Setting a language for project audio leaves
microphone language detection unchanged. Online searches, optional AI interpretation
and cloud scoring in Vertical Videos can still send text to external services.

Stop listening before entering keys in **Settings → Jarvis**. Choose Automatic or
ElevenLabs for the ElevenLabs field. The OpenAI field appears for OpenAI recognition
or interpretation and shares the key with Vertical Videos. To enter a Gemini or Grok
key, enable **Interpret unrecognized phrases with AI** and choose the matching
**Interpretation service**. Save with **OK** before switching services. **Cancel**
discards unsaved key changes.

| Service | Environment variable | macOS Keychain service |
| --- | --- | --- |
| ElevenLabs | `ELEVENLABS_API_KEY` | `Smotri.Jarvis.ElevenLabs` |
| OpenAI | `OPENAI_API_KEY` | `Smotri.VerticalVideos.OpenAI` |
| Google Gemini | `GEMINI_API_KEY` | `Smotri.Jarvis.Gemini` |
| xAI · Grok | `XAI_API_KEY` | `Smotri.Jarvis.Grok` |

On macOS the Keychain account is `api-key`. ElevenLabs also checks the previous
FilmCraft entry. A saved key takes precedence over the environment variable.
Other desktop platforms keep keys entered in Settings for the session. Projects,
preferences and UI inspection exclude the key fields. Never paste keys into
the phrase preview or dictate them.

Microphone commands are processed in memory. The latest phrase may appear in status,
review and control-channel feedback. Avoid dictating secrets. Stopping clears pending
questions and suggestions and drops queued results. An upload already sent to a service
cannot be recalled.

## Finding and speaking commands

Start the phrase with the wake name. Saying it alone arms the next final segment for
four seconds. The default name accepts variants such as «Джарвіс», «джервис» and «жарвис».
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
TinyASR recognizes speech in three languages. Use Russian or English for conversational
commands and check Ukrainian menu labels in the phrase preview.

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
| Open the Effects panel | открой окно эффектов | open effects panel |
| Create captions from an existing transcript | добавь субтитры | add captions |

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

Chains support navigation, selection, markers, deletion, movement, reordering, duration, midpoint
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

### Confirmation and optional AI interpretation

**Confirm command chains** is off by default. Enable it to review locally understood
chains before editing. A recognized single command can still run immediately.

For conversational commands that the local grammar misses, open **Settings → Jarvis**.
Enable **Interpret unrecognized phrases with AI**, which starts off by default.
Choose one **Interpretation service** and enter its key.

| Service | Setting value | Model |
| --- | --- | --- |
| OpenAI | `openai` | `gpt-5.4-mini` |
| Google Gemini | `gemini` | `gemini-3.1-flash-lite` |
| xAI · Grok | `grok` | `grok-4.3` |

1. Jarvis tries the local command grammar first. A local match skips interpretation,
   even if the command later fails because a track is locked. The phrase preview
   always stays local. Cloud speech recognition can still incur separate charges.
2. If you address Jarvis and the grammar misses your request, Jarvis can send
   the text to the selected service with fixed templates. The provider may charge
   for an unclear answer.
   The interpreter receives no recording, project file or timeline state. Names and
   details spoken in the phrase are part of the text. Jarvis filters common credential
   patterns and cancellations and avoids sending requests while a dialog is open.
3. The model can return an empty plan. If Jarvis is unsure, name the clip, action,
   direction and amount as needed. For example, say “shift clip 3 left 12 frames”.
   Jarvis rejects incomplete replies, unknown actions and invalid numbers as a whole.
   It checks the proposal against the local grammar and allows up to eight steps.
   A cleanup suggestion can only start a separate analysis of selected clips.
4. **Every AI suggestion requires approval**, including a single action. Check the
   original request, targets, order and values in **Review voice actions**. Click
   **Confirm** / **Cancel** or say “confirm” / “cancel” or «подтверждаю» / «отмена»
   within 30 seconds. Changing the project, sequence, selection, selected effect or
   playhead invalidates the proposal. Pause playback before requesting a suggestion.
   Turning listening off also clears pending proposals.

## Moving clips and closing gaps

Use a direction and a distance to move clips on their tracks. Select the clips first
or identify one by number. Linked audio follows. Jarvis rejects a move that would
start before the timeline or overwrite another clip.

| Goal | Russian | English |
| --- | --- | --- |
| Shift the selection | подвинь выделенный клип вправо на 7 кадров | move the selected clips right by two seconds |
| Shift a numbered clip | перемести второй клип на 5 кадров назад | shift clip 3 left 12 frames |
| Remove a clip and close the gap | убери второй клип без пустоты | delete clip 2 and close the gap |

“Move **playhead** left by 10 frames” moves the cursor. “Move the selected **clips**
left by 10 frames” changes the edit. Use “move third clip to second position” to
change clip order.

### Ripple delete with overlapping synced layers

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

Say «расшифруй клип» / “transcribe clip” for the selected clip or linked video/audio pair.
Another overlapping use of the same source stays out of that render. Say «расшифруй таймлайн» /
“transcribe timeline” for the full mix, including effects and routing. Each background job
processes up to two hours of mono 16 kHz audio.

**Local · TinyASR** uses the shared offline model and selects one language for the entire
recording. See [Choosing a service](transcripts.md#choosing-a-service) for manual language
selection and multilingual recordings.

**Automatic** sends project audio to ElevenLabs Scribe v2 when an ElevenLabs key is configured.
Otherwise it uses the installed local Whisper model. You can explicitly select **Local · Whisper**
(Tiny, Base or Small), **ElevenLabs · Scribe v2** or **OpenAI · Whisper 1**. The app uses the
same provider keys as Jarvis. Cloud services may charge for audio and receive at most ten minutes
per request. If OpenAI Whisper 1 leaves gaps where the signal suggests speech, the editor can
send up to three short excerpts to OpenAI again, totalling at most 90 seconds of extra audio.
Cancelling prevents project edits. A request already in flight can finish.

The job saves a dated WAV and JSON in `Transcripts/` beside the project, or in the app data
directory for an unsaved project. The JSON includes timeline-relative word times in milliseconds
and a transcript in ticks relative to the WAV. The editor imports the WAV into a separate
audio sequence. Keep the WAV with the project. Voice commands leave the working sequence
active. Open the dated sequence in **Text → Transcript** to review it. Desktop transcription
from the Text panel or the Transcribe Sequence dialog opens the result automatically.

To make captions, activate the sequence whose transcript you want to use, then say
«Джарвис, добавь субтитры» or “Jarvis, add captions”. This creates a caption track from
the words already on that sequence. If it has no transcript, transcribe it first.

With TinyASR, speech detection also protects quiet syllables that the transcript missed.

**The following explicitly scoped pause-removal commands apply cuts immediately**
after successful analysis. For a review first, select clips and say “analyze silence”
or «удали тишину из клипов». See [manual cleanup](#manual-cleanup-of-selected-clips).

- «удали паузы учитывая все слои» / “remove pauses all layers” keeps gaps with audible music
  or effects and removes sustained quiet outside recognized speech.
- «удали паузы везде только голос» / “remove pauses everywhere voice only” can also cut music
  and effects away from speech. It uses nearby waveform activity to protect word edges.
- «удали паузы в голосе в клипе» / “remove pauses in clip voice only” restricts the analysis
  to the selected clip's time span.

The editor protects 100 ms before speech and 160 ms after it. It keeps gaps shorter than
400 ms, leaves another 40 ms on both sides of each cut and snaps the cut inward to frames.
Empty timeline gaps between audio clips stay intact. The calculation uses exact ticks even
for recordings longer than 38 minutes. Each new audio join gets independent 5 ms fades.

Voice pause removal ripples **all tracks within the analysed time span**. Unlock the tracks
first. One Undo restores the edit and removes the imported transcript from the project.
The editor discards stale results if the project revision or active sequence has changed.
A completed WAV and JSON may remain on disk. Review quiet syllables by ear before continuing.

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

For volume, say «Джарвис, громкость минус шесть децибел» or “Jarvis, volume 50 percent”.
An absolute volume from 0% to 100% sets linear gain from silence to unity (0 dB).
50% is approximately −6.02 dB. Use dB to request gain above unity.

### Adding an effect by name

With a clip selected, you can say just the exact effect name after the wake word,
for example «Джарвис, размытие по Гауссу». Without a selection this shortcut does nothing.

Select a clip and say “Jarvis, add an effect” or «Джарвис, накинь эффект». When the
question appears, say “Shaker” or «размытие по Гауссу» within 30 seconds. The reply
can omit the wake name. Say “cancel” to leave the clip unchanged. Changing
the selection, sequence, project or playhead invalidates the pending choice.

To adjust an effect afterward, address Jarvis again. Try «Джарвис, в эффекте шейкер
частота на 3» or “Jarvis, effect shaker strength to 35”. You can also give the full
instruction in a single turn.

- «Джарвис, выдели второй клип и накинь эффект шейкер, затем частота 8 и сила 55 процентов».
- “Jarvis, select clip 2 then add effect Shaker then set frequency to 8 and strength to 55 percent.”
- «Джарвис, на втором клипе поставь контраст на 20».
- «Джарвис, масштаб 125 процентов».

### Choosing a shake preset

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

Select timeline video clips and music. Right-click a selected clip and choose **EDIT**
or use **Clip → EDIT**. “Jarvis, edit”, “Jarvis, make an edit”, «Джарвис, сделай эдит»
and «Джарвис, смонтируй под бит» open the same dialog. The microphone uses the
chosen speech recognizer. Music analysis and the edit stay on this computer.

- Move across a thumbnail to scrub the selected source trim. Click a thumbnail to
  choose the starting shot for the silent example. Hover over an effect or transition
  to isolate it in that example. The example uses two shots to demonstrate the look.
  The final beat times and shot sequence are calculated after OK.
- Uncheck any linked camera audio you do not want in the mix. Audio timing and gaps
  are preserved. The range runs from the first included start to the last included end.
- Leave rhythm on **Auto** for adaptive spectral attacks with tempo guidance.
  Alternatively, combine kicks (roughly 23–190 Hz), hi-hats (4–18 kHz) and
  volume peaks. These are transient detectors. Other sounds with similar frequencies
  can also trigger a cut. A higher threshold in dBFS accepts only louder hits.
  The minimum interval applies to detected hits and is at least six frames.
  When a take ends before the next hit the editor fills the gap with another shot.
- All seven effects and three transitions start enabled. The edit varies the
  chosen accents across hits. Slow motion and speed-up use the clip speed;
  flashes, glow, Shaker, zoom and pan use editable effects. Dissolve, Whip and
  Push are timeline transitions. The editor shortens or skips a transition if
  the required extra frames fall outside the selected trims. Very short clips
  may have to keep their original speed. Disable both groups for plain cuts.
- **Randomize** picks a new visual palette and shot offsets without changing
  the selected audio or rhythm. **Reset** restores all defaults. **Cancel** or
  Escape discards the draft. **OK** starts a background job with one Undo step.

The edit opens as a separate dated sequence. The stereo 48 kHz WAV is kept in
`Jarvis Edits` beside the saved project or in the application data directory.
Undo keeps this file so Redo works. Changing the project, sequence or selection
during analysis prevents application. Jobs supports cancellation.

The selected sound must cover 2–180 seconds. Use up to 100 video clips and
100 audio clips, forward playback without frame holds or animated time remapping.
Video trims must span at least six frames. The output is limited to 1200 shots.

### EDIT automation

`beatEdit.open {}` opens the desktop dialog, `beatEdit.inspect {}` returns the draft,
`beatEdit.cancel {}` discards it and `beatEdit.apply {}` submits it. The main buttons
are `beatEdit.ok`, `beatEdit.cancel`, `beatEdit.randomize` and `beatEdit.reset`.
Checkboxes, sliders and thumbnails use `beatEdit.<option>`, `beatEdit.audio.<clipId>`
and `beatEdit.clip.<clipId>` in the control channel.

The direct engine command `voice.autoEdit {}` retains its immediate, default behavior.
All fields are optional. Set `audioClips` to a nonempty subset of selected audio IDs.
Use `kicks`, `hats` and `peaks` booleans (all false means Auto), `thresholdDb` from
−60 to 0 (default −42) and `gapMs` from 100 to 2000 (default 330). The booleans
`slow`, `fast`, `flash`, `glow`, `shake`, `zoom`, `pan`, `dissolve`, `whip` and
`push` default to true. Set `intensity` from 10 to 150 (default 100) and
`seed` to an unsigned 32-bit integer for repeatable variations.

## Manual cleanup of selected clips

Select clips on the timeline. Right-click and choose **Remove Silence…** or **Remove Duplicate
Takes…**. You can also open the dockable panels from **Window → Silence Removal** or **Window →
Duplicate Takes**. Both work with Jarvis switched off.

Click **Analyze selected clips** to use the current selection. Include enabled, forward-playing
clips on unlocked tracks with audible audio. The editor includes linked partners even with
Linked Selection off and ignores unrelated solo switches. The span from the first to the last
selected audio sample can be up to two hours. Analysis leaves the project unchanged.

### Review silence

1. Start with **Auto-detect threshold from audio (local)**, or set a threshold between
   −80 and −10 dBFS. The defaults keep 120 ms of padding on each side and require at least
   400 ms of removable silence after padding and frame alignment.
2. Enable **Protect words using transcription** if you need to preserve quiet speech.
   This uses the selected transcription service and protects an extra 150 ms before and
   200 ms after recognized words. With TinyASR, a local voice activity detector also
   protects likely speech between words, even if the recognizer missed a syllable.
   Without this option, silence analysis runs locally and needs no API key or speech model.
3. Run the analysis. Each row shows the start and duration of a proposed cut.
   **Preview** plays it at normal speed with up to half a second of context on each side.
   **Checked means remove.** Clear a checkbox to keep that pause. Use **Deselect all**
   to start with nothing selected for deletion, then check only the pauses you want to cut.
4. Check the count and total time under **Silences to remove**. **OK — ripple-delete silence**
   applies the checked cuts in one undoable edit.

The detector measures the loudest channel in each 10 ms window. Opposite-polarity stereo
channels cannot cancel each other in that measurement. The automatic threshold uses the
10th and 95th percentiles within selected audio. Empty spaces between clips do not affect
the estimate or consume padding. A span with no audible or recognized event is skipped.
Very quiet speech can still fall below the threshold, so listen before applying.

### Review duplicate takes

The app transcribes the selected audio and splits takes at word gaps longer than 450 ms
that include at least 220 ms of continuous quiet. With TinyASR, it checks both the signal
level and the probability of speech around each cut. A noisy pause can qualify under the
automatic threshold, but a likely voice can veto a cut even at a low level.
A candidate needs 3–100 words and quiet frame-aligned edges 100–350 ms outside the spoken
phrase. The editor checks the waveform at the actual cut positions, stays inside the selected
audio span and protects neighbouring words. A phrase spanning multiple speaker labels is
skipped. With speaker labelling enabled, takes with different labels are kept in separate groups.

**Take similarity** ranges from 50 to 100% and defaults to 80%. Case, punctuation and Russian
е/ё differences are ignored. Word order matters. Each insertion, deletion or substitution
counts as one edit. The score is `100 × (1 − word edit distance / longer word count)`.
Every pair must meet the threshold. The panel shows the lowest score within each group.

The matcher skips overlapping takes and phrases that repeat only one word. It also checks
tokens containing digits and a list of Russian and English words such as “not”, “before”,
«не» and «после». For example, “we need 15 minutes” and “we need 50 minutes” stay separate.
Recognition and speaker labels are estimates. Similar wording can still have different meanings.

Use **Recalculate matches** after changing the percentage to regroup the same candidates
without retranscribing or editing the project. After a deletion, run a new analysis to change
the threshold. If there are too many comparisons, analyse a smaller selection.

**Preview** plays a take on the current timeline. **Keep this take** immediately ripple-deletes
the other takes in that group and advances to the next group. Each decision creates one Undo
step. The editor remaps the remaining preview times after each choice.

### What changes on the timeline

Only affected tracks ripple. Other tracks and captions stay in place. The editor rejects cuts
that overlap a transition or an unselected clip on an affected track, or that would move later
linked clips out of sync. Independent 5 ms fades soften audio joins and preserve existing
volume automation.

A review belongs to its job, selection, sequence and project revision. After an outside edit,
Undo or Redo, run the analysis again. **Reset analysis** cancels a pending job or clears the
current review. It preserves edits you already accepted.

### Review with Jarvis

Select the clips and use your wake name before each request. «Удали тишину из клипов»
and “remove silent gaps from the selected clip” start a silence review. «Удали дубли
лишние» and “remove repeated takes from the selected clips” start a duplicate review.
Both let you inspect the results before cutting. Ask for each analysis separately.

For silence, say «проанализируй тишину» /
“analyze silence” to start a local analysis with an automatic threshold. Review the
checkboxes in the panel. «Примени удаление тишины» / “apply silence removal” removes
only the checked pauses in that review.

For duplicates, say «проанализируй дубли» / “analyze duplicate takes”. Number groups
and takes from **one** when speaking. «Прослушай дубль 2 в группе 1» / “preview take 2
in group 1” plays the second take in the first group. «Оставь дубль 2 в группе 1» /
“keep take 2 in group 1” removes the other takes in that group.

### Cleanup commands

`audioCleanup.openSilence` and `audioCleanup.openDuplicates` open the desktop panels.
For engine automation, start with `audioCleanup.analyze` and poll `audioCleanup.inspect`
until `finished` is true. Check `valid` and `error` before using the analysis. Pass the returned
`job` ID with subsequent commands to guard against a replaced review. The examples below use
job 7 for silence and job 8 for duplicates. All indices start at zero.

| Example | Effect |
|---|---|
| `audioCleanup.analyze {"minimumMs":400,"paddingMs":120,"protectSpeech":true}` | Find silence with speech protection. |
| `audioCleanup.preview {"job":7,"range":0}` | Return the first proposed silence interval in timeline ticks. The desktop preview adds listening context. |
| `audioCleanup.apply {"job":7,"exclude":[0,2]}` | Keep the first and third pauses and remove the rest. Omitting `exclude` applies all proposed cuts. |
| `audioCleanup.analyze {"duplicates":true,"similarityPercent":80}` | Find duplicate takes. |
| `audioCleanup.regroup {"job":8,"similarityPercent":90}` | Recalculate the groups from the cached phrases. |
| `audioCleanup.preview {"job":8,"group":0,"take":1}` | Return the current timeline bounds of the second take in the first group. |
| `audioCleanup.apply {"job":8,"group":0,"keep":1,"similarityPercent":90}` | Keep the second take and remove the others in the group. |
| `audioCleanup.cancel {}` | Reset the current review. |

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

Timeline clip right-click → **EDIT** opens the [rhythmic edit dialog](#rhythmic-auto-edit)
below the silence and duplicate-take commands.

## Automation and testing

- `jarvis.toggle {}` switches listening on or off. `app.settings.jarvis {}`
  opens preferences. `jarvis.settings` is an alias.
- `speech.install {"model":"tinyasr"}` starts installation or verification for both
  microphone and media recognition. Wait for completion in Settings. Installation
  leaves the provider choices unchanged. `jarvis.install {}` installs or verifies Whisper base.
- `app.settings.mediaAnalysis {}` opens project audio preferences. Use
  `speech.install {"model":"whisper-small"}` to install or verify a local batch model.
  Set `jarvis.provider` and `mediaAnalysis.provider` independently to `tinyasr` with
  `prefs.set`. The `mediaAnalysis.whisperModel` key retains the selected Whisper variant.
  See [transcription commands](transcripts.md#commands) for clip and timeline options.
- `jarvis.preview {"text":"delete clip 2 v1 then move clip 3 in its place"}`
  takes a phrase **without** the wake name and returns the local command ID and
  parameters. It does not execute the command, open a microphone or contact an interpreter.
- `prefs.set` accepts `jarvis.enabled`, `jarvis.provider`, `jarvis.wakeName`,
  `jarvis.verifyChains`, `jarvis.interpret` and `jarvis.interpreter`. Use the recognition
  IDs for `provider` and one of `openai`, `gemini` or `grok` for `interpreter`.
- The `jarvis` object in `ui.inspect` includes `active`, `ready`, `feedback`,
  `speaking` and `awaitingChoice`. The latter covers effect and shake questions.
- Widget IDs include `header.jarvis`, `settings.category.jarvis`,
  `settings.jarvis.wakeName`, `settings.jarvis.provider`, `jarvis.provider.tinyasr`,
  `speech.install`, `settings.jarvis.interpreter`,
  `jarvis.probe`, `jarvis.commandSearch`, `jarvis.confirm`, `jarvis.reject`, `settings.ok` and
  `settings.cancel`. Keep credentials out of automation transcripts.

The UI and grammar live in `crates/ui-egui/src/jarvis.rs` and its modules.
`apps/filmcraft/src/jarvis.rs` and its modules handle microphone input, recognition
and optional interpretation. `crates/engine/src/voice_edit.rs` validates and runs chains.

The optional `FILMCRAFT_JARVIS_SPEECH_FIXTURES` test reads a JSON array with at least
25 rows containing `spoken`, `transcript` and `expected`. The ignored offline recognition
test uses an installed Whisper base model and `FILMCRAFT_JARVIS_PCM` pointing to mono
16 kHz signed 16-bit little-endian PCM. The ignored TinyASR `offline_stream` test reads
`SMOTRI_TINYASR_MODELS` (the parent directory of `tinyasr/`) and `SMOTRI_TINYASR_PCM`
(the same PCM format, up to 25 seconds). Give it one spoken command. It replays the
recording twice to check drafts and final results across turns. Use synthetic or authorized audio.

The ignored `jarvis_interpreter_live` test sends two synthetic text requests to one
provider. Set `SMOTRI_TEST_INTERPRETER` to its setting value and supply the matching
API key via the environment. The test checks a frame number and an unclear request.
It bypasses saved credentials and the microphone. API charges may apply.

Earlier checks on 2026-10-24 exercised the original Scribe path using synthetic Russian
and English speech, a separate demo project, editing and Undo comparisons, shake choices,
batch transcription and Beat Edit export. Those checks predate the new provider choices,
custom wake name and AI review. Test recognition with the intended input device,
network and language before using it on a live project.
