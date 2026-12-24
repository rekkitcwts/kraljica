use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use image::ImageFormat;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Raw RGBA pixels for the extracted first video frame.
pub struct FrameImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// Validated video metadata and its extracted first frame.
pub struct LoadedVideo {
    pub path: PathBuf,
    pub width: u32,
    pub height: u32,
    pub fps_num: u64,
    pub fps_den: u64,
    pub duration_secs: f64,
    pub has_audio: bool,
    pub video_stream_index: usize,
    pub first_frame: FrameImage,
}

#[derive(Debug)]
pub enum LoadError {
    NotFound(String),
    NotAFile,
    ProbeUnavailable(String),
    ProbeFailed(String),
    StillImage,
    NoVideoStream,
    InvalidDimensions,
    ExtractUnavailable(String),
    ExtractFailed(String),
    EmptyFrame,
    DecodeFailed(String),
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(reason) => write!(f, "Cannot read file: {reason}"),
            Self::NotAFile => write!(f, "Dropped item is not a file."),
            Self::ProbeUnavailable(reason) => {
                write!(f, "ffprobe not available ({reason}). Is FFmpeg installed on PATH?")
            }
            Self::ProbeFailed(reason) => {
                if reason.is_empty() {
                    write!(f, "Not a valid video file (ffprobe rejected it).")
                } else {
                    write!(f, "Not a valid video file ({reason}).")
                }
            }
            Self::StillImage => write!(f, "File is a still image, not a video."),
            Self::NoVideoStream => write!(f, "File contains no video stream."),
            Self::InvalidDimensions => write!(f, "Video stream has invalid dimensions."),
            Self::ExtractUnavailable(reason) => {
                write!(f, "ffmpeg not available ({reason}). Is FFmpeg installed on PATH?")
            }
            Self::ExtractFailed(reason) => {
                if reason.is_empty() {
                    write!(f, "Failed to extract first frame.")
                } else {
                    write!(f, "Failed to extract first frame ({reason}).")
                }
            }
            Self::EmptyFrame => write!(f, "FFmpeg returned no frame data."),
            Self::DecodeFailed(reason) => write!(f, "Failed to decode extracted frame ({reason})."),
        }
    }
}

impl std::error::Error for LoadError {}

/// Opens the native OS file picker and returns the selected path, if any.
pub fn pick_video_file() -> Option<PathBuf> {
    rfd::FileDialog::new()
        .set_title("Open Video File")
        .add_filter(
            "Video files",
            &[
                "mp4", "mkv", "mov", "avi", "webm", "m4v", "wmv", "flv", "ts", "mts", "m2ts",
                "mpg", "mpeg", "ogv", "3gp",
            ],
        )
        .add_filter("All files", &["*"])
        .pick_file()
}

/// Validates `path` with `ffprobe` and extracts its first video frame via `ffmpeg`.
pub fn load_video(path: &Path) -> Result<LoadedVideo, LoadError> {
    let meta = std::fs::metadata(path).map_err(|e| LoadError::NotFound(e.to_string()))?;
    if !meta.is_file() {
        return Err(LoadError::NotAFile);
    }

    let probe = probe_video(path)?;
    let frame = extract_first_frame(path, probe.video_stream_index)?;

    Ok(LoadedVideo {
        path: path.to_path_buf(),
        width: frame.width,
        height: frame.height,
        fps_num: probe.fps_num,
        fps_den: probe.fps_den,
        duration_secs: probe.duration_secs,
        has_audio: probe.has_audio,
        video_stream_index: probe.video_stream_index,
        first_frame: frame,
    })
}

struct ProbeInfo {
    /// 0-based index among video streams (used with `-map 0:v:{idx}`).
    video_stream_index: usize,
    fps_num: u64,
    fps_den: u64,
    duration_secs: f64,
    has_audio: bool,
}

pub(crate) fn configure_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub(crate) fn summarize_stderr(stderr: &[u8]) -> String {
    let text = String::from_utf8_lossy(stderr);
    let line = text
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("");
    let truncated: String = line.chars().take(120).collect();
    truncated
}

fn is_still_image_format(format_name: &str) -> bool {
    const IMAGE_FORMATS: &[&str] = &[
        "image2",
        "png_pipe",
        "jpeg_pipe",
        "bmp_pipe",
        "webp_pipe",
        "tiff_pipe",
        "svg_pipe",
        "ppm_pipe",
        "pgm_pipe",
        "pbm_pipe",
        "pam_pipe",
        "psd_pipe",
        "qdraw_pipe",
        "exr_pipe",
        "ico",
        "mjpeg",
        "pcx",
        "qoi_pipe",
        "hdr_pipe",
        "j2k_pipe",
        "dds_pipe",
        "sgi_pipe",
    ];

    let parts: Vec<&str> = format_name
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();

    if parts.is_empty() {
        return false;
    }

    parts
        .iter()
        .all(|p| IMAGE_FORMATS.contains(p) || p.ends_with("_pipe"))
}

#[derive(Default)]
struct StreamFields {
    codec_type: Option<String>,
    codec_name: Option<String>,
    width: Option<u32>,
    height: Option<u32>,
    avg_frame_rate: Option<String>,
    r_frame_rate: Option<String>,
    duration: Option<f64>,
    attached_pic: bool,
}

