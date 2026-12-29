# Transcripts and text-based editing

The **Text ▸ Transcript** tab shows the dialogue in the active sequence. Select words to mark
In/Out, extract or lift their frames, or turn the dialogue into captions.

## Getting started on desktop

1. Open **Settings ▸ Media Analysis & Transcription ▸ Transcription service**. For Russian,
   English or Ukrainian, choose **Local · TinyASR** and click **Install TinyASR** while
   online. The 39.22 MB download includes speech and language detection. Skip installation
   if you already installed TinyASR for Jarvis. Leave **Enable language auto-detection**
   on or clear it and choose a **Default language**. Click **OK** to save.
2. Open a sequence with audible dialogue. Click **Transcribe** in **Text ▸ Transcript** for the
   full mix, or use **Sequence ▸ Transcribe Sequence…** to choose a track, language and speaker
   labelling. You can monitor or cancel the background job in **Progress**.
3. When the job finishes, the editor opens a separate audio sequence with the transcript.
   Review the words in **Text ▸ Transcript**. Text edits and captions apply to the active
   sequence. The original sequence stays intact.

To edit the original clips by their words, use the source-media commands below. These attach
transcripts to project media, so the text follows the clips wherever you use them.

## Choosing a service

New installations use TinyASR. Existing preferences keep their provider, including
**Automatic**. Check this setting before transcribing private recordings.

| Transcription service | What happens to the audio |
|---|---|
| Local · TinyASR (`tinyasr`, default) | Recognizes Russian, English or Ukrainian offline after installation. No API key or audio upload is needed. |
| Automatic · ElevenLabs or local (`auto`) | A configured ElevenLabs key selects Scribe v2 and sends the audio to ElevenLabs. Otherwise the selected local Whisper model runs on this computer. |
| ElevenLabs · Scribe v2 (`eleven`) | Sends audio to ElevenLabs and requests individual word timestamps. Requires an ElevenLabs key. |
| Local · Whisper (`local`) | Runs a multilingual Whisper model on this computer. Choose Tiny, Base or Small under **Local model** and install it. No API key or audio upload is needed. |
| OpenAI · Whisper 1 (`whisper`) | Sends audio to OpenAI using the legacy `whisper-1` API. Requires an OpenAI key and explicit selection. |

