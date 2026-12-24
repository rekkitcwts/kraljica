use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

use crate::chapters::ChapterStore;
use crate::media::load::{configure_command, summarize_stderr};
use crate::project;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExportMode {
    /// Option A: each chapter becomes its own lossless clip in the original format.
    SeparateClips,
    /// Option B: all chapters concatenated into one file with embedded chapter markers.
    MergeWithChapters,
}

impl ExportMode {
    pub fn label(self) -> &'static str {
        match self {
            Self::SeparateClips => "Export marked segments as separate clips",
            Self::MergeWithChapters => "Export and merge into one file with chapters",
        }
    }
}

#[derive(Debug, Clone)]
pub struct ExportChapterSpec {
    pub index_one_based: usize,
    pub name: String,
    pub start_frame: u64,
    pub end_frame: u64,
}

#[derive(Debug, Clone)]
pub struct ExportRequest {
    pub mode: ExportMode,
    pub source_path: PathBuf,
    pub video_stream_index: usize,
    pub fps_num: u64,
    pub fps_den: u64,
    pub chapters: Vec<ExportChapterSpec>,
    /// Snapshot of chapter store used to write the `.kraljica` project file on success.
    pub project_chapters: Vec<crate::chapters::Chapter>,
}

impl ExportRequest {
    pub fn from_state(
        mode: ExportMode,
        source_path: PathBuf,
        video_stream_index: usize,
        fps_num: u64,
        fps_den: u64,
        store: &ChapterStore,
    ) -> Self {
        let chapters = store
            .chapters
            .iter()
            .enumerate()
            .map(|(i, ch)| ExportChapterSpec {
                index_one_based: i + 1,
                name: ch.display_name(i + 1),
                start_frame: ch.start_frame,
                end_frame: ch.end_frame,
            })
            .collect();
        Self {
            mode,
            source_path,
            video_stream_index,
            fps_num,
            fps_den,
            chapters,
            project_chapters: store.chapters.clone(),
        }
    }
}

pub enum ExportEvent {
    Progress { fraction: f32, label: String },
    Finished { summary: String },
    Failed { message: String },
}

pub struct ExportJob {
    rx: Receiver<ExportEvent>,
    pub fraction: f32,
    pub label: String,
}

impl ExportJob {
    pub fn start(request: ExportRequest) -> Self {
        let (tx, rx) = mpsc::channel();
        thread::spawn(move || {
            match run_export(&request, &tx) {
                Ok(summary) => {
                    let _ = tx.send(ExportEvent::Finished { summary });
                }
                Err(message) => {
                    let _ = tx.send(ExportEvent::Failed { message });
                }
            }
        });
        Self {
            rx,
            fraction: 0.0,
            label: "Starting export...".to_string(),
        }
    }

    /// Drains pending events from the export worker without blocking the UI thread.
    /// Returns `Some(Ok(summary))` on completion, `Some(Err(message))` on failure,
    /// or `None` if still running.
    pub fn poll(&mut self) -> Option<Result<String, String>> {
        let mut terminal = None;
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                ExportEvent::Progress { fraction, label } => {
                    self.fraction = fraction.clamp(0.0, 1.0);
                    self.label = label;
                }
                ExportEvent::Finished { summary } => {
                    self.fraction = 1.0;
                    self.label = summary.clone();
                    terminal = Some(Ok(summary));
                }
                ExportEvent::Failed { message } => {
                    terminal = Some(Err(message));
                }
            }
        }
        terminal
    }
}

/// Returns `(extension, fell_back_to_mp4)` for the given mode and source path.
pub fn output_extension(mode: ExportMode, source_path: &Path) -> (String, bool) {
    let orig = source_path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "mp4".to_string());

    if mode == ExportMode::MergeWithChapters && !container_supports_chapters(&orig) {
        ("mp4".to_string(), true)
    } else {
        (orig, false)
    }
}

fn container_supports_chapters(ext: &str) -> bool {
    matches!(
        ext,
        "mp4" | "m4v" | "mov" | "mkv" | "mka" | "webm" | "ogv" | "ogg" | "3gp"
    )
}

fn sanitize_filename_component(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for ch in name.chars() {
        let invalid = matches!(
            ch,
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'
        ) || ch.is_control();
        if invalid {
            out.push('_');
        } else {
            out.push(ch);
        }
    }
    let trimmed = out.trim().trim_matches('.');
    let truncated: String = trimmed.chars().take(64).collect();
    if truncated.is_empty() {
        "chapter".to_string()
    } else {
        truncated
    }
}

