use std::io::Write;
use std::path::Path;
use std::sync::atomic::AtomicBool;

use super::*;

fn write(path: &Path, data: &[u8]) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::File::create(path)
        .unwrap()
        .write_all(data)
        .unwrap();
}

fn no_progress(_: ProgressUpdate) {}

#[test]
fn zip_create_open_extract() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("Photos");
    write(&src.join("a.txt"), b"hello zipbox");
    write(&src.join("sub/b.bin"), &[0u8, 1, 2, 3, 4]);
    let dest = td.path().join("out.zip");
    let result = create_archive(
        &CreateOptions {
            sources: vec![src.clone()],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: false,
            exclude_junk: true,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result.files, 2);
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    assert!(opened.entries.iter().any(|e| e.path == "Photos/a.txt"));
    assert!(opened.entries.iter().any(|e| e.path == "Photos/sub/b.bin"));
    let out = td.path().join("extract");
    extract_archive(
        &opened,
        &out,
        None,
        OverwriteMode::Overwrite,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(out.join("Photos/a.txt")).unwrap(),
        b"hello zipbox"
    );
}

#[test]
fn staged_zip_preserves_later_numbered_names_and_all_contents() {
    let temp = tempfile::tempdir().unwrap();
    let first = temp.path().join("drop-1/report.txt");
    let second = temp.path().join("drop-2/report.txt");
    let external = temp.path().join("desktop/report (2).txt");
    write(&first, b"first");
    write(&second, b"second");
    write(&external, b"external");
    let options = CreateOptions {
        sources: vec![first, second, external.clone()],
        dest: temp.path().join("staged.zip"),
        format: CreateFormat::Zip,
        level: CompressionLevel::Normal,
        zip_method: ZipMethod::Deflate,
        password: None,
        split_bytes: None,
        include_hidden: true,
        exclude_junk: false,
    };
    let cancel = AtomicBool::new(false);
    let result = create_staged_archive(&options, &mut no_progress, &cancel).unwrap();
    assert_eq!(result.files, 3);
    let archive = open_archive(&result.path, None, &mut no_progress).unwrap();
    for (name, expected) in [
        ("report.txt", "first"),
        ("report (2).txt", "external"),
        ("report (3).txt", "second"),
    ] {
        let entry = archive.entry_by_path(name).unwrap();
        let (data, _) = read_entry_bytes(&archive, entry, 64, None).unwrap();
        assert_eq!(data, expected.as_bytes());
    }
    assert_eq!(std::fs::read(external).unwrap(), b"external");
    assert!(create_staged_archive(&options, &mut no_progress, &cancel).is_err());
}

#[test]
fn zip_create_preserves_a_destination_created_during_compression() {
    let temp = tempfile::tempdir().unwrap();
    let file = temp.path().join("note.txt");
    let directory = temp.path().join("photos");
    write(&file, b"test file");
    write(&directory.join("image.txt"), b"test directory");
    let mut options = CreateOptions {
        sources: vec![file, directory],
        dest: temp.path().join("archive.zip"),
        format: CreateFormat::Zip,
        level: CompressionLevel::Normal,
        zip_method: ZipMethod::Deflate,
        password: None,
        split_bytes: None,
        include_hidden: true,
        exclude_junk: false,
    };
    let cancel = AtomicBool::new(false);
    let result = create_archive_noclobber(&options, &mut no_progress, &cancel).unwrap();
    let archive = open_archive(&result.path, None, &mut no_progress).unwrap();
    assert!(archive.entry_by_path("note.txt").is_some());
    assert!(archive.entry_by_path("photos/image.txt").is_some());

    let existing = temp.path().join("existing.zip");
    options.dest = existing.clone();
    let mut report = |_| {
        if !existing.exists() {
            write(&existing, b"keep this file");
        }
    };
    assert!(create_archive_noclobber(&options, &mut report, &cancel).is_err());
    assert_eq!(std::fs::read(existing).unwrap(), b"keep this file");
}

#[test]
fn split_creation_preserves_existing_volumes_and_rolls_back_on_cancel() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("data.bin");
    write(&source, &vec![7; 192 * 1024]);
    let dest = temp.path().join("archive.zip");
    let options = CreateOptions {
        sources: vec![source],
        dest,
        format: CreateFormat::Zip,
        level: CompressionLevel::Store,
        zip_method: ZipMethod::Store,
        password: None,
        split_bytes: Some(64 * 1024),
        include_hidden: true,
        exclude_junk: false,
    };
    let cancel = AtomicBool::new(false);
    let existing = temp.path().join("archive.zip.003");
    write(&existing, b"old volume");
    assert!(create_archive_noclobber(&options, &mut no_progress, &cancel).is_err());
    assert_eq!(std::fs::read(&existing).unwrap(), b"old volume");
    assert!(!temp.path().join("archive.zip.001").exists());
    std::fs::remove_file(existing).unwrap();

    let result = create_archive_noclobber(
        &options,
        &mut |update| {
            if update.current.ends_with(".001") {
                cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        },
        &cancel,
    );
    assert!(matches!(result, Err(EngineError::Cancelled)));
    assert!(!temp.path().join("archive.zip.001").exists());
    cancel.store(false, std::sync::atomic::Ordering::Relaxed);
    let result = create_archive_noclobber(&options, &mut no_progress, &cancel).unwrap();
    assert!(result.part_count > 1);
    let second = temp.path().join("archive.zip.002");
    assert_eq!(
        ArchiveFormat::detect_file(&second),
        Some(ArchiveFormat::Zip)
    );
    for part in [&result.path, &second] {
        let archive = open_archive(part, None, &mut no_progress).unwrap();
        assert_eq!(archive.display_path, result.path);
        assert!(archive.is_split);
        let entry = archive.entry_by_path("data.bin").unwrap();
        let (bytes, truncated) = read_entry_bytes(&archive, entry, 192 * 1024, None).unwrap();
        assert!(!truncated);
        assert_eq!(bytes, vec![7; 192 * 1024]);
    }

    std::fs::remove_file(&second).unwrap();
    let error = open_archive(&result.path, None, &mut no_progress)
        .err()
        .unwrap();
    assert!(error.to_string().contains("archive.zip.002"));
    std::fs::remove_file(&result.path).unwrap();
    let third = temp.path().join("archive.zip.003");
    let error = open_archive(&third, None, &mut no_progress).err().unwrap();
    assert!(error.to_string().contains("archive.zip.001"));
}

