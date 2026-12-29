//! Reading archives back, whoever made them.

mod common;

use archiveme_core::{
    archive::{Level, MANIFEST, Phase, Progress},
    catalog::{self, Category, Locations},
    destination::Disk,
    paths::FolderRejection,
    plan::Selection,
    recycle::{FolderBin, RecycleBin},
    restore::{
        self, Analysis, Answer, Choices, Conflicts, Elsewhere, End, Identity, OpenError, Outcome,
        Presence, Reason, Report, Request, RestoreError, ReviewedItem, Unplaced,
    },
};
use common::{Profile, folders, presets};
use serde_json::json;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Write},
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, SystemTime},
};
use zip::{ZipWriter, write::SimpleFileOptions};

#[test]
fn an_archive_shows_the_items_it_holds() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "12345");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2025.3\o.xml", "a");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2026.1\o.xml", "bc");
    let locked = p.file(r"Projets\Maison\open.db", "busy");
    p.file(r"Projets\Maison\plan.txt", "abc");
    let _held = fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();
    let project = locked.parent().unwrap();
    let selection = Selection {
        presets: presets(&["documents", "pycharm-config"]).presets,
        ..folders(&[project])
    };
    let before = chrono::Local::now().timestamp_millis() - 1000;
    let report = p.back_up(&selection);

    let contents = restore::open(&report.path, &p.locations).unwrap();
    assert_eq!(contents.path, report.path);
    assert!(contents.created.unwrap() >= before);
    let [documents, pycharm, folder] = &contents.items[..] else { panic!("{contents:?}") };

    assert_eq!(documents.identity, Identity::Preset { id: "documents".into() });
    assert_eq!(
        (documents.label.as_str(), documents.category),
        ("Documents", Some(Category::Personal))
    );
    assert_eq!(documents.original_path, p.locations.documents);
    assert_eq!((documents.files, documents.bytes, documents.unsaved), (1, 5, 0));

    // Two versions of the application: one item, and the folder they share.
    assert_eq!(pycharm.label, "PyCharm (réglages)");
    assert_eq!(pycharm.original_path, p.locations.roaming.join("JetBrains"));
    assert_eq!((pycharm.files, pycharm.bytes), (2, 3));

    assert_eq!((&folder.identity, folder.category), (&Identity::Folder, None));
    assert_eq!((folder.label.as_str(), folder.original_path.as_path()), ("Maison", project));
    assert_eq!((folder.files, folder.bytes, folder.unsaved), (1, 3, 1));
}

/// Writes an archive ArchiveMe itself would not, or no longer, write.
fn forge(path: PathBuf, comment: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let mut zip = ZipWriter::new(File::create(&path).unwrap());
    zip.set_comment(comment).unwrap();
    for (name, content) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(content).unwrap();
    }
    zip.finish().unwrap();
    path
}

const SIGNATURE: &str = "Created by ArchiveMe";

#[test]
fn an_archive_from_2_0_0_still_shows_its_items() {
    let p = Profile::new();
    let manifest = json!({
        "application": "ArchiveMe",
        "version": "2.0.0",
        "createdAt": "2026-12-25T10:15:00+01:00",
        "files": 4,
        "bytes": 10,
        "sources": [
            { "originalPath": r"C:\Users\zoe\Documents", "archivePath": "Documents" },
            { "originalPath": r"C:\Users\zoe\AppData\Roaming\JetBrains\PyCharm1", "archivePath": "PyCharm (réglages)/PyCharm1" },
            { "originalPath": r"C:\Users\zoe\AppData\Roaming\JetBrains\PyCharm2", "archivePath": "PyCharm (réglages)/PyCharm2" },
        ],
        "notSaved": [
            { "path": r"C:\Users\zoe\Documents\open.pst", "reason": "locked", "detail": "" },
        ],
    });
    let entries: [(&str, &[u8]); 6] = [
        ("Documents/empty/", b""),
        ("Documents/a.txt", b"1234"),
        ("Documents/sub/b.txt", b"123"),
        ("PyCharm (réglages)/PyCharm1/x", b"1"),
        ("PyCharm (réglages)/PyCharm2/x", b"12"),
        (MANIFEST, &serde_json::to_vec(&manifest).unwrap()),
    ];
    let contents =
        restore::open(&forge(p.out.join("old.zip"), SIGNATURE, &entries), &p.locations).unwrap();
    assert_eq!(contents.created, Some(1_798_190_100_000));
    let [documents, pycharm] = &contents.items[..] else { panic!("{contents:?}") };
    assert_eq!(documents.label, "Documents");
    assert_eq!((documents.files, documents.bytes, documents.unsaved), (2, 7, 1));
    assert_eq!(pycharm.label, "PyCharm (réglages)");
    assert_eq!(pycharm.original_path, Path::new(r"C:\Users\zoe\AppData\Roaming\JetBrains"));
    assert_eq!((pycharm.files, pycharm.bytes, pycharm.unsaved), (2, 3, 0));
    // The archive does not say what they are, and a name is not proof.
    assert!(contents.items.iter().all(|i| i.identity == Identity::Unknown && i.category.is_none()));
}

#[test]
fn a_preset_this_version_does_not_know_keeps_the_name_it_was_saved_under() {
    let p = Profile::new();
    let manifest = json!({
        "format": 1,
        "createdAt": "2027-01-01T00:00:00Z",
        "items": [{ "preset": "vivaldi", "files": 1, "bytes": 1, "unsaved": 0, "added": "later" }],
        "sources": [{ "item": 0, "originalPath": r"C:\V\Data", "archivePath": "Vivaldi/Data" }],
    });
    let entries: [(&str, &[u8]); 1] = [(MANIFEST, &serde_json::to_vec(&manifest).unwrap())];
    let contents =
        restore::open(&forge(p.out.join("a.zip"), SIGNATURE, &entries), &p.locations).unwrap();
    assert_eq!(contents.items[0].label, "Vivaldi");
    assert_eq!(contents.items[0].category, None);
}

#[test]
fn each_file_that_cannot_be_restored_is_told_apart() {
    let p = Profile::new();
    let out = |name: &str| p.out.join(name);
    let photo: [(&str, &[u8]); 1] = [("photo.jpg", b"jpg")];
    let open = |path: PathBuf| restore::open(&path, &p.locations).unwrap_err();

    // Version 1 left only its naming habit behind.
    let version_1 = forge(out("backup_20250102_030405.zip"), "", &photo);
    assert!(matches!(open(version_1), OpenError::Version1));
    assert!(matches!(open(forge(out("holidays.zip"), "", &photo)), OpenError::Foreign));

    let future: [(&str, &[u8]); 1] = [(MANIFEST, br#"{ "format": 2, "things": [] }"#)];
    assert!(matches!(open(forge(out("future.zip"), SIGNATURE, &future)), OpenError::TooRecent));

    assert!(matches!(open(out("missing.zip")), OpenError::Unreadable(_)));
}

#[test]
fn a_damaged_archive_is_reported_as_such() {
    let p = Profile::new();
    let open = |path: PathBuf| restore::open(&path, &p.locations).unwrap_err();
    let is_damaged = |e| matches!(e, OpenError::Damaged(_));

    fs::write(p.out.join("text.zip"), "not a ZIP at all").unwrap();
    assert!(is_damaged(open(p.out.join("text.zip"))));
    fs::write(p.out.join("empty.zip"), "").unwrap();
    assert!(is_damaged(open(p.out.join("empty.zip"))));

    // Cut short, as by a copy that did not finish. Its name must not make it
    // look like an archive from version 1.
    p.file(r"Documents\a.txt", "some text");
    let whole = fs::read(p.back_up(&presets(&["documents"])).path).unwrap();
    let cut = p.out.join("backup_20260102_030405.zip");
    fs::write(&cut, &whole[..whole.len() / 2]).unwrap();
    assert!(is_damaged(open(cut)));

    let no_manifest = forge(p.out.join("lost.zip"), SIGNATURE, &[("a.txt", b"a")]);
    assert!(is_damaged(open(no_manifest)));
    for nonsense in ["", "[]", "{", r#"{ "format": 1 }"#, r#"{ "format": "one" }"#] {
        let entries = [(MANIFEST, nonsense.as_bytes())];
        assert!(is_damaged(open(forge(p.out.join("nonsense.zip"), SIGNATURE, &entries))));
    }
}

// ------------------------------------------------- Restoring to a separate folder

/// Analyses, then restores, watching progress. What does not go to its home
/// location goes to `out\\back`.
fn restore_watching(
    p: &Profile,
    archive: &Path,
    items: &[usize],
    in_place: bool,
    cancel: &AtomicBool,
    notify: &(dyn Fn(Progress) + Sync),
) -> Result<Report, RestoreError> {
    let folder = &p.out.join("back");
    let locations = &p.locations;
    let request = Request {
        archive,
        items,
        in_place,
        places: &HashMap::new(),
        folder,
        locations,
        disk: &|_| None,
        bin: &NoBin,
    };
    Ok(restore::analyse(&request, cancel, notify)?.restore(
        &Conflicts::Keep.into(),
        &NoBin,
        cancel,
        notify,
        &|_| unreachable!("nothing is open"),
    ))
}

fn restore_items(p: &Profile, archive: &Path, items: &[usize]) -> Report {
    restore_watching(p, archive, items, false, &AtomicBool::new(false), &|_| {}).unwrap()
}

/// Analyses a restore to the home locations.
fn analyse(p: &Profile, archive: &Path, items: &[usize]) -> Analysis {
    let folder = &p.out.join("back");
    let locations = &p.locations;
    let request = Request {
        archive,
        items,
        in_place: true,
        places: &HashMap::new(),
        folder,
        locations,
        disk: &|_| None,
        bin: &NoBin,
    };
    restore::analyse(&request, &AtomicBool::new(false), &|_| {}).unwrap()
}

fn carry_out(analysis: Analysis) -> Report {
    settle(analysis, Conflicts::Keep, &NoBin)
}

fn settle(analysis: Analysis, conflicts: Conflicts, bin: &dyn RecycleBin) -> Report {
    analysis.restore(&conflicts.into(), bin, &AtomicBool::new(false), &|_| {}, &never_open)
}

/// A drive without a Recycle Bin.
struct NoBin;

impl RecycleBin for NoBin {
    fn takes(&self, _: &Path, _: u64) -> bool {
        false
    }

    fn recycle(&self, _: &Path) -> io::Result<PathBuf> {
        panic!("it said it could not")
    }
}

fn link(from: &Path, to: &Path) {
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .args([from, to])
        .output()
        .unwrap();
    assert!(made.status.success());
}

/// Every file below a folder, `/`-separated, with its content.
fn tree(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    let mut found = std::collections::BTreeMap::new();
    let mut pending = vec![root.to_path_buf()];
    while let Some(dir) = pending.pop() {
        for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                pending.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
                found.insert(name, fs::read(path).unwrap());
            }
        }
    }
    found
}

fn problems(report: &Report) -> Vec<(&str, Reason)> {
    let mut found: Vec<_> = report.problems.iter().map(|p| (p.path.as_str(), p.reason)).collect();
    found.sort_by_key(|(path, _)| *path);
    found
}

