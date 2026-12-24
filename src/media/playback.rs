use std::collections::VecDeque;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};

use super::load::{FrameImage, configure_command, summarize_stderr};

const MAX_DISPLAY_DIM: u32 = 1920;
const AUDIO_BUFFER_SECONDS: usize = 1;

/// Immutable metadata needed to drive playback and frame-accurate seeking.
#[derive(Clone, Debug)]
pub struct MediaInfo {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps_num: u64,
    pub fps_den: u64,
    pub total_frames: u64,
    pub has_audio: bool,
    pub video_stream_index: usize,
}

impl MediaInfo {
    pub fn new(
        path: PathBuf,
        width: u32,
        height: u32,
        fps_num: u64,
        fps_den: u64,
        duration_secs: f64,
        has_audio: bool,
        video_stream_index: usize,
    ) -> Self {
        let safe_num = fps_num.max(1);
        let safe_den = fps_den.max(1);
        let fps = safe_num as f64 / safe_den as f64;
        let total_frames = if duration_secs > 0.0 && fps.is_finite() {
            (duration_secs * fps).round().max(1.0) as u64
        } else {
            1
        };
        Self {
            path,
            width,
            height,
            fps_num: safe_num,
            fps_den: safe_den,
            total_frames,
            has_audio,
            video_stream_index,
        }
    }

    pub fn max_frame_index(&self) -> u64 {
        self.total_frames.saturating_sub(1)
    }

    pub fn frame_duration(&self) -> Duration {
        let secs = (self.fps_den as f64 / self.fps_num as f64).max(1.0 / 240.0);
        Duration::from_secs_f64(secs)
    }

    pub fn frame_to_seek_secs(&self, frame_index: u64) -> f64 {
        if frame_index == 0 {
            return 0.0;
        }
        // Aim slightly before the target frame's nominal PTS so FFmpeg's accurate
        // seek keeps `frame_index` as the first emitted frame instead of skipping it.
        ((frame_index as f64 - 0.25).max(0.0)) * (self.fps_den as f64 / self.fps_num as f64)
    }

    pub fn frame_to_exact_secs(&self, frame_index: u64) -> f64 {
        frame_index as f64 * (self.fps_den as f64 / self.fps_num as f64)
    }

    pub fn normalized_to_frame(&self, normalized: f32) -> u64 {
        let max_idx = self.max_frame_index();
        ((normalized.clamp(0.0, 1.0) as f64) * max_idx as f64)
            .round()
            .clamp(0.0, max_idx as f64) as u64
    }

    pub fn frame_to_normalized(&self, frame_index: u64) -> f32 {
        let max_idx = self.max_frame_index();
        if max_idx == 0 {
            return 0.0;
        }
        (frame_index as f64 / max_idx as f64).clamp(0.0, 1.0) as f32
    }
}

/// Formats a 0-based frame index as `HH:MM:SS.ff` using exact rational frame rate math.
///
/// `ff` is the exact frame index within the current second derived from `fps_num / fps_den`.
pub fn format_timecode(frame_index: u64, fps_num: u64, fps_den: u64) -> String {
    let num = fps_num.max(1) as u128;
    let den = fps_den.max(1) as u128;
    let idx = frame_index as u128;

    let total_seconds = (idx * den) / num;
    // Smallest integer frame index whose nominal timestamp is >= `total_seconds`.
    let second_start_frame = (total_seconds * num).div_ceil(den);
    let frame_in_second = idx.saturating_sub(second_start_frame);

    let hh = total_seconds / 3600;
    let mm = (total_seconds % 3600) / 60;
    let ss = total_seconds % 60;

    format!("{hh:02}:{mm:02}:{ss:02}.{frame_in_second:02}")
}

/// Computes even display dimensions capped to `MAX_DISPLAY_DIM` without upscaling.
fn compute_display_size(src_w: u32, src_h: u32) -> (u32, u32) {
    let w = src_w.max(2);
    let h = src_h.max(2);
    let max_side = w.max(h);
    if max_side <= MAX_DISPLAY_DIM {
        return (w, h);
    }
    let scale = MAX_DISPLAY_DIM as f64 / max_side as f64;
    let out_w = ((w as f64 * scale).round() as u32).max(2) & !1;
    let out_h = ((h as f64 * scale).round() as u32).max(2) & !1;
    (out_w.max(2), out_h.max(2))
}