#[test]
fn zip_encrypted() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("secret.txt");
    write(&src, b"classified");
    let dest = td.path().join("secret.zip");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: Some("correct horse".into()),
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    assert!(opened.encrypted);
    let out = td.path().join("out");
    let err = extract_archive(
        &opened,
        &out,
        None,
        OverwriteMode::Overwrite,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::PasswordRequired));
    let opened = open_archive(&dest, Some("correct horse"), &mut no_progress).unwrap();
    extract_archive(
        &opened,
        &out,
        None,
        OverwriteMode::Overwrite,
        Some("correct horse"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(out.join("secret.txt")).unwrap(),
        b"classified"
    );
}

#[test]
fn sevenz_encrypted_and_split() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("big");
    std::fs::create_dir_all(&src).unwrap();
    let mut state = 0x1234_5678u32;
    let data: Vec<u8> = (0..300_000)
        .map(|_| {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            (state >> 24) as u8
        })
        .collect();
    write(&src.join("data.bin"), &data);
    let dest = td.path().join("archive.7z");
    let result = create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::SevenZ,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: Some("pw123".into()),
            split_bytes: Some(64 * 1024),
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert!(result.part_count > 1);
    assert!(result.path.to_string_lossy().ends_with(".7z.001"));
    let err = match open_archive(&result.path, None, &mut no_progress) {
        Err(e) => e,
        Ok(_) => panic!("expected password error"),
    };
    assert!(matches!(err, EngineError::PasswordRequired), "got {err:?}");
    let second = td.path().join("archive.7z.002");
    assert_eq!(
        ArchiveFormat::detect_file(&second),
        Some(ArchiveFormat::SevenZ)
    );
    let opened = open_archive(&second, Some("pw123"), &mut no_progress).unwrap();
    assert_eq!(opened.display_path, result.path);
    assert!(opened.is_split);
    assert!(!opened.encrypted || opened.entries.iter().any(|e| e.encrypted));
    let out = td.path().join("extracted");
    extract_archive(
        &opened,
        &out,
        None,
        OverwriteMode::Overwrite,
        Some("pw123"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(std::fs::read(out.join("big/data.bin")).unwrap(), data);
}

#[test]
fn tar_gz_roundtrip() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("notes");
    write(&src.join("readme.txt"), b"tar gz works");
    let dest = td.path().join("notes.tar.gz");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::TarGz,
            level: CompressionLevel::Fast,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    assert_eq!(opened.format, ArchiveFormat::TarGz);
    assert!(opened.entries.iter().any(|e| e.path == "notes/readme.txt"));
    let out = td.path().join("out");
    extract_archive(
        &opened,
        &out,
        None,
        OverwriteMode::Overwrite,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(
        std::fs::read(out.join("notes/readme.txt")).unwrap(),
        b"tar gz works"
    );
}

#[test]
fn edit_zip_rename_remove_add() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("pkg");
    write(&src.join("keep.txt"), b"keep");
    write(&src.join("old.txt"), b"old");
    let dest = td.path().join("edit.zip");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    let new_file = td.path().join("new.txt");
    write(&new_file, b"new content");
    let save = td.path().join("edited.zip");
    save_edits(
        &opened,
        &ZipEdits {
            removals: vec!["pkg/old.txt".into()],
            renames: vec![("pkg/keep.txt".into(), "pkg/renamed.txt".into())],
            add_sources: vec![new_file],
            add_prefix: "pkg".into(),
            ..Default::default()
        },
        &save,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&save, None, &mut no_progress).unwrap();
    assert!(opened.entry_by_path("pkg/old.txt").is_none());
    assert!(opened.entry_by_path("pkg/renamed.txt").is_some());
    assert!(opened.entry_by_path("pkg/new.txt").is_some());
    assert!(opened.entry_by_path("pkg").unwrap().is_dir);
    let (bytes, _) = read_entry_bytes(
        &opened,
        opened.entry_by_path("pkg/new.txt").unwrap(),
        1024,
        None,
    )
    .unwrap();
    assert_eq!(bytes, b"new content");
}

