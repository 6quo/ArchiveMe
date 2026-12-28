//! End-to-end behaviour of the core on a throwaway user profile.

mod common;

use archiveme_core::{
    archive::{self, BackupError, Level, Phase, Progress, Report},
    catalog::{self, Kind},
    destination, estimate,
    issue::Reason,
    plan::Selection,
    settings::{Settings, Theme},
};
use common::{Profile, folders, presets};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    os::windows::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
};

fn contents(report: &Report) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(File::open(&report.path).unwrap()).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut entry = zip.by_index(i).unwrap();
            let name = String::from_utf8(entry.name_raw().to_vec()).unwrap();
            let mut data = Vec::new();
            entry.read_to_end(&mut data).unwrap();
            (name, data)
        })
        .filter(|(name, _)| name != archive::MANIFEST)
        .collect()
}

fn manifest(report: &Report) -> serde_json::Value {
    let mut zip = zip::ZipArchive::new(File::open(&report.path).unwrap()).unwrap();
    serde_json::from_reader(zip.by_name(archive::MANIFEST).unwrap()).unwrap()
}

fn names(report: &Report) -> Vec<String> {
    contents(report).into_keys().collect()
}

#[test]
fn contents_survive_the_round_trip() {
    let p = Profile::new();
    let big: Vec<u8> =
        (0..9_000_000u32).map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    p.file(r"Documents\été 日本.txt", "héhé");
    p.file(r"Documents\sub\big.bin", &big);
    p.file(r"Documents\sub\big.mp4", &big);
    p.file(r"Documents\empty.txt", "");
    fs::create_dir_all(p.locations.documents.join("nothing here")).unwrap();

    let report = p.back_up(&presets(&["documents"]));
    let c = contents(&report);
    assert_eq!(c["Documents/été 日本.txt"], "héhé".as_bytes());
    assert_eq!(c["Documents/sub/big.bin"], big);
    assert_eq!(c["Documents/sub/big.mp4"], big);
    assert_eq!(c["Documents/empty.txt"], b"");
    assert!(c.contains_key("Documents/nothing here/"));
    assert_eq!(report.files, 4);
    assert_eq!(report.source_bytes, 18_000_000 + 6);
    assert!(report.issues.is_empty());
    assert_eq!(fs::read_dir(&p.out).unwrap().count(), 1, "no temporary file is left");
}

/// v1 tested wildcard paths with `FolderExists`, so these were never saved.
#[test]
fn wildcard_presets_are_saved() {
    let p = Profile::new();
    p.file(r"Documents\coffre.kdbx", "docs");
    p.file(r"Documents\other.txt", "no");
    p.file(r"Desktop\coffre.kdbx", "desk");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2025.3\o.xml", "a");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2026.1\o.xml", "b");
    p.file(r"AppData\Roaming\JetBrains\IdeaIC\o.xml", "no");
    p.file(
        r"AppData\Local\Packages\Microsoft.MicrosoftStickyNotes_8we\LocalState\plum.sqlite",
        "n",
    );
    p.file(".gitconfig", "[user]");
    let report = p.back_up(&presets(&[
        "keepass-documents",
        "keepass-desktop",
        "pycharm-config",
        "sticky-notes",
        "git",
    ]));
    assert_eq!(
        names(&report),
        [
            "Configuration Git/.gitconfig",
            "KeePass (Bureau)/coffre.kdbx",
            "KeePass (Documents)/coffre.kdbx",
            "Pense-bêtes/Microsoft.MicrosoftStickyNotes_8we/LocalState/plum.sqlite",
            "PyCharm (réglages)/PyCharm2025.3/o.xml",
            "PyCharm (réglages)/PyCharm2026.1/o.xml",
        ]
    );
}

