use std::fmt;

use crate::media::playback::format_timecode;

/// Distinct RGB palette for chapter regions on the scrub bar and card accents.
const CHAPTER_PALETTE: &[[u8; 3]] = &[
    [78, 168, 222],  // steel blue
    [82, 183, 136],  // emerald
    [224, 122, 95],  // terracotta
    [167, 139, 250], // soft violet
    [244, 162, 97],  // amber
    [231, 111, 151], // rose
    [72, 202, 228],  // cyan
    [158, 206, 106], // lime
];

pub fn chapter_rgb(index: usize) -> [u8; 3] {
    CHAPTER_PALETTE[index % CHAPTER_PALETTE.len()]
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChapterError {
    NoPendingStart,
    InvalidRange { start: u64, end: u64 },
}

impl fmt::Display for ChapterError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NoPendingStart => {
                write!(f, "Press \"Start Chapter\" before \"End Chapter\".")
            }
            Self::InvalidRange { start, end } => {
                write!(
                    f,
                    "End frame ({end}) must be after start frame ({start})."
                )
            }
        }
    }
}

impl std::error::Error for ChapterError {}

/// Single committed chapter storing exact frame bounds and an optional custom name.
#[derive(Debug, Clone)]
pub struct Chapter {
    pub start_frame: u64,
    pub end_frame: u64,
    custom_name: Option<String>,
}

impl Chapter {
    /// Constructs a chapter from persisted data, returning `None` if `start_frame >= end_frame`.
    pub fn from_saved(start_frame: u64, end_frame: u64, custom_name: Option<String>) -> Option<Self> {
        if end_frame <= start_frame {
            return None;
        }
        let cleaned = custom_name.and_then(|s| {
            let trimmed = s.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        });
        Some(Self {
            start_frame,
            end_frame,
            custom_name: cleaned,
        })
    }

    /// Returns the custom name if set, otherwise `"Chapter X"` (1-based creation index).
    pub fn display_name(&self, one_based_index: usize) -> String {
        self.custom_name
            .clone()
            .unwrap_or_else(|| format!("Chapter {one_based_index}"))
    }

    /// Returns the explicit custom name, or `None` if using the default name.
    pub fn custom_name(&self) -> Option<&str> {
        self.custom_name.as_deref()
    }

    #[cfg(test)]
    pub fn has_custom_name(&self) -> bool {
        self.custom_name.is_some()
    }

    pub fn duration_frames(&self) -> u64 {
        self.end_frame.saturating_sub(self.start_frame)
    }

    /// Exact integer conversion from duration frames to milliseconds using rational FPS.
    pub fn duration_ms(&self, fps_num: u64, fps_den: u64) -> u64 {
        let num = fps_num.max(1) as u128;
        let den = fps_den.max(1) as u128;
        let frames = self.duration_frames() as u128;
        let ms = ((frames * den * 1000) + num / 2) / num;
        u64::try_from(ms).unwrap_or(u64::MAX)
    }

    pub fn start_timecode(&self, fps_num: u64, fps_den: u64) -> String {
        format_timecode(self.start_frame, fps_num, fps_den)
    }

    pub fn end_timecode(&self, fps_num: u64, fps_den: u64) -> String {
        format_timecode(self.end_frame, fps_num, fps_den)
    }

    pub fn duration_timecode(&self, fps_num: u64, fps_den: u64) -> String {
        format_timecode(self.duration_frames(), fps_num, fps_den)
    }
}

/// Manages committed chapters, pending start marker, and inline rename state.
#[derive(Debug, Default)]
pub struct ChapterStore {
    pub chapters: Vec<Chapter>,
    pub pending_start: Option<u64>,
    pub editing_index: Option<usize>,
    pub editing_buffer: String,
    pub rename_needs_focus: bool,
}

