//! `.kraljica` project file format (schema v1).
//!
//! JSON document stored next to the original video file after a successful export:
//! ```json
//! {
//!   "version": 1,
//!   "video_path": "C:\\path\\to\\original.mp4",
//!   "fps_num": 30000,
//!   "fps_den": 1001,
//!   "chapters": [
//!     {
//!       "name": "Intro",
//!       "custom_name": true,
//!       "start_frame": 0,
//!       "end_frame": 300
//!     }
//!   ]
//! }
//! ```
//!
//! Fields:
//! - `version`: Schema version integer (must be `1`).
//! - `video_path`: Full path to the associated source video file. When loading,
//!   if this exact path does not exist, a sibling file with the same filename in
//!   the `.kraljica` file's directory is tried as a fallback.
//! - `fps_num`, `fps_den`: Exact rational frame rate of the source video.
//! - `chapters`: Ordered list of chapters (`start_frame < end_frame`).
//!   - `name`: Display name at save time.
//!   - `custom_name`: When `true`, `name` is preserved across deletes/renumbering;
//!     when `false`, the chapter uses its default `"Chapter X"` name.

use std::fmt;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::chapters::{Chapter, ChapterStore};

pub const PROJECT_EXTENSION: &str = "kraljica";
pub const PROJECT_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectFile {
    pub version: u32,
    pub video_path: String,
    pub fps_num: u64,
    pub fps_den: u64,
    pub chapters: Vec<ProjectChapter>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProjectChapter {
    pub name: String,
    #[serde(default)]
    pub custom_name: bool,
    pub start_frame: u64,
    pub end_frame: u64,
}

/// Validated project contents ready to pair with `media::load::load_video`.
#[derive(Debug)]
pub struct LoadedProject {
    pub video_path: PathBuf,
    pub chapters: Vec<Chapter>,
}

#[derive(Debug)]
pub enum ProjectError {
    NotFound(String),
    NotAFile,
    ReadFailed(String),
    WriteFailed(String),
    InvalidJson(String),
    UnsupportedVersion(u32),
    InvalidFrameRate,
    EmptyVideoPath,
    InvalidChapter { index: usize, reason: String },
    MissingParentDir,
}

impl fmt::Display for ProjectError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(r) => write!(f, "Cannot read project file: {r}"),
            Self::NotAFile => write!(f, "Dropped .kraljica path is not a file."),
            Self::ReadFailed(r) => write!(f, "Failed to read .kraljica file ({r})."),
            Self::WriteFailed(r) => write!(f, "Failed to write .kraljica file ({r})."),
            Self::InvalidJson(r) => write!(f, "Malformed .kraljica file ({r})."),
            Self::UnsupportedVersion(v) => {
                write!(f, "Unsupported .kraljica version {v} (expected {PROJECT_VERSION}).")
            }
            Self::InvalidFrameRate => write!(f, "Project file has an invalid frame rate."),
            Self::EmptyVideoPath => write!(f, "Project file is missing its video path."),
            Self::InvalidChapter { index, reason } => {
                write!(f, "Invalid chapter {} in project file: {reason}", index + 1)
            }
            Self::MissingParentDir => {
                write!(f, "Cannot determine folder for .kraljica project file.")
            }
        }
    }
}

impl std::error::Error for ProjectError {}

/// Returns `true` if `path` ends with the `.kraljica` extension (case-insensitive).
pub fn is_project_file(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case(PROJECT_EXTENSION))
}

/// Computes the `.kraljica` path in the same folder as `source_video`.
pub fn project_path_for_video(source_video: &Path) -> Result<PathBuf, ProjectError> {
    let dir = source_video
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or(ProjectError::MissingParentDir)?;
    let stem = source_video
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("project");
    Ok(dir.join(format!("{stem}.{PROJECT_EXTENSION}")))
}

/// Writes the `.kraljica` project file atomically next to `source_video`.
pub fn save_project(
    source_video: &Path,
    fps_num: u64,
    fps_den: u64,
    chapters: &ChapterStore,
) -> Result<PathBuf, ProjectError> {
    if fps_num == 0 || fps_den == 0 {
        return Err(ProjectError::InvalidFrameRate);
    }

    let out_path = project_path_for_video(source_video)?;
    let proj = ProjectFile {
        version: PROJECT_VERSION,
        video_path: source_video.to_string_lossy().into_owned(),
        fps_num,
        fps_den,
        chapters: chapters
            .chapters
            .iter()
            .enumerate()
            .map(|(idx, ch)| ProjectChapter {
                name: ch.display_name(idx + 1),
                custom_name: ch.custom_name().is_some(),
                start_frame: ch.start_frame,
                end_frame: ch.end_frame,
            })
            .collect(),
    };

    let json = serde_json::to_string_pretty(&proj)
        .map_err(|e| ProjectError::WriteFailed(e.to_string()))?;

    let tmp_path = out_path.with_extension(format!("{PROJECT_EXTENSION}.tmp"));
    std::fs::write(&tmp_path, json.as_bytes())
        .map_err(|e| ProjectError::WriteFailed(e.to_string()))?;
    if let Err(err) = std::fs::rename(&tmp_path, &out_path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(ProjectError::WriteFailed(err.to_string()));
    }

    Ok(out_path)
}