/// Without `profiles.ini`, Firefox does not know which profile to open.
#[test]
fn firefox_is_saved_with_the_file_that_names_its_profile() {
    let p = Profile::new();
    p.file(r"AppData\Roaming\Mozilla\Firefox\profiles.ini", "Path=Profiles/a.default");
    p.file(r"AppData\Roaming\Mozilla\Firefox\Profiles\a.default\places.sqlite", "p");
    assert_eq!(
        names(&p.back_up(&presets(&["firefox"]))),
        ["Firefox/Profiles/a.default/places.sqlite", "Firefox/profiles.ini"]
    );
}

#[test]
fn what_a_restore_left_is_not_saved_again() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    p.file(r"Documents\~archiveme.partial", "half a file");
    p.file(r"Documents\sub\~archiveme.partial\x\y", "half a folder");
    p.file(r"AppData\Roaming\JetBrains\PyCharm1\o.xml", "new");
    p.file(r"AppData\Roaming\JetBrains\PyCharm1 (avant restauration)\o.xml", "old");
    p.file(r"AppData\Roaming\JetBrains\PyCharm1 (avant restauration 2)\o.xml", "older");
    // Its new data never came: this is all there is.
    p.file(r"AppData\Roaming\JetBrains\PyCharm2 (avant restauration)\o.xml", "only");
    p.file(r"AppData\Roaming\JetBrains\PyCharm1 (perso)\o.xml", "mine");
    let saved = names(&p.back_up(&presets(&["documents", "pycharm-config"])));
    let files: Vec<_> = saved.into_iter().filter(|n| !n.ends_with('/')).collect();
    assert_eq!(
        files,
        [
            "Documents/a.txt",
            "PyCharm (réglages)/PyCharm1 (perso)/o.xml",
            "PyCharm (réglages)/PyCharm1/o.xml",
            "PyCharm (réglages)/PyCharm2 (avant restauration)/o.xml",
        ]
    );
}

/// v1 stored both under the same name, the second overwriting the first.
#[test]
fn folders_with_the_same_name_stay_apart() {
    let p = Profile::new();
    let a = p.file(r"a\data\f.txt", "from a");
    let b = p.file(r"b\Data\f.txt", "from b");
    p.file(r"Documents\d.txt", "");
    let c = p.file(r"c\documents\f.txt", "from c");
    let mut selection = folders(&[a.parent().unwrap(), b.parent().unwrap(), c.parent().unwrap()]);
    selection.presets = vec!["documents".into()];
    let report = p.back_up(&selection);
    let c = contents(&report);
    assert_eq!(c["data/f.txt"], b"from a");
    assert_eq!(c["Data (2)/f.txt"], b"from b");
    assert_eq!(c["documents (2)/f.txt"], b"from c");
}

#[test]
fn overlapping_sources_are_stored_and_counted_once() {
    let p = Profile::new();
    p.file(r"Documents\OneNote Notebooks\n.one", "12345");
    p.file(r"Documents\k.kdbx", "123");
    let mut selection = presets(&["onenote", "keepass-documents", "documents"]);
    selection.folders = vec![p.locations.documents.clone()];
    let plan = p.plan(&selection);
    assert_eq!(plan.bytes, 8);
    assert_eq!(plan.sources.len(), 1);
    assert_eq!(
        names(&p.back_up(&selection)),
        ["Documents/OneNote Notebooks/n.one", "Documents/k.kdbx",]
    );
}

