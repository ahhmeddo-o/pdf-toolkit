//! Data shown by the Merge screen.

use std::path::PathBuf;

use crate::i18n::Lang;
use crate::theme::Tokens;

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum EntryStatus {
    Inspecting,
    Ready,
    Protected,
    Corrupted,
    NotPdf,
    Missing,
    Io,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FileEntry {
    pub id: u64,
    pub name: String,
    pub path: Option<PathBuf>,
    pub pages: Option<u32>,
    pub size: u64,
    pub status: EntryStatus,
}

impl FileEntry {
    pub fn is_ready(&self) -> bool {
        self.status == EntryStatus::Ready
    }

    pub fn is_inspecting(&self) -> bool {
        self.status == EntryStatus::Inspecting
    }

    pub fn is_blocked(&self) -> bool {
        !matches!(self.status, EntryStatus::Ready | EntryStatus::Inspecting)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub enum Job {
    Idle,
    Running {
        run_id: u64,
        files_done: usize,
        file_name: String,
        fraction: f32,
        processed_pages: u32,
        total_pages: u32,
        total_files: usize,
    },
    Done {
        files: usize,
        pages: u32,
        elapsed_ms: u64,
        output: String,
    },
    Cancelled {
        files_done: usize,
        files_total: usize,
        pages_done: u32,
        pages_total: u32,
    },
    Failed {
        code: &'static str,
        file: Option<String>,
        folder: Option<String>,
    },
}

impl Job {
    pub fn is_running(&self) -> bool {
        matches!(self, Job::Running { .. })
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Notice {
    pub ignored: usize,
    pub duplicates: usize,
    pub folder_empty: bool,
}

/// Snapshot handed to the virtual list. It is `PartialEq`, so Freya re-renders
/// the rows only when the rows, language, tokens, selection or busy flag change.
#[derive(Clone, PartialEq)]
pub struct ListData {
    pub files: Vec<FileEntry>,
    pub lang: Lang,
    pub tok: Tokens,
    pub selected: Option<u64>,
    pub busy: bool,
}