pub enum PlaybackEvent {
    Frame {
        frame_index: u64,
        frame: FrameImage,
    },
    Ended {
        last_frame_index: u64,
    },
    Error {
        message: String,
    },
}

enum InternalEvent {
    Frame {
        generation: u64,
        frame_index: u64,
        frame: FrameImage,
    },
    Ended {
        generation: u64,
        last_frame_index: u64,
    },
    Error {
        generation: u64,
        message: String,
    },
}

struct AudioQueue {
    samples: VecDeque<f32>,
    consumed: u64,
    eof: bool,
    max_samples: usize,
}

struct SharedClock {
    sample_rate: u32,
    channels: usize,
    audio_queue: Option<Arc<Mutex<AudioQueue>>>,
    fallback_start: Mutex<Option<Instant>>,
    fallback_offset_secs: Mutex<f64>,
}

impl SharedClock {
    fn wall_only() -> Self {
        Self {
            sample_rate: 1,
            channels: 1,
            audio_queue: None,
            fallback_start: Mutex::new(None),
            fallback_offset_secs: Mutex::new(0.0),
        }
    }

    fn with_audio(sample_rate: u32, channels: usize, queue: Arc<Mutex<AudioQueue>>) -> Self {
        Self {
            sample_rate: sample_rate.max(1),
            channels: channels.max(1),
            audio_queue: Some(queue),
            fallback_start: Mutex::new(None),
            fallback_offset_secs: Mutex::new(0.0),
        }
    }

    fn start_fallback(&self, offset_secs: f64) {
        if let Ok(mut offset) = self.fallback_offset_secs.lock() {
            *offset = offset_secs;
        }
        if let Ok(mut start) = self.fallback_start.lock() {
            *start = Some(Instant::now());
        }
    }

    /// Elapsed playback seconds since the start of this play session.
    fn elapsed_secs(&self) -> f64 {
        if let Some(queue) = &self.audio_queue
            && let Ok(q) = queue.lock()
        {
            let audio_secs = (q.consumed / self.channels as u64) as f64 / self.sample_rate as f64;
            if q.eof && q.samples.is_empty() {
                drop(q);
                // Audio ended before video; continue smoothly on wall clock from last audio time.
                let mut start = match self.fallback_start.lock() {
                    Ok(g) => g,
                    Err(_) => return audio_secs,
                };
                if start.is_none() {
                    if let Ok(mut off) = self.fallback_offset_secs.lock() {
                        *off = audio_secs;
                    }
                    *start = Some(Instant::now());
                }
                let base = self.fallback_offset_secs.lock().map(|g| *g).unwrap_or(audio_secs);
                return base + start.map(|t| t.elapsed().as_secs_f64()).unwrap_or(0.0);
            }
            return audio_secs;
        }

        let base = self.fallback_offset_secs.lock().map(|g| *g).unwrap_or(0.0);
        let elapsed = self
            .fallback_start
            .lock()
            .ok()
            .and_then(|g| *g)
            .map(|t| t.elapsed().as_secs_f64())
            .unwrap_or(0.0);
        base + elapsed
    }
}

/// Manages off-thread FFmpeg video/audio decoding and single-frame seeking.
pub struct PlaybackEngine {
    media: Option<MediaInfo>,
    is_playing: bool,
    pending_seek: bool,
    current_frame: u64,
    generation: Arc<AtomicU64>,
    stop_flag: Arc<AtomicBool>,
    video_child: Arc<Mutex<Option<Child>>>,
    audio_child: Arc<Mutex<Option<Child>>>,
    audio_stream: Option<cpal::Stream>,
    video_thread: Option<JoinHandle<()>>,
    audio_thread: Option<JoinHandle<()>>,
    event_tx: SyncSender<InternalEvent>,
    event_rx: Receiver<InternalEvent>,
}

