use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{json, Value};
use zhouzhou_configuration::{
    detect_raw_data, migrate_from_raw_with_options, BackupManifest, ConfigurationError,
    ConfigurationStore, DataFileKind, MigrationMarker, MigrationOptions, MigrationStatus,
    MIGRATION_MARKER_FILE,
};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TestDirectory {
    path: PathBuf,
}

impl TestDirectory {
    fn new(name: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "zhouzhou-config-{name}-{}-{id}",
            std::process::id()
        ));
        if path.exists() {
            fs::remove_dir_all(&path).unwrap();
        }
        fs::create_dir_all(&path).unwrap();
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn write_file(path: &Path, contents: impl AsRef<[u8]>) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, contents).unwrap();
}

fn fixture(repo: &Path) -> PathBuf {
    let raw = repo.join("使用").join("server").join("data");
    write_file(
        &raw.join("settings.json"),
        r##"{
  "port": 8787,
  "anchor": {"roomId": "10000000001"},
  "layout": {"panel": {"x": 5}, "futureLayer": {"enabled": true, "x": 99}},
  "style": {"futureColor": "#123456"},
  "customTopLevel": [1, 2, 3]
}
"##,
    );
    write_file(
        &raw.join("settings.default.json"),
        br#"{"port": 8787, "layout": {"canvas": "9:16"}}
"#,
    );
    write_file(
        &raw.join("library.json"),
        r##"{
  "songs": [
    {"id": "s_1", "title": "晴天", "tags": ["流行"], "artist": "周杰伦", "mood": "sunny"}
  ],
  "futureLibraryField": {"kept": true}
}
"##,
    );
    write_file(
        &raw.join("library.log"),
        "{\"t\":1798540235073,\"op\":\"add\",\"body\":{\"title\":\"晴天\"}}\n",
    );
    write_file(
        &raw.join("sessions/2026-12-29_183030.jsonl"),
        "{\"seq\":1,\"t\":1798540230400,\"type\":\"session_new\",\"p\":{\"sessionId\":\"2026-12-29_183030\",\"startedAt\":1798540230400}}\n{\"seq\":2,\"t\":1798540235073,\"type\":\"queue_add\",\"p\":{\"kind\":\"song\",\"value\":\"晴天\"}}\n",
    );
    write_file(
        &raw.join("sessions/archive/2026-12-29_182515.jsonl"),
        br#"{"seq":1,"t":1798540188892,"type":"session_new","p":{"sessionId":"2026-12-29_182515"}}
"#,
    );
    write_file(&raw.join("sessions/.last-dismissed"), b"2026-12-29_182515");
    write_file(
        &raw.join("frames/sakura_white.png"),
        b"\x89PNG\r\n\x1a\nframe",
    );
    write_file(&raw.join("bg.png"), b"\x89PNG\r\n\x1a\nbackground");
    write_file(&raw.join("README.md"), b"# data\n");
    write_file(
        &repo.join("使用/hotkeys/keys.ahk"),
        b"\xef\xbb\xbf; hotkeys\n",
    );
    raw
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    fn visit(root: &Path, directory: &Path, output: &mut BTreeMap<String, Vec<u8>>) {
        for entry in fs::read_dir(directory).unwrap() {
            let entry = entry.unwrap();
            let path = entry.path();
            if path.is_dir() {
                visit(root, &path, output);
            } else {
                let relative = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                output.insert(relative, fs::read(path).unwrap());
            }
        }
    }
    let mut output = BTreeMap::new();
    visit(root, root, &mut output);
    output
}

fn fixed_options(id: &str, timestamp: i64) -> MigrationOptions {
    MigrationOptions {
        migration_id: Some(id.to_string()),
        created_at_ms: Some(timestamp),
    }
}