#[test]
fn zip_edit_creates_directories_and_copies_entries() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("source");
    write(&source.join("a.txt"), b"alpha");
    write(&source.join("folder/b.txt"), b"beta");
    let original = temp.path().join("original.zip");
    create_archive(
        &CreateOptions {
            sources: vec![source],
            dest: original.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&original, None, &mut no_progress).unwrap();
    let edited = temp.path().join("edited.zip");
    let result = save_edits(
        &opened,
        &ZipEdits {
            new_dirs: vec!["empty".into()],
            copies: vec![
                ("source".into(), "copied/source".into()),
                ("source/a.txt".into(), "copied/source/a.txt".into()),
                ("source/folder".into(), "copied/source/folder".into()),
                (
                    "source/folder/b.txt".into(),
                    "copied/source/folder/b.txt".into(),
                ),
            ],
            ..Default::default()
        },
        &edited,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result.created, 1);
    assert_eq!(result.copied, 4);
    let opened = open_archive(&edited, None, &mut no_progress).unwrap();
    assert!(opened.entry_by_path("empty").unwrap().is_dir);
    assert!(opened.entry_by_path("source").unwrap().is_dir);
    assert!(opened.entry_by_path("copied/source/folder/b.txt").is_some());
    let (bytes, _) = read_entry_bytes(
        &opened,
        opened.entry_by_path("copied/source/a.txt").unwrap(),
        1024,
        None,
    )
    .unwrap();
    assert_eq!(bytes, b"alpha");
    let (bytes, _) = read_entry_bytes(
        &opened,
        opened.entry_by_path("copied/source/folder/b.txt").unwrap(),
        1024,
        None,
    )
    .unwrap();
    assert_eq!(bytes, b"beta");
}