fn parse_rational(raw: &str) -> Option<(u64, u64)> {
    let (num_s, den_s) = raw.split_once('/')?;
    let num = num_s.trim().parse::<u64>().ok()?;
    let den = den_s.trim().parse::<u64>().ok()?;
    if num == 0 || den == 0 {
        return None;
    }
    let fps = num as f64 / den as f64;
    if !(1.0..=240.0).contains(&fps) {
        return None;
    }
    Some((num, den))
}

fn probe_video(path: &Path) -> Result<ProbeInfo, LoadError> {
    let output = configure_command("ffprobe")
        .args([
            "-v",
            "error",
            "-show_entries",
            "format=format_name,duration",
            "-show_entries",
            "stream=codec_type,codec_name,width,height,avg_frame_rate,r_frame_rate,duration:stream_disposition=attached_pic",
            "-of",
            "default=noprint_wrappers=0",
            "-i",
        ])
        .arg(path)
        .output()
        .map_err(|e| LoadError::ProbeUnavailable(e.to_string()))?;

    if !output.status.success() {
        return Err(LoadError::ProbeFailed(summarize_stderr(&output.stderr)));
    }

    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut format_name = String::new();
    let mut format_duration: Option<f64> = None;
    let mut streams: Vec<StreamFields> = Vec::new();
    let mut current_stream: Option<StreamFields> = None;
    let mut in_format = false;

    for raw_line in stdout.lines() {
        let line = raw_line.trim();
        match line {
            "[STREAM]" => {
                current_stream = Some(StreamFields::default());
                continue;
            }
            "[/STREAM]" => {
                if let Some(s) = current_stream.take() {
                    streams.push(s);
                }
                continue;
            }
            "[FORMAT]" => {
                in_format = true;
                continue;
            }
            "[/FORMAT]" => {
                in_format = false;
                continue;
            }
            _ => {}
        }

        if let Some((key, value)) = line.split_once('=') {
            let key = key.trim();
            let value = value.trim();
            if in_format {
                match key {
                    "format_name" => format_name = value.to_string(),
                    "duration" => {
                        format_duration = value.parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0);
                    }
                    _ => {}
                }
            } else if let Some(stream) = current_stream.as_mut() {
                match key {
                    "codec_type" => stream.codec_type = Some(value.to_string()),
                    "codec_name" => stream.codec_name = Some(value.to_string()),
                    "width" => stream.width = value.parse::<u32>().ok(),
                    "height" => stream.height = value.parse::<u32>().ok(),
                    "avg_frame_rate" => stream.avg_frame_rate = Some(value.to_string()),
                    "r_frame_rate" => stream.r_frame_rate = Some(value.to_string()),
                    "duration" => {
                        stream.duration = value.parse::<f64>().ok().filter(|d| d.is_finite() && *d >= 0.0);
                    }
                    "DISPOSITION:attached_pic" => stream.attached_pic = value == "1",
                    _ => {}
                }
            }
        }
    }

    if is_still_image_format(&format_name) {
        return Err(LoadError::StillImage);
    }

    let has_audio = streams
        .iter()
        .any(|s| s.codec_type.as_deref() == Some("audio"));

    let mut video_index = 0usize;
    let mut found_video = false;
    let mut found_valid_dims = false;
    let mut selected_video_index = 0usize;
    let mut selected_fps = (30u64, 1u64);
    let mut selected_duration: Option<f64> = None;

    for stream in &streams {
        if stream.codec_type.as_deref() != Some("video") {
            continue;
        }
        let this_v_idx = video_index;
        video_index += 1;

        if stream.attached_pic {
            continue;
        }

        // Ignore still-image codecs if a container wraps only cover art without the flag.
        let is_image_codec = matches!(
            stream.codec_name.as_deref(),
            Some("png" | "bmp" | "webp" | "tiff" | "gif")
        );
        if is_image_codec && format_name.trim() == "mp3" {
            continue;
        }

        found_video = true;
        let w = stream.width.unwrap_or(0);
        let h = stream.height.unwrap_or(0);
        if w > 0 && h > 0 {
            found_valid_dims = true;
            selected_video_index = this_v_idx;
            selected_fps = stream
                .avg_frame_rate
                .as_deref()
                .and_then(parse_rational)
                .or_else(|| stream.r_frame_rate.as_deref().and_then(parse_rational))
                .unwrap_or((30, 1));
            selected_duration = stream.duration;
            break;
        }
    }

    if !found_video {
        return Err(LoadError::NoVideoStream);
    }
    if !found_valid_dims {
        return Err(LoadError::InvalidDimensions);
    }

    let duration_secs = selected_duration.or(format_duration).unwrap_or(0.0);

    Ok(ProbeInfo {
        video_stream_index: selected_video_index,
        fps_num: selected_fps.0,
        fps_den: selected_fps.1,
        duration_secs,
        has_audio,
    })
}

