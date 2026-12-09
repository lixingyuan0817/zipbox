#![allow(unused_imports)]

mod create;
mod edit;
mod extract;
mod preview;
mod read;
mod types;

pub use create::{
    CompressionLevel, CreateFormat, CreateOptions, CreateResult, ZipMethod, create_archive,
};
pub use edit::{EditResult, ZipEdits, save_zip_edits};
pub use extract::{
    ExtractReport, OverwriteMode, extract_archive, extract_entry_to, read_entry_bytes,
};
pub use preview::{PreviewPayload, preview_entry};
pub use read::{open_archive, prepare_source};
pub use types::{
    ArchiveEntry, ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback,
    ProgressUpdate, normalize_entry_path, system_time_to_unix,
};
#[cfg(test)]
mod tests;