impl Default for PlaybackEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaybackEngine {
    pub fn new() -> Self {
        let (event_tx, event_rx) = mpsc::sync_channel(4);
        Self {
            media: None,
            is_playing: false,
            pending_seek: false,
            current_frame: 0,
            generation: Arc::new(AtomicU64::new(0)),
            stop_flag: Arc::new(AtomicBool::new(false)),
            video_child: Arc::new(Mutex::new(None)),
            audio_child: Arc::new(Mutex::new(None)),
            audio_stream: None,
            video_thread: None,
            audio_thread: None,
            event_tx,
            event_rx,
        }
    }

    pub fn media(&self) -> Option<&MediaInfo> {
        self.media.as_ref()
    }

    pub fn is_playing(&self) -> bool {
        self.is_playing
    }

    pub fn is_seeking(&self) -> bool {
        self.pending_seek
    }

    pub fn current_frame(&self) -> u64 {
        self.current_frame
    }

    pub fn timecode(&self) -> String {
        match &self.media {
            Some(m) => format_timecode(self.current_frame, m.fps_num, m.fps_den),
            None => "00:00:00.00".to_string(),
        }
    }

    pub fn set_media(&mut self, info: MediaInfo) {
        self.stop_workers();
        self.is_playing = false;
        self.pending_seek = false;
        self.current_frame = 0;
        self.media = Some(info);
    }

    /// Stops active FFmpeg workers and audio output without losing loaded media state.
    fn stop_workers(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.stop_flag.store(true, Ordering::SeqCst);
        self.pending_seek = false;

        // Drop audio stream first so the device stops pulling immediately.
        self.audio_stream.take();

        // Kill running child processes so blocked pipe reads unblock at once.
        if let Ok(mut guard) = self.video_child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }
        if let Ok(mut guard) = self.audio_child.lock()
            && let Some(mut child) = guard.take()
        {
            let _ = child.kill();
            let _ = child.wait();
        }

        if let Some(handle) = self.video_thread.take() {
            let _ = handle.join();
        }
        if let Some(handle) = self.audio_thread.take() {
            let _ = handle.join();
        }