impl ChapterStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Clears all chapters and pending start state (used when loading a new video).
    pub fn clear(&mut self) {
        self.chapters.clear();
        self.pending_start = None;
        self.editing_index = None;
        self.editing_buffer.clear();
        self.rename_needs_focus = false;
    }

    /// Replaces all chapters with validated chapters restored from a project file.
    pub fn replace_all(&mut self, chapters: Vec<Chapter>) {
        self.clear();
        self.chapters = chapters;
    }

    /// Records or replaces the pending chapter start frame.
    pub fn set_start(&mut self, frame: u64) {
        self.pending_start = Some(frame);
    }

    /// Commits the pending chapter ending at `end_frame` if `start < end`.
    /// On error, leaves `pending_start` unchanged.
    pub fn commit_end(&mut self, end_frame: u64) -> Result<usize, ChapterError> {
        let Some(start_frame) = self.pending_start else {
            return Err(ChapterError::NoPendingStart);
        };
        if end_frame <= start_frame {
            return Err(ChapterError::InvalidRange {
                start: start_frame,
                end: end_frame,
            });
        }
        let idx = self.chapters.len();
        self.chapters.push(Chapter {
            start_frame,
            end_frame,
            custom_name: None,
        });
        self.pending_start = None;
        Ok(idx)
    }

    pub fn begin_rename(&mut self, index: usize) {
        if let Some(chapter) = self.chapters.get(index) {
            self.editing_index = Some(index);
            self.editing_buffer = chapter.display_name(index + 1);
            self.rename_needs_focus = true;
        }
    }

    pub fn commit_rename(&mut self) {
        let Some(index) = self.editing_index.take() else {
            return;
        };
        self.rename_needs_focus = false;
        let trimmed = self.editing_buffer.trim();
        if let Some(chapter) = self.chapters.get_mut(index) {
            if trimmed.is_empty() {
                chapter.custom_name = None;
            } else {
                chapter.custom_name = Some(trimmed.to_string());
            }
        }
        self.editing_buffer.clear();
    }

    pub fn cancel_rename(&mut self) {
        self.editing_index = None;
        self.editing_buffer.clear();
        self.rename_needs_focus = false;
    }

    /// Deletes chapter at `index`. Default names automatically stay sequential
    /// because they are derived from the 1-based position; custom names are preserved.
    pub fn delete(&mut self, index: usize) {
        if index >= self.chapters.len() {
            return;
        }
        self.chapters.remove(index);
        match self.editing_index {
            Some(editing) if editing == index => self.cancel_rename(),
            Some(editing) if editing > index => self.editing_index = Some(editing - 1),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_end_validation_and_replace() {
        let mut store = ChapterStore::new();

        // End without start fails cleanly.
        assert_eq!(store.commit_end(10), Err(ChapterError::NoPendingStart));
        assert!(store.chapters.is_empty());

        // Start then end at or before start fails and preserves pending_start.
        store.set_start(50);
        assert_eq!(
            store.commit_end(50),
            Err(ChapterError::InvalidRange { start: 50, end: 50 })
        );
        assert_eq!(
            store.commit_end(20),
            Err(ChapterError::InvalidRange { start: 50, end: 20 })
        );
        assert_eq!(store.pending_start, Some(50));
        assert!(store.chapters.is_empty());

        // Pressing Start again replaces pending start without stacking.
        store.set_start(10);
        assert_eq!(store.pending_start, Some(10));

        let idx = store.commit_end(40).expect("valid chapter");
        assert_eq!(idx, 0);
        assert_eq!(store.pending_start, None);
        assert_eq!(store.chapters.len(), 1);
        assert_eq!(store.chapters[0].start_frame, 10);
        assert_eq!(store.chapters[0].end_frame, 40);
        assert_eq!(store.chapters[0].display_name(1), "Chapter 1");
    }

    #[test]
    fn rename_empty_reverts_and_delete_renumbers_defaults_only() {
        let mut store = ChapterStore::new();
        for i in 0..3u64 {
            store.set_start(i * 100);
            store.commit_end(i * 100 + 50).expect("commit chapter");
        }

        // Give chapter 2 a custom name.
        store.begin_rename(1);
        store.editing_buffer = "Intro Cut".to_string();
        store.commit_rename();
        assert_eq!(store.chapters[1].display_name(2), "Intro Cut");

        // Deleting chapter 1 keeps custom name on former chapter 2 and renumbers chapter 3 -> Chapter 2.
        store.delete(0);
        assert_eq!(store.chapters.len(), 2);
        assert_eq!(store.chapters[0].display_name(1), "Intro Cut");
        assert_eq!(store.chapters[1].display_name(2), "Chapter 2");

        // Renaming custom name to blank reverts to default "Chapter 1".
        store.begin_rename(0);
        store.editing_buffer = "   ".to_string();
        store.commit_rename();
        assert!(!store.chapters[0].has_custom_name());
        assert_eq!(store.chapters[0].display_name(1), "Chapter 1");
    }

    #[test]
    fn derived_duration_values_use_exact_rational_fps() {
        let ch = Chapter {
            start_frame: 0,
            end_frame: 56_021,
            custom_name: None,
        };
        assert_eq!(ch.duration_frames(), 56_021);
        assert_eq!(ch.duration_ms(30, 1), 1_867_367);
        assert_eq!(ch.duration_timecode(30, 1), "00:31:07.11");

        // 29.97 fps (30000 / 1001)
        assert_eq!(ch.duration_ms(30_000, 1_001), 1_869_234);
        assert_eq!(ch.duration_timecode(30_000, 1_001), "00:31:09.07");

        let exact_sec = Chapter {
            start_frame: 120,
            end_frame: 150,
            custom_name: None,
        };
        assert_eq!(exact_sec.duration_frames(), 30);
        assert_eq!(exact_sec.duration_ms(30, 1), 1000);
        assert_eq!(exact_sec.duration_timecode(30, 1), "00:00:01.00");
        assert_eq!(exact_sec.start_timecode(30, 1), "00:00:04.00");
        assert_eq!(exact_sec.end_timecode(30, 1), "00:00:05.00");
    }

    #[test]
    fn clear_removes_all_chapters_and_pending_start() {
        let mut store = ChapterStore::new();
        store.set_start(5);
        store.commit_end(25).expect("commit");
        store.set_start(30);
        store.begin_rename(0);

        store.clear();
        assert!(store.chapters.is_empty());
        assert_eq!(store.pending_start, None);
        assert_eq!(store.editing_index, None);
    }
}
