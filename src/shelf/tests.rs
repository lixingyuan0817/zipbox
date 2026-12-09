use super::*;
use crate::engine::{
    self, CompressionLevel, CreateFormat, CreateOptions, OverwriteMode, ZipMethod,
};
use std::io::Write;

fn write(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
}

fn import_external(shelf: &mut Shelf, source: &Path, parent: Option<u64>) {
    let staging = tempfile::tempdir_in(shelf.root.parent().unwrap()).unwrap();
    let cancel = AtomicBool::new(false);
    let paths = copy_external(
        &[source.to_path_buf()],
        staging.path(),
        &mut |_| {},
        &cancel,
    )
    .unwrap();
    let target = shelf.folder_path(parent).unwrap();
    shelf.attach(
        parent,
        install_staged(paths, &target, "external", &cancel).unwrap(),
    );
}

#[test]
fn nested_shelf_edits_preserve_the_external_source() {
    let temp = tempfile::tempdir().unwrap();
    let source = temp.path().join("original");
    write(&source.join("nested/note.txt"), b"original contents");
    fs::create_dir_all(source.join("empty")).unwrap();
    let cache = tempfile::tempdir().unwrap();
    let mut shelf = Shelf::new(cache.path().join("shelf"));
    let workspace = shelf.create_folder(None, "workspace").unwrap();
    import_external(&mut shelf, &source, Some(workspace));
    let rows = shelf.visible_rows();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].expanded);
    assert!(!rows[1].expanded);
    let imported = rows[1].id;
    shelf.set_expanded(imported, true);
    let nested = shelf
        .visible_rows()
        .iter()
        .find(|row| row.name == "nested")
        .unwrap()
        .id;
    shelf.set_expanded(nested, true);
    let note = shelf
        .visible_rows()
        .iter()
        .find(|row| row.name == "note.txt")
        .unwrap()
        .id;
    assert!(!shelf.can_move(imported, Some(nested)));
    assert!(shelf.move_item(imported, Some(nested)).is_err());
    let dest = shelf.create_folder(Some(workspace), "target").unwrap();
    shelf.move_item(note, Some(dest)).unwrap();
    shelf.rename(dest, "assembled").unwrap();
    let staged_note = shelf.get(note).unwrap().path.clone();
    assert!(staged_note.ends_with("workspace/assembled/note.txt"));
    assert_eq!(fs::read(&staged_note).unwrap(), b"original contents");
    drop(shelf.remove(note).unwrap());
    assert!(!staged_note.exists());
    drop(shelf.remove(imported).unwrap());
    assert_eq!(
        fs::read(source.join("nested/note.txt")).unwrap(),
        b"original contents"
    );
    assert!(source.join("empty").is_dir());
    drop(shelf.clear().unwrap());
    assert!(shelf.is_empty());
    assert!(!shelf.root.exists());
    assert!(shelf.create_folder(None, "again").is_ok());
}

#[test]
fn collisions_and_invalid_names_do_not_overwrite_shelf_entries() {
    let cache = tempfile::tempdir().unwrap();
    let source = cache.path().join("report.txt");
    write(&source, b"report");
    let mut shelf = Shelf::new(cache.path().join("shelf"));
    import_external(&mut shelf, &source, None);
    import_external(&mut shelf, &source, None);
    assert!(shelf.root.join("report.txt").is_file());
    assert!(shelf.root.join("report (2).txt").is_file());
    let first = shelf
        .visible_rows()
        .into_iter()
        .find(|row| row.name == "report.txt")
        .unwrap()
        .id;
    assert!(shelf.rename(first, "report (2).txt").is_err());
    assert!(shelf.create_folder(None, "../outside").is_err());
    assert!(shelf.create_folder(None, "a/b").is_err());
    assert!(shelf.create_folder(None, "CON").is_err());
    let folder = shelf.create_folder(None, "folder").unwrap();
    import_external(&mut shelf, &source, Some(folder));
    shelf.move_item(first, Some(folder)).unwrap();
    assert!(shelf.root.join("folder/report (2).txt").is_file());
    assert!(shelf.root.join("folder/report.txt").is_file());
    assert_eq!(fs::read(&source).unwrap(), b"report");
}