/// v1 ignored 7-Zip's exit code and announced a success.
#[test]
fn unreadable_files_are_reported_and_the_rest_is_saved() {
    let p = Profile::new();
    p.file(r"Documents\ok.txt", "ok");
    let small = p.file(r"Documents\small.db", "x");
    let large = p.file(r"Documents\large.db", vec![0; 5_000_000]);
    let plan = p.plan(&presets(&["documents"]));
    let lock = |path| fs::OpenOptions::new().read(true).share_mode(0).open(path).unwrap();
    let _locks = (lock(&small), lock(&large));
    let report =
        archive::create(plan, &p.out, "t", Level::Fast, &AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(names(&report), ["Documents/ok.txt"]);
    let mut issues: Vec<_> = report.issues.iter().map(|i| (i.path.clone(), i.reason)).collect();
    issues.sort_by_key(|i| i.0.clone());
    assert_eq!(issues, [(large, Reason::Locked), (small, Reason::Locked)]);
}

#[test]
fn a_file_deleted_after_the_scan_is_reported() {
    let p = Profile::new();
    p.file(r"Documents\ok.txt", "ok");
    let gone = p.file(r"Documents\gone.txt", "x");
    let plan = p.plan(&presets(&["documents"]));
    fs::remove_file(gone).unwrap();
    let report =
        archive::create(plan, &p.out, "t", Level::Fast, &AtomicBool::new(false), &|_| {}).unwrap();
    assert_eq!(report.issues[0].reason, Reason::Vanished);
    assert_eq!(report.files, 1);
}

#[test]
fn exclusions_apply_at_any_depth() {
    let p = Profile::new();
    p.file(r"Documents\keep.txt", "");
    p.file(r"Documents\deep\er\!RansomGuard.docx", "");
    p.file(r"Documents\project\node_modules\x\y.js", "");
    let mut selection = presets(&["documents"]);
    selection.exclusions = vec!["*ransomguard*".into(), "node_modules".into(), "".into()];
    let report = p.back_up(&selection);
    let files: Vec<_> = names(&report).into_iter().filter(|n| !n.ends_with('/')).collect();
    assert_eq!(files, ["Documents/keep.txt"]);
    assert_eq!(report.excluded, 2);
}

/// Backing up the desktop to the desktop must not swallow earlier backups.
#[test]
fn earlier_backups_do_not_nest() {
    let mut p = Profile::new();
    p.out = p.locations.desktop.clone();
    p.file(r"Desktop\note.txt", "n");
    p.file(r"Desktop\backup_20250101_120000.zip", "made by v1");
    p.file(r"Desktop\backup_of_my_thesis.zip", "not a backup of ours");
    p.back_up(&presets(&["desktop"])); // writes Desktop\test.zip
    let plan = p.plan(&presets(&["desktop"]));
    let mut kept: Vec<_> = plan.files.iter().map(|f| f.archive_path.as_str()).collect();
    kept.sort();
    assert_eq!(kept, ["Bureau/backup_of_my_thesis.zip", "Bureau/note.txt"]);
    assert_eq!(plan.previous_backups, 2);
}

#[test]
fn only_empty_folders_are_recorded_as_such() {
    let p = Profile::new();
    p.file(r"Documents\full\a.txt", "a");
    for dir in [r"a\deep", "between", "z"] {
        fs::create_dir_all(p.locations.documents.join(dir)).unwrap();
    }
    let mut plan = p.plan(&presets(&["documents"]));
    plan.empty_dirs.sort();
    assert_eq!(plan.empty_dirs, ["Documents/a/deep", "Documents/between", "Documents/z"]);
}

#[test]
fn junctions_are_not_followed() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    p.file(r"elsewhere\secret.txt", "s");
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(p.locations.documents.join("link"))
        .arg(p.locations.home.join("elsewhere"))
        .output()
        .unwrap();
    assert!(made.status.success());
    let plan = p.plan(&presets(&["documents"]));
    assert_eq!(plan.files.len(), 1);
    assert!(plan.issues.is_empty());
}