#[test]
fn ticked_items_come_back_as_they_were() {
    let p = Profile::new();
    let big: Vec<u8> =
        (0..6_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let letter = p.file(r"Documents\Été\lettre à Zoé 日本.txt", "Chère Zoé");
    let deep =
        format!(r"Documents\{}\fin.txt", ["un dossier assez long pour compter"; 9].join(r"\"));
    p.file(&deep, "deep");
    p.file(r"Documents\big.bin", &big);
    p.file(r"Documents\empty.txt", "");
    fs::create_dir_all(p.locations.documents.join("nothing here")).unwrap();
    p.file(".gitconfig", "[user]");
    p.file(r"AppData\Roaming\PuTTY\key", "not ticked");
    let written = SystemTime::now() - Duration::from_secs(400 * 86_400);
    File::options().write(true).open(&letter).unwrap().set_modified(written).unwrap();
    let archive = p.back_up(&presets(&["documents", "putty", "git"])).path;

    let report = restore_items(&p, &archive, &[0, 2]);
    assert_eq!(report.end, End::Completed);
    assert_eq!((report.restored, report.identical, report.remaining), (5, 0, 0));
    assert!(report.problems.is_empty(), "{:?}", report.problems);

    let back = p.out.join("back");
    let mut expected: std::collections::BTreeMap<_, _> = tree(&p.locations.documents)
        .into_iter()
        .map(|(name, content)| (format!("Documents/{name}"), content))
        .collect();
    expected.insert("Configuration Git/.gitconfig".into(), b"[user]".to_vec());
    assert_eq!(tree(&back), expected);
    assert!(back.join(r"Documents\nothing here").is_dir());

    // ZIP dates are precise to two seconds.
    let modified = |path: &Path| fs::metadata(path).unwrap().modified().unwrap();
    let restored = modified(&back.join(r"Documents\Été\lettre à Zoé 日本.txt"));
    assert!(
        written.duration_since(restored).unwrap_or_else(|e| e.duration()) <= Duration::from_secs(2)
    );
}

#[test]
fn files_already_there_are_never_overwritten() {
    let p = Profile::new();
    for name in ["same", "edited", "longer", "absent", "folder"] {
        p.file(&format!(r"Documents\{name}.txt"), "original");
    }
    let archive = p.back_up(&presets(&["documents"])).path;
    let there = p.out.join(r"back\Documents");
    fs::create_dir_all(there.join("folder.txt")).unwrap();
    fs::write(there.join("same.txt"), "original").unwrap();
    fs::write(there.join("edited.txt"), "ORIGINAL").unwrap();
    fs::write(there.join("longer.txt"), "original, and more").unwrap();

    let report = restore_items(&p, &archive, &[0]);
    assert_eq!((report.restored, report.identical, report.different), (1, 1, 2));
    assert_eq!(problems(&report), [("Documents/folder.txt", Reason::Taken)]);
    assert_eq!(fs::read(there.join("edited.txt")).unwrap(), b"ORIGINAL");
    assert_eq!(fs::read(there.join("longer.txt")).unwrap(), b"original, and more");
    assert_eq!(fs::read(there.join("absent.txt")).unwrap(), b"original");
}

#[test]
fn cancelling_keeps_what_is_done_and_running_again_finishes() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "small, so restored first");
    p.file(r"Documents\b.bin", vec![7; 9_000_000]);
    let archive = p.back_up(&presets(&["documents"])).path;
    let cancel = AtomicBool::new(false);
    let report = restore_watching(&p, &archive, &[0], false, &cancel, &|progress| {
        if progress.phase == Phase::Restoring && progress.done_files == 1 {
            cancel.store(true, Ordering::Relaxed);
        }
        // Messages closer than this are dropped, and each one matters here.
        std::thread::sleep(Duration::from_millis(120));
    })
    .unwrap();
    assert_eq!(report.end, End::Cancelled);
    assert_eq!((report.restored, report.remaining), (1, 1));
    assert_eq!(tree(&p.out.join("back")).into_keys().collect::<Vec<_>>(), ["Documents/a.txt"]);

    let report = restore_items(&p, &archive, &[0]);
    assert_eq!(report.end, End::Completed);
    assert_eq!((report.restored, report.identical, report.remaining), (1, 1, 0));
}

#[test]
fn a_file_cut_short_never_carries_its_name() {
    let p = Profile::new();
    p.file(r"Documents\big.bin", vec![7; 9_000_000]);
    let archive = p.back_up(&presets(&["documents"])).path;
    let cancel = AtomicBool::new(false);
    let report = restore_watching(&p, &archive, &[0], false, &cancel, &|progress| {
        if progress.phase == Phase::Restoring && progress.done_bytes > 0 {
            assert_eq!(progress.done_files, 0);
            cancel.store(true, Ordering::Relaxed);
        }
    })
    .unwrap();
    assert_eq!((report.restored, report.remaining), (0, 1));
    assert!(tree(&p.out.join("back")).is_empty());
}

#[test]
fn cancelling_while_the_archive_is_read_back_writes_nothing() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    let archive = p.back_up(&presets(&["documents"])).path;
    let cancel = AtomicBool::new(false);
    let error = restore_watching(&p, &archive, &[0], false, &cancel, &|progress| {
        assert_eq!(progress.phase, Phase::Verifying);
        cancel.store(true, Ordering::Relaxed);
    });
    assert!(matches!(error, Err(RestoreError::Cancelled)));
    assert!(!p.out.join("back").exists());
}

#[test]
fn lack_of_space_is_known_before_anything_is_written() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "12345");
    p.file(r"Documents\b.txt", "123");
    let archive = p.back_up(&presets(&["documents"])).path;
    let back = p.out.join("back");
    let run = |free| {
        let request = Request {
            archive: &archive,
            items: &[0],
            in_place: false,
            places: &HashMap::new(),
            folder: &back,
            locations: &p.locations,
            disk: &|_| Some(Disk { root: r"C:\".into(), free }),
            bin: &NoBin,
        };
        restore::analyse(&request, &AtomicBool::new(false), &|_| {}).map(carry_out)
    };
    assert!(matches!(run(7), Err(RestoreError::NoSpace { needed: 8, free: 7, .. })));
    assert!(!back.exists());
    // What is already there needs no room.
    fs::create_dir_all(back.join("Documents")).unwrap();
    fs::write(back.join(r"Documents\a.txt"), "12345").unwrap();
    assert_eq!(run(7).unwrap().restored, 1);
}

#[test]
fn nothing_to_restore_is_an_error() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    let archive = p.back_up(&presets(&["documents"])).path;
    for items in [&[][..], &[7]] {
        let result = restore_watching(&p, &archive, items, false, &AtomicBool::new(false), &|_| {});
        assert!(matches!(result, Err(RestoreError::Empty)));
    }
    let missing =
        restore_watching(&p, &p.out.join("no.zip"), &[0], false, &AtomicBool::new(false), &|_| {});
    assert!(matches!(missing, Err(RestoreError::Archive(OpenError::Unreadable(_)))));
}

// ------------------------------------------------------ Damaged and hostile archives

/// An archive whose only item is a folder stored as `root`.
fn forge_item(p: &Profile, root: &str, entries: &[(&str, &[u8])]) -> PathBuf {
    let manifest = json!({
        "format": 1,
        "createdAt": "2026-12-25T10:15:00Z",
        "items": [{ "folder": { "path": r"C:\x" }, "files": 0, "bytes": 0, "unsaved": 0 }],
        "sources": [{ "item": 0, "originalPath": r"C:\x", "archivePath": root }],
    });
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let mut entries = entries.to_vec();
    entries.push((MANIFEST, &manifest));
    forge(p.out.join("forged.zip"), SIGNATURE, &entries)
}

#[test]
fn damaged_files_are_named_and_the_others_restored() {
    let p = Profile::new();
    p.file(r"Documents\good.txt", "good");
    p.file(r"Documents\bad.txt", "about to be damaged");
    let archive = p.back_up_at(&presets(&["documents"]), Level::Store).path;
    let mut bytes = fs::read(&archive).unwrap();
    let at = bytes.windows(5).position(|w| w == b"about").unwrap();
    bytes[at] = b'A';
    fs::write(&archive, bytes).unwrap();

    let report = restore_items(&p, &archive, &[0]);
    assert_eq!(problems(&report), [("Documents/bad.txt", Reason::Damaged)]);
    assert_eq!((report.restored, report.remaining, report.end), (1, 0, End::Completed));
    assert_eq!(tree(&p.out.join("back")).into_keys().collect::<Vec<_>>(), ["Documents/good.txt"]);
}

#[test]
fn names_that_would_leave_the_folder_are_refused() {
    let p = Profile::new();
    let hostile = [
        "x/../../climbed.txt",
        "x/..",
        "x//rooted.txt",
        "x/C:/drive.txt",
        "x/notes.txt:hidden",
        "x/NUL",
        "x/aux.txt",
        "x/dots.",
        "x/space ",
        r"x\..\..\slash.txt",
        "x/~archiveme.partial",
    ];
    let mut entries: Vec<(&str, &[u8])> = hostile.iter().map(|n| (*n, b"bad" as &[u8])).collect();
    entries.push(("x/ok.txt", b"ok"));
    entries.push(("../beside.txt", b"in no item"));
    let archive = forge_item(&p, "x", &entries);
    let before: Vec<_> = tree(p.dir.path()).into_keys().collect();

    let report = restore_items(&p, &archive, &[0]);
    assert_eq!(report.restored, 1);
    let mut expected: Vec<_> = hostile.iter().map(|n| (*n, Reason::UnsafeName)).collect();
    expected.sort_by_key(|(name, _)| *name);
    assert_eq!(problems(&report), expected);
    let mut after = tree(p.dir.path());
    assert_eq!(after.remove("out/back/x/ok.txt").unwrap(), b"ok");
    assert_eq!(after.into_keys().collect::<Vec<_>>(), before);
}

#[test]
fn an_item_cannot_choose_a_place_of_its_own() {
    for root in ["..", "../y", "C:/Windows/Temp", "/y", "a/../../y"] {
        let p = Profile::new();
        let name = format!("{root}/a.txt");
        let archive = forge_item(&p, root, &[(&name, b"bad")]);
        let report = restore_items(&p, &archive, &[0]);
        assert_eq!(problems(&report), [(name.as_str(), Reason::UnsafeName)]);
        assert_eq!(tree(p.dir.path()).into_keys().collect::<Vec<_>>(), ["out/forged.zip"]);
    }
}

#[test]
fn links_in_the_way_are_not_followed() {
    let p = Profile::new();
    p.file(r"Documents\sub\a.txt", "a");
    p.file(r"Documents\b.txt", "b");
    let archive = p.back_up(&presets(&["documents"])).path;
    let elsewhere = p.dir.path().join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    fs::create_dir_all(p.out.join(r"back\Documents")).unwrap();
    link(&p.out.join(r"back\Documents\sub"), &elsewhere);

    let report = restore_items(&p, &archive, &[0]);
    assert_eq!(problems(&report), [("Documents/sub/a.txt", Reason::Link)]);
    assert_eq!(report.restored, 1);
    assert_eq!(fs::read_dir(&elsewhere).unwrap().count(), 0);
}

#[test]
fn names_that_differ_only_by_case_do_not_replace_each_other() {
    let p = Profile::new();
    let archive = forge_item(&p, "x", &[("x/A.txt", b"first"), ("x/a.txt", b"other")]);
    let report = restore_items(&p, &archive, &[0]);
    assert_eq!(report.restored, 1);
    assert_eq!(problems(&report), [("x/a.txt", Reason::Taken)]);
    assert_eq!(fs::read(p.out.join(r"back\x\A.txt")).unwrap(), b"first");
}

#[test]
fn a_leftover_from_a_killed_restore_is_cleared() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    let archive = p.back_up(&presets(&["documents"])).path;
    let there = p.out.join(r"back\Documents");
    fs::create_dir_all(&there).unwrap();
    fs::write(there.join("~archiveme.partial"), "half").unwrap();
    assert_eq!(restore_items(&p, &archive, &[0]).restored, 1);
    assert_eq!(tree(&there).into_keys().collect::<Vec<_>>(), ["a.txt"]);
}

#[test]
fn a_locked_file_already_there_is_reported() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    let archive = p.back_up(&presets(&["documents"])).path;
    let there = p.out.join(r"back\Documents");
    fs::create_dir_all(&there).unwrap();
    fs::write(there.join("a.txt"), "a").unwrap();
    let _held = fs::OpenOptions::new().read(true).share_mode(0).open(there.join("a.txt")).unwrap();
    let report = restore_items(&p, &archive, &[0]);
    assert_eq!(problems(&report), [("Documents/a.txt", Reason::Locked)]);
}

