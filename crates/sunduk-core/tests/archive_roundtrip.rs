use sunduk_core::{
    ArchiveFormat, CancelToken, CompressionLevel, CreateOptions, ExtractOptions, ExtractTarget,
    PreviewContent, ProgressTracker, SundukError, UpdateOptions, create_archive, extract_archive,
    list_archive, preview_entry, test_archive, update_archive,
};
use std::fs;
use std::io::Write;
use tempfile::TempDir;

fn seed_sample_tree(root: &std::path::Path) -> Vec<std::path::PathBuf> {
    let sub = root.join("project").join("src");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("main.rs"), "fn main() {\n    println!(\"hello sunduk\");\n}\n").unwrap();
    fs::write(
        root.join("project").join("config.json"),
        "{\"name\":\"sunduk\",\"threads\":4}\n",
    )
    .unwrap();
    // Create a compressible ~128 KB payload
    let large = "Sunduk multi-threaded compression benchmark line.\n".repeat(2500);
    fs::write(root.join("project").join("log.txt"), large).unwrap();
    vec![root.join("project")]
}

#[test]
fn zip_roundtrip_and_preview() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let archive_path = tmp.path().join("bundle.zip");

    let tracker = ProgressTracker::noop("create");
    let cancel = CancelToken::new();
    let summary = create_archive(
        &CreateOptions {
            inputs,
            output_path: archive_path.clone(),
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Normal,
            password: None,
            threads: 4,
        },
        &tracker,
        &cancel,
    )
    .unwrap();
    assert_eq!(summary.files_processed, 3);

    let listing = list_archive(&archive_path, None).unwrap();
    assert_eq!(listing.format, ArchiveFormat::Zip);
    assert_eq!(listing.entry_count, 3);

    let preview = preview_entry(&archive_path, "project/src/main.rs", None).unwrap();
    match preview {
        PreviewContent::Text { text, language, .. } => {
            assert_eq!(language, "rust");
            assert!(text.contains("hello sunduk"));
        }
        other => panic!("expected text preview, got {other:?}"),
    }

    let out_dir = tmp.path().join("extracted");
    let ex_summary = extract_archive(
        &ExtractOptions {
            archive_path: archive_path.clone(),
            target: ExtractTarget::Custom(out_dir.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        4,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(ex_summary.files_processed, 3);
    assert!(out_dir.join("project/src/main.rs").exists());

    let test_res = test_archive(&archive_path, None, &ProgressTracker::noop("test"), &cancel).unwrap();
    assert!(test_res.ok);
    assert_eq!(test_res.files_tested, 3);
}

#[test]
fn zip_aes256_password_protection() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let archive_path = tmp.path().join("secret.zip");
    let cancel = CancelToken::new();

    create_archive(
        &CreateOptions {
            inputs,
            output_path: archive_path.clone(),
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Fast,
            password: Some("hunter2-aes256".to_owned()),
            threads: 2,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();

    let out_bad = tmp.path().join("bad");
    let err = extract_archive(
        &ExtractOptions {
            archive_path: archive_path.clone(),
            target: ExtractTarget::Custom(out_bad),
            password: Some("wrong-pw".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap_err();
    assert!(matches!(
        err,
        SundukError::InvalidPassword | SundukError::PasswordRequired
    ));

    let out_ok = tmp.path().join("ok");
    let ok = extract_archive(
        &ExtractOptions {
            archive_path,
            target: ExtractTarget::Custom(out_ok.clone()),
            password: Some("hunter2-aes256".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert_eq!(ok.files_processed, 3);
    assert!(out_ok.join("project/config.json").exists());
}

#[test]
fn sevenz_encrypted_and_targz_and_zst_roundtrips() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let cancel = CancelToken::new();

    // 7z with AES-256
    let sz_path = tmp.path().join("pack.7z");
    create_archive(
        &CreateOptions {
            inputs: inputs.clone(),
            output_path: sz_path.clone(),
            format: ArchiveFormat::SevenZ,
            level: CompressionLevel::Normal,
            password: Some("7z-secret".to_owned()),
            threads: 0,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();

    let sz_out = tmp.path().join("sz_out");
    extract_archive(
        &ExtractOptions {
            archive_path: sz_path,
            target: ExtractTarget::Custom(sz_out.clone()),
            password: Some("7z-secret".to_owned()),
            selected_entries: vec![],
            overwrite: true,
        },
        0,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert!(sz_out.join("project/src/main.rs").exists());

    // .tar.gz
    let tgz_path = tmp.path().join("pack.tar.gz");
    create_archive(
        &CreateOptions {
            inputs,
            output_path: tgz_path.clone(),
            format: ArchiveFormat::TarGz,
            level: CompressionLevel::Maximum,
            password: None,
            threads: 0,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    let tgz_out = tmp.path().join("tgz_out");
    extract_archive(
        &ExtractOptions {
            archive_path: tgz_path,
            target: ExtractTarget::Custom(tgz_out.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        0,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert!(tgz_out.join("project/log.txt").exists());

    // Single-file .zst
    let single_src = tmp.path().join("single.txt");
    fs::write(&single_src, "zstd frame content".repeat(200)).unwrap();
    let zst_path = tmp.path().join("single.txt.zst");
    create_archive(
        &CreateOptions {
            inputs: vec![single_src],
            output_path: zst_path.clone(),
            format: ArchiveFormat::Zst,
            level: CompressionLevel::Fast,
            password: None,
            threads: 2,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    )
    .unwrap();
    let zst_out = tmp.path().join("zst_out");
    extract_archive(
        &ExtractOptions {
            archive_path: zst_path,
            target: ExtractTarget::Custom(zst_out.clone()),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    )
    .unwrap();
    assert!(zst_out.join("single.txt").exists());
}

#[test]
fn blocks_zip_slip_malicious_archive() {
    let tmp = TempDir::new().unwrap();
    let evil_zip = tmp.path().join("evil.zip");
    {
        let file = fs::File::create(&evil_zip).unwrap();
        let mut zw = zip::ZipWriter::new(file);
        zw.start_file("../escaped.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zw.write_all(b"pwned").unwrap();
        zw.finish().unwrap();
    }

    let dest = tmp.path().join("sandbox");
    let cancel = CancelToken::new();
    let res = extract_archive(
        &ExtractOptions {
            archive_path: evil_zip,
            target: ExtractTarget::Custom(dest),
            password: None,
            selected_entries: vec![],
            overwrite: true,
        },
        2,
        &ProgressTracker::noop("extract"),
        &cancel,
    );

    assert!(matches!(res, Err(SundukError::UnsafePath { .. })));
    assert!(!tmp.path().join("escaped.txt").exists());
}

#[test]
fn cooperative_cancel_aborts_cleanly() {
    let tmp = TempDir::new().unwrap();
    let inputs = seed_sample_tree(tmp.path());
    let archive_path = tmp.path().join("cancel.zip");
    let cancel = CancelToken::new();
    cancel.cancel();

    let res = create_archive(
        &CreateOptions {
            inputs,
            output_path: archive_path,
            format: ArchiveFormat::Zip,
            level: CompressionLevel::Normal,
            password: None,
            threads: 2,
        },
        &ProgressTracker::noop("create"),
        &cancel,
    );
    assert!(matches!(res, Err(SundukError::Cancelled)));
}

#[test]
fn cancel_while_running_is_reported_as_cancelled() {
    let tmp = TempDir::new().unwrap();
    let input = tmp.path().join("data.bin");
    fs::write(&input, vec![7u8; 256 * 1024]).unwrap();

    for format in [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZ,
        ArchiveFormat::Tar,
        ArchiveFormat::TarGz,
        ArchiveFormat::TarZst,
        ArchiveFormat::Gz,
        ArchiveFormat::Zst,
    ] {
        let cancel = CancelToken::new();
        let trigger = cancel.clone();
        // Cancels once the only file has been started, so nothing but its reader can notice.
        let tracker = ProgressTracker::new("create", 0, 0, move |ev| {
            if !ev.current_file.is_empty() {
                trigger.cancel();
            }
        });
        // Progress is reported at most every 60 ms, counted from the creation of the tracker.
        std::thread::sleep(std::time::Duration::from_millis(80));
        let res = create_archive(
            &CreateOptions {
                inputs: vec![input.clone()],
                output_path: tmp.path().join(format!("out.{}", format.extension())),
                format,
                level: CompressionLevel::Normal,
                password: None,
                threads: 2,
            },
            &tracker,
            &cancel,
        );
        assert!(matches!(res, Err(SundukError::Cancelled)), "{format:?}: {res:?}");
    }
}

#[test]
fn pause_resume_and_eta_snapshot_work() {
    let cancel = CancelToken::new();
    let tracker = ProgressTracker::new("extract", 2, 1024 * 1024 * 10, |_| {});
    tracker.inc_bytes(1024 * 1024 * 2);
    let snap_active = tracker.snapshot();
    assert!(!snap_active.paused);

    cancel.pause();
    tracker.set_paused(true);
    assert!(cancel.is_paused());
    assert!(tracker.snapshot().paused);

    let c2 = cancel.clone();
    let h = std::thread::spawn(move || c2.wait_if_paused());
    std::thread::sleep(std::time::Duration::from_millis(60));
    cancel.resume();
    tracker.set_paused(false);
    assert!(h.join().unwrap().is_ok());
    assert!(!tracker.snapshot().paused);
}

fn create(
    inputs: &[std::path::PathBuf],
    output: &std::path::Path,
    format: ArchiveFormat,
    level: CompressionLevel,
    password: Option<&str>,
) {
    create_archive(
        &CreateOptions {
            inputs: inputs.to_vec(),
            output_path: output.to_path_buf(),
            format,
            level,
            password: password.map(str::to_owned),
            threads: 4,
        },
        &ProgressTracker::noop("create"),
        &CancelToken::new(),
    )
    .unwrap();
}

fn extract(
    archive: &std::path::Path,
    dest: &std::path::Path,
    password: Option<&str>,
    selected: &[&str],
    overwrite: bool,
) -> Result<sunduk_core::OperationSummary, SundukError> {
    extract_archive(
        &ExtractOptions {
            archive_path: archive.to_path_buf(),
            target: ExtractTarget::Custom(dest.to_path_buf()),
            password: password.map(str::to_owned),
            selected_entries: selected.iter().map(|s| (*s).to_owned()).collect(),
            overwrite,
        },
        4,
        &ProgressTracker::noop("extract"),
        &CancelToken::new(),
    )
}

/// Every file and folder below `root`, with its content.
fn snapshot(root: &std::path::Path) -> std::collections::BTreeMap<String, Option<Vec<u8>>> {
    fn walk(
        dir: &std::path::Path,
        prefix: &str,
        out: &mut std::collections::BTreeMap<String, Option<Vec<u8>>>,
    ) {
        for entry in fs::read_dir(dir).unwrap() {
            let entry = entry.unwrap();
            let name = format!("{prefix}{}", entry.file_name().to_string_lossy());
            if entry.file_type().unwrap().is_dir() {
                walk(&entry.path(), &format!("{name}/"), out);
                out.insert(name, None);
            } else {
                out.insert(name, Some(fs::read(entry.path()).unwrap()));
            }
        }
    }
    let mut out = std::collections::BTreeMap::new();
    walk(root, "", &mut out);
    out
}

/// A tree that reaches the special cases: many small files, one that is packed in chunks, data
/// that cannot shrink, empty files and folders, and names outside ASCII.
fn seed_mixed_tree(root: &std::path::Path) -> std::path::PathBuf {
    let base = root.join("дерево");
    fs::create_dir_all(base.join("empty folder")).unwrap();
    for i in 0..150 {
        let dir = base.join(format!("d{}", i % 7));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join(format!("файл {i}.txt")), format!("line {i}\n").repeat(i * 20)).unwrap();
    }
    let mut seed = 99u64;
    let noise: Vec<u8> = (0..3_000_000)
        .map(|_| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 24) as u8
        })
        .collect();
    let mut large = "A line of a large log file, with some repetition in it.\n".repeat(150_000).into_bytes();
    large.extend_from_slice(&noise[..1_000_000]);
    assert!(large.len() > 8 * 1024 * 1024);
    fs::write(base.join("large.log"), large).unwrap();
    fs::write(base.join("noise.bin"), noise).unwrap();
    fs::write(base.join("empty.dat"), "").unwrap();
    base
}

#[test]
fn mixed_tree_survives_every_format() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let input = seed_mixed_tree(&src);
    let expected = snapshot(&src);

    for (format, password) in [
        (ArchiveFormat::Zip, None),
        (ArchiveFormat::Zip, Some("пароль 1")),
        (ArchiveFormat::SevenZ, None),
        (ArchiveFormat::SevenZ, Some("пароль 1")),
        (ArchiveFormat::Tar, None),
        (ArchiveFormat::TarGz, None),
        (ArchiveFormat::TarZst, None),
    ] {
        for level in [CompressionLevel::Store, CompressionLevel::Fast, CompressionLevel::Normal] {
            let name = format!("{format:?} {level:?} {password:?}");
            let archive = tmp.path().join(format!("a.{}", format.extension()));
            create(std::slice::from_ref(&input), &archive, format, level, password);

            let listing = list_archive(&archive, None).unwrap();
            assert_eq!(listing.entry_count, 153, "{name}");
            assert_eq!(listing.has_encrypted_entries, password.is_some(), "{name}");
            let tested =
                test_archive(&archive, password, &ProgressTracker::noop("test"), &CancelToken::new())
                    .unwrap();
            assert_eq!(tested.files_tested, 153, "{name}");

            let out = tmp.path().join("out");
            extract(&archive, &out, password, &[], false).unwrap();
            assert!(snapshot(&out) == expected, "{name}");
            // The files are there now, and must not be replaced without permission.
            let again = extract(&archive, &out, password, &[], false);
            assert!(matches!(again, Err(SundukError::AlreadyExists(_))), "{name}: {again:?}");
            extract(&archive, &out, password, &[], true).unwrap();
            assert!(snapshot(&out) == expected, "{name}");
            fs::remove_dir_all(&out).unwrap();

            if password.is_some() {
                let missing = extract(&archive, &out, None, &[], true);
                assert!(matches!(missing, Err(SundukError::PasswordRequired)), "{missing:?}");
                let wrong = extract(&archive, &out, Some("nope"), &[], true);
                assert!(matches!(wrong, Err(SundukError::InvalidPassword)), "{wrong:?}");
                assert!(!out.exists(), "{name} left empty folders behind");
            }
        }
    }
}

#[test]
fn selection_extracts_only_what_was_picked() {
    let tmp = TempDir::new().unwrap();
    let input = seed_mixed_tree(&tmp.path().join("src"));
    for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ, ArchiveFormat::TarGz] {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        create(std::slice::from_ref(&input), &archive, format, CompressionLevel::Fast, None);
        let out = tmp.path().join("out");
        let summary =
            extract(&archive, &out, None, &["дерево/d1", "дерево/d2/файл 9.txt"], false).unwrap();
        assert_eq!(summary.files_processed, 23, "{format:?}");
        let files = snapshot(&out);
        assert_eq!(files.values().flatten().count(), 23, "{format:?}");
        assert!(files.keys().all(|name| !name.contains("d3")), "{format:?}");
        fs::remove_dir_all(&out).unwrap();
    }
}

#[test]
fn sevenz_level_changes_the_size() {
    let tmp = TempDir::new().unwrap();
    let input = seed_mixed_tree(&tmp.path().join("src"));
    let size = |level| {
        let archive = tmp.path().join("a.7z");
        create(std::slice::from_ref(&input), &archive, ArchiveFormat::SevenZ, level, None);
        fs::metadata(&archive).unwrap().len()
    };
    let store = size(CompressionLevel::Store);
    let fast = size(CompressionLevel::Fast);
    let maximum = size(CompressionLevel::Maximum);
    assert!(maximum < fast && fast < store / 2, "{maximum} {fast} {store}");
}

#[test]
fn gzip_files_with_several_members_are_read_to_the_end() {
    let tmp = TempDir::new().unwrap();
    let archive = tmp.path().join("joined.txt.gz");
    let mut file = fs::File::create(&archive).unwrap();
    for part in ["first ", "second"] {
        let mut gz = flate2::write::GzEncoder::new(&mut file, flate2::Compression::default());
        gz.write_all(part.as_bytes()).unwrap();
        gz.finish().unwrap();
    }
    drop(file);
    let out = tmp.path().join("out");
    extract(&archive, &out, None, &[], false).unwrap();
    assert_eq!(fs::read_to_string(out.join("joined.txt")).unwrap(), "first second");
}

#[test]
fn damaged_archives_are_reported() {
    let tmp = TempDir::new().unwrap();
    let input = seed_mixed_tree(&tmp.path().join("src"));
    for format in [
        ArchiveFormat::Zip,
        ArchiveFormat::SevenZ,
        ArchiveFormat::TarGz,
        ArchiveFormat::TarZst,
    ] {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        create(std::slice::from_ref(&input), &archive, format, CompressionLevel::Fast, None);
        let mut bytes = fs::read(&archive).unwrap();
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0x55;
        fs::write(&archive, bytes).unwrap();
        let result =
            test_archive(&archive, None, &ProgressTracker::noop("test"), &CancelToken::new());
        assert!(result.is_err(), "{format:?}");
    }
}

#[test]
fn a_failed_run_leaves_no_archive_behind() {
    let tmp = TempDir::new().unwrap();
    let input = seed_mixed_tree(&tmp.path().join("src"));
    // Without sharing, nobody else can read this file.
    use std::os::windows::fs::OpenOptionsExt;
    let _locked =
        fs::OpenOptions::new().read(true).share_mode(0).open(input.join("d1/файл 1.txt")).unwrap();
    for format in [ArchiveFormat::Zip, ArchiveFormat::SevenZ, ArchiveFormat::TarGz] {
        let archive = tmp.path().join(format!("a.{}", format.extension()));
        let result = create_archive(
            &CreateOptions {
                inputs: vec![input.clone()],
                output_path: archive.clone(),
                format,
                level: CompressionLevel::Fast,
                password: None,
                threads: 4,
            },
            &ProgressTracker::noop("create"),
            &CancelToken::new(),
        );
        assert!(result.is_err(), "{format:?}");
        assert!(!archive.exists(), "{format:?}");
    }
}

#[test]
fn rar_archives_are_read() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    for (name, password) in [("plain.rar", None), ("solid.rar", None), ("locked.rar", Some("secret"))] {
        let archive = fixtures.join(name);
        let listing = list_archive(&archive, password).unwrap();
        assert_eq!((listing.entry_count, listing.folder_count), (3, 1), "{name}");
        assert!(listing.entries.iter().all(|e| e.is_dir || e.compressed_size.is_some()));

        let tmp = TempDir::new().unwrap();
        extract(&archive, tmp.path(), password, &[], false).unwrap();
        let read = |path: &str| fs::read_to_string(tmp.path().join(path)).unwrap();
        assert_eq!(read("rar/one.txt"), "first file\n");
        assert_eq!(read("rar/два.txt"), "second file\n");
        assert_eq!(read("rar/long.txt"), "repeat ".repeat(500));

        let picked = TempDir::new().unwrap();
        extract(&archive, picked.path(), password, &["rar/два.txt"], false).unwrap();
        assert_eq!(snapshot(picked.path()).values().flatten().count(), 1, "{name}");
        match preview_entry(&archive, "rar/one.txt", password).unwrap() {
            PreviewContent::Text { text, .. } => assert_eq!(text, "first file\n"),
            other => panic!("{other:?}"),
        }
        if password.is_some() {
            let missing = extract(&archive, picked.path(), None, &[], true);
            assert!(matches!(missing, Err(SundukError::PasswordRequired)), "{missing:?}");
            let wrong = extract(&archive, picked.path(), Some("nope"), &[], true);
            assert!(matches!(wrong, Err(SundukError::InvalidPassword)), "{wrong:?}");
        }
    }
}

fn update(
    archive: &std::path::Path,
    inputs: &[std::path::PathBuf],
    folder: &str,
    delete: &[&str],
    password: Option<&str>,
) -> Result<sunduk_core::OperationSummary, SundukError> {
    update_archive(
        &UpdateOptions {
            archive_path: archive.to_path_buf(),
            inputs: inputs.to_vec(),
            folder: folder.to_owned(),
            delete: delete.iter().map(|s| (*s).to_owned()).collect(),
            level: CompressionLevel::Fast,
            password: password.map(str::to_owned),
            threads: 4,
        },
        &ProgressTracker::noop("update"),
        &CancelToken::new(),
    )
}

/// Adds, replaces and deletes, and compares the result with the same changes made on disk.
#[test]
fn archives_are_changed_in_place() {
    let tmp = TempDir::new().unwrap();
    let src = tmp.path().join("src");
    let input = seed_mixed_tree(&src);
    // Longer than a TAR header has room for.
    let deep = input.join("long folder name ".repeat(8).trim()).join("another ".repeat(9).trim());
    fs::create_dir_all(&deep).unwrap();
    fs::write(deep.join("глубоко.txt"), "deep").unwrap();

    let cases = [
        ("a.zip", ArchiveFormat::Zip, None),
        ("b.zip", ArchiveFormat::Zip, Some("пароль")),
        ("a.7z", ArchiveFormat::SevenZ, None),
        ("b.7z", ArchiveFormat::SevenZ, Some("пароль")),
        ("a.tar", ArchiveFormat::Tar, None),
        ("a.tar.gz", ArchiveFormat::TarGz, None),
        ("a.tar.zst", ArchiveFormat::TarZst, None),
    ];
    for (name, format, _) in cases {
        create(
            std::slice::from_ref(&input),
            &tmp.path().join(name),
            format,
            CompressionLevel::Fast,
            cases.iter().find(|case| case.0 == name).unwrap().2,
        );
    }

    let new = tmp.path().join("new");
    fs::create_dir_all(new.join("пакет/sub")).unwrap();
    fs::write(new.join("пакет/sub/один.txt"), "one").unwrap();
    fs::write(new.join("Файл 8.txt"), "replaced").unwrap();
    let added = [new.join("пакет"), new.join("Файл 8.txt")];

    // The same on disk. File 8 is in folder 1.
    fs::create_dir_all(input.join("d1/пакет/sub")).unwrap();
    fs::write(input.join("d1/пакет/sub/один.txt"), "one").unwrap();
    fs::remove_file(input.join("d1/файл 8.txt")).unwrap();
    fs::write(input.join("d1/Файл 8.txt"), "replaced").unwrap();
    fs::remove_dir_all(input.join("d2")).unwrap();
    fs::remove_file(input.join("d3/файл 10.txt")).unwrap();
    let expected = snapshot(&src);

    for (name, _, password) in cases {
        let archive = tmp.path().join(name);
        update(&archive, &added, "дерево/d1", &["дерево/d2", "дерево/d3/файл 10.txt"], password)
            .unwrap_or_else(|err| panic!("{name}: {err}"));
        let out = tmp.path().join(format!("{name}.out"));
        extract(&archive, &out, password, &[], false).unwrap();
        assert!(snapshot(&out) == expected, "{name}");
        test_archive(
            &archive,
            password,
            &ProgressTracker::noop("test"),
            &CancelToken::new(),
        )
        .unwrap();
        let listing = list_archive(&archive, password).unwrap();
        assert!(listing.entries.iter().all(|e| e.is_dir || e.size == 0 || e.encrypted == password.is_some()));
    }
    // No temporary file stays behind.
    assert!(fs::read_dir(tmp.path()).unwrap().all(|e| e.unwrap().path().extension().is_none_or(|e| e != "tmp")));
}

#[test]
fn a_failed_change_keeps_the_archive() {
    let tmp = TempDir::new().unwrap();
    let input = seed_sample_tree(tmp.path()).remove(0);
    for (name, format) in [("a.zip", ArchiveFormat::Zip), ("a.7z", ArchiveFormat::SevenZ)] {
        let archive = tmp.path().join(name);
        create(std::slice::from_ref(&input), &archive, format, CompressionLevel::Fast, Some("pw"));
        let before = fs::read(&archive).unwrap();
        let count = fs::read_dir(tmp.path()).unwrap().count();

        assert!(update(&archive, &[], "", &[], None).is_err());
        assert!(update(&archive, &[tmp.path().join("missing")], "", &[], None).is_err());
        assert!(update(&archive, std::slice::from_ref(&archive), "", &[], None).is_err());
        assert!(update(&archive, std::slice::from_ref(&input), "../up", &[], None).is_err());
        let cancel = CancelToken::new();
        cancel.cancel();
        let options = UpdateOptions {
            archive_path: archive.clone(),
            inputs: vec![input.clone()],
            folder: String::new(),
            delete: Vec::new(),
            level: CompressionLevel::Fast,
            password: None,
            threads: 2,
        };
        let result = update_archive(&options, &ProgressTracker::noop("update"), &cancel);
        assert!(matches!(result, Err(SundukError::Cancelled)));

        assert_eq!(fs::read(&archive).unwrap(), before);
        assert_eq!(fs::read_dir(tmp.path()).unwrap().count(), count);
    }
    // One file of a solid block goes, and the others cannot be read with a wrong password.
    let archive = tmp.path().join("a.7z");
    let before = fs::read(&archive).unwrap();
    for password in [None, Some("wrong")] {
        assert!(update(&archive, &[], "", &["project/log.txt"], password).is_err());
        assert_eq!(fs::read(&archive).unwrap(), before);
    }

    // Everything may go.
    let archive = tmp.path().join("a.zip");
    update(&archive, &[], "", &["project"], None).unwrap();
    assert_eq!(list_archive(&archive, None).unwrap().entries.len(), 0);
}