#[test]
fn paths_beyond_260_characters() {
    let p = Profile::new();
    let deep = format!(r"Documents\{}\f.txt", vec!["d".repeat(60); 6].join(r"\"));
    p.file(&deep, "deep");
    let report = p.back_up(&presets(&["documents"]));
    assert_eq!(contents(&report).values().next().unwrap(), b"deep");
}

#[test]
fn an_existing_archive_is_never_overwritten() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    fs::write(p.out.join("test.zip"), "precious").unwrap();
    let plan = p.plan(&presets(&["documents"]));
    let result =
        archive::create(plan, &p.out, "test", Level::Fast, &AtomicBool::new(false), &|_| {});
    assert!(matches!(result, Err(BackupError::AlreadyExists(_))));
    assert_eq!(fs::read(p.out.join("test.zip")).unwrap(), b"precious");
}

#[test]
fn cancelling_leaves_nothing_behind() {
    let p = Profile::new();
    for i in 0..200 {
        p.file(&format!(r"Documents\{i}.bin"), vec![i as u8; 50_000]);
    }
    p.file(r"Documents\large.bin", vec![1; 20_000_000]);
    for phase in [Phase::Compressing, Phase::Verifying] {
        let cancel = AtomicBool::new(false);
        let on_progress = |progress: Progress| {
            if progress.phase == phase {
                cancel.store(true, Ordering::Relaxed);
            }
        };
        let plan = p.plan(&presets(&["documents"]));
        let result = archive::create(plan, &p.out, "t", Level::Normal, &cancel, &on_progress);
        assert!(matches!(result, Err(BackupError::Cancelled)), "{phase:?}: {result:?}");
        assert_eq!(fs::read_dir(&p.out).unwrap().count(), 0, "{phase:?}");
    }
}

#[test]
fn an_empty_selection_or_a_missing_destination_is_an_error() {
    let p = Profile::new();
    let go = |plan, out: &Path| {
        archive::create(plan, out, "t", Level::Fast, &AtomicBool::new(false), &|_| {})
    };
    assert!(matches!(
        go(p.plan(&presets(&["documents", "nope"])), &p.out),
        Err(BackupError::Empty)
    ));
    p.file(r"Documents\a.txt", "a");
    let missing = p.dir.path().join("missing");
    assert!(matches!(go(p.plan(&presets(&["documents"])), &missing), Err(BackupError::Write(_))));
}

#[test]
fn progress_reaches_the_end() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", vec![0; 10_000]);
    p.file(r"Documents\b.bin", vec![0; 6_000_000]);
    let seen = std::sync::Mutex::new(Vec::new());
    let plan = p.plan(&presets(&["documents"]));
    archive::create(plan, &p.out, "t", Level::Fast, &AtomicBool::new(false), &|x| {
        seen.lock().unwrap().push(x)
    })
    .unwrap();
    let seen = seen.into_inner().unwrap();
    for phase in [Phase::Compressing, Phase::Verifying] {
        let last = seen.iter().rfind(|x| x.phase == phase).unwrap();
        assert_eq!((last.done_bytes, last.done_files), (last.total_bytes, last.total_files));
    }
}

#[test]
fn the_manifest_tells_where_things_came_from() {
    let p = Profile::new();
    p.file(".gitconfig", "x");
    let report = p.back_up(&presets(&["git"]));
    let manifest = manifest(&report);
    assert_eq!(manifest["files"], 1);
    assert_eq!(manifest["sources"][0]["archivePath"], "Configuration Git/.gitconfig");
    assert_eq!(
        manifest["sources"][0]["originalPath"],
        p.locations.home.join(".gitconfig").to_str().unwrap()
    );
}

#[test]
fn an_archive_identifies_its_presets() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "12345");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2025.3\o.xml", "a");
    p.file(r"AppData\Roaming\JetBrains\PyCharm2026.1\o.xml", "bc");
    let manifest = manifest(&p.back_up(&presets(&["documents", "pycharm-config", "chrome"])));
    assert_eq!(manifest["format"], 1);
    // One item each, even when an application has several versions; none for
    // what this computer does not have.
    assert_eq!(
        manifest["items"],
        serde_json::json!([
            { "preset": "documents", "files": 1, "bytes": 5, "unsaved": 0, "excluded": 0 },
            { "preset": "pycharm-config", "files": 2, "bytes": 3, "unsaved": 0, "excluded": 0 },
        ])
    );
    let sources = manifest["sources"].as_array().unwrap();
    let owners: Vec<_> = sources.iter().map(|s| s["item"].as_u64().unwrap()).collect();
    assert_eq!(owners, [0, 1, 1]);
}