#[test]
fn an_archive_from_2_0_0_can_be_restored() {
    let p = Profile::new();
    let manifest = json!({
        "createdAt": "2026-12-25T10:15:00+01:00",
        "sources": [
            { "originalPath": r"C:\Users\zoe\Documents", "archivePath": "Documents" },
            { "originalPath": r"C:\Users\zoe\.gitconfig", "archivePath": "Configuration Git/.gitconfig" },
        ],
        "notSaved": [],
    });
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let entries: [(&str, &[u8]); 4] = [
        ("Documents/a.txt", b"a"),
        ("Documentsx.txt", b"in no item"),
        ("Configuration Git/.gitconfig", b"[user]"),
        (MANIFEST, &manifest),
    ];
    let report = restore_items(&p, &forge(p.out.join("old.zip"), SIGNATURE, &entries), &[0, 1]);
    assert_eq!((report.restored, report.problems.len()), (2, 0));
    let names: Vec<_> = tree(&p.out.join("back")).into_keys().collect();
    assert_eq!(names, ["Configuration Git/.gitconfig", "Documents/a.txt"]);
}

#[test]
fn the_proposed_folder_is_named_after_the_archive_and_never_belongs_to_windows() {
    let parent = Path::new(r"D:\Ici");
    let folder = |archive: &str| restore::folder_for(Path::new(archive), parent);
    assert_eq!(folder(r"E:\Noël 2026.zip"), parent.join("Restauration Noël 2026"));
    assert_eq!(folder(r"E:\a .zip"), parent.join("Restauration a"));

    let p = Profile::new();
    let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
    let check = |folder: &Path| restore::check_separate_folder(folder, &p.locations);
    assert!(check(&p.out.join(r"not yet\there")).is_ok());
    assert!(check(&windows.join("Restauration x")).is_err());
    let programs = PathBuf::from(std::env::var_os("ProgramFiles").unwrap());
    assert!(check(&programs.join("Restauration x")).is_err());
}

// ------------------------------------------------- Restoring to the home locations

/// Another person's computer, sharing only the archive.
fn new_computer(archive: &Path) -> (Profile, PathBuf) {
    let p = Profile::new();
    let copy = p.out.join("copie.zip");
    fs::copy(archive, &copy).unwrap();
    (p, copy)
}

fn counts(item: &ReviewedItem) -> (u64, u64, u64, u64) {
    (item.absent, item.identical, item.different, item.problems)
}

#[test]
fn presets_go_to_the_folders_of_the_current_person() {
    let old = Profile::new();
    old.file(r"Documents\Été\a.txt", "a");
    old.file(r"Desktop\b.txt", "b");
    old.file(".gitconfig", "[user]");
    old.file(r"AppData\Roaming\Microsoft\Windows\PowerShell\PSReadLine\h.txt", "ls");
    let ids = ["documents", "desktop", "git", "powershell-history"];
    let archive = old.back_up(&presets(&ids)).path;

    let (mut p, archive) = new_computer(&archive);
    // Moved by OneDrive.
    p.locations.documents = p.locations.home.join(r"OneDrive\Documents");
    p.locations.desktop = p.locations.home.join(r"OneDrive\Bureau");
    let analysis = analyse(&p, &archive, &[0, 1, 2, 3]);
    let places: Vec<_> = analysis.review().items.iter().map(|i| i.place.clone()).collect();
    let home = &p.locations.home;
    let history = r"AppData\Roaming\Microsoft\Windows\PowerShell\PSReadLine";
    let expected = [r"OneDrive\Documents", r"OneDrive\Bureau", ".gitconfig", history];
    assert_eq!(places, expected.map(|e| home.join(e)));
    assert!(analysis.review().items.iter().all(|i| i.elsewhere.is_none()));
    assert!(!home.exists(), "the analysis writes nothing");

    let report = carry_out(analysis);
    assert_eq!((report.end, report.restored, report.problems.len()), (End::Completed, 4, 0));
    let names: Vec<_> = tree(home).into_keys().collect();
    assert_eq!(
        names,
        [
            ".gitconfig",
            "AppData/Roaming/Microsoft/Windows/PowerShell/PSReadLine/h.txt",
            "OneDrive/Bureau/b.txt",
            "OneDrive/Documents/Été/a.txt",
        ]
    );
    assert!(!p.out.join("back").exists());
}

#[test]
fn files_matched_one_by_one_go_back_next_to_the_others() {
    let old = Profile::new();
    old.file(r"Documents\perso.kdbx", "1");
    old.file(r"Documents\travail.kdbx", "2");
    let archive = old.back_up(&presets(&["keepass-documents"])).path;
    let (p, archive) = new_computer(&archive);
    p.file(r"Documents\travail.kdbx", "2");
    let analysis = analyse(&p, &archive, &[0]);
    let [item] = &analysis.review().items[..] else { panic!() };
    assert_eq!(item.place, p.locations.documents);
    assert_eq!(counts(item), (1, 1, 0, 0));
    assert_eq!(carry_out(analysis).restored, 1);
    assert_eq!(fs::read(p.locations.documents.join("perso.kdbx")).unwrap(), b"1");
}

#[test]
fn the_review_counts_by_content_and_the_restore_only_adds() {
    let p = Profile::new();
    for name in ["same", "edited", "longer", "absent"] {
        p.file(&format!(r"Documents\{name}.txt"), "original");
    }
    p.file(r"Desktop\absent.txt", "original");
    let archive = p.back_up(&presets(&["documents", "desktop"])).path;
    fs::remove_file(p.locations.documents.join("absent.txt")).unwrap();
    fs::remove_dir_all(&p.locations.desktop).unwrap();
    let edited = p.file(r"Documents\edited.txt", "ORIGINAL");
    p.file(r"Documents\longer.txt", "original, and more");
    p.file(r"Documents\mine.txt", "not in the archive");
    // Dates mislead both ways.
    let long_ago = SystemTime::now() - Duration::from_secs(900 * 86_400);
    let touch = |path: &Path| {
        File::options().write(true).open(path).unwrap().set_modified(long_ago).unwrap()
    };
    touch(&edited);
    touch(&p.locations.documents.join("same.txt"));
    let before = tree(&p.locations.home);

    let analysis = analyse(&p, &archive, &[0, 1]);
    let review = analysis.review();
    assert_eq!(review.items.iter().map(counts).collect::<Vec<_>>(), [(1, 1, 2, 0), (1, 0, 0, 0)]);
    assert_eq!((review.absent, review.absent_bytes, review.identical), (2, 16, 1));
    let mut different = review.different.clone();
    different.sort();
    assert_eq!(different, ["Documents/edited.txt", "Documents/longer.txt"]);
    assert_eq!(tree(&p.locations.home), before);

    let report = carry_out(analysis);
    assert_eq!((report.restored, report.identical, report.different), (2, 1, 2));
    assert_eq!((report.end, report.remaining, report.problems.len()), (End::Completed, 0, 0));
    let mut expected = before;
    expected.insert("Documents/absent.txt".into(), b"original".to_vec());
    expected.insert("Desktop/absent.txt".into(), b"original".to_vec());
    assert_eq!(tree(&p.locations.home), expected);
}

#[test]
fn what_changed_since_the_review_is_left_alone_and_reported() {
    let p = Profile::new();
    for name in ["appears", "edited", "gone", "quiet"] {
        p.file(&format!(r"Documents\{name}.txt"), "original");
    }
    let archive = p.back_up(&presets(&["documents"])).path;
    let at = |name: &str| p.locations.documents.join(name);
    fs::remove_file(at("appears.txt")).unwrap();
    let analysis = analyse(&p, &archive, &[0]);
    assert_eq!(counts(&analysis.review().items[0]), (1, 3, 0, 0));

    fs::write(at("appears.txt"), "someone else's").unwrap();
    fs::write(at("edited.txt"), "edited, longer").unwrap();
    fs::remove_file(at("gone.txt")).unwrap();
    let report = carry_out(analysis);
    let changed = ["appears", "edited", "gone"].map(|n| format!("Documents/{n}.txt"));
    let expected: Vec<_> = changed.iter().map(|n| (n.as_str(), Reason::Changed)).collect();
    assert_eq!(problems(&report), expected);
    assert_eq!((report.restored, report.identical), (0, 1));
    assert_eq!(fs::read(at("appears.txt")).unwrap(), b"someone else's");
    assert!(!at("gone.txt").exists());
}

#[test]
fn the_archive_cannot_be_swapped_between_the_review_and_the_restore() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    let archive = p.back_up(&presets(&["documents"])).path;
    let analysis = analyse(&p, &archive, &[0]);
    assert!(fs::write(&archive, "something else").is_err());
    assert!(fs::remove_file(&archive).is_err());
    drop(analysis);
    fs::remove_file(&archive).unwrap();
}

#[test]
fn what_cannot_go_home_goes_to_the_separate_folder_and_says_why() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    p.file(r"AppData\Roaming\PuTTY\key", "k");
    let project = p.file(r"Projets\b.txt", "b").parent().unwrap().to_path_buf();
    let old = p.file(r"Vieux\c.txt", "c").parent().unwrap().to_path_buf();
    let selection = Selection {
        presets: presets(&["documents", "putty", "hosts"]).presets,
        ..folders(&[&project, &old])
    };
    let archive = p.back_up(&selection).path;
    fs::remove_file(project.join("b.txt")).unwrap();
    fs::remove_dir_all(&old).unwrap();

    let contents = restore::open(&archive, &p.locations).unwrap();
    let analysis = analyse(&p, &archive, &[0, 1, 2, 3, 4]);
    let back = p.out.join("back");
    let expected = [
        (p.locations.documents.clone(), None),
        (p.locations.roaming.join("PuTTY"), None),
        (back.join("Fichier hosts"), Some(Elsewhere::SystemFile)),
        (project.clone(), None),
        (old.clone(), None),
    ];
    for ((item, opened), (place, elsewhere)) in
        analysis.review().items.iter().zip(&contents.items).zip(&expected)
    {
        assert_eq!((&item.place, item.elsewhere), (place, *elsewhere));
        // The archive says the same as soon as it is opened.
        assert_eq!(opened.elsewhere, *elsewhere);
        assert_eq!(opened.home.as_ref(), elsewhere.is_none().then_some(place));
    }
    let report = carry_out(analysis);
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_eq!(fs::read(project.join("b.txt")).unwrap(), b"b");
    let names: Vec<_> = tree(&back).into_keys().collect();
    assert_eq!(names, ["Fichier hosts/hosts"]);
    assert_eq!(fs::read(old.join("c.txt")).unwrap(), b"c");
}

#[test]
fn an_archive_without_identities_never_goes_home() {
    let p = Profile::new();
    let manifest = json!({
        "createdAt": "2026-12-25T10:15:00+01:00",
        "sources": [{ "originalPath": p.locations.documents, "archivePath": "Documents" }],
        "notSaved": [],
    });
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let entries: [(&str, &[u8]); 2] = [("Documents/a.txt", b"a"), (MANIFEST, &manifest)];
    let archive = forge(p.out.join("old.zip"), SIGNATURE, &entries);
    let analysis = analyse(&p, &archive, &[0]);
    assert_eq!(analysis.review().items[0].elsewhere, Some(Elsewhere::Unknown));
    assert_eq!(analysis.review().items[0].place, p.out.join(r"back\Documents"));
}

/// An archive that claims to be what `item` says, stored as `root`.
fn forge_claim(p: &Profile, item: serde_json::Value, root: &str, entries: &[&str]) -> PathBuf {
    let mut record = json!({ "files": 0, "bytes": 0, "unsaved": 0 });
    let preset = item["preset"].as_str().and_then(catalog::find);
    let original = preset.map_or(PathBuf::from(r"C:\x"), |found| found.location(&p.locations));
    record.as_object_mut().unwrap().extend(item.as_object().unwrap().clone());
    let manifest = json!({
        "format": 1,
        "createdAt": "2026-12-25T10:15:00Z",
        "items": [record],
        "sources": [{ "item": 0, "originalPath": original, "archivePath": root }],
    });
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let mut entries: Vec<(&str, &[u8])> = entries.iter().map(|n| (*n, b"bad" as &[u8])).collect();
    entries.push((MANIFEST, &manifest));
    forge(p.out.join("claim.zip"), SIGNATURE, &entries)
}