        // Drain any stale events left in the channel.
        while self.event_rx.try_recv().is_ok() {}
    }

    pub fn toggle_play_pause(&mut self) {
        if self.is_playing {
            self.pause();
        } else {
            self.play();
        }
    }

    pub fn pause(&mut self) {
        if !self.is_playing {
            return;
        }
        self.is_playing = false;
        self.stop_workers();
    }

    pub fn play(&mut self) {
        let Some(media) = self.media.clone() else {
            return;
        };
        // If already at the very end, restart from frame 0.
        let start_frame = if self.current_frame >= media.max_frame_index() {
            self.current_frame = 0;
            0
        } else {
            self.current_frame
        };
        self.start_playback_from(&media, start_frame);
    }

    /// Seeks to `frame_index`. Continues playing if already playing; otherwise fetches that single frame.
    pub fn seek_to_frame(&mut self, frame_index: u64) {
        let Some(media) = self.media.clone() else {
            return;
        };
        let clamped = frame_index.min(media.max_frame_index());
        let was_playing = self.is_playing;
        self.current_frame = clamped;

        if was_playing {
            self.start_playback_from(&media, clamped);
        } else {
            self.fetch_single_frame(&media, clamped);
        }
    }

    /// Updates playhead/timecode during a scrub drag while pausing live audio until release.
    pub fn scrub_preview(&mut self, frame_index: u64) {
        let Some(media) = self.media.clone() else {
            return;
        };
        let clamped = frame_index.min(media.max_frame_index());
        if clamped == self.current_frame && !self.is_playing {
            return;
        }
        self.current_frame = clamped;
        self.fetch_single_frame(&media, clamped);
    }

    pub fn step_frame(&mut self, delta: i64) {
        let Some(media) = &self.media else {
            return;
        };
        let target = if delta < 0 {
            self.current_frame.saturating_sub(delta.unsigned_abs())
        } else {
            self.current_frame
                .saturating_add(delta as u64)
                .min(media.max_frame_index())
        };
        self.seek_to_frame(target);
    }

    fn start_playback_from(&mut self, media: &MediaInfo, start_frame: u64) {
        self.stop_workers();

        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.stop_flag = Arc::clone(&stop_flag);
        self.pending_seek = true;
        self.is_playing = true;

        let video_seek_secs = media.frame_to_seek_secs(start_frame);
        let audio_seek_secs = media.frame_to_exact_secs(start_frame);

        let clock = if media.has_audio {
            match self.start_audio_pipeline(
                media,
                audio_seek_secs,
                Arc::clone(&stop_flag),
            ) {
                Some((stream, queue, sr, ch)) => {
                    self.audio_stream = Some(stream);
                    Arc::new(SharedClock::with_audio(sr, ch, queue))
                }
                None => {
                    let clk = Arc::new(SharedClock::wall_only());
                    clk.start_fallback(0.0);
                    clk
                }
            }
        } else {
            let clk = Arc::new(SharedClock::wall_only());
            clk.start_fallback(0.0);
            clk
        };

        let tx = self.event_tx.clone();
        let child_slot = Arc::clone(&self.video_child);
        let media_clone = media.clone();
        let frame_dur = media.frame_duration();

        self.video_thread = Some(thread::spawn(move || {
            run_video_playback(
                media_clone,
                start_frame,
                video_seek_secs,
                frame_dur,
                generation,
                stop_flag,
                child_slot,
                clock,
                tx,
            );
        }));
    }

    fn start_audio_pipeline(
        &mut self,
        media: &MediaInfo,
        seek_secs: f64,
        stop_flag: Arc<AtomicBool>,
    ) -> Option<(cpal::Stream, Arc<Mutex<AudioQueue>>, u32, usize)> {
        let host = cpal::default_host();
        let device = host.default_output_device()?;
        let default_cfg = device.default_output_config().ok()?;
        let sample_rate = default_cfg.sample_rate();
        let channels = default_cfg.channels() as usize;
        if channels == 0 || sample_rate == 0 {
            return None;
        }

        let max_samples = sample_rate as usize * channels * AUDIO_BUFFER_SECONDS;
        let queue = Arc::new(Mutex::new(AudioQueue {
            samples: VecDeque::with_capacity(max_samples),
            consumed: 0,
            eof: false,
            max_samples,
        }));

        let queue_for_cb = Arc::clone(&queue);
        let config = default_cfg.config();
        let stream = device
            .build_output_stream(
                config,
                move |out: &mut [f32], _| {
                    if let Ok(mut q) = queue_for_cb.lock() {
                        let mut played_samples = 0u64;
                        for sample in out.iter_mut() {
                            if let Some(s) = q.samples.pop_front() {
                                *sample = s;
                                played_samples += 1;
                            } else {
                                *sample = 0.0;
                            }
                        }
                        q.consumed += played_samples;
                    } else {
                        out.fill(0.0);
                    }
                },
                |_err| {},
                None,
            )
            .ok()?;

        let queue_for_thread = Arc::clone(&queue);
        let path = media.path.clone();
        let child_slot = Arc::clone(&self.audio_child);
        let stop_for_thread = Arc::clone(&stop_flag);

        self.audio_thread = Some(thread::spawn(move || {
            let mut cmd = configure_command("ffmpeg");
            cmd.args(["-v", "error", "-nostdin"]);
            if seek_secs > 0.0 {
                cmd.args(["-ss", &format!("{seek_secs:.6}")]);
            }
            cmd.arg("-i")
                .arg(&path)
                .args([
                    "-map",
                    "0:a:0",
                    "-f",
                    "f32le",
                    "-ar",
                    &sample_rate.to_string(),
                    "-ac",
                    &channels.to_string(),
                    "pipe:1",
                ])
                .stdout(Stdio::piped())
                .stderr(Stdio::null());

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(_) => {
                    if let Ok(mut q) = queue_for_thread.lock() {
                        q.eof = true;
                    }
                    return;
                }
            };

            let mut stdout = match child.stdout.take() {
                Some(s) => s,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    if let Ok(mut q) = queue_for_thread.lock() {
                        q.eof = true;
                    }
                    return;
                }
            };

            if let Ok(mut slot) = child_slot.lock() {
                *slot = Some(child);
            }

            let mut byte_buf = vec![0u8; 4096 * 4];
            let mut leftover: Vec<u8> = Vec::with_capacity(4);

            loop {
                if stop_for_thread.load(Ordering::SeqCst) {
                    break;
                }

                // Backpressure: wait when buffer is full.
                let room = if let Ok(q) = queue_for_thread.lock() {
                    q.max_samples.saturating_sub(q.samples.len())
                } else {
                    break;
                };
                if room < 1024 {
                    thread::sleep(Duration::from_millis(5));
                    continue;
                }

                let read_len = match stdout.read(&mut byte_buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(_) => break,
                };

                leftover.extend_from_slice(&byte_buf[..read_len]);
                let usable = (leftover.len() / 4) * 4;
                if usable > 0 {
                    if let Ok(mut q) = queue_for_thread.lock() {
                        for chunk in leftover[..usable].chunks_exact(4) {
                            let s = f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]);
                            q.samples.push_back(s);
                        }
                    }
                    leftover.drain(..usable);
                }
            }

            if let Ok(mut q) = queue_for_thread.lock() {
                q.eof = true;
            }
            if let Ok(mut slot) = child_slot.lock()
                && let Some(mut c) = slot.take()
            {
                let _ = c.kill();
                let _ = c.wait();
            }
        }));

        // Briefly prebuffer audio so playback begins smoothly in lockstep with video.
        let prebuffer_target = (sample_rate as usize * channels) / 20; // ~50ms
        let deadline = Instant::now() + Duration::from_millis(250);
        while Instant::now() < deadline && !stop_flag.load(Ordering::SeqCst) {
            let ready = queue
                .lock()
                .map(|q| q.samples.len() >= prebuffer_target || q.eof)
                .unwrap_or(true);
            if ready {
                break;
            }
            thread::sleep(Duration::from_millis(4));
        }

        if stream.play().is_err() {
            stop_flag.store(true, Ordering::SeqCst);
            return None;
        }

        Some((stream, queue, sample_rate, channels))
    }

    fn fetch_single_frame(&mut self, media: &MediaInfo, frame_index: u64) {
        self.stop_workers();

        let generation = self.generation.fetch_add(1, Ordering::SeqCst) + 1;
        let stop_flag = Arc::new(AtomicBool::new(false));
        self.stop_flag = Arc::clone(&stop_flag);
        self.pending_seek = true;

        let seek_secs = media.frame_to_seek_secs(frame_index);
        let tx = self.event_tx.clone();
        let child_slot = Arc::clone(&self.video_child);
        let media_clone = media.clone();

        self.video_thread = Some(thread::spawn(move || {
            let (out_w, out_h) = compute_display_size(media_clone.width, media_clone.height);
            let frame_bytes = (out_w as usize) * (out_h as usize) * 4;
            let map_spec = format!("0:v:{}", media_clone.video_stream_index);

            let mut cmd = configure_command("ffmpeg");
            cmd.args(["-v", "error", "-nostdin"]);
            if seek_secs > 0.0 {
                cmd.args(["-ss", &format!("{seek_secs:.6}")]);
            }
            cmd.arg("-i")
                .arg(&media_clone.path)
                .args(["-map", &map_spec, "-frames:v", "1"]);
            if out_w != media_clone.width || out_h != media_clone.height {
                cmd.args(["-vf", &format!("scale={out_w}:{out_h}")]);
            }
            cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    if !stop_flag.load(Ordering::SeqCst) {
                        let _ = tx.send(InternalEvent::Error {
                            generation,
                            message: format!("ffmpeg unavailable ({e})."),
                        });
                    }
                    return;
                }
            };

            let mut stdout = match child.stdout.take() {
                Some(s) => s,
                None => {
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
            };
            let mut stderr = child.stderr.take();

            if let Ok(mut slot) = child_slot.lock() {
                *slot = Some(child);
            }

            let mut buf = vec![0u8; frame_bytes];
            let read_res = stdout.read_exact(&mut buf);

            let mut stderr_bytes = Vec::new();
            if let Some(mut se) = stderr.take() {
                let _ = se.read_to_end(&mut stderr_bytes);
            }

            let status = if let Ok(mut slot) = child_slot.lock() {
                slot.take().and_then(|mut c| c.wait().ok())
            } else {
                None
            };

            if stop_flag.load(Ordering::SeqCst) {
                return;
            }

            match read_res {
                Ok(()) => {
                    let _ = tx.send(InternalEvent::Frame {
                        generation,
                        frame_index,
                        frame: FrameImage {
                            width: out_w,
                            height: out_h,
                            rgba: buf,
                        },
                    });
                }
                Err(_) => {
                    if let Some(st) = status
                        && !st.success()
                    {
                        let reason = summarize_stderr(&stderr_bytes);
                        let msg = if reason.is_empty() {
                            "Failed to decode requested frame.".to_string()
                        } else {
                            format!("Failed to decode frame ({reason}).")
                        };
                        let _ = tx.send(InternalEvent::Error {
                            generation,
                            message: msg,
                        });
                    }
                }
            }
        }));
    }

    /// Non-blockingly drains playback events from worker threads for the current generation.
    pub fn poll_events(&mut self) -> Vec<PlaybackEvent> {
        let current_gen = self.generation.load(Ordering::SeqCst);
        let mut out = Vec::new();

        while let Ok(ev) = self.event_rx.try_recv() {
            match ev {
                InternalEvent::Frame {
                    generation,
                    frame_index,
                    frame,
                } if generation == current_gen => {
                    self.pending_seek = false;
                    self.current_frame = frame_index;
                    if let Some(media) = &mut self.media
                        && frame_index >= media.total_frames
                    {
                        media.total_frames = frame_index + 1;
                    }
                    out.push(PlaybackEvent::Frame { frame_index, frame });
                }
                InternalEvent::Ended {
                    generation,
                    last_frame_index,
                } if generation == current_gen => {
                    self.is_playing = false;
                    self.pending_seek = false;
                    self.current_frame = last_frame_index;
                    if let Some(media) = &mut self.media {
                        media.total_frames = (last_frame_index + 1).max(media.total_frames);
                    }
                    self.audio_stream.take();
                    out.push(PlaybackEvent::Ended { last_frame_index });
                }
                InternalEvent::Error {
                    generation,
                    message,
                } if generation == current_gen => {
                    self.is_playing = false;
                    self.pending_seek = false;
                    self.audio_stream.take();
                    out.push(PlaybackEvent::Error { message });
                }
                _ => {}
            }
        }

        out
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        self.stop_workers();
    }
}

