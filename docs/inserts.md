# Inserts / Вставки

Window → Inserts opens a normal dockable FilmCraft panel. It follows the application's theme,
can be moved/floated like the other panels, and is included next to Project in the default editing
layout. Existing saved workspaces can open it from Window. Russian UI title: «Вставки».

Settings → Inserts stores the GIPHY API key in macOS Keychain (service
`FilmCraft.Inserts.GIPHY`, account `api-key`). The masked draft is cleared on Cancel and is never
serialized in project, preference or inspection JSON. Other desktop platforms support
`GIPHY_API_KEY` at startup and in-memory key changes. No key is bundled in the app or repository.

Search sends the user's exact query (1–50 characters) directly to GIPHY's Search API. It requests
24 GIFs per page, uses `pg-13` rating, and selects Russian/English language hints from the query.
The Sources checkbox includes/excludes GIPHY. No Tenor connection is advertised as functional.
The panel displays centered, aspect-preserving thumbnails, result titles, source links, and
Powered By GIPHY attribution. Narrow docks stack the controls. Click a thumbnail with a play
icon for an animated preview, click again to stop, or choose another thumbnail. This uses a small
GIF rendition in memory. An unavailable preview does not prevent importing the original.

The desktop host decodes images away from the UI thread. Search and preview each have one worker
and at most one waiting request. Editing the query or disabling GIPHY clears previous results and
discards their pending replies. A new search can start before all thumbnails finish. Pagination
uses the service's reported total when available. Previews are capped at 4 MiB compressed, 512
pixels per side, 240 frames and 32 MiB decoded. Only the visible selected thumbnail schedules
animation repaints. Previewing never writes to the project or the timeline.

Import downloads the original animated GIF (maximum 25 MiB and 4096 pixels per side), checks
its first frame and trailer, then calls `file.import` with image sequence detection disabled.
It opens the imported item in the Source monitor. Automatic placement follows the preference below. Files are stored
in an `Inserts` directory beside a saved project, or in FilmCraft's application data directory for
an unsaved project. Undo removes the project import; it does not erase downloaded files. Changing
the project during download rejects automatic import into the changed project.

Control/automation:
- `window.panel.Inserts`, `app.settings.inserts`
- `inserts.search {query, offset?}`
- `inserts.preview {id}` and `inserts.stop {}`
- `inserts.import {id}` (only IDs in the current search results)
- `inserts.inspect {}` includes `busy` for the query, `thumbnailsPending`, `next`, `preview` for
  the selected ID, `previewing` for a ready animation, and `canPreview` on each result.
  Credentials and rendition URLs remain private.
- `inserts.query`, `inserts.search`, `inserts.source.giphy`, `inserts.settings`,
  `inserts.preview.<id>`, `inserts.stop`, `inserts.import.<id>`, `inserts.source.<id>`,
  `inserts.previous`, `inserts.next` widget IDs.

GIPHY API documentation: https://developers.giphy.com/docs/api/
Downloaded user media and QA screenshots stay outside version control; no GIPHY assets are
bundled in the distribution.

Validation (2026-10-24): real GIPHY search returned 24 results and the next page; disabling the
source rejected search. An original GIF was downloaded, imported as animated media, opened in Source,
placed on a new timeline track and rendered at a later frame. Undo reversed placement and import.
Settings, results and timeline were visually inspected. Native URL/response validation, UI invalid
input/thumbnail tests, 22 Jarvis regressions, docking and settings tests passed; scoped Clippy,
formatting and diff checks passed. Installed in `~/Applications/FilmCraft.app` and reopened the user's
saved project with Inserts visible. API key was configured in Keychain, not committed.

### Automatic timeline placement

Settings → Inserts → Add to timeline after import is on by default and saved in
`inserts.addToTimeline`. With it off, imports remain in the Project panel only.
With it on, Import remembers the active sequence and playhead before downloading,
then places the complete GIF on an unlocked, enabled video track above any overlapping
footage. It creates a track when needed. Placement (including a new track) is one Undo
step; a second Undo removes the project import. If there is no active sequence, the
GIF imports into Project only; if the sequence changes while downloading, placement
is skipped with a message. No existing clips are overwritten.

Validated the default-on setting and both import modes against a real GIPHY GIF,
including moving the playhead during download, placement at the captured frame, and Undo.
The synthetic placement test covers new-track creation and restoring the original project.