fn unique_output_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let candidate = dir.join(format!("{stem}.{ext}"));
    if !candidate.exists() {
        return candidate;
    }
    let mut n = 1usize;
    loop {
        let numbered = dir.join(format!("{stem} ({n}).{ext}"));
        if !numbered.exists() {
            return numbered;
        }
        n += 1;
    }
}

fn frames_to_secs(frames: u64, fps_num: u64, fps_den: u64) -> f64 {
    frames as f64 * (fps_den.max(1) as f64 / fps_num.max(1) as f64)
}

fn escape_concat_path(path: &Path) -> String {
    let normalized = path.to_string_lossy().replace('\\', "/");
    normalized.replace('\'', "'\\''")
}

fn escape_ffmetadata_value(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '=' | ';' | '#' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            '\n' | '\r' => out.push(' '),
            _ => out.push(ch),
        }
    }
    out
}

fn build_ffmetadata(segments: &[(String, u64)]) -> String {
    let mut text = String::from(";FFMETADATA1\n");
    let mut cursor_ms: u64 = 0;
    for (title, duration_ms) in segments {
        let end_ms = cursor_ms.saturating_add((*duration_ms).max(1));
        text.push_str("[CHAPTER]\n");
        text.push_str("TIMEBASE=1/1000\n");
        text.push_str(&format!("START={cursor_ms}\n"));
        text.push_str(&format!("END={end_ms}\n"));
        text.push_str(&format!("title={}\n", escape_ffmetadata_value(title)));
        cursor_ms = end_ms;
    }
    text
}

fn has_non_mp4_text_subtitles(path: &Path) -> bool {
    let Ok(output) = configure_command("ffprobe")
        .args([
            "-v",
            "error",
            "-select_streams",
            "s",
            "-show_entries",
            "stream=codec_name",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            "-i",
        ])
        .arg(path)
        .output()
    else {
        return false;
    };
    if !output.status.success() {
        return false;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.lines().map(str::trim).any(|codec| {
        matches!(
            codec,
            "subrip" | "srt" | "ass" | "ssa" | "webvtt" | "text"
        )
    })
}

fn probe_duration_ms(path: &Path, fallback_ms: u64) -> u64 {
    let Ok(output) = configure_command("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=duration",
            "-of",
            "default=noprint_wrappers=1:nokey=1",
            "-i",
        ])
        .arg(path)
        .output()
    else {
        return fallback_ms;
    };
    if !output.status.success() {
        return fallback_ms;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|d| d.is_finite() && *d > 0.0)
        .map(|d| (d * 1000.0).round() as u64)
        .unwrap_or(fallback_ms)
}

fn cut_segment(
    source_path: &Path,
    video_stream_index: usize,
    start_secs: f64,
    duration_secs: f64,
    temp_out: &Path,
    transcode_subs_to_mov_text: bool,
) -> Result<(), String> {
    let map_v = format!("0:v:{video_stream_index}");
    let mut cmd = configure_command("ffmpeg");
    cmd.args(["-v", "error", "-nostdin", "-n"]);
    if start_secs > 0.0 {
        cmd.args(["-ss", &format!("{start_secs:.6}")]);
    }
    cmd.arg("-i")
        .arg(source_path)
        .args([
            "-t",
            &format!("{duration_secs:.6}"),
            "-map",
            &map_v,
            "-map",
            "0:a?",
            "-map",
            "0:s?",
            "-map_metadata",
            "0",
        ]);
    if transcode_subs_to_mov_text {
        cmd.args(["-c:v", "copy", "-c:a", "copy", "-c:s", "mov_text"]);
    } else {
        cmd.args(["-c", "copy"]);
    }
    cmd.args(["-avoid_negative_ts", "make_zero"])
        .arg(temp_out);

    let output = cmd
        .output()
        .map_err(|e| format!("ffmpeg unavailable ({e})."))?;

    if !output.status.success() {
        let _ = std::fs::remove_file(temp_out);
        let reason = summarize_stderr(&output.stderr);
        return Err(if reason.is_empty() {
            "FFmpeg failed while cutting segment.".to_string()
        } else {
            format!("FFmpeg failed: {reason}")
        });
    }
    Ok(())
}

