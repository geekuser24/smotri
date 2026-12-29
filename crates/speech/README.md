# filmcraft-speech

Speech recognition for the Text panel ▸ Transcript, audio cleanup, Vertical Videos and
Jarvis (L2). See [transcription settings and commands](../../docs/transcripts.md) and
[Jarvis microphone setup](../../docs/jarvis.md).

- `Transcriber` trait (mono 16 kHz in, word-timed `filmcraft_project::Transcript` out) and
  `FixedTranscriber` for tests and agents.
- `models`: TinyASR and Whisper catalogue (pinned revisions, SHA-256, sizes, licences) and, with feature
  `download`, the verified downloader (ureq + rustls + RustCrypto). Weights are never bundled.
- `tiny` (feature `whisper`): TinyASR v10, TinyLID language detection and Silero voice
  activity detection on the CPU. The desktop microphone adapter uses a streaming session
  per turn. Batch transcription uses one language per recording.
- `whisper` (feature `whisper`): Whisper inference on candle (CPU, pure Rust).
- `mel`, `vad`, `diarize`: log-mel front end, word-bound tightening, MFCC-clustering speaker labels.

Both features are off by default and are never enabled for wasm (`cargo xtask wasm` checks the
crate without them).

## Local recognition

The desktop app enables both features. New preferences select `tinyasr` independently
for Jarvis and media transcription. `whisper-base` remains the default Whisper variant.
Use `models::find(id)` and `models::download` for explicit installation. Pass the parent
of the model directories to `load(models_dir, id)`. Recognition never downloads a model
or falls back to a cloud service. The desktop host handles cloud recognition separately.

The `tinyasr/` directory holds three compressed files totalling 39,215,808 bytes.
`tiny::load_verified` checks each file's size and SHA-256 before decompressing it in
memory with a fixed output limit. Microphone and batch jobs read this same package.
Batch input is limited to two hours. Set Russian (`ru`), English (`en`) or Ukrainian
(`uk`) explicitly. Other manual languages return an error. When the language is omitted
or set to `auto`, the detector samples up to 12 seconds of speech. The adapter validates
word bounds, joins continuation tokens and optionally labels speakers using the shared
local diarizer.

`Transcriber::speech_probabilities` optionally returns one probability per 10 ms window,
including the last partial window. TinyASR uses the maximum probability from overlapping
32 ms detector frames. Audio cleanup can use these values to protect likely speech near
a cut. Recognizers without a detector return `None`.

## TinyASR tests

Run `cargo test --locked -p filmcraft-speech --features whisper --lib tiny::tests`
for checks on language codes, malformed audio, word bounds and damaged model files.
The ignored `offline_tinyasr_timed_words` test also checks the installed recognizer,
cancellation and speech detection. Set `SMOTRI_TINYASR_MODELS` to the directory containing
`tinyasr/` and `SMOTRI_TINYASR_PCM` to synthetic or authorized Russian speech containing
«тишину» (raw mono 16 kHz signed 16-bit little-endian PCM). Run the same command with
`-- --ignored` to exercise this fixture.

## References

The TinyASR runtime and catalogue use the [same pinned revision](https://github.com/dkaraush/tinyasr/tree/c2e03f26442ab2e4b9e14c3919a85eede2f86d84).
The catalogue records Apache-2.0 for TinyASR and MIT for Silero VAD.

Whisper follows the published model description by A. Radford et al., "Robust Speech
Recognition via Large-Scale Weak Supervision" (OpenAI, 2022), the model cards and configuration
files published with the weights (`config.json`, `generation_config.json`, `tokenizer.json`), and
the candle tensor library's public API. The OpenAI Whisper weights use the MIT licence.