The editor chooses one service when a job starts. A failure stops that job without switching
providers. Cloud use may incur charges. The desktop app shares each provider's key across the
features that use it, including Jarvis and Vertical Videos. Turn Jarvis off before changing
keys. [Jarvis microphone recognition](jarvis.md#recognition-and-privacy) has its own
provider. The batch setting also applies to duplicate takes, speech protection and the
transcription step of Vertical Videos. In Vertical Videos, **Automatic** uses local
Whisper when story selection runs locally or through Ollama. Choosing a cloud service
explicitly still sends audio to that service. Cloud story selection can send transcript
text even when speech recognition runs locally.

OpenAI [plans to retire the hosted Whisper 1 endpoint on February 26, 2027](https://developers.openai.com/api/docs/guides/speech-to-text#timestamps).
The local Whisper models run independently of that endpoint. GPT Live Transcribe is available
for microphone commands. Its realtime transcript lacks the individual word timestamps needed
for timeline edits. See the [OpenAI file transcription guide](https://developers.openai.com/api/docs/guides/speech-to-text).

### Choosing a language

TinyASR detects **one language per recording** from a sample of speech. Leading silence
is skipped when enough speech is available. If the language is wrong, turn off automatic
detection and choose Russian (`ru`), English (`en`) or Ukrainian (`uk`) in Settings.
For example, if an English introduction precedes a Russian interview, transcribe the clips
separately. Select the introduction and run `voice.transcribe {"scope":"clip","language":"en"}`.
When the job finishes, select the interview and run `voice.transcribe {"scope":"clip","language":"ru"}`.
Each job creates its own transcript sequence. A single mix receives one language for both sections.

For another language, switch to **Local · Whisper** or a suitable cloud provider.
TinyASR rejects an unsupported manual language. Switching providers preserves your
Whisper model choice. **Whisper tiny** and **TinyASR** are separate downloads.

### Audio and speaker labels

The editor processes up to two hours of mono 16 kHz audio per recording. Each cloud request
contains at most ten minutes of WAV audio. The editor looks for a quiet split near each boundary.
During continuous speech it includes overlapping context and maps the returned words back to the
recording's timebase. For a single Scribe request, speaker labelling uses Scribe's speaker IDs.
For all other services and split Scribe recordings, the editor estimates speakers locally
across the recording. Review labels before renaming speakers.

During [silence and duplicate-take review](jarvis.md#manual-cleanup-of-selected-clips),
TinyASR supplies a second check for speech near proposed cuts. The editor combines it
with signal levels and word times. Silence review uses this check only when **Protect
words using transcription** is enabled. Preview cuts before applying them.

When OpenAI Whisper 1 leaves a gap that sounds like speech, the editor can send the isolated
passage to OpenAI again. It retries up to three passages of at most 30 seconds each. The total
extra audio cannot exceed half the recording or 90 seconds, whichever is shorter.

The desktop session keeps up to three eligible transcripts in memory. The editor first checks
for an exact match of the audio samples, service, model and options. When a job needs words
without speaker labels, such as speech protection, it can also reuse a labelled transcript
for the same audio, service, model and language. It removes the labels from a copy. If only
an unlabelled transcript is cached, requesting speaker labels runs transcription again.

The cache holds transcripts and audio fingerprints. It excludes audio samples, paths and API keys.
Closing the app clears the cache. Saved transcripts and rendered WAV/JSON files remain available.

## Commands

### Rendered timeline or clip

`voice.transcribe` returns a job ID and runs in the background. The desktop Text panel and
Transcribe Sequence dialog request `showTranscript: true` to open the result. Calling the
command directly leaves the source sequence active by default.

| Example | Scope |
|---|---|
| `voice.transcribe {"scope":"timeline","track":"mix","showTranscript":true}` | Render the active timeline mix and open the new transcript sequence. |
| `voice.transcribe {"scope":"timeline","track":"A1","language":"ru","diarize":true}` | Render A1 alone at its original timeline positions. A numeric audio track ID also works. |
| `voice.transcribe {"scope":"clip"}` | Render one selected clip or linked video/audio pair, respecting the edit's start, trim and speed. With no selection, use the clip under the playhead. |
| `voice.transcribe {"scope":"clip","target":{"kind":"audio","track":1,"ordinal":2}}` | Render the second clip on A1. Track and clip numbers in a target start at one. |

A successful job writes a WAV and JSON pair in `Transcripts/` beside the saved project or under
the app data directory for an unsaved project. The JSON's top-level `words` use timeline
milliseconds (`startMs`, `endMs`). The nested `transcript.words` use ticks relative to the WAV's
first sample. `timelineStartMs` records the origin. The editor imports the WAV and adds the
transcript sequence in one undo step. Keep the WAV with the project.

Cancellation leaves the project unchanged. A change to the project revision or active sequence
prevents the editor from applying stale results. A finished export may still be available on disk.

### Source media and text edits

The direct engine commands `transcript.generate` and `sequence.transcribe` run synchronously
and process **whole source media**, including audio outside timeline trims. With a cloud service
this sends the whole source audio. Use `voice.transcribe` with clip scope for just the edited
portion.

Recognition commands accept `language` (for example `ru`, `en`, `uk` or `auto`), `diarize` and
`maxSpeakers` (1–32). Omitted options use the transcription preferences and the default speaker
limit of six. An explicit catalogue `model`, such as `whisper-base`, selects local inference
even when the current service is a cloud provider. For example,
`transcript.generate {"model":"tinyasr","language":"uk"}` uses installed TinyASR
for Ukrainian source audio without changing your saved service.

| Command | What it does |
|---|---|
| `transcript.generate` | Transcribe `items` or one `item`. Without explicit IDs, use the Project selection, then the active sequence's enabled audio clips. Duplicate media are processed once. |
| `sequence.transcribe` | Transcribe the media used by the active sequence's audio clips. Pass `track` as `mix`, `A1` or a numeric track ID. |
| `transcript.set` | Import a transcript for an `item`. Supply `language`, `speakers` and `words` with `text`, `start`, `end` and optional `speaker`. Times must fall within the media duration. |
| `transcript.delete` | Delete transcripts for `items` or one `item`. An empty parameter object deletes all transcripts. |
| `transcript.inspect` | List sequence words, their indices and times, speakers, clips, paragraphs and the word at the playhead. |
| `transcript.search` | Match a phrase ignoring case and punctuation. The last query word may be a prefix. |
| `transcript.select` | Mark In/Out around word indices `from` through `to` inclusive, snapped outward to frames, and move the playhead there. |
| `transcript.extract` / `transcript.lift` | Ripple-delete the words' frames or leave a gap on targeted tracks. |
| `transcript.renameSpeaker` | Rename a speaker by name across transcripts or by index in one `item`. |
| `transcript.removeFillers` | Ripple-delete filler words or phrases from the `fillers` list. Defaults include “um”, “uh” and “erm”. |
| `transcript.removePauses` | Ripple-delete pauses of at least `minSeconds`, keeping `keepSeconds` of air on each side. |
| `transcript.createCaptions` | Create a caption track with `maxChars`, `lines`, `minSeconds`, `maxSeconds` and `gapFrames`. |
| `transcript.models` / `transcript.downloadModel` | List the configured service and local model catalogue, or download a local model by ID. |

### How word times follow edits

Each transcript belongs to a media item in `Project::transcripts` (project schema v9 onward).
Words carry media-time bounds in `Tick`s, an optional speaker index and confidence. Subclips
resolve to the parent media's transcript. The sequence view maps words through clip trims,
timeline offsets and playback speed. A word belongs to the clip containing its midpoint, with
its displayed bounds clipped to the edit. The first enabled transcribed track covering that
midpoint takes priority, so duplicated dialogue reads once. Disabled, reversed and frame-hold
clips contribute no words.

## Local models and builds

The desktop app enables the `whisper` feature by default. It includes both CPU recognizers.
Whisper uses [candle](https://github.com/huggingface/candle). TinyASR uses its own Rust
runtime. The app downloads files on request into `<data dir>/models/<id>/` from pinned
revisions of the [TinyASR repository](https://github.com/dkaraush/tinyasr) on GitHub or
OpenAI's Whisper repositories on Hugging Face. Desktop recognition checks file sizes
and SHA-256 digests before loading. If verification fails, choose **Verify and repair**
or the install button in Settings. Both actions reuse files that pass verification.

| ID | Languages | Licence |
|---|---|---|
| `tinyasr` | Russian, English, Ukrainian | Apache-2.0 (TinyASR), MIT (Silero VAD) |
| `whisper-tiny` | multilingual | MIT (OpenAI), HF conversion Apache-2.0 |
| `whisper-base` (default Whisper variant) | multilingual | MIT (OpenAI), HF conversion Apache-2.0 |
| `whisper-small` | multilingual | MIT (OpenAI), HF conversion Apache-2.0 |

The engine and CLI can be built without local recognition. The desktop host supplies
`Session::speech_host`. Other hosts and tests can install a `Transcriber` in
`Session::transcriber`. Without either recogniser or the `whisper` feature,
`transcript.generate` and `sequence.transcribe` are disabled. `transcript.set` remains available.
The engine's `speech-download` feature enables `transcript.downloadModel`. Pass
`{"model":"tinyasr"}` to install TinyASR or `{}` to use the current local model.
On desktop, `speech.install {"model":"tinyasr"}` starts the same download in the background.
Installing a model leaves both provider settings unchanged.

In `transcript.models`, inspect `provider` and `localModel` for the current batch choices.
`available` reports built-in local recognition support and `canTranscribe` reports whether
the engine has a recognition path. Check credentials and local files separately.

### Testing

Run `cargo test --locked -p filmcraft-engine --lib transcript` for synthetic tests of routing,
word timing, isolation, cancellation, opening the result and undo. These tests use a fixed
recogniser and require no keys or model files.

The end-to-end test `crates/speech/tests/whisper_model.rs` (feature `whisper`) runs when weights
are in `target/models/<id>/` (or `$FILMCRAFT_MODELS_DIR`) and speech samples (mono 16 kHz f32
with a reference `.txt`) are in `target/fixtures/speech/`. Otherwise it prints SKIPPED.
On 2026-10-01, `whisper-tiny` measured 12.2% word error rate on 797 English words from local
LibriSpeech and dialogue samples. That release build took about 9.5 minutes on an Apple silicon
laptop CPU.