const STARTUP: &str = r"AppData\Roaming\Microsoft\Windows\Start Menu\Programs\Startup";

#[test]
fn protected_locations_are_refused_for_every_file() {
    // Whether or not the folder exists already.
    for exists in [true, false] {
        let p = Profile::new();
        fs::create_dir_all(&p.locations.home).unwrap();
        if exists {
            fs::create_dir_all(p.locations.home.join(STARTUP)).unwrap();
        }
        let evil = format!("x/{}/evil.lnk", STARTUP.replace('\\', "/"));
        let shouted = format!("x/{}/deeper/evil.lnk", STARTUP.replace('\\', "/").to_uppercase());
        let claim = json!({ "folder": { "path": p.locations.home } });
        let archive = forge_claim(&p, claim, "x", &[&evil, &shouted, "x/ok.txt"]);
        let analysis = analyse(&p, &archive, &[0]);
        assert_eq!(counts(&analysis.review().items[0]), (1, 0, 0, 2));
        let report = carry_out(analysis);
        let refused = report.problems.iter().all(|p| p.reason == Reason::Protected);
        assert!(refused && report.problems.len() == 2, "{:?}", report.problems);
        assert_eq!(tree(&p.locations.home).into_keys().collect::<Vec<_>>(), ["ok.txt"]);
    }
}

#[test]
fn a_link_does_not_hide_a_protected_location() {
    let p = Profile::new();
    let startup = p.locations.home.join(STARTUP);
    fs::create_dir_all(&startup).unwrap();
    // The place itself is a link: it is followed, as for folders people moved.
    let innocent = p.locations.home.join("Innocent");
    link(&innocent, &startup);
    let claim = json!({ "folder": { "path": innocent } });
    let archive = forge_claim(&p, claim, "x", &["x/evil.lnk"]);
    let opened = restore::open(&archive, &p.locations).unwrap();
    assert_eq!(opened.items[0].unplaced, Some(Unplaced::Protected));
    // It became one once the archive was checked.
    fs::remove_dir(&innocent).unwrap();
    let analysis = analyse(&p, &archive, &[0]);
    link(&innocent, &startup);
    assert_eq!(problems(&carry_out(analysis)), [("x/evil.lnk", Reason::Link)]);
    assert!(tree(&startup).is_empty());

    let moved = p.dir.path().join("moved");
    fs::create_dir_all(&moved).unwrap();
    link(&p.locations.documents, &moved);
    let claim = json!({ "preset": "documents" });
    let archive = forge_claim(&p, claim, "Documents", &["Documents/a.txt"]);
    assert_eq!(carry_out(analyse(&p, &archive, &[0])).restored, 1);
    assert!(moved.join("a.txt").exists());
}

#[test]
fn an_item_cannot_pass_for_a_preset_it_is_not() {
    let p = Profile::new();
    for root in ["KeePass/evil.exe", "KeePass/../../x.kdbx", "KeePass/a/b.kdbx", "KeePass"] {
        let claim = json!({ "preset": "keepass-documents" });
        let archive = forge_claim(&p, claim, root, &[root]);
        let analysis = analyse(&p, &archive, &[0]);
        assert_eq!(analysis.review().items[0].elsewhere, Some(Elsewhere::Unknown), "{root}");
        drop(analysis);
    }
    // Reaching for another computer would hand it this person's identity.
    for path in [r"\\localhost\c$\Users", r"\\?\UNC\localhost\c$", "C:relative", r"C:\Users\.."] {
        let claim = json!({ "folder": { "path": path } });
        let archive = forge_claim(&p, claim, "x", &["x/a"]);
        let contents = restore::open(&archive, &p.locations).unwrap();
        assert_eq!(contents.items[0].unplaced, Some(Unplaced::Missing), "{path}");
    }
}

/// Firefox used to be saved without `profiles.ini`: putting such an archive in
/// place would leave it looking for a profile that is gone.
#[test]
fn a_preset_that_covered_another_folder_then_does_not_go_home() {
    let p = Profile::new();
    let manifest = json!({
        "format": 1,
        "createdAt": "2026-12-25T10:15:00Z",
        "items": [{ "preset": "firefox", "files": 1, "bytes": 1, "unsaved": 0 }],
        "sources": [{
            "item": 0,
            "originalPath": r"C:\Users\zoé\AppData\Roaming\Mozilla\Firefox\Profiles",
            "archivePath": "Firefox",
        }],
    });
    let manifest = serde_json::to_vec(&manifest).unwrap();
    let entries: [(&str, &[u8]); 2] = [("Firefox/a.default/x", b"x"), (MANIFEST, &manifest)];
    let archive = forge(p.out.join("firefox.zip"), SIGNATURE, &entries);
    let contents = restore::open(&archive, &p.locations).unwrap();
    assert_eq!(contents.items[0].elsewhere, Some(Elsewhere::Unknown));
    let report = carry_out(analyse(&p, &archive, &[0]));
    assert_eq!((report.restored, report.applications.len()), (1, 0));
    assert!(!p.locations.roaming.join("Mozilla").exists());
}

#[test]
fn the_separate_folder_only_matters_when_something_goes_there() {
    let mut p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    let archive = p.back_up(&presets(&["documents", "hosts"])).path;
    fs::remove_dir_all(&p.locations.documents).unwrap();
    p.locations.desktop = missing_drive().join("Bureau");
    let run = |items: &[usize], in_place, folder: &Path| {
        let request = Request {
            archive: &archive,
            items,
            in_place,
            places: &HashMap::new(),
            folder,
            locations: &p.locations,
            disk: &|_| None,
            bin: &NoBin,
        };
        restore::analyse(&request, &AtomicBool::new(false), &|_| {}).map(|a| a.review().absent)
    };
    let desktop = restore::folder_for(&archive, &p.locations.desktop);
    let windows = p.locations.system_root.join("Restauration");
    for (folder, reason) in
        [(&desktop, FolderRejection::NotAFolder), (&windows, FolderRejection::SystemFolder)]
    {
        assert_eq!(run(&[0], true, folder).unwrap(), 1);
        for (items, in_place) in [(&[0, 1], true), (&[0, 1], false)] {
            let error = run(items, in_place, folder).unwrap_err();
            assert!(matches!(error, RestoreError::Folder(why) if why == reason), "{error}");
        }
    }
}