#[test]
fn detects_raw_data_from_project_root_and_migrates_safely() {
    let temp = TestDirectory::new("migration");
    let repo = temp.path().join("repo");
    let raw = fixture(&repo);
    let target = temp.path().join("native-data");
    let source_before = snapshot_tree(&raw);

    let layout = detect_raw_data(&repo).unwrap();
    let canonical_raw = fs::canonicalize(&raw).unwrap();
    let canonical_raw = canonical_raw
        .to_string_lossy()
        .strip_prefix(r"\\?\")
        .map(PathBuf::from)
        .unwrap_or(canonical_raw);
    assert_eq!(layout.root, canonical_raw);
    assert!(layout.has_settings());
    assert!(layout.has_library());
    assert!(layout.has_sessions());
    assert_eq!(layout.background_images.len(), 1);
    assert!(layout.hotkeys_ahk.is_some());

    let options = fixed_options("migration-test-1", 1_798_540_230_400);
    let report = migrate_from_raw_with_options(&raw, &target, &options).unwrap();
    assert_eq!(report.migration_id, "migration-test-1");
    assert_eq!(report.files_copied, source_before.len());
    assert_eq!(report.sessions_copied, 2);
    assert!(report.warnings.is_empty());
    assert_eq!(report.marker.version, 1);
    assert_eq!(report.marker.created_at_utc, "2026-12-29T10:30:30.400Z");
    // The Windows runner can return an 8.3 alias for the temp directory.
    assert_eq!(
        report.backup_dir.canonicalize().unwrap(),
        target
            .join("backups/migration-test-1")
            .canonicalize()
            .unwrap()
    );

    assert_eq!(
        snapshot_tree(&target.join("backups/migration-test-1/raw")),
        source_before
    );
    assert_eq!(snapshot_tree(&raw), source_before);

    let settings_bytes = fs::read(raw.join("settings.json")).unwrap();
    assert_eq!(
        fs::read(target.join("settings.json")).unwrap(),
        settings_bytes
    );
    let settings: Value =
        serde_json::from_slice(&fs::read(target.join("settings.json")).unwrap()).unwrap();
    assert_eq!(settings["layout"]["futureLayer"]["x"], 99);
    assert_eq!(settings["style"]["futureColor"], "#123456");
    assert_eq!(settings["customTopLevel"], json!([1, 2, 3]));

    let library: Value =
        serde_json::from_slice(&fs::read(target.join("library.json")).unwrap()).unwrap();
    assert_eq!(library["songs"][0]["mood"], "sunny");
    assert_eq!(library["futureLibraryField"]["kept"], true);

    let marker: MigrationMarker =
        serde_json::from_slice(&fs::read(target.join(MIGRATION_MARKER_FILE)).unwrap()).unwrap();
    assert_eq!(marker, report.marker);
    assert_eq!(marker.files.len(), source_before.len());
    let manifest: BackupManifest = serde_json::from_slice(
        &fs::read(target.join("backups/migration-test-1/manifest.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(manifest.source_fingerprint, report.source_fingerprint);
    assert_eq!(manifest.files, marker.files);

    let leftover_staging: Vec<_> = fs::read_dir(temp.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name.to_string_lossy().contains("migrating"))
        .collect();
    assert!(leftover_staging.is_empty());

    let already = migrate_from_raw_with_options(&raw, &target, &options).unwrap_err();
    match already {
        ConfigurationError::AlreadyMigrated(marker) => {
            assert_eq!(marker.migration_id, "migration-test-1");
        }
        other => panic!("unexpected error: {other}"),
    }

    let custom_target_settings = br#"{"changedAfterMigration":true}"#;
    fs::write(target.join("settings.json"), custom_target_settings).unwrap();
    assert!(matches!(
        migrate_from_raw_with_options(&raw, &target, &options),
        Err(ConfigurationError::AlreadyMigrated(_))
    ));
    assert_eq!(
        fs::read(target.join("settings.json")).unwrap(),
        custom_target_settings
    );

    fs::write(raw.join("README.md"), b"changed source").unwrap();
    assert!(matches!(
        migrate_from_raw_with_options(&raw, &target, &options),
        Err(ConfigurationError::SourceChangedSinceMigration(_))
    ));
    assert_eq!(
        fs::read(target.join("settings.json")).unwrap(),
        custom_target_settings
    );
}

#[test]
fn missing_library_is_generated_without_changing_the_source_backup() {
    let temp = TestDirectory::new("missing-library");
    let raw = temp.path().join("raw");
    write_file(&raw.join("settings.json"), b"{\"port\":8787}\n");
    let target = temp.path().join("target");

    let report =
        migrate_from_raw_with_options(&raw, &target, &fixed_options("missing-library", 1_000))
            .unwrap();
    assert_eq!(report.generated_files, vec!["library.json"]);
    let library: Value =
        serde_json::from_slice(&fs::read(target.join("library.json")).unwrap()).unwrap();
    assert_eq!(library, json!({"songs": []}));
    assert!(!target
        .join("backups/missing-library/raw/library.json")
        .exists());
}

#[test]
fn malformed_inputs_are_reported_with_specific_context_and_no_target() {
    type Arrange = Box<dyn Fn(&Path)>;
    type AssertError = Box<dyn Fn(ConfigurationError)>;
    let cases: Vec<(&str, Arrange, AssertError)> = vec![
        (
            "missing-settings",
            Box::new(|raw| write_file(&raw.join("sessions/x.jsonl"), b"")),
            Box::new(|error| {
                assert!(matches!(error, ConfigurationError::MissingSettings(_)));
            }),
        ),
        (
            "bad-settings",
            Box::new(|raw| {
                write_file(&raw.join("settings.json"), b"{not-json");
            }),
            Box::new(|error| match error {
                ConfigurationError::InvalidJson {
                    kind: DataFileKind::Settings,
                    source,
                    ..
                } => assert!(source.line() >= 1),
                other => panic!("unexpected error: {other}"),
            }),
        ),
        (
            "bad-library",
            Box::new(|raw| {
                write_file(&raw.join("settings.json"), b"{}");
                write_file(&raw.join("library.json"), b"{\"songs\":\"nope\"}");
            }),
            Box::new(|error| match error {
                ConfigurationError::InvalidData {
                    kind: DataFileKind::Library,
                    message,
                    ..
                } => assert!(message.contains("songs")),
                other => panic!("unexpected error: {other}"),
            }),
        ),
        (
            "bad-session-line",
            Box::new(|raw| {
                write_file(&raw.join("settings.json"), b"{}");
                write_file(
                    &raw.join("sessions/2026-12-29_183030.jsonl"),
                    b"{\"seq\":1,\"t\":1,\"type\":\"session_new\",\"p\":{}}\n{broken\n",
                );
            }),
            Box::new(|error| match error {
                ConfigurationError::InvalidJson {
                    kind: DataFileKind::SessionLog,
                    line: Some(2),
                    ..
                } => assert!(error.to_string().contains("line 2")),
                other => panic!("unexpected error: {other}"),
            }),
        ),
        (
            "bad-library-log",
            Box::new(|raw| {
                write_file(&raw.join("settings.json"), b"{}");
                write_file(&raw.join("library.log"), b"{\"op\":\"add\"}\n");
            }),
            Box::new(|error| match error {
                ConfigurationError::InvalidData {
                    kind: DataFileKind::LibraryLog,
                    line: Some(1),
                    ..
                } => {}
                other => panic!("unexpected error: {other}"),
            }),
        ),
    ];

    for (name, arrange, assert_error) in cases {
        let temp = TestDirectory::new(name);
        let raw = temp.path().join("raw");
        let target = temp.path().join("target");
        fs::create_dir_all(&raw).unwrap();
        arrange(&raw);
        let error =
            migrate_from_raw_with_options(&raw, &target, &fixed_options("should-not-land", 42))
                .unwrap_err();
        assert_error(error);
        assert!(!target.exists(), "target must not exist for case {name}");
    }
}

#[test]
fn duplicate_session_sequences_are_preserved_with_a_warning() {
    let temp = TestDirectory::new("duplicate-seq");
    let raw = temp.path().join("raw");
    write_file(&raw.join("settings.json"), b"{}");
    let log = b"{\"seq\":1,\"t\":1,\"type\":\"session_new\",\"p\":{}}\n{\"seq\":1,\"t\":2,\"type\":\"queue_add\",\"p\":{}}\n";
    write_file(&raw.join("sessions/dup.jsonl"), log);
    let target = temp.path().join("target");
    let report = migrate_from_raw_with_options(&raw, &target, &fixed_options("dup", 7)).unwrap();
    assert_eq!(report.warnings.len(), 1);
    assert!(report.warnings[0].contains("duplicate seq 1"));
    assert_eq!(fs::read(target.join("sessions/dup.jsonl")).unwrap(), log);
}

#[test]
fn refuses_to_overwrite_non_empty_targets_and_unsafe_paths() {
    let temp = TestDirectory::new("target-safety");
    let raw = temp.path().join("raw");
    write_file(&raw.join("settings.json"), b"{}");

    let non_empty = temp.path().join("non-empty");
    write_file(&non_empty.join("keep.txt"), b"keep me");
    assert!(matches!(
        migrate_from_raw_with_options(&raw, &non_empty, &fixed_options("nonempty", 1)),
        Err(ConfigurationError::TargetNotEmpty(_))
    ));
    assert_eq!(fs::read(non_empty.join("keep.txt")).unwrap(), b"keep me");
    assert!(!non_empty.join(MIGRATION_MARKER_FILE).exists());

    let file_target = temp.path().join("file-target");
    write_file(&file_target, b"file");
    assert!(matches!(
        migrate_from_raw_with_options(&raw, &file_target, &fixed_options("file", 1)),
        Err(ConfigurationError::TargetNotDirectory(_))
    ));
    assert_eq!(fs::read(file_target).unwrap(), b"file");

    assert!(matches!(
        migrate_from_raw_with_options(&raw, raw.join("nested-target"), &fixed_options("inside", 1)),
        Err(ConfigurationError::TargetInsideSource { .. })
    ));
    assert!(matches!(
        migrate_from_raw_with_options(&raw, temp.path(), &fixed_options("contains", 1)),
        Err(ConfigurationError::SourceInsideTarget { .. })
    ));

    let invalid_options = MigrationOptions {
        migration_id: Some("../escape".to_string()),
        created_at_ms: Some(1),
    };
    assert!(matches!(
        migrate_from_raw_with_options(&raw, temp.path().join("bad-id"), &invalid_options),
        Err(ConfigurationError::InvalidMigrationOptions(_))
    ));

    write_file(&raw.join("backups/reserved.txt"), b"x");
    assert!(matches!(
        migrate_from_raw_with_options(
            &raw,
            temp.path().join("reserved-target"),
            &fixed_options("reserved", 1)
        ),
        Err(ConfigurationError::ReservedPath(_))
    ));
}

#[test]
fn configuration_store_round_trips_unknown_fields_and_migration_status() {
    let temp = TestDirectory::new("store");
    let repo = temp.path().join("repo");
    let raw = fixture(&repo);
    let target = temp.path().join("store-data");

    let store = ConfigurationStore::open(&target).unwrap();
    assert_eq!(
        store.migration_status().unwrap(),
        MigrationStatus::NotMigrated
    );
    assert!(matches!(
        store.load_settings(),
        Err(ConfigurationError::MissingSettings(_))
    ));

    let report = store
        .migrate_from_raw_with_options(&raw, &fixed_options("store-migration", 500))
        .unwrap();
    assert_eq!(
        report.target_root.canonicalize().unwrap(),
        target.canonicalize().unwrap()
    );
    assert!(matches!(
        store.migration_status().unwrap(),
        MigrationStatus::Migrated(_)
    ));
    assert_eq!(
        store.migration_marker().unwrap().unwrap().migration_id,
        "store-migration"
    );
    let config = store.load_app_config().unwrap();
    assert_eq!(
        config.settings.get("layout").unwrap()["futureLayer"]["enabled"],
        true
    );
    assert_eq!(config.library["songs"][0]["artist"], "周杰伦");
    assert!(config.default_settings.is_some());

    let mut settings = config.settings.clone();
    settings.insert("addedUnknown", json!({"nested": [1, 2]}));
    store.save_settings(&settings).unwrap();
    let reloaded = ConfigurationStore::open(&target)
        .unwrap()
        .load_settings()
        .unwrap();
    assert_eq!(reloaded, settings);
    assert_eq!(
        reloaded.get("addedUnknown").unwrap(),
        &json!({"nested": [1, 2]})
    );

    let mut library = config.library.clone();
    library["songs"][0]["newField"] = json!(true);
    store.save_library(&library).unwrap();
    assert_eq!(store.load_library().unwrap(), library);
    assert!(store.save_library(&json!({"songs": 1})).is_err());

    let leftover: Vec<_> = fs::read_dir(&target)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.ends_with(".tmp") || name.contains(".tmp-") || name.contains(".bak-"))
        .collect();
    assert!(leftover.is_empty());
}
