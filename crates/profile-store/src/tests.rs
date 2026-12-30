    use super::*;

    fn temp_dir() -> PathBuf {
        static NEXT_TEST_DIR: std::sync::atomic::AtomicU64 =
            std::sync::atomic::AtomicU64::new(0);
        let seq = NEXT_TEST_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        std::env::temp_dir().join(format!(
            "pt-store-test-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            seq
        ))
    }

    #[test]
    fn discovery_priority_ignore_rules_and_size_limit() {
        let base = temp_dir();
        let user = base.join("user");
        let project = base.join("project");
        fs::create_dir_all(user.join(".git")).unwrap();
        fs::create_dir_all(&project).unwrap();

        let base_profile = "schema_version: 1\nid: shared\nkind: terminal\nname: FromUser\n";
        fs::write(user.join("shared.yaml"), base_profile).unwrap();
        fs::write(project.join("shared.yaml"), "schema_version: 1\nid: shared\nkind: terminal\nname: FromProject\n").unwrap();
        fs::write(user.join(".git").join("ignored.yaml"), "schema_version: 1\nid: git-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("skip.tmp"), "schema_version: 1\nid: tmp-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("skip.bak"), "schema_version: 1\nid: bak-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join(".hidden.yaml"), "schema_version: 1\nid: hidden-ignored\nkind: terminal\n").unwrap();
        fs::write(user.join("huge.yaml"), format!("schema_version: 1\nid: huge\nkind: terminal\ndescription: {}\n", "x".repeat(1_100_000))).unwrap();

        let store = ProfileStore::with_dirs(vec![
            (user.clone(), ProfileScope::User),
            (project.clone(), ProfileScope::Project),
        ]);
        let doc = store.read_document("shared").unwrap();
        assert!(doc.content.contains("FromProject"));
        assert_eq!(doc.revision, 1);
        assert!(store.read_document("git-ignored").is_err());
        assert!(store.read_document("tmp-ignored").is_err());
        assert!(store.read_document("bak-ignored").is_err());
        assert!(store.read_document("hidden-ignored").is_err());
        assert!(store.read_document("huge").is_err());
        assert!(store.list_summaries().iter().any(|s| s.id == "global"));
        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn atomic_save_and_optimistic_lock_conflict() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("demo.yaml");
        let v1 = "schema_version: 1\nid: demo\nkind: terminal\nname: V1\n";
        fs::write(&path, v1).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert_eq!(store.read_document("demo").unwrap().revision, 1);

        let v2 = "schema_version: 1\nid: demo\nkind: terminal\nname: V2\n";
        let rev2 = store.save("demo", 1, v2).unwrap();
        assert_eq!(rev2, 2);
        assert_eq!(fs::read_to_string(&path).unwrap(), v2);
        assert_eq!(ProfileStore::hash_content(v2), store.entry("demo").unwrap().content_hash);
        assert_eq!(ProfileStore::hash_content(v2).len(), 64);

        // External edit bumps disk content but store still has revision 2 until reload.
        let external = "schema_version: 1\nid: demo\nkind: terminal\nname: External\n";
        fs::write(&path, external).unwrap();
        let changes = store.reload().unwrap();
        assert!(changes.iter().any(|c| c.id == "demo" && c.revision == 3));

        let conflict = store.save("demo", 2, "schema_version: 1\nid: demo\nkind: terminal\nname: Mine\n");
        assert!(matches!(conflict, Err(StoreError::RevisionConflict { expected_revision: 2, current_revision: 3, .. })));
        assert_eq!(fs::read_to_string(&path).unwrap(), external, "conflict must not overwrite newer disk content");

        // Saving with correct revision succeeds.
        let v4 = "schema_version: 1\nid: demo\nkind: terminal\nname: V4\n";
        assert_eq!(store.save("demo", 3, v4).unwrap(), 4);
        assert_eq!(fs::read_to_string(&path).unwrap(), v4);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn atomic_write_failure_keeps_original_intact() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("orig.yaml");
        let original = "schema_version: 1\nid: orig\nkind: terminal\n";
        fs::write(&path, original).unwrap();
        // Parent is a regular file: directory creation fails before any replacement.
        let bad_target = path.join("target.yaml");
        assert!(atomic_write(&bad_target, "broken").is_err());
        assert_eq!(fs::read_to_string(&path).unwrap(), original);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn resolve_inherits_builtin_and_user_profile() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("child.yaml"),
            "schema_version: 1\nid: child\nkind: terminal\nextends: [local-bash]\nname: Custom Local\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child").unwrap();
        assert_eq!(resolved.chain, vec!["local-bash", "child"]);
        assert_eq!(resolved.profile.display_name(), "Custom Local");
        assert!(matches!(
            resolved.profile.connection,
            Some(rabby_profile::ConnectionConfig::Local { .. })
        ));
        let _ = fs::remove_dir_all(dir);
    }

    const YAML_BASE: &str = r#"schema_version: 1
