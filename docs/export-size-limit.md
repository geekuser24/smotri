# Export with a maximum file size

In Export mode, choose H.264 and enable **Compress to** beside the estimated file size.
Enter decimal megabytes: 1 MB = 1,000,000 bytes. The setting is saved with presets and
queue items and is available to agents as `settings.targetSizeBytes` in
`file.exportMedia`, `export.resolve`, and `export.queue.add`.

The budget is based on the output frames covered by the range, including partially
covered frames. The editor reserves 4 KiB plus 0.6% for headers and rate variations,
adds the UTF-8 metadata size, and estimates 16 bytes per frame and 4 per AAC packet.
It allocates 32–320 kbps to AAC (up to 160 kbps in mono) and the remaining bandwidth
to the built-in two-pass H.264 encoder. With no audio, all available bandwidth goes
to video. The editor preserves the selected resolution and frame rate. Turning the
limit off in the export panel restores the manual encoding settings.

For example, 60 seconds at 30 fps with a 20 MB limit and 48 kHz stereo uses a
target of 2,516 kbps for video and 128 kbps for audio. Actual output can be smaller,
especially for simple images.

The completed MP4/MOV is measured before publication. If it exceeds the limit,
the editor subtracts the measured byte cost of everything except video and scales
the video target to the remaining space. Up to two retries reuse the first-pass
statistics and measured loudness. Each encodes from the original sequence with
1.5% and then 6% headroom on the revised video target. An impossible budget or exhausted attempts produces an error instead
of delivering an oversized file. Native exports use unique temporary files next to
the destination, removed on error/cancellation. An existing destination is replaced
only by an accepted result; filesystem replacement failures leave it intact.

The limit is a maximum, not an exact size. This is lossy compression, not lossless:
small budgets can visibly reduce detail. No VMAF/SSIM quality guarantee is made.
Limits are 1–100,000 MB for native files, and up to 256 MB for in-memory/web output.
H.265, AV1, image sequences and reserved batch-output handles are not supported by
this mode. Captions exported as a separate sidecar are not included in the video limit.

Validation covers hostile budgets, duration and audio preservation, settings/queue
round-trips, UI controls in Russian and English, temporary-file cleanup and bounded
retries with an intentionally oversized metadata payload. Optional FFprobe is used
only as an external duration/stream test oracle.