fn run_export(request: &ExportRequest, tx: &Sender<ExportEvent>) -> Result<String, String> {
    if request.chapters.is_empty() {
        return Err("No chapters to export.".to_string());
    }

    let source_dir = request
        .source_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "Cannot determine source video folder.".to_string())?;
    let source_stem = request
        .source_path
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("video");

    let summary = match request.mode {
        ExportMode::SeparateClips => run_separate_clips(request, source_dir, source_stem, tx)?,
        ExportMode::MergeWithChapters => {
            run_merge_with_chapters(request, source_dir, source_stem, tx)?
        }
    };

    let _ = tx.send(ExportEvent::Progress {
        fraction: 0.97,
        label: "Writing .kraljica project file...".to_string(),
    });

    let mut store = ChapterStore::new();
    store.replace_all(request.project_chapters.clone());
    let proj_path = project::save_project(
        &request.source_path,
        request.fps_num,
        request.fps_den,
        &store,
    )
    .map_err(|e| format!("Export succeeded, but failed to save project file: {e}"))?;

    let proj_name = proj_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("project.kraljica");

    Ok(format!("{summary} + {proj_name}"))
}

fn run_separate_clips(
    request: &ExportRequest,
    source_dir: &Path,
    source_stem: &str,
    tx: &Sender<ExportEvent>,
) -> Result<String, String> {
    let (ext, _) = output_extension(ExportMode::SeparateClips, &request.source_path);
    let total = request.chapters.len();

    for (idx, ch) in request.chapters.iter().enumerate() {
        let fraction = (idx as f32) / (total as f32) * 0.94;
        let _ = tx.send(ExportEvent::Progress {
            fraction,
            label: format!("Exporting clip {}/{total}...", idx + 1),
        });

        let start_secs = frames_to_secs(ch.start_frame, request.fps_num, request.fps_den);
        let dur_secs = frames_to_secs(
            ch.end_frame.saturating_sub(ch.start_frame),
            request.fps_num,
            request.fps_den,
        );
        let safe_name = sanitize_filename_component(&ch.name);
        let base_stem = format!("{source_stem}_{:02}_{safe_name}", ch.index_one_based);
        let final_path = unique_output_path(source_dir, &base_stem, &ext);
        let temp_path = source_dir.join(format!(
            ".kraljica_tmp_{}_{}.{ext}",
            std::process::id(),
            idx
        ));

        let _ = std::fs::remove_file(&temp_path);
        cut_segment(
            &request.source_path,
            request.video_stream_index,
            start_secs,
            dur_secs,
            &temp_path,
            false,
        )?;

        if let Err(err) = std::fs::rename(&temp_path, &final_path) {
            let _ = std::fs::remove_file(&temp_path);
            return Err(format!("Failed to finalize output clip ({err})."));
        }
    }

    Ok(if total == 1 {
        "Exported 1 clip".to_string()
    } else {
        format!("Exported {total} clips")
    })
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_merge_with_chapters(
    request: &ExportRequest,
    source_dir: &Path,
    source_stem: &str,
    tx: &Sender<ExportEvent>,
) -> Result<String, String> {
    let (out_ext, fell_back_to_mp4) =
        output_extension(ExportMode::MergeWithChapters, &request.source_path);
    let transcode_subs = fell_back_to_mp4 && has_non_mp4_text_subtitles(&request.source_path);

    let work_dir_path = source_dir.join(format!(".kraljica_export_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir_path);
    std::fs::create_dir_all(&work_dir_path)
        .map_err(|e| format!("Failed to create temporary export folder ({e})."))?;
    let _guard = TempDirGuard(work_dir_path.clone());

    let total = request.chapters.len();
    let mut segment_paths: Vec<PathBuf> = Vec::with_capacity(total);
    let mut chapter_durations: Vec<(String, u64)> = Vec::with_capacity(total);

    for (idx, ch) in request.chapters.iter().enumerate() {
        let fraction = (idx as f32) / (total as f32) * 0.72;
        let _ = tx.send(ExportEvent::Progress {
            fraction,
            label: format!("Cutting segment {}/{total}...", idx + 1),
        });

        let start_secs = frames_to_secs(ch.start_frame, request.fps_num, request.fps_den);
        let dur_secs = frames_to_secs(
            ch.end_frame.saturating_sub(ch.start_frame),
            request.fps_num,
            request.fps_den,
        );
        let seg_path = work_dir_path.join(format!("seg_{idx:04}.{out_ext}"));

        cut_segment(
            &request.source_path,
            request.video_stream_index,
            start_secs,
            dur_secs,
            &seg_path,
            transcode_subs,
        )?;

        let planned_ms = (dur_secs * 1000.0).round().max(1.0) as u64;
        let actual_ms = probe_duration_ms(&seg_path, planned_ms);
        chapter_durations.push((ch.name.clone(), actual_ms));
        segment_paths.push(seg_path);
    }

    let _ = tx.send(ExportEvent::Progress {
        fraction: 0.80,
        label: "Merging segments with chapter markers...".to_string(),
    });

    let concat_path = work_dir_path.join("concat.txt");
    let mut concat_text = String::new();
    for seg in &segment_paths {
        concat_text.push_str(&format!("file '{}'\n", escape_concat_path(seg)));
    }
    std::fs::write(&concat_path, concat_text.as_bytes())
        .map_err(|e| format!("Failed to write concat list ({e})."))?;

    let metadata_path = work_dir_path.join("ffmetadata.txt");
    let metadata_text = build_ffmetadata(&chapter_durations);
    std::fs::write(&metadata_path, metadata_text.as_bytes())
        .map_err(|e| format!("Failed to write chapter metadata ({e})."))?;

    let temp_merged = work_dir_path.join(format!("merged.{out_ext}"));
    let output = configure_command("ffmpeg")
        .args(["-v", "error", "-nostdin", "-n", "-f", "concat", "-safe", "0", "-i"])
        .arg(&concat_path)
        .arg("-i")
        .arg(&metadata_path)
        .args([
            "-map",
            "0:v",
            "-map",
            "0:a?",
            "-map",
            "0:s?",
            "-map_metadata",
            "0",
            "-map_chapters",
            "1",
            "-c",
            "copy",
        ])
        .arg(&temp_merged)
        .output()
        .map_err(|e| format!("ffmpeg unavailable ({e})."))?;

    if !output.status.success() {
        let reason = summarize_stderr(&output.stderr);
        return Err(if reason.is_empty() {
            "FFmpeg failed while merging segments.".to_string()
        } else {
            format!("FFmpeg merge failed: {reason}")
        });
    }

    let final_path = unique_output_path(source_dir, &format!("{source_stem}_chapters"), &out_ext);
    if let Err(err) = std::fs::rename(&temp_merged, &final_path) {
        return Err(format!("Failed to finalize merged output ({err})."));
    }

    let filename = final_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("merged output");
    Ok(format!("Exported {filename}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn container_chapter_support_and_fallback() {
        assert_eq!(
            output_extension(ExportMode::SeparateClips, Path::new("movie.avi")),
            ("avi".to_string(), false)
        );
        assert_eq!(
            output_extension(ExportMode::MergeWithChapters, Path::new("movie.avi")),
            ("mp4".to_string(), true)
        );
        assert_eq!(
            output_extension(ExportMode::MergeWithChapters, Path::new("movie.mkv")),
            ("mkv".to_string(), false)
        );
        assert_eq!(
            output_extension(ExportMode::MergeWithChapters, Path::new("movie.MP4")),
            ("mp4".to_string(), false)
        );
    }

    #[test]
    fn collision_suffix_and_ffmetadata_escaping() {
        let dir = std::env::temp_dir().join(format!("kraljica_exp_util_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        let first = unique_output_path(&dir, "clip", "mp4");
        assert_eq!(first, dir.join("clip.mp4"));
        std::fs::write(&first, b"x").expect("write");

        let second = unique_output_path(&dir, "clip", "mp4");
        assert_eq!(second, dir.join("clip (1).mp4"));
        std::fs::write(&second, b"x").expect("write");

        let third = unique_output_path(&dir, "clip", "mp4");
        assert_eq!(third, dir.join("clip (2).mp4"));

        let meta = build_ffmetadata(&[
            ("Intro = Part #1; \\test".to_string(), 1500),
            ("Main".to_string(), 2000),
        ]);
        assert!(meta.contains("START=0\nEND=1500\n"));
        assert!(meta.contains("START=1500\nEND=3500\n"));
        assert!(meta.contains("title=Intro \\= Part \\#1\\; \\\\test\n"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn option_a_and_b_export_end_to_end() {
        let dir = std::env::temp_dir().join(format!("kraljica_exp_e2e_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");

        // Synthesize a 4s MP4 with video + 2 audio streams (second flagged default).
        let src = dir.join("source.mp4");
        let status = configure_command("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "testsrc=size=160x120:rate=30:duration=4",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=440:duration=4",
                "-f",
                "lavfi",
                "-i",
                "sine=frequency=880:duration=4",
                "-map",
                "0:v:0",
                "-map",
                "1:a:0",
                "-map",
                "2:a:0",
                "-c:v",
                "libx264",
                "-g",
                "30",
                "-keyint_min",
                "30",
                "-pix_fmt",
                "yuv420p",
                "-c:a",
                "aac",
                "-disposition:a:0",
                "0",
                "-disposition:a:1",
                "default",
            ])
            .arg(&src)
            .status()
            .expect("ffmpeg must be available");
        assert!(status.success(), "failed to synthesize test video");

        let mut store = ChapterStore::new();
        store.set_start(0);
        store.commit_end(30).expect("ch1");
        store.begin_rename(0);
        store.editing_buffer = "Opening".to_string();
        store.commit_rename();
        store.set_start(60);
        store.commit_end(90).expect("ch2");

        // Option A: separate clips.
        let req_a = ExportRequest::from_state(ExportMode::SeparateClips, src.clone(), 0, 30, 1, &store);
        let (tx_a, _rx_a) = mpsc::channel();
        let res_a = run_export(&req_a, &tx_a).expect("option A export");
        assert!(res_a.contains("2 clips"), "unexpected summary: {res_a}");
        let clip1 = dir.join("source_01_Opening.mp4");
        let clip2 = dir.join("source_02_Chapter 2.mp4");
        assert!(clip1.exists());
        assert!(clip2.exists());
        assert!(dir.join("source.kraljica").exists());

        // Verify both audio tracks are preserved on clip1.
        let audio_count = configure_command("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "a",
                "-show_entries",
                "stream=index",
                "-of",
                "csv=p=0",
                "-i",
            ])
            .arg(&clip1)
            .output()
            .expect("ffprobe audio count");
        let audio_text = String::from_utf8_lossy(&audio_count.stdout);
        let lines: Vec<_> = audio_text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect();
        assert_eq!(lines.len(), 2, "expected 2 audio tracks preserved");

        // Option B: merge into one file with chapter markers.
        let req_b =
            ExportRequest::from_state(ExportMode::MergeWithChapters, src.clone(), 0, 30, 1, &store);
        let (tx_b, _rx_b) = mpsc::channel();
        let res_b = run_export(&req_b, &tx_b).expect("option B export");
        assert!(res_b.contains("source_chapters.mp4"), "unexpected summary: {res_b}");
        let merged = dir.join("source_chapters.mp4");
        assert!(merged.exists());

        // Verify chapter markers exist in merged output via ffprobe.
        let ch_probe = configure_command("ffprobe")
            .args([
                "-v",
                "error",
                "-show_chapters",
                "-of",
                "default=noprint_wrappers=1",
                "-i",
            ])
            .arg(&merged)
            .output()
            .expect("ffprobe chapters");
        let ch_text = String::from_utf8_lossy(&ch_probe.stdout);
        assert!(ch_text.contains("TAG:title=Opening"), "chapters missing Opening: {ch_text}");
        assert!(ch_text.contains("TAG:title=Chapter 2"), "chapters missing Chapter 2: {ch_text}");

        // Verify both audio tracks survived merge.
        let merged_audio = configure_command("ffprobe")
            .args([
                "-v",
                "error",
                "-select_streams",
                "a",
                "-show_entries",
                "stream=index",
                "-of",
                "csv=p=0",
                "-i",
            ])
            .arg(&merged)
            .output()
            .expect("ffprobe merged audio");
        let merged_audio_text = String::from_utf8_lossy(&merged_audio.stdout);
        let m_lines: Vec<_> = merged_audio_text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .collect();
        assert_eq!(m_lines.len(), 2, "expected 2 audio tracks in merged output");

        // Verify .kraljica project file loads back cleanly.
        let loaded_proj = project::load_project(&dir.join("source.kraljica")).expect("load project");
        assert_eq!(loaded_proj.chapters.len(), 2);
        assert_eq!(loaded_proj.chapters[0].custom_name(), Some("Opening"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