#[test]
fn replace_zip_entry_preserves_other_members_and_readback() {
    let td = tempfile::tempdir().unwrap();
    let zip_path = td.path().join("编辑.zip");
    let encoding = TextEncoding::Utf16Le;
    let original = encoding.encode("# Hello\r\n");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    let options = zip::write::SimpleFileOptions::default().unix_permissions(0o640);
    zip.set_comment("archive comment").unwrap();
    zip.add_directory("notes/", options).unwrap();
    zip.start_file("notes/指南.md", options).unwrap();
    zip.write_all(&original).unwrap();
    zip.start_file("keep.bin", options).unwrap();
    zip.write_all(b"\0\xfa\xff").unwrap();
    zip.finish().unwrap();

    let opened = open_archive(&zip_path, None, &mut no_progress).unwrap();
    let target = opened.entry_by_path("notes/指南.md").unwrap();
    let replacement = encoding.encode(&preserve_line_endings("# Hello\r\n", "# 更新\r\n\n"));
    let after = replace_entry(
        &opened,
        target,
        &original,
        &replacement,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(after.display_path, zip_path);
    let edited = after.entry_by_path(&target.path).unwrap();
    assert_eq!((edited.index, edited.mode), (target.index, target.mode));
    assert_eq!(
        read_entry_bytes(&after, edited, 1024, None).unwrap(),
        (replacement, false)
    );
    assert!(after.entry_by_path("notes").unwrap().is_dir);
    let keep = after.entry_by_path("keep.bin").unwrap();
    assert_eq!(
        read_entry_bytes(&after, keep, 1024, None).unwrap().0,
        b"\0\xfa\xff"
    );
    let zip = zip::ZipArchive::new(std::fs::File::open(&zip_path).unwrap()).unwrap();
    assert_eq!(zip.comment(), b"archive comment");
    assert_eq!(zip.len(), 3);
    match preview_entry(&after, edited, td.path(), None, 1024).unwrap() {
        PreviewPayload::Markdown {
            content,
            encoding: Some(TextEncoding::Utf16Le),
            truncated: false,
            ..
        } => {
            assert_eq!(content, "# 更新\r\n\r\n");
        }
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn replace_zip_entry_leaves_original_on_conflict_or_cancellation() {
    let td = tempfile::tempdir().unwrap();
    let zip_path = td.path().join("edit.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    zip.start_file("note.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"current text").unwrap();
    zip.finish().unwrap();
    let before = std::fs::read(&zip_path).unwrap();
    let opened = open_archive(&zip_path, None, &mut no_progress).unwrap();
    let target = opened.entry_by_path("note.txt").unwrap();
    let result = replace_entry(
        &opened,
        target,
        b"stale   text",
        b"draft",
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(EngineError::Message(_))));
    assert_eq!(std::fs::read(&zip_path).unwrap(), before);
    let cancel = AtomicBool::new(false);
    let result = replace_entry(
        &opened,
        target,
        b"current text",
        b"draft",
        None,
        &mut |_| cancel.store(true, std::sync::atomic::Ordering::Relaxed),
        &cancel,
    );
    assert!(matches!(result, Err(EngineError::Cancelled)));
    assert_eq!(std::fs::read(&zip_path).unwrap(), before);
    assert_eq!(std::fs::read_dir(td.path()).unwrap().count(), 1);
}

#[cfg(windows)]
#[test]
fn replace_zip_entry_preserves_original_when_windows_denies_replacement() {
    use std::os::windows::fs::OpenOptionsExt;

    let td = tempfile::tempdir().unwrap();
    let zip_path = td.path().join("locked.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    zip.start_file("note.txt", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.write_all(b"before").unwrap();
    zip.finish().unwrap();
    let before = std::fs::read(&zip_path).unwrap();
    let opened = open_archive(&zip_path, None, &mut no_progress).unwrap();
    let target = opened.entry_by_path("note.txt").unwrap();
    let lock = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(0x1)
        .open(&zip_path)
        .unwrap();
    let result = replace_entry(
        &opened,
        target,
        b"before",
        b"after",
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(EngineError::Io(_))));
    assert_eq!(std::fs::read(&zip_path).unwrap(), before);
    assert_eq!(std::fs::read_dir(td.path()).unwrap().count(), 1);
    drop(lock);
}

#[test]
fn preview_only_exposes_encoding_for_complete_lossless_text() {
    let td = tempfile::tempdir().unwrap();
    let zip_path = td.path().join("text.zip");
    let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
    for (name, bytes) in [
        ("empty.txt", vec![]),
        ("bom.txt", TextEncoding::Utf8Bom.encode("中")),
        ("utf16be.txt", TextEncoding::Utf16Be.encode("中")),
        ("legacy.txt", vec![0xd6, 0xd0, 0xce, 0xc4]),
        ("large.txt", vec![b'a'; 2048]),
    ] {
        zip.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(&bytes).unwrap();
    }
    zip.finish().unwrap();
    let opened = open_archive(&zip_path, None, &mut no_progress).unwrap();
    for (name, expected_encoding, expected_truncated) in [
        ("empty.txt", Some(TextEncoding::Utf8), false),
        ("bom.txt", Some(TextEncoding::Utf8Bom), false),
        ("utf16be.txt", Some(TextEncoding::Utf16Be), false),
        ("legacy.txt", None, false),
        ("large.txt", None, true),
    ] {
        let target = opened.entry_by_path(name).unwrap();
        match preview_entry(&opened, target, td.path(), None, 1024).unwrap() {
            PreviewPayload::Text {
                encoding,
                truncated,
                ..
            } => {
                assert_eq!(
                    (encoding, truncated),
                    (expected_encoding, expected_truncated),
                    "{name}"
                );
            }
            other => panic!("{name}: unexpected {other:?}"),
        }
    }
}

#[test]
fn preview_text_markdown_and_image() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("files");
    write(&src.join("note.md"), b"# Hello\n\nZipBox preview");
    let png: &[u8] = &[
        0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, b'I', b'H', b'D',
        b'R', 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1f,
        0x15, 0xc4, 0x89, 0x00, 0x00, 0x00, 0x0a, b'I', b'D', b'A', b'T', 0x78, 0x9c, 0x63, 0x00,
        0x01, 0x00, 0x00, 0x05, 0x00, 0x01, 0x0d, 0x0a, 0x2d, 0xb4, 0x00, 0x00, 0x00, 0x00, b'I',
        b'E', b'N', b'D', 0xae, 0x42, 0x60, 0x82,
    ];
    write(&src.join("pixel.png"), png);
    let dest = td.path().join("preview.zip");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    let cache = td.path().join("cache");
    let md = opened.entry_by_path("files/note.md").unwrap();
    match preview_entry(&opened, md, &cache, None, 64 * 1024).unwrap() {
        PreviewPayload::Markdown { content, .. } => assert!(content.contains("ZipBox preview")),
        other => panic!("unexpected {other:?}"),
    }
    let img = opened.entry_by_path("files/pixel.png").unwrap();
    match preview_entry(&opened, img, &cache, None, 64 * 1024).unwrap() {
        PreviewPayload::Image { path, .. } => assert!(path.exists()),
        other => panic!("unexpected {other:?}"),
    }
}

#[test]
fn rar_list_and_extract() {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/version.rar");
    let opened = open_archive(&fixture, None, &mut no_progress).unwrap();
    assert_eq!(opened.format, ArchiveFormat::Rar);
    assert!(!opened.entries.is_empty());
    let td = tempfile::tempdir().unwrap();
    extract_archive(
        &opened,
        td.path(),
        None,
        OverwriteMode::Overwrite,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let files: Vec<_> = opened.entries.iter().filter(|e| !e.is_dir).collect();
    if let Some(first) = files.first() {
        assert!(Path::new(td.path()).join(&first.path).exists());
    }
}

#[test]
fn create_tar_and_single_stream_formats_round_trip() {
    let temp = tempfile::tempdir().unwrap();
    let directory = temp.path().join("Folder");
    write(&directory.join("a.txt"), b"tar contents");
    write(&directory.join("nested/b.txt"), b"nested contents");
    for format in [
        CreateFormat::Tar,
        CreateFormat::TarBz2,
        CreateFormat::TarXz,
        CreateFormat::TarZst,
    ] {
        let dest = temp.path().join(format!("archive.{}", format.extension()));
        let options = CreateOptions {
            sources: vec![directory.clone()],
            dest: dest.clone(),
            format,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        };
        create_archive(&options, &mut no_progress, &AtomicBool::new(false)).unwrap();
        let opened = open_archive(&dest, None, &mut no_progress).unwrap();
        assert_eq!(opened.entries.iter().filter(|e| !e.is_dir).count(), 2);
        let out = temp.path().join(format!("out-{}", format.extension()));
        extract_archive(
            &opened,
            &out,
            None,
            OverwriteMode::Overwrite,
            None,
            &mut no_progress,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(out.join("Folder/a.txt")).unwrap(),
            b"tar contents"
        );
        assert_eq!(
            std::fs::read(out.join("Folder/nested/b.txt")).unwrap(),
            b"nested contents"
        );
    }

    let source = temp.path().join("note.txt");
    write(&source, b"single stream contents");
    for format in [
        CreateFormat::Gzip,
        CreateFormat::Bzip2,
        CreateFormat::Xz,
        CreateFormat::Zstd,
    ] {
        let dest = temp.path().join(format!("note.{}", format.extension()));
        let options = CreateOptions {
            sources: vec![source.clone()],
            dest: dest.clone(),
            format,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        };
        create_archive(&options, &mut no_progress, &AtomicBool::new(false)).unwrap();
        let opened = open_archive(&dest, None, &mut no_progress).unwrap();
        assert_eq!(opened.entries.len(), 1);
        let out = temp.path().join(format!("stream-{}", format.extension()));
        extract_archive(
            &opened,
            &out,
            None,
            OverwriteMode::Overwrite,
            None,
            &mut no_progress,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(
            std::fs::read(out.join("note")).unwrap(),
            b"single stream contents"
        );
    }

    let invalid = CreateOptions {
        sources: vec![directory],
        dest: temp.path().join("invalid.gz"),
        format: CreateFormat::Gzip,
        level: CompressionLevel::Normal,
        zip_method: ZipMethod::Deflate,
        password: None,
        split_bytes: None,
        include_hidden: true,
        exclude_junk: false,
    };
    assert!(create_archive(&invalid, &mut no_progress, &AtomicBool::new(false)).is_err());
}

#[test]
fn content_search_finds_text_entries() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("files");
    write(&source.join("notes.txt"), b"Alpha NEEDLE omega");
    write(&source.join("binary.bin"), &[0u8, 1, 2, 3, 4]);
    write(&source.join("empty.txt"), b"");
    for format in [CreateFormat::Zip, CreateFormat::SevenZ, CreateFormat::TarGz] {
        let dest = temp.path().join(format!("search.{}", format.extension()));
        let options = CreateOptions {
            sources: vec![source.clone()],
            dest: dest.clone(),
            format,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        };
        create_archive(&options, &mut no_progress, &AtomicBool::new(false)).unwrap();
        let opened = open_archive(&dest, None, &mut no_progress).unwrap();
        let matches = search_content(
            &opened,
            "needle",
            None,
            &mut no_progress,
            &AtomicBool::new(false),
        )
        .unwrap();
        assert_eq!(matches, vec!["files/notes.txt".to_string()], "{format:?}");
    }
}

#[test]
fn extra_formats_iso_cab_xar() {
    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let paths = [
        (fixtures.join("sample.iso"), ArchiveFormat::Iso),
        (fixtures.join("sample.cab"), ArchiveFormat::Cab),
        (fixtures.join("sample.xar"), ArchiveFormat::Xar),
    ];
    for (path, format) in &paths {
        let opened = open_archive(path, None, &mut no_progress).unwrap();
        assert_eq!(opened.format, *format);
        assert!(!opened.entries.is_empty(), "{format:?} has no entries");
        assert!(
            opened.entry_by_path("Hello.txt").is_some(),
            "{format:?} missing Hello.txt"
        );
        let hello = opened.entry_by_path("Hello.txt").unwrap();
        let (bytes, _) = read_entry_bytes(&opened, hello, 1024, None).unwrap();
        assert_eq!(bytes, b"Hello ISO\n", "{format:?} preview data mismatch");
        let td = tempfile::tempdir().unwrap();
        extract_archive(
            &opened,
            td.path(),
            None,
            OverwriteMode::Overwrite,
            None,
            &mut no_progress,
            &AtomicBool::new(false),
        )
        .unwrap();
        for entry in opened.entries.iter().filter(|e| !e.is_dir) {
            assert!(
                td.path().join(&entry.path).exists(),
                "{format:?} missing {}",
                entry.path
            );
        }
        assert_eq!(
            std::fs::read(td.path().join("Hello.txt")).unwrap(),
            b"Hello ISO\n",
            "{format:?} extracted data mismatch"
        );
    }
}

#[test]
fn content_search_handles_encrypted_zip_and_entry_limit() {
    let temp = tempfile::tempdir().unwrap();
    let secret = temp.path().join("secret.txt");
    write(&secret, b"classified needle");
    let encrypted = temp.path().join("secret.zip");
    create_archive(
        &CreateOptions {
            sources: vec![secret],
            dest: encrypted.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: Some("pw".into()),
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&encrypted, Some("pw"), &mut no_progress).unwrap();
    let err = search_content(
        &opened,
        "needle",
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::PasswordRequired), "got {err:?}");
    let err = search_content(
        &opened,
        "needle",
        Some("wrong"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::WrongPassword), "got {err:?}");
    let matches = search_content(
        &opened,
        "needle",
        Some("pw"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(matches, vec!["secret.txt".to_string()]);

    let folder = temp.path().join("sized");
    let mut large = vec![b'a'; 5 * 1024 * 1024];
    large.extend_from_slice(b"needle");
    write(&folder.join("large.txt"), &large);
    let mut huge = vec![b'b'; 8 * 1024 * 1024 + 1];
    huge.extend_from_slice(b"needle");
    write(&folder.join("huge.txt"), &huge);
    let dest = temp.path().join("sized.zip");
    create_archive(
        &CreateOptions {
            sources: vec![folder],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Store,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    let matches = search_content(
        &opened,
        "needle",
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(matches, vec!["sized/large.txt".to_string()]);
}

#[test]
fn test_archive_streams_and_detects_corruption() {
    let temp = tempfile::tempdir().unwrap();
    let content = b"ZIPBOX-VERIFY-CONTENT";
    let src = temp.path().join("payload.txt");
    write(&src, content);
    let dest = temp.path().join("verify.zip");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Store,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    let report = test_archive(&opened, None, &mut no_progress, &AtomicBool::new(false)).unwrap();
    assert_eq!(report.files, 1);
    assert_eq!(report.bytes, content.len() as u64);

    let mut bytes = std::fs::read(&dest).unwrap();
    let offset = bytes
        .windows(content.len())
        .position(|window| window == content)
        .expect("stored ZIP payload");
    bytes[offset] ^= 0xff;
    std::fs::write(&dest, bytes).unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    let err = test_archive(&opened, None, &mut no_progress, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, EngineError::Message(_)), "got {err:?}");

    let secret = temp.path().join("secret.txt");
    write(&secret, b"classified");
    let encrypted = temp.path().join("secret.zip");
    create_archive(
        &CreateOptions {
            sources: vec![secret],
            dest: encrypted.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: Some("pw".into()),
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&encrypted, Some("pw"), &mut no_progress).unwrap();
    let err = test_archive(&opened, None, &mut no_progress, &AtomicBool::new(false)).unwrap_err();
    assert!(matches!(err, EngineError::PasswordRequired), "got {err:?}");
    let err = test_archive(
        &opened,
        Some("wrong"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::WrongPassword), "got {err:?}");
    test_archive(
        &opened,
        Some("pw"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();

    let fixtures = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for name in ["sample.iso", "sample.cab", "sample.xar", "version.rar"] {
        let opened = open_archive(&fixtures.join(name), None, &mut no_progress).unwrap();
        let report =
            test_archive(&opened, None, &mut no_progress, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.files, opened.file_count(), "{name}");
    }

    let folder = temp.path().join("multi");
    write(&folder.join("a.txt"), b"verify sevenz tar stream");
    for format in [
        CreateFormat::SevenZ,
        CreateFormat::TarGz,
        CreateFormat::Gzip,
    ] {
        let dest = temp.path().join(format!("verify.{}", format.extension()));
        create_archive(
            &CreateOptions {
                sources: vec![if format.is_single_stream() {
                    folder.join("a.txt")
                } else {
                    folder.clone()
                }],
                dest: dest.clone(),
                format,
                level: CompressionLevel::Normal,
                zip_method: ZipMethod::Deflate,
                password: None,
                split_bytes: None,
                include_hidden: true,
                exclude_junk: false,
            },
            &mut no_progress,
            &AtomicBool::new(false),
        )
        .unwrap();
        let opened = open_archive(&dest, None, &mut no_progress).unwrap();
        let report =
            test_archive(&opened, None, &mut no_progress, &AtomicBool::new(false)).unwrap();
        assert_eq!(report.files, 1, "{format:?}");
    }
}

#[test]
fn edit_encrypted_zip_and_replace_entry() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("secret.txt");
    write(&src, b"classified");
    let dest = td.path().join("secret.zip");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: Some("pw".into()),
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, Some("pw"), &mut no_progress).unwrap();
    let new_file = td.path().join("added.txt");
    write(&new_file, b"added secret");
    let edited = td.path().join("edited.zip");
    let edits = ZipEdits {
        add_sources: vec![new_file],
        renames: vec![("secret.txt".into(), "renamed.txt".into())],
        ..Default::default()
    };
    let err = save_edits(
        &opened,
        &edits,
        &edited,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::PasswordRequired), "got {err:?}");
    let err = save_edits(
        &opened,
        &edits,
        &edited,
        Some("wrong"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::WrongPassword), "got {err:?}");
    save_edits(
        &opened,
        &edits,
        &edited,
        Some("pw"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let edited_opened = open_archive(&edited, Some("pw"), &mut no_progress).unwrap();
    assert!(edited_opened.encrypted);
    assert!(edited_opened.entry_by_path("secret.txt").is_none());
    for name in ["renamed.txt", "added.txt"] {
        let entry = edited_opened.entry_by_path(name).unwrap();
        assert!(entry.encrypted, "{name} should stay encrypted");
        let (bytes, _) = read_entry_bytes(&edited_opened, entry, 1024, Some("pw")).unwrap();
        assert!(!bytes.is_empty());
        let err = read_entry_bytes(&edited_opened, entry, 1024, Some("wrong")).unwrap_err();
        assert!(matches!(err, EngineError::WrongPassword), "got {err:?}");
    }

    let target = edited_opened.entry_by_path("added.txt").unwrap();
    let replacement = b"replaced secret";
    let result = replace_entry(
        &edited_opened,
        target,
        b"added secret",
        replacement,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(EngineError::PasswordRequired)));
    let result = replace_entry(
        &edited_opened,
        target,
        b"added secret",
        replacement,
        Some("wrong"),
        &mut no_progress,
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(EngineError::WrongPassword)));
    let after = replace_entry(
        &edited_opened,
        target,
        b"added secret",
        replacement,
        Some("pw"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let updated = after.entry_by_path("added.txt").unwrap();
    assert!(updated.encrypted);
    assert_eq!(
        read_entry_bytes(&after, updated, 1024, Some("pw"))
            .unwrap()
            .0,
        replacement
    );
    let renamed = after.entry_by_path("renamed.txt").unwrap();
    assert_eq!(
        read_entry_bytes(&after, renamed, 1024, Some("pw"))
            .unwrap()
            .0,
        b"classified"
    );
}

#[test]
fn edit_sevenz_rename_remove_add_and_copy() {
    let td = tempfile::tempdir().unwrap();
    let source = td.path().join("source");
    write(&source.join("a.txt"), b"alpha");
    write(&source.join("folder/b.txt"), b"beta");
    let original = td.path().join("original.7z");
    create_archive(
        &CreateOptions {
            sources: vec![source],
            dest: original.clone(),
            format: CreateFormat::SevenZ,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&original, None, &mut no_progress).unwrap();
    let added = td.path().join("new.txt");
    write(&added, b"new content");
    let edited = td.path().join("edited.7z");
    let result = save_edits(
        &opened,
        &ZipEdits {
            removals: vec!["source/folder/b.txt".into()],
            renames: vec![("source/a.txt".into(), "source/renamed.txt".into())],
            add_sources: vec![added],
            add_prefix: "source".into(),
            new_dirs: vec!["empty".into()],
            copies: vec![("source/a.txt".into(), "copied/a.txt".into())],
        },
        &edited,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result.added, 1);
    assert_eq!(result.removed, 1);
    assert_eq!(result.renamed, 1);
    assert_eq!(result.created, 1);
    assert_eq!(result.copied, 1);
    let opened = open_archive(&edited, None, &mut no_progress).unwrap();
    assert!(opened.entry_by_path("source/folder/b.txt").is_none());
    assert!(opened.entry_by_path("source/renamed.txt").is_some());
    assert!(opened.entry_by_path("source/new.txt").is_some());
    assert!(opened.entry_by_path("empty").unwrap().is_dir);
    assert!(opened.entry_by_path("copied/a.txt").is_some());
    for (name, expected) in [
        ("source/renamed.txt", b"alpha".as_slice()),
        ("copied/a.txt", b"alpha".as_slice()),
        ("source/new.txt", b"new content".as_slice()),
    ] {
        let entry = opened.entry_by_path(name).unwrap();
        let (bytes, _) = read_entry_bytes(&opened, entry, 1024, None).unwrap();
        assert_eq!(bytes, expected, "{name}");
    }
}

#[test]
fn edit_encrypted_sevenz_and_replace_entry() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("secret");
    write(&src.join("note.txt"), b"classified");
    let original = td.path().join("secret.7z");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: original.clone(),
            format: CreateFormat::SevenZ,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: Some("pw".into()),
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&original, Some("pw"), &mut no_progress).unwrap();
    assert!(opened.encrypted);
    let added = td.path().join("added.txt");
    write(&added, b"new secret");
    let edited = td.path().join("edited.7z");
    let edits = ZipEdits {
        add_sources: vec![added],
        add_prefix: "secret".into(),
        renames: vec![("secret/note.txt".into(), "secret/renamed.txt".into())],
        ..Default::default()
    };
    let err = save_edits(
        &opened,
        &edits,
        &edited,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::PasswordRequired), "got {err:?}");
    let err = save_edits(
        &opened,
        &edits,
        &edited,
        Some("wrong"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::WrongPassword), "got {err:?}");
    save_edits(
        &opened,
        &edits,
        &edited,
        Some("pw"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&edited, Some("pw"), &mut no_progress).unwrap();
    assert!(opened.encrypted);
    assert!(opened.entry_by_path("secret/note.txt").is_none());
    for (name, expected) in [
        ("secret/renamed.txt", b"classified".as_slice()),
        ("secret/added.txt", b"new secret".as_slice()),
    ] {
        let entry = opened.entry_by_path(name).unwrap();
        let (bytes, _) = read_entry_bytes(&opened, entry, 1024, Some("pw")).unwrap();
        assert_eq!(bytes, expected, "{name}");
    }
    let target = opened.entry_by_path("secret/added.txt").unwrap();
    let replacement = b"updated secret";
    let result = replace_entry(
        &opened,
        target,
        b"new secret",
        replacement,
        None,
        &mut no_progress,
        &AtomicBool::new(false),
    );
    assert!(matches!(result, Err(EngineError::PasswordRequired)));
    let after = replace_entry(
        &opened,
        target,
        b"new secret",
        replacement,
        Some("pw"),
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let updated = after.entry_by_path("secret/added.txt").unwrap();
    assert_eq!(
        read_entry_bytes(&after, updated, 1024, Some("pw"))
            .unwrap()
            .0,
        replacement
    );
    let kept = after.entry_by_path("secret/renamed.txt").unwrap();
    assert_eq!(
        read_entry_bytes(&after, kept, 1024, Some("pw")).unwrap().0,
        b"classified"
    );
}

#[test]
fn convert_archive_reexports_entries_and_validates_destination() {
    let td = tempfile::tempdir().unwrap();
    let src = td.path().join("docs");
    write(&src.join("readme.md"), b"# Title");
    write(&src.join("sub/data.txt"), b"payload");
    let zip = td.path().join("source.zip");
    create_archive(
        &CreateOptions {
            sources: vec![src],
            dest: zip.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&zip, None, &mut no_progress).unwrap();
    let target = td.path().join("converted.7z");
    let options = ConvertOptions {
        dest: target.clone(),
        format: CreateFormat::SevenZ,
        level: CompressionLevel::Normal,
        zip_method: ZipMethod::Deflate,
        password: Some("pw".into()),
        split_bytes: None,
        overwrite: false,
    };
    let result = convert_archive(
        &opened,
        None,
        &options,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(result.files, 2);
    let err = convert_archive(
        &opened,
        None,
        &options,
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::Message(_)), "got {err:?}");
    let converted = open_archive(&target, Some("pw"), &mut no_progress).unwrap();
    for (name, expected) in [
        ("docs/readme.md", b"# Title".as_slice()),
        ("docs/sub/data.txt", b"payload".as_slice()),
    ] {
        let entry = converted.entry_by_path(name).unwrap();
        let (bytes, _) = read_entry_bytes(&converted, entry, 1024, Some("pw")).unwrap();
        assert_eq!(bytes, expected, "{name}");
    }

    let tar_gz = td.path().join("converted.tar.gz");
    convert_archive(
        &opened,
        None,
        &ConvertOptions {
            dest: tar_gz.clone(),
            format: CreateFormat::TarGz,
            level: CompressionLevel::Fast,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            overwrite: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let converted = open_archive(&tar_gz, None, &mut no_progress).unwrap();
    let entry = converted.entry_by_path("docs/sub/data.txt").unwrap();
    assert_eq!(
        read_entry_bytes(&converted, entry, 1024, None).unwrap().0,
        b"payload"
    );

    let bad_gz = td.path().join("bad.gz");
    let err = convert_archive(
        &opened,
        None,
        &ConvertOptions {
            dest: bad_gz,
            format: CreateFormat::Gzip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            overwrite: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap_err();
    assert!(matches!(err, EngineError::Message(_)), "got {err:?}");
}

#[test]
fn preview_reports_media_info_cards() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("media");
    let mut wav = Vec::new();
    wav.extend_from_slice(b"RIFF");
    wav.extend_from_slice(&40u32.to_le_bytes());
    wav.extend_from_slice(b"WAVEfmt ");
    wav.extend_from_slice(&16u32.to_le_bytes());
    wav.extend_from_slice(&1u16.to_le_bytes());
    wav.extend_from_slice(&2u16.to_le_bytes());
    wav.extend_from_slice(&44100u32.to_le_bytes());
    wav.extend_from_slice(&176400u32.to_le_bytes());
    wav.extend_from_slice(&4u16.to_le_bytes());
    wav.extend_from_slice(&16u16.to_le_bytes());
    wav.extend_from_slice(b"data");
    wav.extend_from_slice(&0u32.to_le_bytes());
    write(&source.join("doc.pdf"), b"%PDF-1.7\nbody");
    write(&source.join("sound.wav"), &wav);
    write(&source.join("clip.mp4"), b"\x00\x00\x00\x18ftypmp42");
    write(&source.join("font.ttf"), b"\x00\x01\x00\x00");
    let dest = temp.path().join("media.zip");
    create_archive(
        &CreateOptions {
            sources: vec![source],
            dest: dest.clone(),
            format: CreateFormat::Zip,
            level: CompressionLevel::Normal,
            zip_method: ZipMethod::Deflate,
            password: None,
            split_bytes: None,
            include_hidden: true,
            exclude_junk: false,
        },
        &mut no_progress,
        &AtomicBool::new(false),
    )
    .unwrap();
    let opened = open_archive(&dest, None, &mut no_progress).unwrap();
    let cache = temp.path().join("cache");
    let pdf = opened.entry_by_path("media/doc.pdf").unwrap();
    match preview_entry(&opened, pdf, &cache, None, 1024).unwrap() {
        PreviewPayload::Info(info) => {
            assert_eq!(info.kind, InfoKind::Pdf);
            assert!(
                info.details
                    .iter()
                    .any(|(field, value)| *field == InfoField::Version && value == "PDF 1.7")
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    let wav_entry = opened.entry_by_path("media/sound.wav").unwrap();
    match preview_entry(&opened, wav_entry, &cache, None, 1024).unwrap() {
        PreviewPayload::Info(info) => {
            assert_eq!(info.kind, InfoKind::Audio);
            assert!(
                info.details
                    .iter()
                    .any(|(field, value)| *field == InfoField::SampleRate && value == "44100 Hz")
            );
            assert!(
                info.details
                    .iter()
                    .any(|(field, value)| *field == InfoField::Channels && value == "2")
            );
            assert!(
                info.details
                    .iter()
                    .any(|(field, value)| *field == InfoField::BitDepth && value == "16 bit")
            );
        }
        other => panic!("unexpected {other:?}"),
    }
    for (name, kind) in [
        ("media/clip.mp4", InfoKind::Video),
        ("media/font.ttf", InfoKind::Font),
    ] {
        let entry = opened.entry_by_path(name).unwrap();
        match preview_entry(&opened, entry, &cache, None, 1024).unwrap() {
            PreviewPayload::Info(info) => assert_eq!(info.kind, kind),
            other => panic!("unexpected {other:?}"),
        }
    }
}