/// Another person's profile has another path: what matters is where the folder
/// was inside it.
#[test]
fn an_archive_identifies_custom_folders() {
    let p = Profile::new();
    let inside = p.file(r"Projets\Maison\plan.txt", "abc").parent().unwrap().to_path_buf();
    let outside = p.dir.path().join("elsewhere");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("b.txt"), "b").unwrap();
    // Windows ignores case, and so must the comparison with the profile.
    let shouted = PathBuf::from(inside.to_str().unwrap().to_uppercase());
    let manifest = manifest(&p.back_up(&folders(&[&shouted, &outside])));
    assert_eq!(
        manifest["items"],
        serde_json::json!([
            { "folder": { "path": shouted, "inProfile": r"PROJETS\MAISON" }, "files": 1, "bytes": 3, "unsaved": 0, "excluded": 0 },
            { "folder": { "path": outside, "inProfile": null }, "files": 1, "bytes": 1, "unsaved": 0, "excluded": 0 },
        ])
    );
}

#[test]
fn an_archive_tells_which_item_each_unsaved_file_belongs_to() {
    let p = Profile::new();
    p.file(r"Documents\ok.txt", "ok");
    let project = p.file(r"Projet\ok.txt", "ok").parent().unwrap().to_path_buf();
    let locked = p.file(r"Projet\open.db", "busy");
    let _held = fs::OpenOptions::new().read(true).share_mode(0).open(&locked).unwrap();
    let selection =
        Selection { presets: vec!["documents".into()], ..folders(&[project.as_path()]) };
    let manifest = manifest(&p.back_up(&selection));
    let unsaved: Vec<_> =
        manifest["items"].as_array().unwrap().iter().map(|i| i["unsaved"].clone()).collect();
    assert_eq!(unsaved, [0, 1]);
    assert_eq!(manifest["notSaved"][0]["path"], locked.to_str().unwrap());
    assert_eq!(manifest["notSaved"][0]["item"], 1);
}

#[test]
fn an_item_folded_into_another_is_not_listed() {
    let p = Profile::new();
    p.file(r"Documents\OneNote Notebooks\n.one", "note");
    let inner = p.file(r"Documents\Perso\a.txt", "a").parent().unwrap().to_path_buf();
    let selection = Selection {
        presets: vec!["onenote".into(), "documents".into()],
        ..folders(&[inner.as_path()])
    };
    let manifest = manifest(&p.back_up(&selection));
    assert_eq!(
        manifest["items"],
        serde_json::json!([{ "preset": "documents", "files": 2, "bytes": 5, "unsaved": 0, "excluded": 0 }])
    );
    assert_eq!(manifest["sources"][0]["item"], 0);
}

/// Restoring file by file would break an application's data, and replacing a
/// system file is never right: a preset in the wrong list does real damage.
#[test]
fn every_preset_says_how_it_can_be_restored() {
    let of = |kind| {
        let presets = catalog::PRESETS.iter().filter(|p| p.kind == kind);
        presets.map(|p| p.id).collect::<Vec<_>>()
    };
    assert_eq!(
        of(Kind::Application),
        [
            "firefox",
            "chrome",
            "vscode",
            "pycharm-config",
            "pycharm-local",
            "notepadpp",
            "putty",
            "obsidian",
            "sticky-notes",
            "outlook-local",
        ]
    );
    assert_eq!(of(Kind::SeparateFolder), ["hosts"]);
    assert_eq!(
        of(Kind::Documents),
        [
            "documents",
            "desktop",
            "downloads",
            "favorites",
            "recent",
            "git",
            "powershell-history",
            "onenote",
            "outlook-documents",
            "excel-recovery",
            "word-recovery",
            "keepass-documents",
            "keepass-desktop",
        ]
    );
}