#[allow(clippy::too_many_arguments)]
fn run_video_playback(
    media: MediaInfo,
    start_frame: u64,
    seek_secs: f64,
    frame_dur: Duration,
    generation: u64,
    stop_flag: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<Child>>>,
    clock: Arc<SharedClock>,
    tx: SyncSender<InternalEvent>,
) {
    let (out_w, out_h) = compute_display_size(media.width, media.height);
    let frame_bytes = (out_w as usize) * (out_h as usize) * 4;
    let map_spec = format!("0:v:{}", media.video_stream_index);

    let mut cmd = configure_command("ffmpeg");
    cmd.args(["-v", "error", "-nostdin"]);
    if seek_secs > 0.0 {
        cmd.args(["-ss", &format!("{seek_secs:.6}")]);
    }
    cmd.arg("-i")
        .arg(&media.path)
        .args(["-map", &map_spec]);
    if out_w != media.width || out_h != media.height {
        cmd.args(["-vf", &format!("scale={out_w}:{out_h}")]);
    }
    cmd.args(["-f", "rawvideo", "-pix_fmt", "rgba", "pipe:1"])
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(e) => {
            if !stop_flag.load(Ordering::SeqCst) {
                let _ = tx.send(InternalEvent::Error {
                    generation,
                    message: format!("ffmpeg unavailable ({e})."),
                });
            }
            return;
        }
    };

    let mut stdout = match child.stdout.take() {
        Some(s) => s,
        None => {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
    };
    let mut stderr = child.stderr.take();

    if let Ok(mut slot) = child_slot.lock() {
        *slot = Some(child);
    }

    let frame_period_secs = frame_dur.as_secs_f64();
    let mut emitted_count: u64 = 0;
    let mut last_frame_index: u64 = start_frame;

    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }

        let mut buf = vec![0u8; frame_bytes];
        if stdout.read_exact(&mut buf).is_err() {
            break;
        }

        let frame_index = start_frame + emitted_count;
        let target_elapsed = emitted_count as f64 * frame_period_secs;
        emitted_count += 1;
        last_frame_index = frame_index;

        // Pace against shared audio/wall clock.
        loop {
            if stop_flag.load(Ordering::SeqCst) {
                break;
            }
            let now_elapsed = clock.elapsed_secs();
            let ahead = target_elapsed - now_elapsed;
            if ahead <= 0.002 {
                break;
            }
            thread::sleep(Duration::from_secs_f64(ahead.min(0.010)));
        }

        if stop_flag.load(Ordering::SeqCst) {
            break;
        }

        // Drop display send only if substantially behind so audio stays tight.
        let behind = clock.elapsed_secs() - target_elapsed;
        if behind > frame_period_secs * 2.5 && emitted_count > 1 {
            continue;
        }

        let _ = tx.try_send(InternalEvent::Frame {
            generation,
            frame_index,
            frame: FrameImage {
                width: out_w,
                height: out_h,
                rgba: buf,
            },
        });
    }

    let mut stderr_bytes = Vec::new();
    if let Some(mut se) = stderr.take() {
        let _ = se.read_to_end(&mut stderr_bytes);
    }

    let status = if let Ok(mut slot) = child_slot.lock() {
        slot.take().and_then(|mut c| c.wait().ok())
    } else {
        None
    };

    if stop_flag.load(Ordering::SeqCst) {
        return;
    }

    if let Some(st) = status
        && !st.success()
        && emitted_count == 0
    {
        let reason = summarize_stderr(&stderr_bytes);
        let msg = if reason.is_empty() {
            "Failed to play video stream.".to_string()
        } else {
            format!("Playback error ({reason}).")
        };
        let _ = tx.send(InternalEvent::Error {
            generation,
            message: msg,
        });
        return;
    }

    let _ = tx.send(InternalEvent::Ended {
        generation,
        last_frame_index,
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timecode_exact_integer_fps() {
        assert_eq!(format_timecode(0, 30, 1), "00:00:00.00");
        assert_eq!(format_timecode(1, 30, 1), "00:00:00.01");
        assert_eq!(format_timecode(29, 30, 1), "00:00:00.29");
        assert_eq!(format_timecode(30, 30, 1), "00:00:01.00");
        assert_eq!(format_timecode(59, 30, 1), "00:00:01.29");
        assert_eq!(format_timecode(60 * 30, 30, 1), "00:01:00.00");
        assert_eq!(format_timecode(3600 * 30 + 61 * 30 + 7, 30, 1), "01:01:01.07");

        assert_eq!(format_timecode(23, 24, 1), "00:00:00.23");
        assert_eq!(format_timecode(24, 24, 1), "00:00:01.00");

        assert_eq!(format_timecode(24, 25, 1), "00:00:00.24");
        assert_eq!(format_timecode(25, 25, 1), "00:00:01.00");

        assert_eq!(format_timecode(59, 60, 1), "00:00:00.59");
        assert_eq!(format_timecode(60, 60, 1), "00:00:01.00");
    }

    #[test]
    fn timecode_ntsc_fractional_fps() {
        // 29.97 fps (30000 / 1001)
        assert_eq!(format_timecode(0, 30000, 1001), "00:00:00.00");
        assert_eq!(format_timecode(29, 30000, 1001), "00:00:00.29");
        assert_eq!(format_timecode(30, 30000, 1001), "00:00:01.00");
        assert_eq!(format_timecode(59, 30000, 1001), "00:00:01.29");
        assert_eq!(format_timecode(60, 30000, 1001), "00:00:02.00");
        assert_eq!(format_timecode(10010, 30000, 1001), "00:05:34.00");

        // 23.976 fps (24000 / 1001)
        assert_eq!(format_timecode(0, 24000, 1001), "00:00:00.00");
        assert_eq!(format_timecode(23, 24000, 1001), "00:00:00.23");
        assert_eq!(format_timecode(24, 24000, 1001), "00:00:01.00");
    }

    #[test]
    fn display_size_caps_without_upscaling() {
        assert_eq!(compute_display_size(1280, 720), (1280, 720));
        assert_eq!(compute_display_size(1920, 1080), (1920, 1080));
        assert_eq!(compute_display_size(3840, 2160), (1920, 1080));
        assert_eq!(compute_display_size(2160, 3840), (1080, 1920));
    }

    #[test]
    fn playback_seek_accuracy_and_eof() {
        let dir = std::env::temp_dir().join(format!("kraljica_pb_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");

        // Build a 10-frame, 10 fps video with exact color bands:
        // frames 0..=2 red, 3..=5 green, 6..=9 blue (no audio).
        let video_path = dir.join("bands.mp4");
        let status = configure_command("ffmpeg")
            .args([
                "-y",
                "-v",
                "error",
                "-f",
                "lavfi",
                "-i",
                "color=c=red:s=64x48:r=10:d=0.3",
                "-f",
                "lavfi",
                "-i",
                "color=c=green:s=64x48:r=10:d=0.3",
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x48:r=10:d=0.4",
                "-filter_complex",
                "[0:v][1:v][2:v]concat=n=3:v=1:a=0[v]",
                "-map",
                "[v]",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ])
            .arg(&video_path)
            .status()
            .expect("ffmpeg must be available");
        assert!(status.success(), "failed to synthesize test video");

        let loaded = crate::media::load::load_video(&video_path).expect("load test video");
        assert!(!loaded.has_audio);

        let mut engine = PlaybackEngine::new();
        engine.set_media(MediaInfo::new(
            loaded.path,
            loaded.width,
            loaded.height,
            loaded.fps_num,
            loaded.fps_den,
            loaded.duration_secs,
            loaded.has_audio,
            loaded.video_stream_index,
        ));

        // Helper to wait for a single seeked frame's dominant RGB channel.
        let wait_seek = |eng: &mut PlaybackEngine, target: u64| -> (u8, u8, u8) {
            eng.seek_to_frame(target);
            let deadline = Instant::now() + Duration::from_secs(3);
            while Instant::now() < deadline {
                for ev in eng.poll_events() {
                    if let PlaybackEvent::Frame { frame_index, frame } = ev {
                        assert_eq!(frame_index, target);
                        return (frame.rgba[0], frame.rgba[1], frame.rgba[2]);
                    }
                    if let PlaybackEvent::Error { message } = ev {
                        panic!("seek error: {message}");
                    }
                }
                thread::sleep(Duration::from_millis(5));
            }
            panic!("timed out waiting for seek frame {target}");
        };

        let (r0, g0, b0) = wait_seek(&mut engine, 0);
        assert!(r0 > 180 && g0 < 60 && b0 < 60, "frame 0 should be red, got ({r0},{g0},{b0})");

        let (r3, g3, b3) = wait_seek(&mut engine, 3);
        assert!(g3 > 100 && r3 < 60 && b3 < 60, "frame 3 should be green, got ({r3},{g3},{b3})");

        let (r6, g6, b6) = wait_seek(&mut engine, 6);
        assert!(b6 > 180 && r6 < 60 && g6 < 60, "frame 6 should be blue, got ({r6},{g6},{b6})");

        // Now play from frame 0 to EOF and verify it stops automatically.
        engine.seek_to_frame(0);
        let _ = wait_seek(&mut engine, 0);
        engine.play();
        assert!(engine.is_playing());

        let deadline = Instant::now() + Duration::from_secs(5);
        let mut saw_ended = false;
        let mut saw_frames = 0usize;
        while Instant::now() < deadline {
            for ev in engine.poll_events() {
                match ev {
                    PlaybackEvent::Frame { .. } => saw_frames += 1,
                    PlaybackEvent::Ended { last_frame_index } => {
                        assert!(last_frame_index >= 8, "unexpected EOF at {last_frame_index}");
                        saw_ended = true;
                    }
                    PlaybackEvent::Error { message } => panic!("playback error: {message}"),
                }
            }
            if saw_ended {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }

        assert!(saw_frames > 0, "expected playback frames");
        assert!(saw_ended, "expected playback to reach EOF");
        assert!(!engine.is_playing(), "playback should stop at EOF");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