id: base-yaml
kind: terminal
name: Base YAML
connection:
  type: ssh
  host: example.com
  port: 22
  username: deploy
  auth:
    method: private_key
    private_keys:
      - ~/.ssh/id_ed25519
terminal:
  cwd: ~/projects/base
  scrollback_lines: 2000
quick_commands:
  - id: logs
    command: tail -f app.log
"#;

    #[test]
    fn profile_id_is_immutable_and_group_references_are_validated() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("global.yaml"),
            "schema_version: 1\nid: global\nkind: global\nprofiles:\n  groups:\n    work:\n      name: Work\n",
        )
        .unwrap();
        fs::write(
            dir.join("dev.yaml"),
            "schema_version: 1\nid: dev\nkind: terminal\nname: Dev\ngroup: work\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert!(store.diagnostics("dev").unwrap().is_empty());

        // Changing the top-level id on save is rejected and nothing is written.
        let before = fs::read_to_string(dir.join("dev.yaml")).unwrap();
        let err = store
            .save(
                "dev",
                1,
                "schema_version: 1\nid: renamed\nkind: terminal\nname: Dev\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
            )
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(ref msg) if msg.contains("immutable")), "{err}");
        assert_eq!(fs::read_to_string(dir.join("dev.yaml")).unwrap(), before);

        // Creating a Profile whose document id differs from the target id fails.
        let err = store
            .create(
                "other",
                "schema_version: 1\nid: mismatch\nkind: terminal\nname: Other\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
            )
            .unwrap_err();
        assert!(matches!(err, StoreError::Invalid(ref msg) if msg.contains("immutable")), "{err}");
        assert!(!dir.join("other.yaml").exists());

        // Unknown / virtual group references produce diagnostics on reload.
        fs::write(
            dir.join("bad-group.yaml"),
            "schema_version: 1\nid: bad-group\nkind: terminal\nname: Bad\ngroup: missing\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
        )
        .unwrap();
        fs::write(
            dir.join("virtual-group.yaml"),
            "schema_version: 1\nid: virtual-group\nkind: terminal\nname: Virtual\ngroup: __builtin__\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
        )
        .unwrap();
        store.reload().unwrap();
        assert!(store
            .diagnostics("bad-group")
            .unwrap()
            .iter()
            .any(|d| d.code == "profile.semantic.group_unknown"));
        assert!(store
            .diagnostics("virtual-group")
            .unwrap()
            .iter()
            .any(|d| d.code == "profile.semantic.group_virtual"));

        // Dotted ids are rejected by the shared id rule.
        assert!(store
            .create(
                "bad.id",
                "schema_version: 1\nid: bad.id\nkind: terminal\nname: Bad\nconnection:\n  type: local\n  shell:\n    preset: auto\n",
            )
            .is_err());
    }

    #[test]
    fn yaml_profile_is_discovered_validated_and_saved() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let yaml_path = dir.join("dev-server.yaml");
        fs::write(&yaml_path, YAML_BASE).unwrap();
        // `.yml` is also discovered.
        fs::write(
            dir.join("short.yml"),
            "schema_version: 1\nid: short-yml\nkind: terminal\n",
        )
        .unwrap();
        // Non-profile files (including legacy .toml) must be ignored even if
        // their content looks like a Profile.
        fs::write(
            dir.join("notes.txt"),
            "schema_version: 1\nid: notes\nkind: terminal\n",
        )
        .unwrap();
        fs::write(
            dir.join("legacy.toml"),
            "schema_version = 1\nid = \"toml-ignored\"\nkind = \"terminal\"\n",
        )
        .unwrap();

        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let entry = store.entry("base-yaml").expect("yaml profile discovered");
        assert_eq!(entry.format, Format::Yaml);
        assert_eq!(entry.scope, ProfileScope::User);
        assert!(entry.diagnostics.is_empty(), "{:?}", entry.diagnostics);
        assert!(store.entry("short-yml").is_some(), ".yml files are Profiles");
        assert!(store.entry("notes").is_none(), ".txt files are not Profiles");
        assert!(store.entry("toml-ignored").is_none(), ".toml files are not Profiles");

        let doc = store.read_document("base-yaml").unwrap();
        assert_eq!(doc.format, "yaml");
        assert_eq!(doc.revision, 1);
        assert!(doc.path.ends_with("dev-server.yaml"));
        assert!(store.diagnostics("base-yaml").unwrap().is_empty());

        // Summary reflects kind/name from the typed YAML document.
        let summary = store
            .list_summaries()
            .into_iter()
            .find(|s| s.id == "base-yaml")
            .expect("summary");
        assert_eq!(summary.kind, "terminal");
        assert_eq!(summary.name, "Base YAML");
        assert_eq!(summary.diagnostic_error_count, 0);

        // Resolved typed model keeps YAML values.
        let resolved = store.resolve("base-yaml").unwrap();
        match resolved.profile.connection.unwrap() {
            rabby_profile::ConnectionConfig::Ssh { host, auth, .. } => {
                assert_eq!(host, "example.com");
                assert_eq!(auth.unwrap().method, rabby_profile::AuthMethod::PrivateKey);
            }
            other => panic!("unexpected connection: {other:?}"),
        }
        let term = resolved.profile.terminal.unwrap();
        assert_eq!(term.scrollback_lines, Some(2000));
        assert_eq!(resolved.profile.quick_commands.len(), 1);

        // Atomic save bumps the revision and re-parses.
        let updated = YAML_BASE.replace("Base YAML", "Saved YAML").replace("2000", "4000");
        let rev = store.save("base-yaml", 1, &updated).unwrap();
        assert_eq!(rev, 2);
        assert_eq!(fs::read_to_string(&yaml_path).unwrap(), updated);
        assert_eq!(store.entry("base-yaml").unwrap().format, Format::Yaml);
        assert_eq!(
            store.entry("base-yaml").unwrap().value.as_ref().unwrap()["terminal"]["scrollback_lines"],
            4000
        );
        assert_eq!(store.resolve("base-yaml").unwrap().profile.display_name(), "Saved YAML");

        // Stale revision is rejected without touching disk.
        let conflict = store.save("base-yaml", 1, "schema_version: 1\nid: base-yaml\nkind: terminal\n");
        assert!(matches!(conflict, Err(StoreError::RevisionConflict { expected_revision: 1, current_revision: 2, .. })));
        assert_eq!(fs::read_to_string(&yaml_path).unwrap(), updated);

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_diagnostics_point_to_yaml_lines() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("broken.yaml"),
            "schema_version: 1\nid: broken\nkind: terminal\n\nconnection:\n  type: ssh\n  host: example.com\n  port: 70000\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert!(store.entry("broken").is_some(), "invalid profile is still listed");
        let diags = store.diagnostics("broken").unwrap();
        let port = diags.iter().find(|d| d.pointer == "/connection/port").expect("port diag");
        assert_eq!(port.file, dir.join("broken.yaml").to_string_lossy());
        assert_eq!(port.start_line, 8);
        assert_eq!(port.start_column, 9);
        assert!(port.code == "profile.schema.port_range" || port.code == "profile.schema.invalid_value");

        // Syntax errors in YAML are reported as L1 diagnostics with a range.
        let dir2 = temp_dir();
        fs::create_dir_all(&dir2).unwrap();
        fs::write(dir2.join("syntax.yaml"), "id: bad\nconnection: [\nport: 1\n").unwrap();
        let store2 = ProfileStore::with_dirs(vec![(dir2.clone(), ProfileScope::User)]);
        // Unparseable file has no id -> not listed, but reload succeeds.
        assert!(store2.list_summaries().iter().all(|s| s.id != "bad"));
        let _ = fs::remove_dir_all(dir2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_extends_yaml_profile_across_files() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("base.yaml"), YAML_BASE).unwrap();
        fs::write(
            dir.join("child.yaml"),
            "schema_version: 1\nid: child\nkind: terminal\nextends: [base-yaml]\nname: Child YAML\nterminal:\n  scrollback_lines: 500\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child").unwrap();
        assert_eq!(resolved.chain, vec!["base-yaml", "child"]);
        let p = resolved.profile;
        assert_eq!(p.display_name(), "Child YAML");
        let term = p.terminal.unwrap();
        assert_eq!(term.cwd.as_deref(), Some("~/projects/base"));
        assert_eq!(term.scrollback_lines, Some(500));
        assert_eq!(p.quick_commands.len(), 1);
        assert!(matches!(p.connection, Some(rabby_profile::ConnectionConfig::Ssh { .. })));
        // Field origins point back to the file that defined them.
        assert!(resolved.sources.get("/connection/host").unwrap().ends_with("base.yaml"));
        assert!(resolved
            .sources
            .get("/terminal/scrollback_lines")
            .unwrap()
            .ends_with("child.yaml"));

        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn yaml_profile_hot_reload_via_watcher() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = Arc::new(ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]));
        let (tx, rx) = mpsc::channel();
        let _watcher = store.clone().watch(tx).expect("watcher");

        // Create a new YAML Profile on disk after the watcher started.
        let path = dir.join("hot.yaml");
        fs::write(
            &path,
            "schema_version: 1\nid: hot\nkind: terminal\nname: Hot V1\n",
        )
        .unwrap();
        let changes = recv_until(&rx, Duration::from_secs(8), |c| c.iter().any(|x| x.id == "hot"))
            .expect("watcher reports new YAML profile");
        let first = changes.iter().find(|c| c.id == "hot").unwrap().clone();
        assert_eq!(first.revision, 1);

        // Modify it: revision increments and content is re-parsed.
        fs::write(
            &path,
            "schema_version: 1\nid: hot\nkind: terminal\nname: Hot V2\nterminal:\n  scrollback_lines: 1234\n",
        )
        .unwrap();
        let changes = recv_until(&rx, Duration::from_secs(8), |c| {
            c.iter().any(|x| x.id == "hot" && x.revision == 2)
        })
        .expect("watcher reports YAML modification");
        assert!(changes.iter().any(|c| c.id == "hot" && c.revision == 2));
        let entry = store.entry("hot").unwrap();
        assert_eq!(entry.format, Format::Yaml);
        assert_eq!(entry.revision, 2);
        assert_eq!(
            entries_name(&entry),
            "Hot V2".to_string(),
            "reloaded content must reflect the edited YAML"
        );
        assert_eq!(store.resolve("hot").unwrap().profile.terminal.unwrap().scrollback_lines, Some(1234));
        let _ = fs::remove_dir_all(dir);
    }

    fn entries_name(entry: &ProfileEntry) -> String {
        entry.value.as_ref().and_then(|v| v.get("name")).and_then(|v| v.as_str()).unwrap_or("").to_string()
    }

    #[test]
    fn registry_aware_diagnostics_cover_missing_extends_and_cycles() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("ok-child.yaml"),
            "schema_version: 1\nid: ok-child\nkind: terminal\nextends: [local-bash]\nname: OK\n",
        )
        .unwrap();
        fs::write(
            dir.join("missing-child.yaml"),
            "schema_version: 1\nid: missing-child\nkind: terminal\nextends: [no-such-base]\n",
        )
        .unwrap();
        fs::write(
            dir.join("a.yaml"),
            "schema_version: 1\nid: a\nkind: terminal\nextends: [b]\n",
        )
        .unwrap();
        fs::write(
            dir.join("b.yaml"),
            "schema_version: 1\nid: b\nkind: terminal\nextends: [a]\n",
        )
        .unwrap();
        // Same-scope duplicate id (two files in one directory).
        fs::write(dir.join("dup1.yaml"), "schema_version: 1\nid: dup\nkind: terminal\nname: First\n")
            .unwrap();
        fs::write(dir.join("dup2.yaml"), "schema_version: 1\nid: dup\nkind: terminal\nname: Second\n")
            .unwrap();

        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        // Valid built-in extends target resolves without diagnostics.
        assert!(store.diagnostics("ok-child").unwrap().is_empty());
        // Missing target is reported and points at the extends entry.
        let missing = store.diagnostics("missing-child").unwrap();
        assert!(
            missing.iter().any(|d| d.code == "profile.semantic.extends_missing"
                && d.pointer.starts_with("/extends")),
            "missing extends diagnostics: {missing:?}"
        );
        // Cycle is reported on both members.
        for id in ["a", "b"] {
            let diags = store.diagnostics(id).unwrap();
            assert!(
                diags.iter().any(|d| d.code == "profile.semantic.extends_cycle"),
                "{id} cycle diagnostics: {diags:?}"
            );
            // Resolution fails cleanly rather than panicking.
            assert!(store.resolve(id).is_err());
        }
        // Duplicate id within the same scope is flagged; higher-priority winner stays listed.
        let dup_diags = store.diagnostics("dup").unwrap();
        assert!(
            dup_diags.iter().any(|d| d.code == "profile.semantic.duplicate_id"),
            "duplicate diagnostics: {dup_diags:?}"
        );
        assert_eq!(store.resolve("dup").unwrap().profile.display_name(), "Second");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn inherited_semantic_error_is_attributed_to_defining_file_and_line() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        // Base YAML: ssh port 0 on line 8 (schema-valid u16, L3 semantic error).
        let base_path = dir.join("base-bad.yaml");
        fs::write(
            &base_path,
            "schema_version: 1\nid: base-bad\nkind: terminal\n\nconnection:\n  type: ssh\n  host: example.com\n  port: 0\n",
        )
        .unwrap();
        let child_path = dir.join("child.yaml");
        fs::write(
            &child_path,
            "schema_version: 1\nid: child\nkind: terminal\nextends: [base-bad]\nname: Child\n",
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let base_diags = store.diagnostics("base-bad").unwrap();
        assert!(base_diags.iter().any(|d| d.code == "profile.semantic.port_range"));
        let child_diags = store.diagnostics("child").unwrap();
        let inherited = child_diags
            .iter()
            .find(|d| d.code == "profile.semantic.port_range")
            .expect("child validate must surface inherited error");
        assert_eq!(inherited.file, base_path.to_string_lossy());
        assert_eq!(inherited.pointer, "/connection/port");
        assert_eq!(inherited.start_line, 8);
        assert!(inherited.start_column > 1);
        // The child's own file is only the origin for its own fields.
        let resolved = store.resolve("child").unwrap();
        assert_eq!(
            resolved.origin_of("/connection/port"),
            Some(base_path.to_string_lossy().as_ref())
        );
        assert_eq!(
            resolved.origin_of("/name"),
            Some(child_path.to_string_lossy().as_ref())
        );
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn multi_level_yaml_extends_tracks_winning_sources() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("base.yaml"),
            r#"schema_version: 1
id: base-ml
kind: terminal
name: Base
terminal:
  cwd: /base
  scrollback_lines: 2000
quick_commands:
  - id: logs
    command: tail base.log
"#,
        )
        .unwrap();
        fs::write(
            dir.join("mid.yaml"),
            r#"schema_version: 1
id: mid-ml
kind: terminal
extends: [base-ml]
name: Mid
terminal:
  cwd: /mid
quick_commands:
  - id: logs
    command: tail mid.log
  - id: deploy
    command: ./deploy-mid.sh
"#,
        )
        .unwrap();
        fs::write(
            dir.join("child.yaml"),
            r#"schema_version: 1
id: child-ml
kind: terminal
extends: [mid-ml]
name: Child
quick_commands:
  - id: logs
    command: tail child.log
"#,
        )
        .unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let resolved = store.resolve("child-ml").unwrap();
        assert_eq!(resolved.chain, vec!["base-ml", "mid-ml", "child-ml"]);
        let p = &resolved.profile;
        assert_eq!(p.display_name(), "Child");
        let term = p.terminal.as_ref().unwrap();
        assert_eq!(term.cwd.as_deref(), Some("/mid"));
        assert_eq!(term.scrollback_lines, Some(2000));
        let ids: Vec<&str> = p.quick_commands.iter().map(|q| q.id.as_str()).collect();
        assert_eq!(ids, vec!["logs", "deploy"]);
        assert_eq!(p.quick_commands[0].command, "tail child.log");
        assert_eq!(p.quick_commands[1].command, "./deploy-mid.sh");
        // Sources for winning values (multi-level YAML by-id merge).
        let base_file = dir.join("base.yaml").to_string_lossy().into_owned();
        let mid_file = dir.join("mid.yaml").to_string_lossy().into_owned();
        let child_file = dir.join("child.yaml").to_string_lossy().into_owned();
        assert_eq!(resolved.sources.get("/terminal/cwd").cloned(), Some(mid_file.clone()));
        assert_eq!(
            resolved.sources.get("/terminal/scrollback_lines").cloned(),
            Some(base_file.clone())
        );
        assert_eq!(resolved.sources.get("/name").cloned(), Some(child_file.clone()));
        assert_eq!(
            resolved.sources.get("/quick_commands/0/command").cloned(),
            Some(child_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/command").cloned(),
            Some(mid_file)
        );
        assert_eq!(
            resolved.sources.get("/quick_commands/1/id").cloned(),
            Some(store.resolve("mid-ml").unwrap().sources["/quick_commands/1/id"].clone())
        );
        assert!(store.diagnostics("child-ml").unwrap().is_empty());
        // Builtin helper exposes the built-in ids for import conflict checks.
        let builtins = builtin_profile_ids();
        assert!(builtins.contains(&"global".to_string()));
        assert!(builtins.contains(&"local-bash".to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn custom_icons_load_only_safe_svgs_from_profile_icons_dir() {
        let dir = temp_dir();
        let icons = dir.join("icons");
        fs::create_dir_all(&icons).unwrap();
        let safe = r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><path d="M2 2h12v12H2z" fill="none" stroke="black"/></svg>"#;
        fs::write(icons.join("logo.svg"), safe).unwrap();
        fs::write(icons.join("script.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><script>alert(1)</script></svg>"#).unwrap();
        fs::write(icons.join("handler.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg" onload = "x()"><path d="M0 0"/></svg>"#).unwrap();
        fs::write(icons.join("external.svg"), r#"<svg xmlns="http://www.w3.org/2000/svg"><image href="file:///c:/secret.png"/></svg>"#).unwrap();
        fs::write(icons.join("huge.svg"), format!("<svg>{}</svg>", "x".repeat(70 * 1024))).unwrap();
        // A sibling outside `icons/` must never be reachable through the name.
        fs::write(dir.join("outside.svg"), safe).unwrap();

        for (id, icon) in [
            ("custom-ok", "custom:logo"),
            ("custom-missing", "custom:missing"),
            ("custom-traversal", "custom:../outside"),
            ("custom-script", "custom:script"),
            ("custom-handler", "custom:handler"),
            ("custom-external", "custom:external"),
            ("custom-huge", "custom:huge"),
            ("semantic", "ubuntu"),
        ] {
            fs::write(
                dir.join(format!("{id}.yaml")),
                format!("schema_version: 1\nid: {id}\nkind: terminal\nicon: {icon}\n"),
            )
            .unwrap();
        }
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);

        assert_eq!(store.read_document("custom-ok").unwrap().icon_svg.as_deref(), Some(safe));
        for rejected in [
            "custom-missing",
            "custom-traversal",
            "custom-script",
            "custom-handler",
            "custom-external",
            "custom-huge",
            "semantic",
        ] {
            assert!(
                store.read_document(rejected).unwrap().icon_svg.is_none(),
                "expected no icon_svg for {rejected}"
            );
        }

        // Direct safety checks.
        assert!(is_safe_svg(safe));
        assert!(!is_safe_svg("<script>alert(1)</script>"));
        assert!(!is_safe_svg(r#"<svg><a xlink:href="https://evil">x</a></svg>"#));
        assert!(!is_safe_svg(r#"<svg><style>body{}</style></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path style="fill:red"/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><!DOCTYPE svg><path/></svg>"#));
        assert!(!is_safe_svg(r#"<svg><path fill="url(#x)"/></svg>"#));
        assert!(!is_safe_svg("<svg><path/></svg><svg></svg>"));
        assert!(is_valid_custom_icon_name("logo-1_a"));
        assert!(!is_valid_custom_icon_name(""));
        assert!(!is_valid_custom_icon_name("../evil"));
        assert!(!is_valid_custom_icon_name("a/b"));
        assert!(!is_valid_custom_icon_name(&"x".repeat(65)));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn builtin_templates_are_comment_free_and_validate() {
        for (filename, content) in BUILTIN_PROFILES {
            assert!(
                !content.lines().any(|line| line.trim_start().starts_with('#')),
                "builtin {filename} must not contain YAML comment lines"
            );
            let parsed = rabby_profile::parse::parse(content, Format::Yaml, filename)
                .unwrap_or_else(|e| panic!("builtin {filename} failed to parse: {e:?}"));
            let (_, diagnostics) = validate_value(
                &parsed.value,
                &parsed.spans,
                filename,
                &rabby_profile::SemanticContext::default(),
            );
            let errors: Vec<_> = diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .collect();
            assert!(
                errors.is_empty(),
                "builtin {filename} has validation errors: {errors:?}"
            );
        }
    }

    #[test]
    fn builtin_quick_commands_profile_is_listed_and_overrideable() {
        let store = ProfileStore::with_dirs(Vec::new());
        let doc = store
            .read_document("quick-commands")
            .expect("builtin quick-commands profile");
        assert!(doc.content.contains("kind: quick-commands"), "{}", doc.content);
        assert!(doc.content.contains("id: quick-commands"), "{}", doc.content);
        let summary = store
            .list_summaries()
            .into_iter()
            .find(|summary| summary.id == "quick-commands")
            .expect("quick-commands summary");
        assert_eq!(summary.kind, "quick-commands");
        // The builtin is read-only until materialized as a user override.
        let err = store
            .save("quick-commands", doc.revision, &doc.content)
            .expect_err("builtin must be read-only");
        assert!(matches!(err, StoreError::BuiltinReadOnly { .. }), "{err:?}");

        let dir = temp_dir();
        std::fs::create_dir_all(&dir).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        let override_content = doc
            .content
            .replace("enabled: true", "enabled: false")
            .replace("default_group: default", "default_group: default");
        assert_eq!(store.create("quick-commands", &override_content).unwrap(), 1);
        let created = store.read_document("quick-commands").unwrap();
        assert!(created.content.contains("enabled: false"));
        let updated = created.content.replace("enabled: false", "enabled: true");
        assert_eq!(store.save("quick-commands", created.revision, &updated).unwrap(), 2);
        assert!(store.read_document("quick-commands").unwrap().content.contains("enabled: true"));
        store.delete("quick-commands").unwrap();
        store.reload().unwrap();
        assert!(store
            .read_document("quick-commands")
            .unwrap()
            .path
            .starts_with("builtin://"));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn save_preserves_comments_and_formatting_verbatim() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("commented.yaml");
        let original = "# ============================================================================\n# user header comment\n# ============================================================================\nschema_version: 1\nid: commented\nkind: terminal\nname: Before # inline comment\n# section comment\nconnection:\n  type: local # connection comment\n  shell:\n    preset: auto\n";
        fs::write(&path, original).unwrap();
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]);
        assert_eq!(store.read_document("commented").unwrap().revision, 1);
        let updated = original.replace("name: Before", "name: After");
        let rev = store.save("commented", 1, &updated).unwrap();
        assert_eq!(rev, 2);
        assert_eq!(fs::read_to_string(&path).unwrap(), updated);
        assert_eq!(store.read_document("commented").unwrap().content, updated);
        // Comments are still there in the stored document.
        let content = store.read_document("commented").unwrap().content;
        for comment in [
            "# user header comment",
            "# section comment",
            "# inline comment",
            "# connection comment",
        ] {
            assert!(content.contains(comment), "missing {comment} in saved content");
        }
        let _ = fs::remove_dir_all(dir);
    }

    fn fake_auto_ssh(id: &str, name: &str) -> rabby_profile_detect::AutoProfile {
        let content = format!(
            "schema_version: 1\nid: {id}\nkind: terminal\nname: \"{name}\"\nconnection:\n  type: ssh\n  host: example.com\n  username: dev\n  auth:\n    method: agent\n  known_hosts:\n    policy: accept-new\n"
        );
        rabby_profile_detect::AutoProfile {
            id: id.to_string(),
            name: name.to_string(),
            origin: rabby_profile_detect::AutoOrigin::SshConfig,
            content,
        }
    }

    fn store_with_auto(
        dir: &Path,
        profiles: Vec<rabby_profile_detect::AutoProfile>,
    ) -> ProfileStore {
        let store =
            ProfileStore::with_dirs(vec![(dir.to_path_buf(), ProfileScope::User)]).with_auto_detector(
                Arc::new(move || profiles.clone()),
            );
        // Tests inject an immediate fake detector; prime it deterministically.
        store.refresh_auto_blocking();
        store
    }

    #[test]
    fn auto_profiles_are_listed_read_resolved_and_read_only() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-dev", "dev (dev@example.com)")]);

        let summaries = store.list_summaries();
        let auto = summaries.iter().find(|s| s.id == "auto-ssh-dev").expect("auto profile listed");
        assert!(auto.auto);
        assert_eq!(auto.name, "dev (dev@example.com)");
        assert_eq!(auto.kind, "terminal");
        assert!(summaries.iter().any(|s| s.id == "global" && !s.auto));
        assert!(summaries.iter().any(|s| s.id == "local-bash" && !s.auto));

        let entry = store.entry("auto-ssh-dev").unwrap();
        assert_eq!(entry.scope, ProfileScope::Auto);
        assert_eq!(entry.revision, 1);

        let doc = store.read_document("auto-ssh-dev").unwrap();
        assert_eq!(doc.path, "auto://auto-ssh-dev");
        assert_eq!(doc.format, "yaml");
        assert_eq!(doc.revision, 1);
        assert!(doc.content.contains("host: example.com"));
        assert!(store.diagnostics("auto-ssh-dev").unwrap().is_empty());

        let resolved = store.resolve("auto-ssh-dev").unwrap();
        assert_eq!(resolved.profile.id, "auto-ssh-dev");
        match resolved.profile.connection {
            Some(rabby_profile::ConnectionConfig::Ssh { host, username, .. }) => {
                assert_eq!(host, "example.com");
                assert_eq!(username.as_deref(), Some("dev"));
            }
            other => panic!("unexpected connection: {other:?}"),
        }

        // Editing an auto-detected Profile is rejected as read-only.
        let err = store.save("auto-ssh-dev", 1, &fake_auto_ssh("auto-ssh-dev", "x").content).unwrap_err();
        assert!(matches!(err, StoreError::BuiltinReadOnly { ref id } if id == "auto-ssh-dev"));
        assert!(err.to_string().contains("read-only"));
        assert!(!builtin_profile_ids().contains(&"auto-ssh-dev".to_string()));
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn explicit_user_profile_with_same_id_overrides_auto_profile() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let user_yaml = "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: User Override\nconnection:\n  type: ssh\n  host: user.example.com\n  auth:\n    method: agent\n";
        fs::write(dir.join("auto-ssh-dev.yaml"), user_yaml).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-dev", "Auto Name")]);

        let matching: Vec<_> = store.list_summaries().into_iter().filter(|s| s.id == "auto-ssh-dev").collect();
        assert_eq!(matching.len(), 1, "auto entry must be hidden by the user Profile");
        assert!(!matching[0].auto);
        assert_eq!(matching[0].name, "User Override");
        let doc = store.read_document("auto-ssh-dev").unwrap();
        assert!(doc.path.ends_with("auto-ssh-dev.yaml"));
        assert!(doc.content.contains("user.example.com"));
        assert_eq!(store.entry("auto-ssh-dev").unwrap().scope, ProfileScope::User);

        let v2 = "schema_version: 1\nid: auto-ssh-dev\nkind: terminal\nname: User Override v2\n";
        assert_eq!(store.save("auto-ssh-dev", 1, v2).unwrap(), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_detector_results_are_cached_until_invalidated() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]).with_auto_detector(
            Arc::new(move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                vec![fake_auto_ssh("auto-ssh-cached", "Cached")]
            }),
        );
        store.refresh_auto_blocking();
        assert!(store.list_summaries().iter().any(|s| s.id == "auto-ssh-cached"));
        assert!(store.read_document("auto-ssh-cached").is_ok());
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        store.invalidate_auto_cache();
        assert!(store.list_summaries().iter().any(|s| s.id == "auto-ssh-cached"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 2);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn invalid_or_duplicate_auto_profiles_are_skipped_silently() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let bad = rabby_profile_detect::AutoProfile {
            id: "auto-bad".into(),
            name: "Bad".into(),
            origin: rabby_profile_detect::AutoOrigin::Shell,
            content: "not: [valid yaml".into(),
        };
        let invalid_schema = rabby_profile_detect::AutoProfile {
            id: "auto-invalid-schema".into(),
            name: "Invalid".into(),
            origin: rabby_profile_detect::AutoOrigin::Shell,
            content: "schema_version: 1\nid: auto-invalid-schema\nkind: terminal\nconnection:\n  type: ssh\n".into(),
        };
        let store = store_with_auto(
            &dir,
            vec![
                bad,
                invalid_schema,
                fake_auto_ssh("auto-ssh-dup", "First"),
                fake_auto_ssh("auto-ssh-dup", "Second"),
                fake_auto_ssh("auto-ssh-ok", "OK"),
            ],
        );
        let summaries = store.list_summaries();
        assert!(!summaries.iter().any(|s| s.id == "auto-bad"));
        assert!(!summaries.iter().any(|s| s.id == "auto-invalid-schema"));
        let dup: Vec<_> = summaries.iter().filter(|s| s.id == "auto-ssh-dup").collect();
        assert_eq!(dup.len(), 1);
        assert_eq!(dup[0].name, "First");
        assert!(summaries.iter().any(|s| s.id == "auto-ssh-ok"));
        assert!(store.read_document("auto-bad").is_err());
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn auto_profile_resolves_directly_and_unknown_save_is_not_found() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let store = store_with_auto(&dir, vec![fake_auto_ssh("auto-ssh-base", "Base")]);
        let resolved = store.resolve("auto-ssh-base").unwrap();
        assert_eq!(resolved.chain, vec!["auto-ssh-base"]);
        assert_eq!(resolved.profile.display_name(), "Base");
        match resolved.profile.connection {
            Some(rabby_profile::ConnectionConfig::Ssh { host, .. }) => assert_eq!(host, "example.com"),
            other => panic!("unexpected connection: {other:?}"),
        }
        assert!(matches!(store.save("no-such-id", 0, "x"), Err(StoreError::NotFound { .. })));
        let _ = fs::remove_dir_all(dir);
    }

    fn recv_until(
        rx: &mpsc::Receiver<Vec<WatchChange>>,
        timeout: Duration,
        mut pred: impl FnMut(&[WatchChange]) -> bool,
    ) -> Option<Vec<WatchChange>> {
        let deadline = std::time::Instant::now() + timeout;
        loop {
            let remaining = deadline.checked_duration_since(std::time::Instant::now())?;
            match rx.recv_timeout(remaining) {
                Ok(changes) if pred(&changes) => return Some(changes),
                Ok(_) => continue,
                Err(_) => return None,
            }
        }
    }

    #[test]
    fn slow_auto_detector_never_blocks_lookup_and_updates_in_background() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&calls);
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)]).with_auto_detector(
            Arc::new(move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // Simulates a slow WSL/System probe that must never be awaited by
                // startup/profile list responses.
                std::thread::sleep(Duration::from_millis(250));
                vec![fake_auto_ssh("auto-ssh-slow", "Slow")]
            }),
        );
        let started = Instant::now();
        let first = store.list_summaries();
        assert!(
            started.elapsed() < Duration::from_millis(150),
            "list_summaries blocked on slow auto detector: {:?}",
            started.elapsed()
        );
        assert!(!first.iter().any(|s| s.id == "auto-ssh-slow"));
        assert!(store.wait_for_auto_idle(Duration::from_secs(2)));
        let second = store.list_summaries();
        assert!(second.iter().any(|s| s.id == "auto-ssh-slow"));
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        // Still fresh: no duplicate detector run.
        let _ = store.list_summaries();
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn slow_wsl_detector_is_deferred_while_fast_profiles_are_immediately_available() {
        let dir = temp_dir();
        fs::create_dir_all(&dir).unwrap();
        let wsl_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let counter = Arc::clone(&wsl_calls);
        let store = ProfileStore::with_dirs(vec![(dir.clone(), ProfileScope::User)])
            .with_auto_detector(Arc::new(|| vec![fake_auto_ssh("auto-ssh-fast", "Fast")]))
            .with_wsl_detector(Arc::new(move || {
                counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                // Worst-case hung WSL probe simulation (must stay off the lookup
                // critical path).
                std::thread::sleep(Duration::from_millis(300));
                vec![rabby_profile_detect::AutoProfile {
                    id: "auto-wsl-ubuntu".into(),
                    name: "WSL · Ubuntu".into(),
                    origin: rabby_profile_detect::AutoOrigin::Wsl,
                    content: "schema_version: 1
id: auto-wsl-ubuntu
kind: terminal
name: \"WSL · Ubuntu\"
connection:
  type: wsl
  distro: \"Ubuntu\"
  shell:
    preset: auto
".into(),
                }]
            }));
        store.refresh_auto_blocking();
        let started = Instant::now();
        let summaries = store.list_summaries();
        assert!(started.elapsed() < Duration::from_millis(150));
        assert!(summaries.iter().any(|s| s.id == "auto-ssh-fast"));
        assert!(!summaries.iter().any(|s| s.id == "auto-wsl-ubuntu"));
        assert!(store.wait_for_auto_idle(Duration::from_secs(2)));
        assert_eq!(wsl_calls.load(std::sync::atomic::Ordering::SeqCst), 1);
        let summaries = store.list_summaries();
        assert!(summaries.iter().any(|s| s.id == "auto-wsl-ubuntu"));
        let _ = fs::remove_dir_all(dir);
    }
