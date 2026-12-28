# SoundPad

Window → SoundPad opens a dockable MyInstants sound browser. Search by name, listen without adding a project item, then import. Results are numbered for voice control and paginated. Stop ends preview playback; previews are capped at 60 seconds. Original MP3 files are imported in full.

Choose another result to switch playback in one click, even during download or decoding. The highlighted row and the toolbar both have Stop. Changing tabs, closing SoundPad, starting a new search, or playing the Source or Program monitor cancels preview. At most two preview workers can be outstanding, allowing a cancelled network read to finish while its replacement starts. During rapid clicks the latest selection replaces any queued one. A blocked request can delay a queued preview until a worker becomes available. Cancelled completions never update the active selection.

SoundPad keeps the last successfully decoded original MP3 in memory (up to 20 MB) for replay or import. No file is written until Import. In compact panels, controls use icons with hover labels. The source link opens the original MyInstants page through the editor’s browser hook. Pagination uses the submitted query and returns to the first row. The search button shows the remaining throttle time where space permits.

Settings → SoundPad defaults to adding imported sounds at the captured playhead on an unlocked, enabled audio track with no overlap. If needed, one new audio track is created. Turn this off to import into Project only. Downloads are saved in `SoundPad` beside a saved project, or in the application data directory for an unsaved project. Import and timeline placement use normal undoable editor commands. If the project changes during download, the file is retained but no automatic edit is performed.

The MyInstants search endpoint returned HTTP 401 without a token on 2026-12-28.
Open **Settings → SoundPad** to enter a token and press OK. The help link opens
[MyInstants' instructions](https://www.myinstants.com/api/v1/?format=api).
Without a token, use **Search on website** to open a browser with your query.
This is a manual website search. It does not import results into SoundPad.
The editor sends no API queries until configured. Search requests have a minimum
interval of seven seconds. HTTP 429 never triggers automatic retries.
Tokens use the Authorization header and macOS Keychain (`Smotri.SoundPad.MyInstants`).
Other desktop platforms use session-only tokens or `MYINSTANTS_API_TOKEN`.
The project and preferences JSON contain no tokens. API access and availability depend on MyInstants. User-imported sounds are not bundled or redistributed with the editor; source links stay visible.

Transport accepts only HTTPS MP3 URLs under `www.myinstants.com/media/sounds/`, follows no redirects, caps JSON at 1 MB, sound downloads at 20 MB and results at 50/page. Workers catch panics and report failure rather than leaving the UI busy. Files are written with exclusive creation and removed after failed writes. Preview uses the existing Rust decoder and audio output, without creating project items. During preview and a three-second tail, Jarvis accepts only stop commands so a sound saying a wake word cannot edit the project.

## Commands

- `soundpad.search {query, page?:1..1000}`
- `soundpad.preview {index:1-based}` or `{id:slug}`
- `soundpad.stop {}`
- `soundpad.import {index:1-based, timeline?:bool}` or `{id:slug, timeline?:bool}`
- `soundpad.inspect {}` includes `previewIndex` (one-based) and `previewId` for the selected preview, both null when idle.

## Jarvis examples

- «Открой саундпад» / “open soundpad”.
- «Найди звук удар» / “search sounds impact”.
- «Послушай звук второй» / “preview sound two”.
- «Добавь звук 2 на таймлайн» / “import sound 2 into project”.
- «Следующие звуки» / “next sounds”.
- «Останови звук» / “stop sound”.

New workflow grammar also covers opening Inserts, Downloader, Silence Removal, Duplicate Takes and Vertical Videos; GIF search/import by number; downloader probe/download/audio-only/quality/cancel/import; silence analysis/apply; duplicate analysis and explicit take/group preview/keep; shorts source selection, 30/60/90-second analysis, numbered preview/selection, select-all, creation, framing/caption options, 1–5 variants, folder picker and batch export. All model-assisted analysis still uses configured providers and their billing. Unknown or negated editing clauses are rejected; this is a bounded bilingual grammar, not unrestricted language understanding.

Examples: «Проанализируй шортсы на 60 секунд», «Выбери шортс второй», «Покажи шортс 1», «Шортсы с размытым фоном», «Субтитры шортсов снизу», «Создай шортсы», «Выбери папку для шортсов», «Экспортируй шортсы», «Прослушай дубль 2 в группе 1», «Оставь дубль 2 в группе 1».

## Verification (macOS ARM, 2026-10-25)

234 UI/library tests passed, including voice routing, bounded hostile inputs, free audio track allocation and Undo; 30 settings tests passed serially (the hardware decoder flag is process-global); two native transport tests passed, including a real anonymous API search and MP3 decode. Clippy on affected crates/all targets, formatting, layer checks and asset attribution checks passed. The release app was driven over its control channel: search, audio preview, timeline import, unchanged video tracks, Undo, project-only import and settings screenshot. Microphone recognition itself was not re-tested in this pass; voice-command dispatch was tested with transcript input. No claim of unrestricted natural-language understanding or new cross-platform release binaries.
