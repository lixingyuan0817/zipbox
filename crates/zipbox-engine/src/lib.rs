mod create;
mod edit;
mod extract;
mod preview;
mod read;
mod types;

pub use create::{
    CompressionLevel, CreateFormat, CreateOptions, CreateResult, ZipMethod, create_archive,
    create_archive_noclobber,
};
pub use edit::{EditResult, ZipEdits, replace_zip_entry, save_zip_edits};
pub use extract::{
    ExtractReport, OverwriteMode, extract_archive, extract_entry_to, read_entry_bytes,
};
pub use preview::{
    PreviewPayload, QUICK_LOOK_TEXT_LIMIT, TextEncoding, preserve_line_endings, preview_entry,
};
pub use read::{open_archive, prepare_source};
pub use types::{
    ArchiveEntry, ArchiveFormat, EngineError, EngineResult, OpenedArchive, ProgressCallback,
    ProgressUpdate, first_volume_path, normalize_entry_path, system_time_to_unix,
};
#[cfg(test)]
mod tests;
