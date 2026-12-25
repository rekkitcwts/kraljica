# Kraljica

Version 1.0.0

Kraljica is a native Rust desktop application for losslessly cutting and chapter-marking video files. It is built with `eframe`/`egui` and FFmpeg as a lightweight native alternative to LosslessCut (no Electron, WebView, or browser runtime).

## Features

- **Video loading and validation:** Click the empty-state drop zone, click **Open File**, or drag and drop a video file onto the window. Files are probed with `ffprobe` and rejected with a non-blocking error message if they are missing, unreadable, non-video files, still images, or audio-only files. Dragging a new file while a video is loaded stops playback, clears existing chapters, and replaces the current video.
- **Playback:** Single **Play** / **Pause** toggle button and `Space` keyboard shortcut (ignored while a text field or modal has focus). Plays video off the UI thread via FFmpeg and plays audio in sync via `cpal` when the file has an audio stream and an output device is available. Playback falls back to video-only if there is no audio stream or audio device. Reaching the end of the file stops playback and resets the button to **Play**.
- **Frame-accurate timecode readout:** Displays the current position as `HH:MM:SS.ff` centered between the video panel and the scrub bar. `ff` is the 0-based frame index within the current second, computed with integer rational math from the video's probed frame rate (`avg_frame_rate`, falling back to `r_frame_rate` or `30/1`).
- **Scrub / seek bar:** Click or drag along the bar to seek. Seeking while playing resumes playback from the new position; seeking while paused stays paused on that frame. Press `Left` and `Right` arrow keys to step one frame backward or forward.
- **Chapter marking:**
  - **Start Chapter** marks the current playhead frame as a pending start (shown as an amber marker on the scrub bar); pressing it again replaces the pending start.
  - **End Chapter** commits the chapter if a pending start exists and `start < end`; otherwise it shows a non-blocking message and keeps the pending start.
  - Committed chapters appear as distinct non-interactive coloured regions on the scrub bar (the playhead renders on top; dragging only moves the playhead).
  - The right-hand **Chapters** panel displays each chapter as a card with its 1-based badge, name (default `"Chapter X"`), start/end timestamps (`HH:MM:SS.ff — HH:MM:SS.ff`), duration (`HH:MM:SS.ff`), and duration in milliseconds and frames.
  - Each card's **`...`** menu provides **Rename** (inline edit; `Enter` or losing focus saves, `Escape` cancels, and blank input reverts to `"Chapter X"`) and **Delete** (removes the chapter and re-numbers remaining default names while keeping custom names).
- **Lossless export wizard:** Clicking **Export** (with at least one chapter marked) opens a two-step modal:
  1. Choose **Export marked segments as separate clips** (each chapter becomes its own file in the original format) or **Export and merge into one file with chapters** (concatenates all chapters starting at `00:00` and embeds real chapter markers).
  2. Review the summary (mode, chapter count, format, output folder, project file) and start. **Back** and **Cancel** abort before writing any files.
  - Outputs are written to the same folder as the original video with collision-safe numeric suffixes (` (1)`, ` (2)`, ...).
  - Uses FFmpeg stream copy (`-c copy`) and maps all audio tracks, all embedded subtitle tracks, and metadata (`-map 0:v:<index> -map 0:a? -map 0:s? -map_metadata 0`).
  - In merge mode, if the original file extension cannot carry chapter markers (anything other than `mp4`, `m4v`, `mov`, `mkv`, `mka`, `webm`, `ogv`, `ogg`, or `3gp`), the output falls back to `.mp4`. If that fallback encounters text-based subtitles (`subrip`, `srt`, `ass`, `ssa`, `webvtt`, `text`), only those subtitles are converted to `mov_text` while video and audio remain stream-copied.
  - Shows a non-blocking progress bar while exporting; in-progress exports cannot be cancelled (closing the app stops the process).
- **`.kraljica` project files:** After a successful export, Kraljica saves `<original_stem>.kraljica` (JSON v1 containing the video path, rational frame rate, and chapter frame bounds/names) in the same folder as the original video. Drag and drop a `.kraljica` file onto the window to validate it, re-validate the associated video (falling back to a sibling file with the same filename if moved alongside the project file), and restore its chapters.

## Requirements

- **FFmpeg (`ffmpeg` and `ffprobe`):** Must be installed and available on your system `PATH`. Kraljica invokes them directly as subprocesses and does not bundle FFmpeg.
- **Rust toolchain:** Rust `1.95` or newer (Edition 2024, required by `eframe 0.38.1`).
- **`app.ico`:** Expected in the project root at compile time (`build.rs` embeds it into Windows executables and extracts a PNG for the runtime window icon).

## Build and Run

Run in debug mode:

```sh
cargo run
```

Build a release executable:

```sh
cargo build --release
```

On Windows, the release binary is written to:

```text
target\release\kraljica.exe
```

On macOS/Linux, the binary is written to `target/release/kraljica`.

## Usage

1. Launch Kraljica.
2. Click the drop zone or drag a video file onto the window to load it. (You can also drag a `.kraljica` file onto the window to reload a video together with its saved chapters.)
3. Play with **Play** / **Pause** or `Space`, drag the scrub bar to seek, and use `Left` / `Right` arrow keys for single-frame stepping.
4. Click **Start Chapter** at a segment's beginning and **End Chapter** at its end. Repeat for each chapter. Use the **`...`** menu on a chapter card to rename or delete it.
5. Click **Export**, choose either separate clips or merge with chapters, confirm the summary, and click **Start Export**. A progress bar runs until completion, after which the exported video file(s) and `<name>.kraljica` project file appear in the same folder as the original video.

## Platform Support

Windows is the primary target and the only tested platform. macOS and Linux build support (including `cfg`-gated icon generation in `build.rs` for `.icns` and PNG) is present in the codebase, but untested.
