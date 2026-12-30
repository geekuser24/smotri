# SoundPad

**Window → SoundPad** opens a dockable browser. Pick the source under the search box. Press Enter or click Search, then use Play, the star, or Import on a numbered result. The most recently selected source persists. Changing sources clears the query and stops the preview.

| Source | Search and playback |
| --- | --- |
| Smotri Sounds | Default. Search the published collection at smotri.cc in English or Russian, or leave the name blank to browse. No account or API key. The credit line distinguishes SFX Bank from original CC0 effects. |
| Openverse | Enter a query to search for MP3 previews of Freesound recordings marked CC0. The source link opens the Openverse record. Import uses the MP3 supplied by the catalog, which can differ from the original recording. Anonymous search quotas apply. |
| MyInstants | Enter a query. With a personal token the editor searches MyInstants directly. Without one it asks the Smotri server, which requires an approved application token. If unavailable, open the search on the website or enter your own token in Settings. |
| My sounds | Add folders under **Settings → SoundPad**. Browse or filter local audio, including nested directories. Import references the selected original. Removing a folder from the list leaves its files intact. |
| Favorites | Use the star to bookmark up to 500 results from Smotri Sounds, Openverse and My sounds. Search runs locally. Remote entries still need a network connection for playback or import. MyInstants remains separate. |

Search terms for online catalogs go to the selected service as indicated above. The editor keeps folder paths and bookmarks in local preferences. A lookup in My sounds or Favorites sends no request. The scanner accepts up to 32 roots, visits at most 50,000 entries and descends up to 24 directories. It skips symbolic links, hidden entries and files above 64 MiB. The link button on a local result copies its path.

Preview lasts up to 60 seconds. Import uses the complete file available from that source. Choose another result to switch playback in one click, even during download or decoding. The highlighted row and the toolbar both have Stop. Changing tabs, closing SoundPad, starting a new search, or playing the Source or Program monitor cancels preview. At most two preview workers can be outstanding, allowing a cancelled network read to finish while its replacement starts. During rapid clicks the latest selection replaces any queued one. A blocked request can delay a queued preview until a worker becomes available. Cancelled completions never update the active selection.

SoundPad keeps the last successfully decoded remote file in memory (up to 64 MiB for Smotri Sounds or 20 MiB for other providers) for replay or import. No file is written until Import. In compact panels, controls use icons with hover labels. Pagination uses the submitted query and returns to the first row. The search button shows the remaining throttle time where space permits.

Settings → SoundPad defaults to adding imported sounds at the captured playhead on an unlocked, enabled audio track with no overlap. If needed, one new audio track is created. Turn this off to import into Project only. Remote downloads are saved in `SoundPad` beside a saved project, or in the application data directory for an unsaved project. Import and timeline placement use normal undoable editor commands. If the project changes during download, the file is retained but no automatic edit is performed.

The [MyInstants API](https://www.myinstants.com/api/v1/?format=api) requires a token. Personal tokens use the Authorization header and macOS Keychain (`Smotri.SoundPad.MyInstants`). Other desktop platforms use session-only tokens or `MYINSTANTS_API_TOKEN`. Project files and preferences contain no API tokens. MyInstants queries are spaced at least seven seconds apart. No automatic retries follow a rate-limit error. Browser search is manual and does not send results back to the editor.

Only provider-specific HTTPS locations are accepted. There are no redirects. The editor validates each Smotri Sounds download against its SHA-256 identifier. Search responses are capped at 1 MiB and 50 rows. Files are created exclusively, with failed writes removed. During a preview and for three seconds after it stops, Jarvis accepts only stop commands.

## Hosting

The website uses the `site/soundpad.py` router. The default store is `/var/lib/smotri/sounds`, outside the web root. The CLI indexes only operator-selected material that may be distributed individually. Do not mix provider search results into this collection. For a curated folder, run the following command using the website's virtual environment.

```sh
python site/soundpad.py /path/to/approved-sounds --credit 'Author or collection' --approved-sha256 /path/to/approved.txt
```

The allowlist contains one lowercase SHA-256 digest per line. The command replaces the index atomically after verifying the complete set. Add `--originals /path/to/cc0` for separately credited original Smotri CC0 effects. To reuse an approved ZIP in place, pass its absolute path through `--approved-zip` and set `SMOTRI_SOUNDS_ZIP` to the same path for the service. Keep the archive and folder readable by the service. Public requests only resolve indexed digest filenames. Existing pack downloads still require the site's usual grant.

Only enable the optional MyInstants relay after approval of the application, branding and attribution by the provider. Store its application token in `MYINSTANTS_API_TOKEN` on the server. With no token the endpoint returns 503 without contacting MyInstants. The supplied single-worker service limits upstream requests to 100 per rolling hour and one per client every seven seconds. No queries or results are saved by the relay. Review [the provider terms](https://www.myinstants.com/en/api_terms_of_service.html) before activation.

## Commands

- `soundpad.source {source}` accepts `smotri`, `myinstants`, `openverse`, `local` or `favorites`.
- `soundpad.search {query, source?, page?:1..1000}`
- `soundpad.favorite {index:1-based, enabled?:bool}` toggles a bookmark when enabled is omitted.
- `soundpad.preview {index:1-based}` or `{id:string}`
- `soundpad.stop {}`
- `soundpad.import {index:1-based, timeline?:bool}` or `{id:string, timeline?:bool}`
- `soundpad.inspect {}` includes `previewIndex` (one-based) and `previewId` for the selected preview, both null when idle.

## Jarvis examples

- «Открой саундпад» / “open soundpad”.
- «Открой мои звуки» / “open my sounds”.
- «Добавь звук второй в избранное» / “favorite sound two”.
- «Открой избранные звуки» / “open favorite sounds”.
- «Найди звук удар» / “search sounds impact”.
- «Послушай звук второй» / “preview sound two”.
- «Добавь звук 2 на таймлайн» / “import sound 2 into project”.
- «Следующие звуки» / “next sounds”.
- «Останови звук» / “stop sound”.

New workflow grammar also covers opening Inserts, Downloader, Silence Removal, Duplicate Takes and Vertical Videos; GIF search/import by number; downloader probe/download/audio-only/quality/cancel/import; silence analysis/apply; duplicate analysis and explicit take/group preview/keep; shorts source selection, 30/60/90-second analysis, numbered preview/selection, select-all, creation, framing/caption options, 1–5 variants, folder picker and batch export. All model-assisted analysis still uses configured providers and their billing. Unknown or negated editing clauses are rejected; this is a bounded bilingual grammar, not unrestricted language understanding.

Examples: «Проанализируй шортсы на 60 секунд», «Выбери шортс второй», «Покажи шортс 1», «Шортсы с размытым фоном», «Субтитры шортсов снизу», «Создай шортсы», «Выбери папку для шортсов», «Экспортируй шортсы», «Прослушай дубль 2 в группе 1», «Оставь дубль 2 в группе 1».

## Verification (macOS ARM, 2026-10-25)

234 UI/library tests passed, including voice routing, bounded hostile inputs, free audio track allocation and Undo; 30 settings tests passed serially (the hardware decoder flag is process-global); two native transport tests passed, including a real anonymous API search and MP3 decode. Clippy on affected crates/all targets, formatting, layer checks and asset attribution checks passed. The release app was driven over its control channel: search, audio preview, timeline import, unchanged video tracks, Undo, project-only import and settings screenshot. Microphone recognition itself was not re-tested in this pass; voice-command dispatch was tested with transcript input. No claim of unrestricted natural-language understanding or new cross-platform release binaries.