#[test]
fn the_estimate_is_close_to_the_real_archive() {
    let p = Profile::new();
    let text = "Lorem ipsum dolor sit amet, consectetur adipiscing elit. ";
    for i in 0..40 {
        let body: String =
            (0..4000).map(|j| format!("{}{text}", (i * j * 7919) % 100_003)).collect();
        p.file(&format!(r"Documents\{i}.txt"), body);
    }
    p.file(r"Documents\photo.jpg", vec![5; 3_000_000]);
    let selection = presets(&["documents"]);
    let guess = estimate::estimate(&p.plan(&selection), Level::Normal);
    let real = p.back_up(&selection).archive_bytes as f64;
    let error = (guess.bytes as f64 - real).abs() / real;
    assert!(error < 0.1, "estimated {} for {real}", guess.bytes);
}

/// Small files compress less well and weigh more in headers than big ones.
#[test]
fn the_estimate_accounts_for_many_small_files() {
    let p = Profile::new();
    for i in 0..1500u64 {
        let body: String = (0..12).map(|j| format!("let v{} = {};\n", j, i * 7919 + j)).collect();
        p.file(&format!(r"Documents\module_{}\source_{i}.rs", i % 20), body);
    }
    p.file(r"Documents\generated.rs", "pub const ZERO: u32 = 0;\n".repeat(20_000));
    let selection = presets(&["documents"]);
    let guess = estimate::estimate(&p.plan(&selection), Level::Normal);
    let real = p.back_up(&selection).archive_bytes as f64;
    let error = (guess.bytes as f64 - real).abs() / real;
    assert!(error < 0.2, "estimated {} for {real}", guess.bytes);
}

#[test]
fn the_last_backup_is_found_whatever_its_name() {
    let p = Profile::new();
    p.file(r"Documents\a.txt", "a");
    assert!(destination::inspect(&p.out).last_backup.is_none());
    fs::write(p.out.join("holiday.zip"), "someone else's archive, long enough").unwrap();
    assert!(destination::inspect(&p.out).last_backup.is_none());
    p.back_up(&presets(&["documents"]));
    assert_eq!(destination::inspect(&p.out).last_backup.unwrap().name, "test.zip");
}

#[test]
fn archives_are_listed_newest_first() {
    let p = Profile::new();
    let archive = |name: &str, content: &[u8], age: u64| {
        let path = p.out.join(name);
        fs::write(&path, content).unwrap();
        let time = std::time::SystemTime::now() - std::time::Duration::from_secs(age);
        File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    };
    archive("old.zip", b"Created by ArchiveMe", 300);
    archive("new.zip", b"..Created by ArchiveMe", 100);
    archive("backup_20250102_030405.zip", b"version 1", 200);
    archive("photos.zip", b"someone else's", 0);
    archive("half.zip.partial", b"Created by ArchiveMe", 0);

    let found = destination::archives(&p.out).unwrap();
    let names: Vec<_> = found.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["new.zip", "backup_20250102_030405.zip", "old.zip"]);
    assert_eq!(found[0].path, p.out.join("new.zip"));
    assert_eq!(found[0].bytes, 22);
    assert!(destination::archives(&p.out.join("unplugged")).is_err());
}

#[test]
fn settings_round_trip_and_survive_damage() {
    let p = Profile::new();
    let file = p.dir.path().join(r"config\settings.json");
    assert_eq!(Settings::load(&file).selection.exclusions, ["*ransomguard*"]);
    let mut settings = Settings { theme: Theme::Dark, ..Settings::default() };
    settings.selection.presets = vec!["git".into()];
    settings.save(&file).unwrap();
    settings.save(&file).unwrap();
    let loaded = Settings::load(&file);
    assert_eq!(loaded.theme, Theme::Dark);
    assert_eq!(loaded.selection.presets, ["git"]);
    fs::write(&file, "{ broken").unwrap();
    assert_eq!(Settings::load(&file).theme, Theme::System);
}