fn extract_first_frame(path: &Path, video_stream_index: usize) -> Result<FrameImage, LoadError> {
    let map_spec = format!("0:v:{video_stream_index}");
    let output = configure_command("ffmpeg")
        .args(["-v", "error", "-nostdin", "-i"])
        .arg(path)
        .args([
            "-map",
            &map_spec,
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-vcodec",
            "png",
            "pipe:1",
        ])
        .output()
        .map_err(|e| LoadError::ExtractUnavailable(e.to_string()))?;

    if !output.status.success() {
        return Err(LoadError::ExtractFailed(summarize_stderr(&output.stderr)));
    }
    if output.stdout.is_empty() {
        return Err(LoadError::EmptyFrame);
    }

    let decoded = image::load_from_memory_with_format(&output.stdout, ImageFormat::Png)
        .map_err(|e| LoadError::DecodeFailed(e.to_string()))?;
    let rgba = decoded.to_rgba8();
    let (width, height) = rgba.dimensions();

    if width == 0 || height == 0 {
        return Err(LoadError::InvalidDimensions);
    }

    Ok(FrameImage {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_test_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kraljica_test_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn run_ffmpeg(args: &[&str], out_path: &Path) {
        let status = configure_command("ffmpeg")
            .args(["-y", "-v", "error"])
            .args(args)
            .arg(out_path)
            .status()
            .expect("ffmpeg must be available for integration tests");
        assert!(status.success(), "ffmpeg failed for {:?}", out_path);
    }

    #[test]
    fn still_image_format_detection() {
        assert!(is_still_image_format("image2"));
        assert!(is_still_image_format("png_pipe"));
        assert!(is_still_image_format("jpeg_pipe"));
        assert!(is_still_image_format("webp_pipe"));
        assert!(is_still_image_format("mjpeg"));
        assert!(!is_still_image_format("mov,mp4,m4a,3gp,3g2,mj2"));
        assert!(!is_still_image_format("matroska,webm"));
        assert!(!is_still_image_format("avi"));
    }

    #[test]
    fn load_video_validates_and_extracts_first_frame() {
        let dir = temp_test_dir("load_video");

        // 1. Valid synthetic MP4 (64x48, 0.2s)
        let valid_mp4 = dir.join("sample.mp4");
        run_ffmpeg(
            &[
                "-f",
                "lavfi",
                "-i",
                "color=c=blue:s=64x48:d=0.2",
                "-c:v",
                "libx264",
                "-pix_fmt",
                "yuv420p",
            ],
            &valid_mp4,
        );
        let loaded = load_video(&valid_mp4).expect("valid mp4 should load");
        assert_eq!(loaded.width, 64);
        assert_eq!(loaded.height, 48);
        assert_eq!(loaded.first_frame.rgba.len(), 64 * 48 * 4);

        // 2. Plain text renamed to .mp4
        let fake_txt = dir.join("not_a_video.mp4");
        std::fs::write(&fake_txt, b"hello this is not a video").expect("write fake txt");
        assert!(matches!(
            load_video(&fake_txt),
            Err(LoadError::ProbeFailed(_))
        ));

        // 3. PNG image renamed to .mp4
        let real_png = dir.join("real.png");
        let fake_png = dir.join("image_as_mp4.mp4");
        run_ffmpeg(
            &["-f", "lavfi", "-i", "color=c=red:s=32x32", "-frames:v", "1"],
            &real_png,
        );
        std::fs::rename(&real_png, &fake_png).expect("rename png to mp4");
        assert!(matches!(load_video(&fake_png), Err(LoadError::StillImage)));

        // 4. Audio-only WAV
        let audio_wav = dir.join("audio.wav");
        run_ffmpeg(
            &["-f", "lavfi", "-i", "sine=frequency=440:duration=0.2"],
            &audio_wav,
        );
        assert!(matches!(
            load_video(&audio_wav),
            Err(LoadError::NoVideoStream)
        ));

        // 5. Audio-only MP3 with embedded cover art (attached_pic)
        let cover_png = dir.join("cover.png");
        run_ffmpeg(
            &["-f", "lavfi", "-i", "color=c=green:s=32x32", "-frames:v", "1"],
            &cover_png,
        );
        let mp3_with_cover = dir.join("song.mp3");
        let status = configure_command("ffmpeg")
            .args(["-y", "-v", "error", "-i"])
            .arg(&audio_wav)
            .arg("-i")
            .arg(&cover_png)
            .args([
                "-map",
                "0:a:0",
                "-map",
                "1:v:0",
                "-c:a",
                "libmp3lame",
                "-c:v",
                "png",
                "-disposition:v:0",
                "attached_pic",
            ])
            .arg(&mp3_with_cover)
            .status();
        if let Ok(s) = status
            && s.success()
        {
            assert!(matches!(
                load_video(&mp3_with_cover),
                Err(LoadError::NoVideoStream)
            ));
        }

        // 6. Directory path
        assert!(matches!(load_video(&dir), Err(LoadError::NotAFile)));

        // 7. Missing file
        let missing = dir.join("does_not_exist.mp4");
        assert!(matches!(load_video(&missing), Err(LoadError::NotFound(_))));

        let _ = std::fs::remove_dir_all(&dir);
    }
}