#[test]
fn implicit_archive_folder_and_empty_folders_survive_repacking() {
    let temp = tempfile::tempdir().unwrap();
    let archive_path = temp.path().join("source.zip");
    let mut zip = zip::ZipWriter::new(fs::File::create(&archive_path).unwrap());
    zip.start_file(
        "project/nested/a.txt",
        zip::write::SimpleFileOptions::default(),
    )
    .unwrap();
    zip.write_all(b"archive content").unwrap();
    zip.add_directory("project/empty/", zip::write::SimpleFileOptions::default())
        .unwrap();
    zip.finish().unwrap();
    let opened = engine::open_archive(&archive_path, None, &mut |_| {}).unwrap();
    assert!(opened.entry_by_path("project").is_none());
    let paths = archive_selection(
        &opened,
        vec![
            "project".into(),
            "project/nested/a.txt".into(),
            "missing".into(),
        ],
    );
    assert_eq!(paths, ["project"]);
    let cancel = AtomicBool::new(false);
    let cache = tempfile::tempdir().unwrap();
    let staging = tempfile::tempdir_in(cache.path()).unwrap();
    engine::extract_archive(
        &opened,
        staging.path(),
        Some(&paths),
        OverwriteMode::Overwrite,
        None,
        &mut |_| {},
        &cancel,
    )
    .unwrap();
    let mut shelf = Shelf::new(cache.path().join("shelf"));
    let items = install_staged(
        vec![staging.path().join("project")],
        &shelf.root,
        "archive",
        &cancel,
    )
    .unwrap();
    shelf.attach(None, items);
    drop(opened);
    fs::remove_file(archive_path).unwrap();
    let project = shelf.roots()[0].id;
    shelf.rename(project, "assembled").unwrap();
    shelf.create_folder(Some(project), "manual-child").unwrap();
    shelf.create_folder(None, "empty-root").unwrap();
    let exported = temp.path().join("export");
    for item in shelf.roots() {
        copy_recursive(&item.path, &exported.join(&item.name), &mut |_| {}, &cancel).unwrap();
    }
    assert_eq!(
        fs::read(exported.join("assembled/nested/a.txt")).unwrap(),
        b"archive content"
    );
    assert!(exported.join("assembled/manual-child").is_dir());
    assert!(exported.join("empty-root").is_dir());
    for format in [CreateFormat::Zip, CreateFormat::SevenZ, CreateFormat::TarGz] {
        let dest = temp
            .path()
            .join(format!("assembled.{}", format.extension()));
        engine::create_archive(
            &CreateOptions {
                sources: shelf.roots().iter().map(|item| item.path.clone()).collect(),
                dest: dest.clone(),
                format,
                level: CompressionLevel::Fast,
                zip_method: ZipMethod::Deflate,
                password: None,
                split_bytes: None,
                include_hidden: true,
                exclude_junk: false,
            },
            &mut |_| {},
            &cancel,
        )
        .unwrap();
        let result = engine::open_archive(&dest, None, &mut |_| {}).unwrap();
        for path in ["assembled/empty", "assembled/manual-child", "empty-root"] {
            assert!(
                result.entry_by_path(path).is_some_and(|entry| entry.is_dir),
                "{format:?}: {path}"
            );
        }
        assert!(result.entry_by_path("assembled/nested/a.txt").is_some());
    }
}

#[test]
fn failed_or_cancelled_import_does_not_leave_visible_or_hidden_entries() {
    let temp = tempfile::tempdir().unwrap();
    let staging = tempfile::tempdir_in(temp.path()).unwrap();
    let target = temp.path().join("shelf");
    let valid = staging.path().join("valid.txt");
    write(&valid, b"data");
    let cancel = AtomicBool::new(false);
    assert!(
        install_staged(
            vec![valid, staging.path().join("missing")],
            &target,
            "archive",
            &cancel
        )
        .is_err()
    );
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    let other = staging.path().join("other.txt");
    write(&other, b"data");
    cancel.store(true, Ordering::Relaxed);
    assert!(matches!(
        install_staged(vec![other], &target, "archive", &cancel),
        Err(EngineError::Cancelled)
    ));
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
}