/// Validates and parses a `.kraljica` project file without panicking.
pub fn load_project(path: &Path) -> Result<LoadedProject, ProjectError> {
    let meta = std::fs::metadata(path).map_err(|e| ProjectError::NotFound(e.to_string()))?;
    if !meta.is_file() {
        return Err(ProjectError::NotAFile);
    }

    let content = std::fs::read_to_string(path)
        .map_err(|e| ProjectError::ReadFailed(e.to_string()))?;
    let parsed: ProjectFile =
        serde_json::from_str(&content).map_err(|e| ProjectError::InvalidJson(e.to_string()))?;

    if parsed.version != PROJECT_VERSION {
        return Err(ProjectError::UnsupportedVersion(parsed.version));
    }
    if parsed.fps_num == 0 || parsed.fps_den == 0 {
        return Err(ProjectError::InvalidFrameRate);
    }
    if parsed.video_path.trim().is_empty() {
        return Err(ProjectError::EmptyVideoPath);
    }

    let mut chapters = Vec::with_capacity(parsed.chapters.len());
    for (index, ch) in parsed.chapters.into_iter().enumerate() {
        if ch.end_frame <= ch.start_frame {
            return Err(ProjectError::InvalidChapter {
                index,
                reason: format!("end_frame ({}) must be > start_frame ({})", ch.end_frame, ch.start_frame),
            });
        }
        let custom_name = if ch.custom_name { Some(ch.name) } else { None };
        let chapter = Chapter::from_saved(ch.start_frame, ch.end_frame, custom_name).ok_or_else(
            || ProjectError::InvalidChapter {
                index,
                reason: "invalid frame bounds".to_string(),
            },
        )?;
        chapters.push(chapter);
    }

    let video_path = resolve_video_path(path, &parsed.video_path);

    Ok(LoadedProject {
        video_path,
        chapters,
    })
}

fn resolve_video_path(project_path: &Path, stored_video_path: &str) -> PathBuf {
    let direct = PathBuf::from(stored_video_path);
    if direct.exists() {
        return direct;
    }
    if let (Some(project_dir), Some(file_name)) = (project_path.parent(), direct.file_name()) {
        let sibling = project_dir.join(file_name);
        if sibling.exists() {
            return sibling;
        }
    }
    direct
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("kraljica_proj_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    #[test]
    fn round_trip_save_and_load_project() {
        let dir = temp_dir("round_trip");
        let video = dir.join("clip.mp4");
        std::fs::write(&video, b"placeholder").expect("write placeholder");

        let mut store = ChapterStore::new();
        store.set_start(0);
        store.commit_end(30).expect("ch1");
        store.set_start(45);
        store.commit_end(90).expect("ch2");
        store.begin_rename(1);
        store.editing_buffer = "Highlight".to_string();
        store.commit_rename();

        let saved_path = save_project(&video, 30_000, 1_001, &store).expect("save");
        assert!(is_project_file(&saved_path));
        assert!(saved_path.exists());

        let loaded = load_project(&saved_path).expect("load");
        assert_eq!(loaded.video_path, video);
        assert_eq!(loaded.chapters.len(), 2);
        assert_eq!(loaded.chapters[0].start_frame, 0);
        assert_eq!(loaded.chapters[0].end_frame, 30);
        assert_eq!(loaded.chapters[0].custom_name(), None);
        assert_eq!(loaded.chapters[0].display_name(1), "Chapter 1");
        assert_eq!(loaded.chapters[1].start_frame, 45);
        assert_eq!(loaded.chapters[1].end_frame, 90);
        assert_eq!(loaded.chapters[1].custom_name(), Some("Highlight"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_malformed_and_invalid_projects() {
        let dir = temp_dir("invalid");

        let bad_json = dir.join("bad.kraljica");
        std::fs::write(&bad_json, "{not valid json").expect("write");
        assert!(matches!(load_project(&bad_json), Err(ProjectError::InvalidJson(_))));

        let bad_ver = dir.join("ver.kraljica");
        std::fs::write(
            &bad_ver,
            r#"{"version":99,"video_path":"x.mp4","fps_num":30,"fps_den":1,"chapters":[]}"#,
        )
        .expect("write");
        assert!(matches!(
            load_project(&bad_ver),
            Err(ProjectError::UnsupportedVersion(99))
        ));

        let bad_chapter = dir.join("ch.kraljica");
        std::fs::write(
            &bad_chapter,
            r#"{"version":1,"video_path":"x.mp4","fps_num":30,"fps_den":1,"chapters":[{"name":"A","custom_name":false,"start_frame":100,"end_frame":50}]}"#,
        )
        .expect("write");
        assert!(matches!(
            load_project(&bad_chapter),
            Err(ProjectError::InvalidChapter { index: 0, .. })
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