#[test]
fn each_disk_must_have_room() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "12345");
    p.file(r"Desktop\b.txt", "123");
    let archive = p.back_up(&presets(&["documents", "desktop"])).path;
    fs::remove_dir_all(&p.locations.documents).unwrap();
    fs::remove_dir_all(&p.locations.desktop).unwrap();
    let run = |documents, desktop| {
        let disk = |path: &Path| {
            let (root, free) =
                if path.ends_with("Desktop") { (r"D:\", desktop) } else { (r"C:\", documents) };
            Some(Disk { root: root.into(), free })
        };
        let request = Request {
            archive: &archive,
            items: &[0, 1],
            in_place: true,
            places: &HashMap::new(),
            folder: &p.out,
            locations: &p.locations,
            disk: &disk,
            bin: &NoBin,
        };
        restore::analyse(&request, &AtomicBool::new(false), &|_| {}).map(|_| ())
    };
    assert!(run(5, 3).is_ok());
    let Err(RestoreError::NoSpace { disk, needed, free }) = run(5, 2) else { panic!() };
    assert_eq!((disk, needed, free), (PathBuf::from(r"D:\"), 3, 2));
    assert!(matches!(run(4, 3), Err(RestoreError::NoSpace { needed: 5, .. })));
}

#[test]
fn the_real_locations_protect_windows_programs_and_startup() {
    let locations = Locations::from_system().unwrap();
    let is_protected = |path: &str| {
        let path = path.to_lowercase();
        locations.protected.iter().any(|p| p.to_string_lossy().to_lowercase().ends_with(&path))
    };
    for path in
        [r"\windows", r"\program files", r"\program files (x86)", r"\appdata\local\programs"]
    {
        assert!(is_protected(path), "{path}: {:?}", locations.protected);
    }
    let startups = locations
        .protected
        .iter()
        .filter(|p| p.to_string_lossy().to_lowercase().ends_with(r"start menu\programs\startup"));
    assert_eq!(startups.count(), 2, "{:?}", locations.protected);
}

// ------------------------------------------------------- Placing custom folders

/// Analyses a restore to the home locations, some of them chosen.
fn analyse_placed(
    p: &Profile,
    archive: &Path,
    items: &[usize],
    places: &[(usize, &Path)],
) -> Result<Analysis, RestoreError> {
    let request = Request {
        archive,
        items,
        in_place: true,
        places: &places.iter().map(|(item, place)| (*item, place.to_path_buf())).collect(),
        folder: &p.out.join("back"),
        locations: &p.locations,
        disk: &|_| None,
        bin: &NoBin,
    };
    restore::analyse(&request, &AtomicBool::new(false), &|_| {})
}

/// A drive letter nothing uses.
fn missing_drive() -> PathBuf {
    let free = ('D'..='Z').rev().map(|letter| PathBuf::from(format!(r"{letter}:\")));
    free.into_iter().find(|root| !root.exists()).expect("a free drive letter")
}

#[test]
fn a_custom_folder_goes_to_the_same_place_in_the_profile_of_the_current_person() {
    let old = Profile::new();
    let project = old.file(r"Projets\Été\a.txt", "a").parent().unwrap().to_path_buf();
    let archive = old.back_up(&folders(&[&project])).path;

    // The other profile still exists: its files are someone else's.
    let (p, archive) = new_computer(&archive);
    let place = p.locations.home.join(r"Projets\Été");
    let opened = restore::open(&archive, &p.locations).unwrap();
    assert_eq!(opened.items[0].home.as_ref(), Some(&place));
    assert_eq!((opened.items[0].unplaced, opened.items[0].elsewhere), (None, None));
    let analysis = analyse(&p, &archive, &[0]);
    assert_eq!(analysis.review().items[0].place, place);
    assert_eq!(carry_out(analysis).restored, 1);
    assert_eq!(fs::read(place.join("a.txt")).unwrap(), b"a");
}

#[test]
fn a_place_in_the_profile_cannot_leave_it() {
    let p = Profile::new();
    let recorded = p.dir.path().join("recorded");
    for inside in [r"..\..\x", r"C:\Windows\Temp", r"\x", "C:x", "a/../../x", r"a\nul", r"\\h\s"] {
        let claim = json!({ "folder": { "path": recorded, "inProfile": inside } });
        let archive = forge_claim(&p, claim, "x", &["x/a"]);
        let opened = restore::open(&archive, &p.locations).unwrap();
        assert_eq!(opened.items[0].home.as_ref(), Some(&recorded), "{inside}");
    }
}

#[test]
fn a_custom_folder_from_elsewhere_goes_back_there_if_that_can_exist() {
    let p = Profile::new();
    let disk = p.dir.path().join("disk");
    fs::create_dir_all(disk.join("Photos")).unwrap();
    fs::write(disk.join(r"Photos\a.jpg"), "jpg").unwrap();
    let archive = p.back_up(&folders(&[&disk.join("Photos")])).path;

    let home = || restore::open(&archive, &p.locations).unwrap().items.remove(0);
    fs::remove_dir_all(disk.join("Photos")).unwrap();
    assert_eq!(home().home, Some(disk.join("Photos")));
    assert_eq!(carry_out(analyse(&p, &archive, &[0])).restored, 1);
    assert_eq!(fs::read(disk.join(r"Photos\a.jpg")).unwrap(), b"jpg");

    // Without its parent, nothing says it belongs here.
    fs::remove_dir_all(&disk).unwrap();
    assert_eq!((home().home, home().unplaced), (None, Some(Unplaced::Missing)));
}

#[test]
fn a_custom_folder_without_a_place_waits_for_one() {
    let p = Profile::new();
    let drive = missing_drive();
    let windows = &p.locations.system_root;
    let programs = PathBuf::from(std::env::var_os("ProgramFiles").unwrap());
    for (path, why) in [
        (drive.join("Photos"), Unplaced::Missing),
        (drive.join(r"Images\Photos"), Unplaced::Missing),
        (windows.join("Photos"), Unplaced::Protected),
        (programs.join("Photos"), Unplaced::Protected),
    ] {
        let claim = json!({ "folder": { "path": path } });
        let archive = forge_claim(&p, claim, "Photos", &["Photos/a.jpg"]);
        let opened = restore::open(&archive, &p.locations).unwrap();
        let item = &opened.items[0];
        assert_eq!((&item.home, item.unplaced, item.elsewhere), (&None, Some(why), None));

        let refused = analyse_placed(&p, &archive, &[0], &[]);
        assert!(matches!(refused, Err(RestoreError::Undecided { item: 0 })), "{path:?}");
        // A separate folder needs no decision.
        assert_eq!(restore_items(&p, &archive, &[0]).problems.len(), 0);

        let chosen = p.dir.path().join(r"ailleurs\Photos");
        let analysis = analyse_placed(&p, &archive, &[0], &[(0, &chosen)]).unwrap();
        assert_eq!(analysis.review().items[0].place, chosen);
        assert_eq!(carry_out(analysis).problems.len(), 0);
        assert_eq!(fs::read(chosen.join("a.jpg")).unwrap(), b"bad");
    }
}

#[test]
fn a_chosen_place_replaces_the_proposed_one_and_is_compared_anew() {
    let p = Profile::new();
    let photos = p.file(r"Photos\a.jpg", "jpg").parent().unwrap().to_path_buf();
    let archive = p.back_up(&folders(&[&photos])).path;
    let analysis = analyse_placed(&p, &archive, &[0], &[]).unwrap();
    assert_eq!(counts(&analysis.review().items[0]), (0, 1, 0, 0));
    let other = p.dir.path().join("autre");
    let analysis = analyse_placed(&p, &archive, &[0], &[(0, &other)]).unwrap();
    assert_eq!(counts(&analysis.review().items[0]), (1, 0, 0, 0));
    carry_out(analysis);
    assert_eq!(fs::read(other.join("a.jpg")).unwrap(), b"jpg");
}

#[test]
fn a_chosen_place_is_a_folder_named_like_the_item() {
    let p = Profile::new();
    let there = p.dir.path().join("Images");
    fs::create_dir_all(there.join("photos")).unwrap();
    let place = |folder: &Path, name: &str| restore::place_in(folder, name, &p.locations);
    assert_eq!(place(&there, "Photos").unwrap(), there.join("Photos"));
    // The folder itself was picked.
    assert_eq!(place(&there.join("photos"), "Photos").unwrap(), there.join("photos"));
    // A whole drive was saved, or the archive lies about the name.
    assert_eq!(place(&there, r"D:\").unwrap(), there.join("D"));
    assert_eq!(place(&there, r"..\..\x").unwrap(), there.join("x"));

    let windows = &p.locations.system_root;
    let drive = windows.parent().unwrap();
    assert_eq!(place(drive, "Photos").unwrap(), drive.join("Photos"));
    let programs = PathBuf::from(std::env::var_os("ProgramFiles").unwrap());
    let startup = p.locations.home.join(STARTUP);
    fs::create_dir_all(&startup).unwrap();
    let detour = p.dir.path().join("detour");
    link(&detour, &startup);
    for refused in [windows, &windows.join("Temp"), &programs, &startup, &detour] {
        assert_eq!(place(refused, "Photos"), Err(FolderRejection::SystemFolder), "{refused:?}");
    }
    // Neither can Windows be reached by its own name.
    let name = windows.file_name().unwrap().to_str().unwrap();
    assert_eq!(place(drive, name), Err(FolderRejection::SystemFolder));
    assert_eq!(place(&p.dir.path().join("absent"), "x"), Err(FolderRejection::NotAFolder));
}

#[test]
fn a_chosen_place_is_checked_again_by_the_analysis() {
    let p = Profile::new();
    let photos = p.file(r"Photos\a.jpg", "jpg").parent().unwrap().to_path_buf();
    let archive = p.back_up(&folders(&[&photos])).path;
    let refused = |place: &Path| match analyse_placed(&p, &archive, &[0], &[(0, place)]) {
        Err(RestoreError::Place { item: 0, reason }) => reason,
        other => panic!("{:?}", other.map(|a| a.review().clone())),
    };
    let windows = &p.locations.system_root;
    assert_eq!(refused(&windows.join("Photos")), FolderRejection::SystemFolder);
    assert_eq!(refused(windows.parent().unwrap()), FolderRejection::SystemFolder);
    assert_eq!(refused(&missing_drive().join("Photos")), FolderRejection::NotAFolder);
    assert_eq!(refused(Path::new("Photos")), FolderRejection::NotAFolder);
}

#[test]
fn only_custom_folders_can_be_placed() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    p.file(r"AppData\Roaming\PuTTY\key", "k");
    let archive = p.back_up(&presets(&["documents", "putty"])).path;
    let other = p.dir.path().join("autre");
    let analysis =
        analyse_placed(&p, &archive, &[0, 1], &[(0, &other), (1, &other.join("b"))]).unwrap();
    let places: Vec<_> = analysis.review().items.iter().map(|i| i.place.clone()).collect();
    assert_eq!(places, [p.locations.documents.clone(), p.locations.roaming.join("PuTTY")]);
}

#[test]
fn items_cannot_share_a_place() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    p.file(r"AppData\Roaming\PuTTY\key", "k");
    let one = p.file(r"Un\a.txt", "1").parent().unwrap().to_path_buf();
    let two = p.file(r"Deux\a.txt", "2").parent().unwrap().to_path_buf();
    let selection =
        Selection { presets: presets(&["documents", "putty"]).presets, ..folders(&[&one, &two]) };
    let archive = p.back_up(&selection).path;
    let overlap = |items: &[usize], places: &[(usize, &Path)]| match analyse_placed(
        &p, &archive, items, places,
    ) {
        Err(RestoreError::Overlap { items }) => Some(items),
        Err(error) => panic!("{error}"),
        Ok(_) => None,
    };
    let all = [0, 1, 2, 3];
    let documents = &p.locations.documents;
    let shouted = PathBuf::from(one.to_str().unwrap().to_uppercase());
    let detour = p.dir.path().join("detour");
    link(&detour, &one);
    assert_eq!(overlap(&all, &[]), None);
    assert_eq!(overlap(&all, &[(3, &one)]), Some([2, 3]));
    assert_eq!(overlap(&all, &[(3, &shouted)]), Some([2, 3]));
    assert_eq!(overlap(&all, &[(3, &detour)]), Some([2, 3]));
    assert_eq!(overlap(&all, &[(3, &one.join("Deux"))]), Some([2, 3]));
    assert_eq!(overlap(&all, &[(3, one.parent().unwrap())]), Some([0, 3]));
    assert_eq!(overlap(&all, &[(3, &documents.join("Deux"))]), Some([0, 3]));
    assert_eq!(overlap(&all, &[(3, &p.locations.roaming.join(r"PuTTY\x"))]), Some([1, 3]));
    // Side by side is fine, and so is the place of an item left out.
    assert_eq!(overlap(&all, &[(3, &one.with_file_name("Unique"))]), None);
    assert_eq!(overlap(&[0, 1, 3], &[(3, &one)]), None);
}

#[test]
fn a_folder_can_be_placed_next_to_files_matched_one_by_one() {
    let p = Profile::new();
    p.file(r"Documents\perso.kdbx", "1");
    let photos = p.file(r"Photos\a.jpg", "jpg").parent().unwrap().to_path_buf();
    let selection =
        Selection { presets: presets(&["keepass-documents"]).presets, ..folders(&[&photos]) };
    let archive = p.back_up(&selection).path;
    let place = p.locations.documents.join("Photos");
    assert!(analyse_placed(&p, &archive, &[0, 1], &[(1, &place)]).is_ok());
}

// ------------------------------------------------------------- Settling conflicts

/// A profile whose `lettre.txt` was edited since the backup, its archive, and a
/// Recycle Bin.
fn conflict() -> (Profile, PathBuf, FolderBin) {
    let p = Profile::new();
    p.file(r"Documents\lettre.txt", "archived");
    let archive = p.back_up(&presets(&["documents"])).path;
    p.file(r"Documents\lettre.txt", "edited since");
    let bin = FolderBin(p.out.join("bin"));
    (p, archive, bin)
}

fn analyse_with(p: &Profile, archive: &Path, bin: &dyn RecycleBin) -> Analysis {
    let folder = &p.out.join("back");
    let locations = &p.locations;
    let request = Request {
        archive,
        items: &[0],
        in_place: true,
        places: &HashMap::new(),
        folder,
        locations,
        disk: &|_| None,
        bin,
    };
    restore::analyse(&request, &AtomicBool::new(false), &|_| {}).unwrap()
}

fn documents(p: &Profile) -> Vec<(String, String)> {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    tree(&p.locations.documents).into_iter().map(|(name, c)| (name, text(c))).collect()
}

fn expect(files: &[(&str, &str)]) -> Vec<(String, String)> {
    files.iter().map(|(name, content)| (name.to_string(), content.to_string())).collect()
}

/// Changes the date an archive says it was made.
fn dated(archive: &Path, date: &str) -> PathBuf {
    let mut old = zip::ZipArchive::new(File::open(archive).unwrap()).unwrap();
    let to = archive.with_file_name("dated.zip");
    let mut new = ZipWriter::new(File::create(&to).unwrap());
    new.set_comment(SIGNATURE).unwrap();
    for index in 0..old.len() {
        let mut entry = old.by_index(index).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut content = Vec::new();
        io::Read::read_to_end(&mut entry, &mut content).unwrap();
        if name == MANIFEST {
            let mut manifest: serde_json::Value = serde_json::from_slice(&content).unwrap();
            manifest["createdAt"] = date.into();
            content = serde_json::to_vec(&manifest).unwrap();
        }
        new.start_file(name, SimpleFileOptions::default()).unwrap();
        new.write_all(&content).unwrap();
    }
    new.finish().unwrap();
    to
}

#[test]
fn replacing_sends_the_current_file_to_the_bin() {
    let (p, archive, bin) = conflict();
    let analysis = analyse_with(&p, &archive, &bin);
    let review = analysis.review();
    assert_eq!(review.different, ["Documents/lettre.txt"]);
    assert_eq!((review.replace_bytes, review.copy_bytes, review.copied), (8, 8, 0));
    assert!(review.unrecyclable.is_empty());

    let report = settle(analysis, Conflicts::Replace, &bin);
    assert_eq!((report.replaced, report.erased, report.different), (1, 0, 0));
    assert_eq!((report.restored, report.restored_bytes, report.remaining), (0, 8, 0));
    assert!(report.problems.is_empty());
    assert_eq!(documents(&p), expect(&[("lettre.txt", "archived")]));
    assert_eq!(fs::read(bin.0.join("lettre.txt")).unwrap(), b"edited since");
}

#[test]
fn keeping_mine_touches_nothing() {
    let (p, archive, bin) = conflict();
    let report = settle(analyse_with(&p, &archive, &bin), Conflicts::Keep, &bin);
    assert_eq!((report.different, report.replaced, report.kept_twice), (1, 0, 0));
    assert_eq!(documents(&p), expect(&[("lettre.txt", "edited since")]));
    assert!(!bin.0.exists());
}

#[test]
fn without_a_bin_replacing_is_announced_as_final() {
    let (p, archive, _) = conflict();
    let analysis = analyse_with(&p, &archive, &NoBin);
    assert_eq!(analysis.review().unrecyclable, ["Documents/lettre.txt"]);
    let report = settle(analysis, Conflicts::Replace, &NoBin);
    assert_eq!((report.replaced, report.erased), (1, 1));
    assert_eq!(documents(&p), expect(&[("lettre.txt", "archived")]));
}

/// A Recycle Bin that promises, then does something else.
struct BadBin<F: Fn(&Path) -> io::Result<PathBuf>>(F);

impl<F: Fn(&Path) -> io::Result<PathBuf> + Send + Sync> RecycleBin for BadBin<F> {
    fn takes(&self, _: &Path, _: u64) -> bool {
        true
    }

    fn recycle(&self, file: &Path) -> io::Result<PathBuf> {
        (self.0)(file)
    }
}

#[test]
fn a_file_the_bin_refuses_after_all_stays() {
    let (p, archive, _) = conflict();
    let bin = BadBin(|_| Err(io::Error::other("full")));
    let analysis = analyse_with(&p, &archive, &bin);
    assert!(analysis.review().unrecyclable.is_empty());
    let report = settle(analysis, Conflicts::Replace, &bin);
    assert_eq!(problems(&report), [("Documents/lettre.txt", Reason::NotRecycled)]);
    assert_eq!((report.replaced, report.remaining), (0, 0));
    assert_eq!(documents(&p), expect(&[("lettre.txt", "edited since")]));
}

#[test]
fn a_file_comes_back_from_the_bin_when_its_replacement_cannot_take_its_place() {
    let (p, archive, bin) = conflict();
    let held = std::sync::Mutex::new(None);
    let bad = BadBin(|file| {
        // Something, an antivirus for example, holds the replacement.
        let partial = file.with_file_name("~archiveme.partial");
        *held.lock().unwrap() =
            Some(fs::OpenOptions::new().read(true).share_mode(3).open(partial)?);
        bin.recycle(file)
    });
    let report = settle(analyse_with(&p, &archive, &bad), Conflicts::Replace, &bad);
    assert_eq!(problems(&report), [("Documents/lettre.txt", Reason::Locked)]);
    assert_eq!(report.replaced, 0);
    let current = fs::read(p.locations.documents.join("lettre.txt")).unwrap();
    assert_eq!(current, b"edited since");
    assert_eq!(fs::read_dir(&bin.0).unwrap().count(), 0);
}

#[test]
fn when_someone_takes_the_place_meanwhile_the_report_says_where_the_file_is() {
    let (p, archive, bin) = conflict();
    let bad = BadBin(|file| {
        let recycled = bin.recycle(file)?;
        fs::write(file, "a third version")?;
        Ok(recycled)
    });
    let report = settle(analyse_with(&p, &archive, &bad), Conflicts::Replace, &bad);
    assert_eq!(problems(&report), [("Documents/lettre.txt", Reason::InBin)]);
    assert_eq!(documents(&p), expect(&[("lettre.txt", "a third version")]));
    assert_eq!(fs::read(bin.0.join("lettre.txt")).unwrap(), b"edited since");
}

#[test]
fn a_file_open_in_another_program_is_not_replaced() {
    for with_bin in [true, false] {
        let (p, archive, bin) = conflict();
        let bin: &dyn RecycleBin = if with_bin { &bin } else { &NoBin };
        // As Word does: others may read it. It could even be renamed.
        let _open = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .share_mode(if with_bin { 1 } else { 7 })
            .open(p.locations.documents.join("lettre.txt"))
            .unwrap();
        let report = settle(analyse_with(&p, &archive, bin), Conflicts::Replace, bin);
        assert_eq!(problems(&report), [("Documents/lettre.txt", Reason::Locked)]);
        assert_eq!(documents(&p), expect(&[("lettre.txt", "edited since")]));
    }
}

#[test]
fn a_conflict_that_changed_since_the_review_is_left_alone() {
    for conflicts in [Conflicts::Keep, Conflicts::Replace, Conflicts::KeepBoth] {
        let (p, archive, bin) = conflict();
        let analysis = analyse_with(&p, &archive, &bin);
        p.file(r"Documents\lettre.txt", "edited once more");
        let report = settle(analysis, conflicts, &bin);
        assert_eq!(problems(&report), [("Documents/lettre.txt", Reason::Changed)]);
        assert_eq!(documents(&p), expect(&[("lettre.txt", "edited once more")]));
        assert!(!bin.0.exists());
    }
}

#[test]
fn keeping_both_names_the_copy_after_the_archive_only_once() {
    let (p, archive, bin) = conflict();
    let archive = dated(&archive, "2026-12-25T23:30:00+01:00");
    let both = || {
        let analysis = analyse_with(&p, &archive, &bin);
        let (copied, bytes) = (analysis.review().copied, analysis.review().copy_bytes);
        let report = settle(analysis, Conflicts::KeepBoth, &bin);
        assert!(report.problems.is_empty());
        assert_eq!((report.kept_twice, report.different, report.replaced), (1, 0, 0));
        (copied, bytes, report.restored_bytes)
    };
    let twice = expect(&[
        ("lettre (archive du 2026-12-25).txt", "archived"),
        ("lettre.txt", "edited since"),
    ]);
    assert_eq!(both(), (0, 8, 8));
    assert_eq!(documents(&p), twice);
    // Running again adds nothing, even once the first file changed again.
    assert_eq!(both(), (1, 0, 0));
    assert_eq!(documents(&p), twice);
    assert!(!bin.0.exists());

    // The copy was edited, at the same length: it is not the archive's any more.
    p.file(r"Documents\lettre (archive du 2026-12-25).txt", "ARCHIVED");
    let thrice = expect(&[
        ("lettre (archive du 2026-12-25) (2).txt", "archived"),
        ("lettre (archive du 2026-12-25).txt", "ARCHIVED"),
        ("lettre.txt", "edited since"),
    ]);
    assert_eq!(both(), (0, 8, 8));
    assert_eq!(documents(&p), thrice);
    assert_eq!(both(), (1, 0, 0));
    assert_eq!(documents(&p), thrice);
}

#[test]
fn a_copy_never_takes_the_name_of_an_archived_file() {
    let p = Profile::new();
    let copy = r"Documents\Notes (archive du 2026-12-25)";
    p.file(r"Documents\Notes", "archived");
    p.file(copy, "also archived");
    p.file(r"Documents\.bashrc", "archived");
    let archive = dated(&p.back_up(&presets(&["documents"])).path, "2026-12-25T10:00:00+01:00");
    p.file(r"Documents\Notes", "edited");
    p.file(r"Documents\.bashrc", "edited");
    fs::remove_file(p.locations.home.join(copy)).unwrap();
    let report = settle(analyse_with(&p, &archive, &NoBin), Conflicts::KeepBoth, &NoBin);
    assert_eq!((report.restored, report.kept_twice, report.problems.len()), (1, 2, 0));
    assert_eq!(
        documents(&p),
        expect(&[
            (".bashrc", "edited"),
            (".bashrc (archive du 2026-12-25)", "archived"),
            ("Notes", "edited"),
            ("Notes (archive du 2026-12-25)", "also archived"),
            ("Notes (archive du 2026-12-25) (2)", "archived"),
        ])
    );
}

#[test]
fn room_is_checked_for_the_choice_made() {
    let (p, archive, bin) = conflict();
    let analysis = analyse_with(&p, &archive, &bin);
    let disk = |free| move |_: &Path| Some(Disk { root: r"D:\".into(), free });
    analysis.check_space(&Conflicts::Keep.into(), &disk(0)).unwrap();
    for conflicts in [Conflicts::Replace, Conflicts::KeepBoth] {
        analysis.check_space(&conflicts.into(), &disk(8)).unwrap();
        let error = analysis.check_space(&conflicts.into(), &disk(7)).unwrap_err();
        assert!(matches!(error, RestoreError::NoSpace { needed: 8, free: 7, .. }), "{error:?}");
    }
}

// ------------------------------------------------------------- Application data

/// Two versions of an application, one changed since the backup and one
/// deleted, the archive, and a Recycle Bin.
fn applications() -> (Profile, PathBuf, FolderBin) {
    let p = Profile::new();
    p.file(r"AppData\Roaming\JetBrains\PyCharm1\o.xml", "archived");
    p.file(r"AppData\Roaming\JetBrains\PyCharm1\sub\k.xml", "archived too");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2\o.xml", "second");
    let archive = p.back_up(&presets(&["pycharm-config"])).path;
    p.file(r"AppData\Roaming\JetBrains\PyCharm1\o.xml", "current");
    p.file(r"AppData\Roaming\JetBrains\PyCharm1\new.xml", "since then");
    fs::remove_file(jetbrains(&p).join(r"PyCharm1\sub\k.xml")).unwrap();
    fs::remove_dir_all(jetbrains(&p).join("PyCharm2")).unwrap();
    let bin = FolderBin(p.out.join("bin"));
    (p, archive, bin)
}

fn jetbrains(p: &Profile) -> PathBuf {
    p.locations.roaming.join("JetBrains")
}

fn replacing(items: &[usize]) -> Choices {
    Choices { conflicts: Conflicts::Keep, replace: items.iter().copied().collect() }
}

fn choose(analysis: Analysis, items: &[usize], bin: &dyn RecycleBin) -> Report {
    answer(analysis, items, bin, &|_| Answer::Skip)
}

fn answer(
    analysis: Analysis,
    items: &[usize],
    bin: &dyn RecycleBin,
    ask: &dyn Fn(usize) -> Answer,
) -> Report {
    analysis.restore(&replacing(items), bin, &AtomicBool::new(false), &|_| {}, ask)
}

fn never_open(_: usize) -> Answer {
    unreachable!("nothing is open")
}

const OLD: [(&str, &str); 2] = [("new.xml", "since then"), ("o.xml", "current")];
const NEW: [(&str, &str); 2] = [("o.xml", "archived"), ("sub/k.xml", "archived too")];

/// Fails unless the first version holds exactly this, next to nothing left by
/// the exchange.
#[track_caller]
fn assert_data(p: &Profile, expected: &[(&str, &str)]) {
    let text = |bytes| String::from_utf8(bytes).unwrap();
    let found: Vec<_> =
        tree(&jetbrains(p).join("PyCharm1")).into_iter().map(|(n, c)| (n, text(c))).collect();
    assert_eq!(found, expect(expected));
    let beside = fs::read_dir(jetbrains(p)).unwrap().flatten().map(|e| e.file_name());
    let beside: Vec<_> = beside.filter(|n| n != "PyCharm1" && n != "PyCharm2").collect();
    assert!(beside.is_empty(), "{beside:?}");
}

#[test]
fn application_data_is_kept_unless_asked_and_each_version_is_its_own() {
    let (p, archive, bin) = applications();
    let analysis = analyse_with(&p, &archive, &bin);
    let review = analysis.review();
    let [first, second] = &review.applications[..] else { panic!("{review:?}") };
    assert_eq!((first.place.clone(), second.place.clone()), {
        (jetbrains(&p).join("PyCharm1"), jetbrains(&p).join("PyCharm2"))
    });
    assert_eq!((first.state, first.files, first.bytes), (Presence::Different, 2, 20));
    assert_eq!((first.current_files, first.current_bytes), (2, 17));
    assert_eq!((first.recyclable, first.damaged), (true, 0));
    assert_eq!((second.state, second.files), (Presence::Absent, 1));
    // What needs a decision is not announced as restored.
    assert_eq!((review.absent, review.absent_bytes, review.different.len()), (1, 6, 0));
    assert_eq!(counts(&review.items[0]), (1, 0, 0, 0));
    assert_data(&p, &OLD);

    let report = settle(analysis, Conflicts::Replace, &bin);
    assert_eq!(report.applications, [Outcome::Kept, Outcome::Restored]);
    assert_eq!((report.end, report.restored, report.remaining), (End::Completed, 1, 0));
    assert_data(&p, &OLD);
    assert_eq!(fs::read(jetbrains(&p).join(r"PyCharm2\o.xml")).unwrap(), b"second");
    assert!(!bin.0.exists());
}

#[test]
fn replaced_application_data_leaves_no_mixture_and_goes_to_the_bin_whole() {
    let (p, archive, bin) = applications();
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_eq!(report.applications, [Outcome::Replaced, Outcome::Restored]);
    assert_eq!((report.restored, report.restored_bytes, report.remaining), (3, 26, 0));
    assert!(report.problems.is_empty(), "{:?}", report.problems);
    assert_data(&p, &NEW);
    let binned = tree(&bin.0).into_keys().collect::<Vec<_>>();
    // A name of its own: taken out of the bin, it does not mix with the new.
    let old = "PyCharm1 (avant restauration)";
    assert_eq!(binned, [format!("{old}/new.xml"), format!("{old}/o.xml")]);

    // Again: nothing to ask, nothing to do.
    let analysis = analyse_with(&p, &archive, &bin);
    let states: Vec<_> = analysis.review().applications.iter().map(|a| a.state).collect();
    assert_eq!(states, [Presence::Identical, Presence::Identical]);
    assert_eq!((analysis.review().absent, analysis.review().identical), (0, 3));
    let report = choose(analysis, &[0, 1], &bin);
    assert_eq!(report.applications, [Outcome::Identical, Outcome::Identical]);
    assert_eq!((report.identical, report.restored, report.remaining), (3, 0, 0));
}

#[test]
fn identical_application_data_that_changed_since_the_review_is_reported() {
    let (p, archive, bin) = applications();
    choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    let analysis = analyse_with(&p, &archive, &bin);
    fs::remove_file(jetbrains(&p).join(r"PyCharm1\sub\k.xml")).unwrap();
    let report = choose(analysis, &[], &bin);
    assert_eq!(report.applications, [Outcome::Failed, Outcome::Identical]);
    assert_eq!(problems(&report), [("PyCharm (réglages)/PyCharm1", Reason::Changed)]);
    assert_eq!((report.identical, report.remaining), (1, 0));
}

#[test]
fn an_archive_tells_what_was_excluded_from_each_item() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    p.file(r"AppData\Roaming\PuTTY\key", "k");
    p.file(r"AppData\Roaming\PuTTY\x.log", "l");
    p.file(r"AppData\Roaming\PuTTY\logs.log\y", "l");
    let selection =
        Selection { exclusions: vec!["*.log".into()], ..presets(&["documents", "putty"]) };
    let contents = restore::open(&p.back_up(&selection).path, &p.locations).unwrap();
    assert_eq!(contents.items.iter().map(|i| i.excluded).collect::<Vec<_>>(), [0, 2]);
}

#[test]
fn one_file_more_makes_application_data_different() {
    let (p, archive, bin) = applications();
    choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    p.file(r"AppData\Roaming\JetBrains\PyCharm1\sub\more.xml", "");
    assert_eq!(
        analyse_with(&p, &archive, &bin).review().applications[0].state,
        Presence::Different
    );
}

#[test]
fn cancelling_at_any_file_leaves_application_data_as_it_was() {
    let files = [r"a.bin", r"b.bin", r"c\d.bin"];
    for stop_at in 0..3 {
        let p = Profile::new();
        for name in files {
            p.file(&format!(r"AppData\Roaming\Code\{name}"), vec![7; 3_000_000]);
        }
        let archive = p.back_up(&presets(&["vscode"])).path;
        for name in files {
            p.file(&format!(r"AppData\Roaming\Code\{name}"), "current");
        }
        let code = p.locations.roaming.join("Code");
        let before = tree(&code);
        let bin = FolderBin(p.out.join("bin"));
        let cancel = AtomicBool::new(false);
        let analysis = analyse_with(&p, &archive, &bin);
        let report = analysis.restore(
            &replacing(&[0]),
            &bin,
            &cancel,
            &|progress| {
                assert_eq!(tree(&code), before);
                if progress.done_files == stop_at && progress.done_bytes % 3_000_000 != 0 {
                    cancel.store(true, Ordering::Relaxed);
                }
                std::thread::sleep(Duration::from_millis(120));
            },
            &never_open,
        );
        assert_eq!((report.end, report.restored), (End::Cancelled, 0), "{stop_at}");
        assert_eq!((report.applications, report.remaining), (vec![Outcome::NotReached], 3));
        assert_eq!(tree(&code), before);
        assert_eq!(fs::read_dir(&p.locations.roaming).unwrap().count(), 1);
        assert!(!bin.0.exists());
    }
}

#[test]
fn an_open_application_keeps_its_data() {
    let (p, archive, bin) = applications();
    let file = jetbrains(&p).join(r"PyCharm1\new.xml");
    // As a program does that lets others read, or delete, what it uses.
    for sharing in [0, 1, 1 | 2, 1 | 2 | 4] {
        let analysis = analyse_with(&p, &archive, &bin);
        let held = File::options().read(true).write(true).share_mode(sharing).open(&file).unwrap();
        let report = choose(analysis, &[0], &bin);
        assert_eq!(report.applications, [Outcome::Failed, Outcome::Restored], "{sharing}");
        assert_eq!(problems(&report), [("PyCharm (réglages)/PyCharm1", Reason::Open)]);
        assert_eq!(report.remaining, 0);
        drop(held);
        assert_data(&p, &OLD);
        fs::remove_dir_all(jetbrains(&p).join("PyCharm2")).unwrap();
    }
    assert!(!bin.0.exists());
}

/// Holds a file as an application would.
fn hold(file: &Path) -> File {
    File::options().read(true).write(true).share_mode(1).open(file).unwrap()
}

#[test]
fn closing_the_application_and_trying_again_replaces_its_data() {
    let (p, archive, bin) = applications();
    let held = std::cell::RefCell::new(Some(hold(&jetbrains(&p).join(r"PyCharm1\new.xml"))));
    let asked = std::cell::RefCell::new(Vec::new());
    let report = answer(analyse_with(&p, &archive, &bin), &[0], &bin, &|application| {
        // Nothing moves, and nothing else goes on, while it waits.
        assert_data(&p, &OLD);
        assert!(!jetbrains(&p).join("PyCharm2").exists());
        asked.borrow_mut().push(application);
        // Not closed the first time, whatever the person says.
        if asked.borrow().len() == 2 {
            held.borrow_mut().take();
        }
        Answer::Retry
    });
    assert_eq!(asked.into_inner(), [0, 0]);
    assert_eq!(report.applications, [Outcome::Replaced, Outcome::Restored]);
    assert_eq!((report.end, report.problems.len()), (End::Completed, 0));
    assert_data(&p, &NEW);
}

#[test]
fn an_application_opened_during_the_copy_is_waited_for_without_copying_again() {
    let p = Profile::new();
    let roaming = &p.locations.roaming;
    for name in ["a", "b", "c"] {
        p.file(&format!(r"AppData\Roaming\Code\{name}"), vec![7; 3_000_000]);
    }
    let archive = p.back_up(&presets(&["vscode"])).path;
    let archived = tree(&roaming.join("Code"));
    let current = p.file(r"AppData\Roaming\Code\a", "current");
    let bin = FolderBin(p.out.join("bin"));
    let staged = roaming.join(r"~archiveme.partial\Code");
    let held = std::sync::Mutex::new(None);
    let asked = std::cell::Cell::new(0);
    let notify = |progress: archiveme_core::archive::Progress| {
        assert!(progress.done_files <= progress.total_files);
        let mut held = held.lock().unwrap();
        if held.is_none() && staged.join("a").exists() {
            *held = Some(hold(&current));
        }
        std::thread::sleep(Duration::from_millis(120));
    };
    let ask = |_| {
        assert_eq!(tree(&staged), archived);
        assert_eq!(fs::read(&current).unwrap(), b"current");
        asked.set(asked.get() + 1);
        held.lock().unwrap().take();
        Answer::Retry
    };
    let analysis = analyse_with(&p, &archive, &bin);
    let report = analysis.restore(&replacing(&[0]), &bin, &AtomicBool::new(false), &notify, &ask);
    assert_eq!((asked.get(), report.applications), (1, vec![Outcome::Replaced]));
    assert_eq!(tree(&roaming.join("Code")), archived);
    assert_eq!(fs::read_dir(roaming).unwrap().count(), 1);
}

#[test]
fn a_restore_can_be_cancelled_while_it_waits_for_an_application() {
    // Whatever it answers, which nobody chose.
    for answer in [Answer::Retry, Answer::Skip] {
        let (p, archive, bin) = applications();
        let held = hold(&jetbrains(&p).join(r"PyCharm1\new.xml"));
        let cancel = AtomicBool::new(false);
        let ask = |_| {
            cancel.store(true, Ordering::Relaxed);
            answer
        };
        let analysis = analyse_with(&p, &archive, &bin);
        let report = analysis.restore(&replacing(&[0]), &bin, &cancel, &|_| {}, &ask);
        drop(held);
        assert_eq!((report.end, report.problems.len()), (End::Cancelled, 0));
        assert_eq!(report.applications, [Outcome::NotReached; 2]);
        assert_eq!(report.remaining, 3);
        assert_data(&p, &OLD);
        assert!(!jetbrains(&p).join("PyCharm2").exists());
    }
}

#[test]
fn data_that_was_skipped_misses_nothing_of_a_damaged_archive() {
    let p = Profile::new();
    let current = p.file(r"AppData\Roaming\Code\a.txt", "current");
    let entries = ["Code/a.txt", "Code/nul"];
    let archive = forge_claim(&p, json!({ "preset": "vscode" }), "Code", &entries);
    let analysis = analyse_with(&p, &archive, &NoBin);
    let held = hold(&current);
    let report = choose(analysis, &[0], &NoBin);
    drop(held);
    assert_eq!(problems(&report), [("Code", Reason::Open)]);
    assert_eq!(fs::read(&current).unwrap(), b"current");
}

#[test]
fn current_data_comes_back_when_the_new_cannot_take_its_place() {
    let p = Profile::new();
    let code = p.locations.roaming.join("Code");
    for name in ["a", "b", "c"] {
        p.file(&format!(r"AppData\Roaming\Code\{name}"), vec![7; 3_000_000]);
    }
    let archive = p.back_up(&presets(&["vscode"])).path;
    p.file(r"AppData\Roaming\Code\a", "current");
    let before = tree(&code);
    let bin = FolderBin(p.out.join("bin"));
    let staged = p.locations.roaming.join(r"~archiveme.partial\Code\a");
    let held = std::sync::Mutex::new(None);
    let analysis = analyse_with(&p, &archive, &bin);
    let report = analysis.restore(
        &replacing(&[0]),
        &bin,
        &AtomicBool::new(false),
        &|_| {
            // An antivirus that does not let go of what was just written.
            let mut held = held.lock().unwrap();
            if held.is_none() && staged.exists() {
                *held = Some(File::options().read(true).share_mode(7).open(&staged).unwrap());
            }
            std::thread::sleep(Duration::from_millis(120));
        },
        &never_open,
    );
    assert!(held.lock().unwrap().take().is_some());
    assert_eq!(report.applications, [Outcome::Failed]);
    assert_eq!(report.problems.len(), 1);
    assert_eq!(tree(&code), before);
    assert!(!p.locations.roaming.join("Code (avant restauration)").exists());
    assert!(!bin.0.exists());
}

/// A bin that said yes and then does something else.
struct Unreliable<F: Fn(&Path) -> io::Result<PathBuf> + Send + Sync>(F);

impl<F: Fn(&Path) -> io::Result<PathBuf> + Send + Sync> RecycleBin for Unreliable<F> {
    fn takes(&self, _: &Path, _: u64) -> bool {
        true
    }

    fn recycle(&self, file: &Path) -> io::Result<PathBuf> {
        self.0(file)
    }
}

#[test]
fn current_data_comes_back_when_the_bin_refuses_it() {
    let (p, archive, _) = applications();
    for claims in [true, false] {
        let bin =
            Unreliable(
                |file: &Path| {
                    if claims { Ok(file.to_path_buf()) } else { Err(io::Error::other("no")) }
                },
            );
        let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
        assert_eq!(report.applications[0], Outcome::Failed);
        assert_eq!(problems(&report), [("PyCharm (réglages)/PyCharm1", Reason::NotRecycled)]);
        assert_data(&p, &OLD);
    }
}

#[test]
fn data_that_is_no_longer_whole_never_comes_back() {
    let (p, archive, _) = applications();
    let bin = Unreliable(|file: &Path| {
        fs::remove_file(file.join("new.xml"))?;
        Err(io::Error::other("stopped halfway"))
    });
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_eq!(report.applications[0], Outcome::SetAside);
    let aside = jetbrains(&p).join("PyCharm1 (avant restauration)");
    let [problem] = &report.problems[..] else { panic!("{:?}", report.problems) };
    assert_eq!((problem.reason, Path::new(&problem.detail)), (Reason::OldAside, &*aside));
    assert_eq!(fs::read(aside.join("o.xml")).unwrap(), b"current");
    fs::remove_dir_all(aside).unwrap();
    assert_data(&p, &NEW);
}

#[test]
fn an_application_started_during_the_exchange_loses_nothing() {
    let (p, archive, _) = applications();
    let held = std::sync::Mutex::new(None);
    let new = jetbrains(&p).join(r"PyCharm1\o.xml");
    let bin = Unreliable(|_: &Path| {
        *held.lock().unwrap() = Some(File::open(&new)?);
        Err(io::Error::other("no"))
    });
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    held.lock().unwrap().take().unwrap();
    assert_eq!(report.applications[0], Outcome::SetAside);
    assert_eq!(problems(&report), [("PyCharm (réglages)/PyCharm1", Reason::OldAside)]);
    let aside = jetbrains(&p).join("PyCharm1 (avant restauration)");
    assert_eq!(tree(&aside).len(), 2);
    // A second one gets another name.
    let report = choose(analyse_with(&p, &archive, &bin), &[], &bin);
    assert_eq!(report.applications[0], Outcome::Identical);
    fs::write(&new, "used").unwrap();
    choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert!(jetbrains(&p).join("PyCharm1 (avant restauration 2)").is_dir());
    assert_eq!(tree(&aside).len(), 2);
}

#[test]
fn without_a_bin_replacing_application_data_is_announced_as_final() {
    let (p, archive, _) = applications();
    let analysis = analyse_with(&p, &archive, &NoBin);
    assert!(!analysis.review().applications[0].recyclable);
    assert!(analysis.review().applications[1].recyclable, "there is nothing to lose");
    let report = choose(analysis, &[0], &NoBin);
    assert_eq!(report.applications[0], Outcome::Erased);
    assert_data(&p, &NEW);
}

#[test]
fn the_bin_is_asked_about_all_the_data_at_once() {
    struct Small(std::sync::Mutex<Vec<(PathBuf, u64)>>);
    impl RecycleBin for Small {
        fn takes(&self, file: &Path, size: u64) -> bool {
            self.0.lock().unwrap().push((file.to_path_buf(), size));
            size < 17
        }
        fn recycle(&self, _: &Path) -> io::Result<PathBuf> {
            unreachable!()
        }
    }
    let (p, archive, _) = applications();
    let bin = Small(Default::default());
    assert!(!analyse_with(&p, &archive, &bin).review().applications[0].recyclable);
    let asked = bin.0.into_inner().unwrap();
    let [(path, 17)] = &asked[..] else { panic!("{asked:?}") };
    assert!(path.ends_with(r"PyCharm1 (avant restauration)\new.xml"), "{path:?}");
}

#[test]
fn a_damaged_archive_is_announced_and_never_replaces_everything_with_nothing() {
    let claim = |p: &Profile, entries: &[&str]| {
        forge_claim(p, json!({ "preset": "vscode" }), "Code", entries)
    };
    let p = Profile::new();
    let current = p.file(r"AppData\Roaming\Code\a.txt", "current");
    let bin = FolderBin(p.out.join("bin"));
    let archive = claim(&p, &["Code/a.txt", "Code/nul", "Code/../../evil"]);
    let analysis = analyse_with(&p, &archive, &bin);
    let data = &analysis.review().applications[0];
    assert_eq!((data.state, data.files, data.damaged), (Presence::Different, 1, 2));
    assert_eq!(analysis.review().problems.len(), 2);
    // Kept data misses nothing, whatever the archive lacks.
    let report = choose(analysis, &[], &bin);
    assert_eq!((report.problems.len(), report.applications[0]), (0, Outcome::Kept));
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_eq!((report.problems.len(), report.applications[0]), (2, Outcome::Replaced));
    assert_eq!(fs::read(&current).unwrap(), b"bad");

    let archive = claim(&p, &["Code/nul"]);
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_eq!(report.applications[0], Outcome::Kept);
    assert_eq!(fs::read(&current).unwrap(), b"bad");
    fs::remove_dir_all(p.locations.roaming.join("Code")).unwrap();
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_eq!((report.problems.len(), report.applications[0]), (1, Outcome::Failed));
}

#[test]
fn application_data_that_appeared_since_the_review_is_left_alone() {
    let (p, archive, bin) = applications();
    let analysis = analyse_with(&p, &archive, &bin);
    let started = p.file(r"AppData\Roaming\JetBrains\PyCharm2\mine.xml", "mine");
    let report = choose(analysis, &[], &bin);
    assert_eq!(report.applications[1], Outcome::Failed);
    assert_eq!(problems(&report), [("PyCharm (réglages)/PyCharm2", Reason::Changed)]);
    assert_eq!(fs::read(started).unwrap(), b"mine");
    assert_eq!(tree(&jetbrains(&p).join("PyCharm2")).len(), 1);
    assert_data(&p, &OLD);
}

#[test]
fn folders_without_files_are_not_data() {
    let (p, archive, bin) = applications();
    fs::create_dir_all(jetbrains(&p).join(r"PyCharm2\a\b")).unwrap();
    let analysis = analyse_with(&p, &archive, &bin);
    assert_eq!(analysis.review().applications[1].state, Presence::Absent);
    let report = choose(analysis, &[], &bin);
    assert_eq!(report.applications[1], Outcome::Restored);
    assert!(!jetbrains(&p).join(r"PyCharm2\a").exists());
}

#[test]
fn what_a_killed_restore_left_is_cleared_without_following_links() {
    let (p, archive, bin) = applications();
    let precious = p.file(r"Precious\a.txt", "a");
    let left = jetbrains(&p).join("~archiveme.partial");
    fs::create_dir_all(left.join("PyCharm1")).unwrap();
    fs::write(left.join(r"PyCharm1\stale.xml"), "stale").unwrap();
    choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_data(&p, &NEW);

    p.file(r"AppData\Roaming\JetBrains\PyCharm1\o.xml", "used");
    link(&left, precious.parent().unwrap());
    let bin = FolderBin(p.out.join("bin 2"));
    choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_data(&p, &NEW);
    assert_eq!(fs::read(precious).unwrap(), b"a");
}

#[test]
fn application_data_someone_moved_elsewhere_stays_there() {
    let (p, archive, bin) = applications();
    let (place, moved) = (jetbrains(&p).join("PyCharm1"), p.dir.path().join("moved"));
    fs::rename(&place, &moved).unwrap();
    link(&place, &moved);
    let report = choose(analyse_with(&p, &archive, &bin), &[0], &bin);
    assert_eq!(report.applications[0], Outcome::Replaced);
    assert!(fs::symlink_metadata(&place).unwrap().is_symlink());
    assert_eq!(tree(&moved).into_keys().collect::<Vec<_>>(), ["o.xml", "sub/k.xml"]);
}

#[test]
fn room_is_checked_for_the_temporary_copies() {
    let (p, archive, bin) = applications();
    let disk = |free| move |_: &Path| Some(Disk { root: r"C:\".into(), free });
    let analysis = analyse_with(&p, &archive, &bin);
    analysis.check_space(&replacing(&[]), &disk(6)).unwrap();
    analysis.check_space(&replacing(&[0]), &disk(26)).unwrap();
    for (choices, free, wanted) in [(replacing(&[]), 5, 6), (replacing(&[0]), 25, 26)] {
        let error = analysis.check_space(&choices, &disk(free)).unwrap_err();
        assert!(matches!(error, RestoreError::NoSpace { needed, .. } if needed == wanted));
    }
}

#[test]
fn a_separate_folder_takes_application_data_as_ordinary_files() {
    let (p, archive, _) = applications();
    let report = restore_items(&p, &archive, &[0]);
    assert_eq!((report.restored, report.applications.len()), (3, 0));
    assert_data(&p, &OLD);
}

#[test]
fn an_archive_tells_whether_this_account_made_it() {
    let p = Profile::new();
    p.file(r"AppData\Local\Google\Chrome\User Data\x", "x");
    let archive = p.back_up(&presets(&["chrome"])).path;
    assert!(restore::open(&archive, &p.locations).unwrap().same_account);
    let (other, copy) = new_computer(&archive);
    assert!(!restore::open(&copy, &other.locations).unwrap().same_account);
    // Without knowing, better warn.
    let unknown = Locations { origin: None, ..p.locations.clone() };
    assert!(!restore::open(&archive, &unknown).unwrap().same_account);
    let silent = forge_claim(&p, json!({ "preset": "chrome" }), "Chrome", &["Chrome/x"]);
    assert!(!restore::open(&silent, &unknown).unwrap().same_account);
}

/// Uses the Recycle Bin of whoever runs it, and takes its file back out. Run it
/// with `cargo test -p archiveme-core -- --ignored`.
#[test]
#[ignore = "uses the real Recycle Bin"]
fn the_real_bin_takes_a_file_and_gives_it_back() {
    let p = Profile::new();
    let file = p.file(r"Documents\lettre d’essai ArchiveMe.txt", "current");
    let bin = archiveme_core::recycle::WindowsBin;
    assert!(bin.takes(&file, 7));
    assert!(!bin.takes(&file, u64::MAX));
    let recycled = bin.recycle(&file.canonicalize().unwrap()).unwrap();
    assert!(!file.exists());
    assert_eq!(fs::read(&recycled).unwrap(), b"current");
    bin.put_back(&recycled, &file).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"current");
    assert!(!recycled.exists());
}

/// The same with all the data of an application, as a restore sends it.
#[test]
#[ignore = "uses the real Recycle Bin"]
fn the_real_bin_takes_application_data_whole_and_gives_it_back() {
    use archiveme_core::recycle::WindowsBin;
    /// Remembers where things went, to take them out again.
    struct Watched(std::sync::Mutex<Vec<PathBuf>>);
    impl RecycleBin for Watched {
        fn takes(&self, file: &Path, size: u64) -> bool {
            WindowsBin.takes(file, size)
        }
        fn recycle(&self, file: &Path) -> io::Result<PathBuf> {
            let recycled = WindowsBin.recycle(file)?;
            self.0.lock().unwrap().push(recycled.clone());
            Ok(recycled)
        }
    }
    let (p, archive, _) = applications();
    let before = tree(&jetbrains(&p).join("PyCharm1"));
    let bin = Watched(Default::default());
    let analysis = analyse_with(&p, &archive, &bin);
    assert!(analysis.review().applications[0].recyclable);
    let report = choose(analysis, &[0], &bin);
    let recycled = bin.0.into_inner().unwrap();
    let [recycled] = &recycled[..] else { panic!("{recycled:?} {report:?}") };
    let back = p.dir.path().join("back");
    let contents = tree(recycled);
    WindowsBin.put_back(recycled, &back).unwrap();
    assert_eq!(report.applications[0], Outcome::Replaced, "{:?}", report.problems);
    assert_data(&p, &NEW);
    assert_eq!((contents, tree(&back)), (before.clone(), before));
    assert!(!recycled.exists());
}
