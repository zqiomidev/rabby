use super::*;
use super::yaml_patch::{yaml_scalar, yaml_scalar_kind};
use crate::profile_parse::ProfileMeta;
use dotterm_protocol::ProfileSummary;
use crate::profile_templates::new_connection_template;
use serde_yaml::Value;
use std::collections::{HashMap, HashSet};
#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile_parse::parse_profile_meta;

    fn summary(id: &str, name: &str, kind: &str, auto: bool) -> ProfileSummary {
        ProfileSummary {
            id: id.to_string(),
            name: name.to_string(),
            kind: kind.to_string(),
            favorite: false,
            diagnostic_error_count: 0,
            diagnostic_warning_count: 0,
            auto,
        }
    }

    fn meta_of(id: &str, yaml: &str) -> ProfileMeta {
        let mut meta = parse_profile_meta(yaml);
        meta.path = Some(format!("C:/profiles/{id}.yaml"));
        meta
    }

    #[test]
    fn groups_user_auto_and_builtin_profiles() {
        let summaries = vec![
            summary("dev", "Dev Server", "terminal", false),
            summary("auto-shell-cmd", "Command Prompt", "terminal", true),
            summary("auto-ssh-bastion", "bastion", "terminal", true),
            summary("auto-serial-com3", "CH340 (COM3)", "terminal", true),
            summary("windows-pwsh", "PowerShell 7", "terminal", false),
            summary("graphite-dark", "Graphite Dark", "theme", false),
            summary("global", "Global", "global", false),
        ];
        let mut meta = HashMap::new();
        meta.insert(
            "dev".to_string(),
            meta_of(
                "dev",
                "name: Dev Server\nconnection:\n  type: ssh\n  host: dev.example.com\n  username: deploy\n  port: 2222\n",
            ),
        );
        meta.insert(
            "auto-shell-cmd".to_string(),
            {
                let mut m = meta_of("auto-shell-cmd", "name: Command Prompt\nconnection:\n  type: local\n  shell:\n    preset: cmd\n");
                m.path = Some("auto://auto-shell-cmd".to_string());
                m
            },
        );
        meta.insert(
            "auto-ssh-bastion".to_string(),
            {
                let mut m = meta_of("auto-ssh-bastion", "name: bastion\nconnection:\n  type: ssh\n  host: 10.0.0.2\n");
                m.path = Some("auto://auto-ssh-bastion".to_string());
                m
            },
        );
        meta.insert(
            "auto-serial-com3".to_string(),
            {
                let mut m = meta_of("auto-serial-com3", "name: CH340 (COM3)\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n");
                m.path = Some("auto://auto-serial-com3".to_string());
                m
            },
        );
        let mut pwsh_meta = parse_profile_meta("name: PowerShell 7\nconnection:\n  type: local\n  shell:\n    preset: pwsh\n");
        pwsh_meta.path = Some("builtin://windows-pwsh.yaml".to_string());
        meta.insert("windows-pwsh".to_string(), pwsh_meta);

        let groups = build_connection_groups(&summaries, &meta, "");
        let kinds: Vec<ConnectionGroupKind> = groups.iter().map(|g| g.kind).collect();
        assert_eq!(
            kinds,
            vec![
                ConnectionGroupKind::User,
                ConnectionGroupKind::Pc,
                ConnectionGroupKind::SshConfig,
                ConnectionGroupKind::Serial,
                ConnectionGroupKind::Builtin,
            ]
        );
        assert_eq!(groups[0].items[0].description, "deploy@dev.example.com:2222");
        assert_eq!(groups[0].items[0].origin, ConnectionOrigin::User);
        assert!(!groups[0].items[0].is_read_only());
        assert_eq!(groups[1].items[0].description, "cmd.exe");
        assert!(groups[1].items[0].is_read_only());
        assert_eq!(groups[2].items[0].description, "10.0.0.2");
        assert_eq!(groups[3].items[0].description, "COM3");
        assert_eq!(groups[4].items[0].origin, ConnectionOrigin::Builtin);
        assert!(groups[4].items[0].is_read_only());
        // Themes/global are not connectable and never listed.
        assert!(groups.iter().flat_map(|g| &g.items).all(|i| !matches!(i.id.as_str(), "graphite-dark" | "global")));
    }

    #[test]
    fn user_override_of_builtin_id_stays_editable() {
        let summaries = vec![summary("windows-pwsh", "My PowerShell", "terminal", false)];
        let mut meta = HashMap::new();
        meta.insert(
            "windows-pwsh".to_string(),
            meta_of("windows-pwsh", "name: My PowerShell\nconnection:\n  type: local\n  shell:\n    preset: pwsh\n"),
        );
        let groups = build_connection_groups(&summaries, &meta, "");
        assert_eq!(groups[0].kind, ConnectionGroupKind::User);
        assert!(!groups[0].items[0].is_read_only());
        // Without a document path fallback still recognizes the builtin id.
        assert_eq!(profile_origin("windows-pwsh", false, None), ConnectionOrigin::Builtin);
        assert_eq!(profile_origin("dev", false, Some("C:/profiles/dev.yaml")), ConnectionOrigin::User);
        assert_eq!(profile_origin("auto-ssh-dev", true, Some("auto://auto-ssh-dev")), ConnectionOrigin::AutoSsh);
        assert_eq!(profile_origin("x", true, None), ConnectionOrigin::AutoOther);
    }

    #[test]
    fn filter_matches_name_description_type_and_id() {
        let summaries = vec![
            summary("dev-server", "Dev Server", "terminal", false),
            summary("serial-board", "Board", "terminal", false),
            summary("auto-wsl-ubuntu", "Ubuntu", "terminal", true),
        ];
        let mut meta = HashMap::new();
        meta.insert(
            "dev-server".to_string(),
            meta_of("dev-server", "name: Dev Server\nconnection:\n  type: ssh\n  host: dev.example.com\n  port: 22\n"),
        );
        meta.insert(
            "serial-board".to_string(),
            meta_of("serial-board", "name: Board\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n"),
        );
        meta.insert(
            "auto-wsl-ubuntu".to_string(),
            {
                let mut m = meta_of("auto-wsl-ubuntu", "name: Ubuntu\nconnection:\n  type: wsl\n  distro: Ubuntu-24.04\n");
                m.path = Some("auto://auto-wsl-ubuntu".to_string());
                m
            },
        );
        let all: Vec<String> = build_connection_groups(&summaries, &meta, "")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(all.len(), 3);

        let by_name: Vec<String> = build_connection_groups(&summaries, &meta, "dev server")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_name, vec!["dev-server".to_string()]);

        let by_desc: Vec<String> = build_connection_groups(&summaries, &meta, "com3")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_desc, vec!["serial-board".to_string()]);

        let by_type: Vec<String> = build_connection_groups(&summaries, &meta, "串口")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_type, vec!["serial-board".to_string()]);

        let by_id: Vec<String> = build_connection_groups(&summaries, &meta, "auto-wsl")
            .into_iter()
            .flat_map(|g| g.items.into_iter().map(|i| i.id))
            .collect();
        assert_eq!(by_id, vec!["auto-wsl-ubuntu".to_string()]);

        assert!(build_connection_groups(&summaries, &meta, "no-such-thing").is_empty());
    }

    #[test]
    fn user_tag_groups_are_folders_after_ungrouped() {
        let summaries = vec![
            summary("b", "Beta", "terminal", false),
            summary("a", "Alpha", "terminal", false),
            summary("c", "Gamma", "terminal", false),
        ];
        let mut meta = HashMap::new();
        meta.insert("a".to_string(), meta_of("a", "name: Alpha\ntags: [work]\nconnection:\n  type: ssh\n  host: a.example.com\n"));
        meta.insert("b".to_string(), meta_of("b", "name: Beta\nconnection:\n  type: ssh\n  host: b.example.com\n"));
        meta.insert("c".to_string(), meta_of("c", "name: Gamma\ntags: [home]\nconnection:\n  type: ssh\n  host: c.example.com\n"));
        let groups = build_connection_groups(&summaries, &meta, "");
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].tag, None);
        assert_eq!(groups[0].items[0].id, "b");
        assert_eq!(groups[1].tag.as_deref(), Some("home"));
        assert_eq!(groups[2].tag.as_deref(), Some("work"));
    }

    #[test]
    fn generated_ids_are_safe_and_unique() {
        assert_eq!(suggest_connection_id(ConnectionKind::Ssh, "Dev Server", "", &HashSet::new()), "ssh-dev-server");
        assert_eq!(suggest_connection_id(ConnectionKind::Serial, "Serial", "COM3", &HashSet::new()), "serial-com3");
        assert_eq!(suggest_connection_id(ConnectionKind::Serial, "我的开发板 COM3", "", &HashSet::new()), "serial-com3");
        assert_eq!(suggest_connection_id(ConnectionKind::Serial, "开发板", "COM3", &HashSet::new()), "serial-com3");
        assert_eq!(suggest_connection_id(ConnectionKind::Ssh, "开发服务器", "dev.example.com", &HashSet::new()), "ssh-dev-example-com");
        let existing: HashSet<String> = ["ssh-dev".to_string(), "ssh-dev-2".to_string()].into_iter().collect();
        assert_eq!(suggest_connection_id(ConnectionKind::Ssh, "Dev", "", &existing), "ssh-dev-3");
        assert_eq!(duplicate_profile_id("dev", &HashSet::new()), "dev-copy");
        let existing: HashSet<String> = ["dev-copy".to_string()].into_iter().collect();
        assert_eq!(duplicate_profile_id("dev", &existing), "dev-copy-2");
        assert_eq!(duplicate_profile_id("auto-ssh-dev", &HashSet::new()), "ssh-dev-copy");
        assert!(validate_profile_id_full("ssh-dev_1"));
        assert!(!validate_profile_id_full("-bad"));
        assert!(!validate_profile_id_full("a b"));
        assert!(!validate_profile_id_full(""));
        assert!(!validate_profile_id_full(&"a".repeat(129)));
    }

    #[test]
    fn replace_top_level_id_preserves_comments_and_nested_ids() {
        let yaml = "# header comment\nschema_version: 1\nid: old-dev # keep me\nkind: terminal\nconnection:\n  type: ssh\n  host: a\n  env:\n    id: nested\n";
        let out = replace_top_level_id(yaml, "new-dev").unwrap();
        assert!(out.contains("# header comment"));
        assert!(out.contains("id: new-dev # keep me"));
        assert!(out.contains("    id: nested"));
        assert!(!out.contains("id: old-dev"));
        assert!(replace_top_level_id("kind: terminal\n", "x").is_none());
    }

    #[test]
    fn patches_update_scalars_and_keep_existing_comments() {
        let yaml = r#"# ============================================================================
# SSH profile
# ============================================================================
schema_version: 1
id: dev
kind: terminal
name: SSH

connection:
  type: ssh
  host: example.com
  # port note
  port: 22 # inline port note
  username: user
  auth:
    method: agent
    # private_keys: [~/.ssh/id_ed25519]
    # passphrase_secret: ssh passphrase
  known_hosts:
    policy: accept-new
    # path: ~/.ssh/known_hosts

# tail comment
"#;
        let form = ConnectionForm {
            name: "开发服务器".into(),
            host: "dev.example.com".into(),
            port: "2222".into(),
            username: "deploy".into(),
            auth_method: "private_key".into(),
            private_key: "~/.ssh/id_ed25519".into(),
            passphrase_secret: "secret://ssh/dev/passphrase".into(),
            password_secret: String::new(),
            known_hosts_policy: "strict".into(),
            known_hosts_path: "~/.ssh/known_hosts_custom".into(),
            icon: "ubuntu".into(),
            icon_color: "#112233".into(),
            tags: "work, linux".into(),
            ..ConnectionForm::from_template(ConnectionKind::Ssh)
        };
        let out = form.apply_to_existing(yaml);
        assert!(out.contains("# SSH profile"));
        assert!(out.contains("# port note"));
        assert!(out.contains("port: 2222 # inline port note"));
        assert!(out.contains("name: 开发服务器"));
        assert!(out.contains("  host: dev.example.com"));
        assert!(out.contains("    method: private_key"));
        assert!(out.contains("    private_keys: [~/.ssh/id_ed25519]"));
        assert!(out.contains("    passphrase_secret: secret://ssh/dev/passphrase"));
        assert!(out.contains("    policy: strict"));
        assert!(out.contains("    path: ~/.ssh/known_hosts_custom"));
        assert!(out.contains("# tail comment"));
        assert!(out.contains("icon: ubuntu"));
        assert!(out.contains("icon_color: \"#112233\""));
        assert!(out.contains("tags: [work, linux]"));
        // Patched YAML must parse back to the expected values.
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["name"], "开发服务器");
        assert_eq!(value["connection"]["port"], 2222);
        assert_eq!(value["connection"]["auth"]["method"], "private_key");
        assert_eq!(value["connection"]["known_hosts"]["policy"], "strict");
        assert_eq!(value["tags"][1], "linux");
    }

    #[test]
    fn patches_remove_cleared_optional_fields_and_keep_comments() {
        let yaml = "schema_version: 1\nid: dev\nkind: terminal\nname: Dev\nconnection:\n  type: ssh\n  host: host\n  port: 22 # ported\n  username: bob\n  auth:\n    method: password\n    password_secret: secret://ssh/dev/password\n    passphrase_secret: secret://ssh/dev/passphrase\n  known_hosts:\n    policy: accept-new\n    path: ~/.ssh/known_hosts\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, yaml);
        form.auth_method = "agent".into();
        form.username.clear();
        form.port.clear();
        form.known_hosts_path.clear();
        let out = form.apply_to_existing(yaml);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert!(value["connection"].get("port").is_none());
        assert!(value["connection"].get("username").is_none());
        assert!(value["connection"]["known_hosts"].get("path").is_none());
        // password_secret may stay (valid secret ref); passphrase_secret must
        // be removed for non-private-key auth (Core rejects it otherwise).
        assert!(value["connection"]["auth"].get("passphrase_secret").is_none());
        assert_eq!(value["connection"]["auth"]["method"], "agent");
        assert!(out.contains("schema_version: 1"));
    }

    #[test]
    fn patches_serial_fields_sequences_and_maps() {
        let yaml = "# serial header\nschema_version: 1\nid: board\nkind: terminal\nname: Serial\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Serial, yaml);
        form.device = "COM9".into();
        form.baud_rate = "9600".into();
        form.data_bits = "7".into();
        form.parity = "even".into();
        form.stop_bits = "two".into();
        form.flow_control = "hardware".into();
        form.encoding = "utf-8".into();
        form.line_ending = "lf".into();
        let out = form.apply_to_existing(yaml);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["device"], "COM9");
        assert_eq!(value["connection"]["baud_rate"], 9600);
        assert_eq!(value["connection"]["data_bits"], 7);
        assert_eq!(value["connection"]["parity"], "even");
        assert_eq!(value["connection"]["stop_bits"], "two");
        assert_eq!(value["connection"]["flow_control"], "hardware");
        assert_eq!(value["connection"]["line_ending"], "lf");
        assert!(out.contains("# serial header"));

        // Local shell args/env list+map patching.
        let local = "# local header\nschema_version: 1\nid: sh\nkind: terminal\nname: Sh\nconnection:\n  type: local\n  shell:\n    preset: auto\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Local, local);
        form.shell_preset = "pwsh".into();
        form.shell_program = "pwsh.exe".into();
        form.shell_args = "-NoLogo\n-NoProfile".into();
        form.cwd = "~/projects".into();
        form.env = "EDITOR=nvim\nLANG=zh_CN.UTF-8".into();
        let out = form.apply_to_existing(local);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["shell"]["preset"], "pwsh");
        assert_eq!(value["connection"]["shell"]["program"], "pwsh.exe");
        assert_eq!(value["connection"]["shell"]["args"][0], "-NoLogo");
        assert_eq!(value["connection"]["shell"]["args"][1], "-NoProfile");
        assert_eq!(value["connection"]["cwd"], "~/projects");
        assert_eq!(value["connection"]["env"]["EDITOR"], "nvim");
        assert_eq!(value["connection"]["env"]["LANG"], "zh_CN.UTF-8");
        assert!(out.contains("# local header"));
        // Clearing env/args removes the keys again.
        form.shell_args.clear();
        form.env.clear();
        let out2 = form.apply_to_existing(&out);
        let value2: Value = serde_yaml::from_str(&out2).unwrap();
        assert!(value2["connection"]["shell"].get("args").is_none());
        assert!(value2["connection"].get("env").is_none());
        assert!(out2.contains("# local header"));
    }

    #[test]
    fn new_connection_yaml_is_schema_valid_and_comment_free() {
        // `dotterm-profile` is a dev-dependency; validate through Core's real
        // validator so every kind saved by the modal passes schema checks.
        for kind in ConnectionKind::ALL {
            let mut form = ConnectionForm::from_template(kind);
            form.name = match kind {
                ConnectionKind::Local => "本地开发".to_string(),
                ConnectionKind::Ssh => "开发服务器".to_string(),
                ConnectionKind::Wsl => "Ubuntu 24.04".to_string(),
                ConnectionKind::Serial => "开发板".to_string(),
                ConnectionKind::Telnet => "交换机".to_string(),
            };
            match kind {
                ConnectionKind::Ssh => {
                    form.host = "dev.example.com".into();
                    form.port = "2222".into();
                    form.username = "deploy".into();
                    form.auth_method = "private_key".into();
                    form.private_key = "~/.ssh/id_ed25519".into();
                }
                ConnectionKind::Serial => {
                    form.device = "COM3".into();
                    form.baud_rate = "9600".into();
                }
                ConnectionKind::Telnet => {
                    form.host = "10.0.0.2".into();
                    form.port = "2323".into();
                }
                ConnectionKind::Wsl => {
                    form.distro = "Ubuntu-24.04".into();
                }
                ConnectionKind::Local => {
                    form.shell_preset = "pwsh".into();
                    form.shell_args = "-NoLogo".into();
                }
            }
            form.validate().unwrap_or_else(|e| panic!("{kind:?} form invalid: {e:?}"));
            let id = suggest_connection_id(kind, &form.name, form.id_hint_endpoint(), &HashSet::new());
            assert!(validate_profile_id_full(&id), "{id}");
            let yaml = form.to_yaml_new(&id);
            assert!(
                !yaml.lines().any(|line| line.trim_start().starts_with('#')),
                "template must stay comment-free for {kind:?}:\n{yaml}"
            );
            let report = dotterm_profile::validate_text(
                &yaml,
                dotterm_profile::Format::Yaml,
                &format!("{id}.yaml"),
                &dotterm_profile::SemanticContext::default(),
            );
            let errors: Vec<_> = report
                .diagnostics
                .iter()
                .filter(|d| d.severity == "error")
                .map(|d| format!("{}: {}", d.code, d.message))
                .collect();
            assert!(errors.is_empty(), "{kind:?} produced invalid YAML: {errors:#?}\n{yaml}");
        }
    }

    #[test]
    fn form_validation_rejects_invalid_values() {
        let mut form = ConnectionForm::from_template(ConnectionKind::Ssh);
        form.name.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.name_required");
        form.name = "Dev".into();
        form.host.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.host_required");
        form.host = "example.com".into();
        form.port = "99999".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.port_invalid");
        form.port = "22".into();
        form.icon = "nope".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.icon_invalid");
        form.icon = "custom:logo_1".into();
        form.icon_color = "red".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.color_invalid");
        form.icon_color = "#112233".into();
        form.auth_method = "private_key".into();
        form.private_key.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.private_key_required");
        form.private_key = "~/.ssh/id_ed25519".into();
        form.passphrase_secret = "hunter2".into();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.secret_invalid");
        form.passphrase_secret = "secret://ssh/dev/passphrase".into();
        form.validate().unwrap();
        form.auth_method = "password".into();
        form.password_secret.clear();
        assert_eq!(form.validate().unwrap_err().key, "connections.error.password_secret_required");
        form.password_secret = "secret://ssh/dev/password".into();
        form.validate().unwrap();

        let mut serial = ConnectionForm::from_template(ConnectionKind::Serial);
        serial.device.clear();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.device_required");
        serial.device = "COM3".into();
        serial.baud_rate = "abc".into();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.baud_invalid");
        serial.baud_rate.clear();
        // Empty baud falls back to 115200 (Core schema requires > 0).
        serial.validate().unwrap();
        assert_eq!(serial.effective_baud_rate(), "115200");
        assert_eq!(
            serial.patches().iter().find(|p| p.path == "connection.baud_rate").unwrap().value,
            PatchValue::Number("115200".into())
        );
        serial.data_bits = "9".into();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.data_bits_invalid");
        serial.data_bits = "8".into();
        serial.encoding = "gbk".into();
        assert_eq!(serial.validate().unwrap_err().key, "connections.error.encoding_invalid");

        let mut wsl = ConnectionForm::from_template(ConnectionKind::Wsl);
        wsl.shell_preset = "powershell".into();
        assert_eq!(wsl.validate().unwrap_err().key, "connections.error.shell_preset_invalid");
        wsl.shell_preset = "auto".into();
        wsl.shell_args = "--login".into();
        assert_eq!(wsl.validate().unwrap_err().key, "connections.error.shell_args_require_shell");

        let mut local = ConnectionForm::from_template(ConnectionKind::Local);
        local.shell_preset.clear();
        local.shell_program.clear();
        assert_eq!(local.validate().unwrap_err().key, "connections.error.shell_required");
        local.shell_program = "bash".into();
        local.env = "NOT_A_PAIR".into();
        assert_eq!(local.validate().unwrap_err().key, "connections.error.env_invalid");
    }

    #[test]
    fn scalar_quoting_is_safe_for_yaml() {
        assert_eq!(yaml_scalar("example.com"), "example.com");
        assert_eq!(yaml_scalar("utf-8"), "utf-8");
        assert_eq!(yaml_scalar("~/.ssh/id_ed25519"), "~/.ssh/id_ed25519");
        assert_eq!(yaml_scalar("New Profile"), "New Profile");
        assert_eq!(yaml_scalar("#112233"), "\"#112233\"");
        assert_eq!(yaml_scalar("true"), "\"true\"");
        assert_eq!(yaml_scalar("123"), "\"123\"");
        assert_eq!(yaml_scalar("a: b"), "\"a: b\"");
        assert_eq!(yaml_scalar("C:\\Windows\\System32"), "\"C:\\\\Windows\\\\System32\"");
        assert_eq!(yaml_scalar("-NoLogo"), "\"-NoLogo\"");
        assert_eq!(yaml_scalar(""), "\"\"");
        assert_eq!(yaml_scalar_kind("22", true), "22");
    }

    #[test]
    fn patches_insert_missing_parent_mappings_and_preserve_crlf() {
        // Minimal SSH profile without auth / known_hosts blocks: saving the
        // modal must create the missing nested mappings.
        let yaml = "schema_version: 1\r\nid: mini\r\nkind: terminal\r\nname: Mini\r\nconnection:\r\n  type: ssh\r\n  host: old.example.com\r\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, yaml);
        form.host = "new.example.com".into();
        form.auth_method = "private_key".into();
        form.private_key = "~/.ssh/id_ed25519".into();
        form.known_hosts_policy = "strict".into();
        form.known_hosts_path = "~/.ssh/known_hosts_custom".into();
        let out = form.apply_to_existing(yaml);
        assert!(out.contains("host: new.example.com\r\n"));
        assert!(out.contains("  auth:\r\n    method: private_key\r\n"));
        assert!(out.contains("    private_keys: [~/.ssh/id_ed25519]\r\n"));
        assert!(out.contains("  known_hosts:\r\n    policy: strict\r\n"));
        assert!(out.contains("    path: ~/.ssh/known_hosts_custom\r\n"));
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["auth"]["method"], "private_key");
        assert_eq!(value["connection"]["known_hosts"]["policy"], "strict");

        // Local profile without a shell block gets one created.
        let local = "schema_version: 1\nid: sh\nkind: terminal\nname: Sh\nconnection:\n  type: local\n";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Local, local);
        form.shell_preset = "pwsh".into();
        form.shell_args = "-NoLogo".into();
        let out = form.apply_to_existing(local);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["shell"]["preset"], "pwsh");
        assert_eq!(value["connection"]["shell"]["args"][0], "-NoLogo");
    }

    #[test]
    fn flow_style_documents_fall_back_to_commentless_rebuild() {
        let yaml = "{schema_version: 1, id: flow, kind: terminal, name: Flow, connection: {type: ssh, host: old.example.com}}";
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, yaml);
        form.host = "new.example.com".into();
        let out = form.apply_to_existing(yaml);
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["host"], "new.example.com");
        assert_eq!(value["id"], "flow");
        // Malformed input is never destroyed.
        let broken = ": not yaml : [";
        assert_eq!(form.apply_to_existing(broken), broken);
    }

    #[test]
    fn local_and_wsl_forms_build_schema_valid_profiles() {
        for kind in [ConnectionKind::Local, ConnectionKind::Wsl] {
            let mut form = ConnectionForm::from_template(kind);
            form.name = "Shell".into();
            form.shell_preset = "pwsh".into();
            if kind == ConnectionKind::Wsl {
                form.shell_preset = "bash".into();
                form.shell_args = "-l".into();
                form.distro = "Ubuntu-24.04".into();
            } else {
                form.shell_args = "-NoLogo".into();
            }
            form.cwd = "~/projects".into();
            form.env = "EDITOR=nvim".into();
            form.validate().unwrap();
            let yaml = form.to_yaml_new("shell-test");
            let report = dotterm_profile::validate_text(
                &yaml,
                dotterm_profile::Format::Yaml,
                "shell-test.yaml",
                &dotterm_profile::SemanticContext::default(),
            );
            assert!(
                !report.has_errors(),
                "{kind:?} invalid: {:#?}\n{yaml}",
                report.diagnostics
            );
        }
    }

    #[test]
    fn connections_locale_keys_exist_in_both_locales() {
        fn flatten(value: &Value, prefix: &str, out: &mut HashSet<String>) {
            match value {
                Value::Mapping(map) => {
                    for (k, v) in map {
                        let Some(key) = k.as_str() else { continue };
                        let full = if prefix.is_empty() {
                            key.to_string()
                        } else {
                            format!("{prefix}.{key}")
                        };
                        flatten(v, &full, out);
                    }
                }
                Value::Null => {}
                _ => {
                    out.insert(prefix.to_string());
                }
            }
        }
        fn keys(yaml: &str) -> HashSet<String> {
            let value: Value = serde_yaml::from_str(yaml).unwrap();
            let mut out = HashSet::new();
            flatten(&value, "", &mut out);
            out
        }
        let zh = keys(include_str!("../../locales/zh-CN.yaml"));
        let en = keys(include_str!("../../locales/en-US.yaml"));

        let mut required: Vec<String> = Vec::new();
        for field in FormField::ALL {
            required.push(field.label_key().to_string());
            let hint = field.hint_key();
            if !hint.is_empty() {
                required.push(hint.to_string());
            }
        }
        for tab in ConnectionTab::ALL {
            required.push(tab.label_key().to_string());
        }
        for kind in ConnectionKind::ALL {
            required.push(format!("connections.kind.{}", kind.as_str()));
        }
        for badge in ["ssh", "serial", "telnet"] {
            required.push(format!("connections.badge.{badge}"));
        }
        for method in AUTH_METHODS {
            required.push(format!("connections.option.auth_{}", method.replace('-', "_")));
        }
        for policy in KNOWN_HOSTS_POLICIES {
            required.push(format!(
                "connections.option.known_hosts_{}",
                policy.replace('-', "_")
            ));
        }
        for parity in PARITIES {
            required.push(format!("connections.option.parity_{parity}"));
        }
        for bits in STOP_BITS {
            required.push(format!("connections.option.stop_bits_{bits}"));
        }
        for flow in FLOW_CONTROLS {
            required.push(format!("connections.option.flow_{flow}"));
        }
        for ending in LINE_ENDINGS {
            required.push(format!("connections.option.line_ending_{ending}"));
        }
        for preset in LOCAL_SHELL_PRESETS.iter().chain(WSL_SHELL_PRESETS) {
            required.push(format!("connections.option.shell_{}", preset.replace('-', "_")));
        }
        for key in [
            "title",
            "filter_placeholder",
            "new",
            "group_ungrouped",
            "group_pc",
            "group_ssh_config",
            "group_wsl",
            "group_serial",
            "group_auto",
            "group_builtin",
            "empty",
            "no_matching",
            "read_only_hint",
            "launch",
            "edit",
            "duplicate",
            "delete",
            "modal_new_title",
            "modal_edit_title",
            "type_heading",
            "cancel",
            "save",
            "saving",
            "keep",
            "copy_name",
            "created",
            "saved",
            "copied",
            "deleted",
            "validation_warning",
            "secret_set",
            "secret_not_set",
            "delete_confirm",
            "delete_confirm_hint",
        ] {
            required.push(format!("connections.{key}"));
        }
        for key in [
            "name_required",
            "icon_invalid",
            "color_invalid",
            "host_required",
            "port_invalid",
            "auth_invalid",
            "private_key_required",
            "password_secret_required",
            "secret_invalid",
            "known_hosts_policy_invalid",
            "device_required",
            "baud_invalid",
            "data_bits_invalid",
            "parity_invalid",
            "stop_bits_invalid",
            "flow_control_invalid",
            "line_ending_invalid",
            "encoding_invalid",
            "shell_preset_invalid",
            "shell_required",
            "shell_args_require_shell",
            "env_invalid",
            "id_invalid",
            "already_exists",
            "revision_conflict",
            "read_only",
            "save_failed_code",
            "delete_failed",
            "core_offline",
            "unsupported_kind",
        ] {
            required.push(format!("connections.error.{key}"));
        }
        for key in &required {
            assert!(zh.contains(key), "missing zh-CN locale key: {key}");
            assert!(en.contains(key), "missing en-US locale key: {key}");
        }
    }

    fn populated_form(kind: ConnectionKind) -> ConnectionForm {
        let mut form = ConnectionForm::from_template(kind);
        form.name = "Roundtrip".into();
        form.tags = "work, ops".into();
        form.icon = "server".into();
        form.icon_color = "#A1B2C3".into();
        match kind {
            ConnectionKind::Ssh => {
                form.host = "rt.example.com".into();
                form.port = "2200".into();
                form.username = "deploy".into();
                form.auth_method = "private_key".into();
                form.private_key = "~/.ssh/id_rsa_rt".into();
                form.passphrase_secret = "secret://ssh/rt/passphrase".into();
                form.password_secret = "secret://ssh/rt/password".into();
                form.known_hosts_policy = "strict".into();
                form.known_hosts_path = "~/.ssh/known_hosts_rt".into();
            }
            ConnectionKind::Local => {
                form.shell_preset = "pwsh".into();
                form.shell_program = "pwsh.exe".into();
                form.shell_args = "-NoLogo\n-NoProfile".into();
                form.cwd = "~/projects".into();
                form.env = "EDITOR=nvim\nLANG=zh_CN.UTF-8".into();
            }
            ConnectionKind::Wsl => {
                form.distro = "Ubuntu-24.04".into();
                form.username = "dev".into();
                form.shell_preset = "bash".into();
                form.shell_program = "/bin/bash".into();
                form.shell_args = "-l".into();
                form.cwd = "~/wsl-projects".into();
                form.env = "EDITOR=vim".into();
            }
            ConnectionKind::Serial => {
                form.device = "COM7".into();
                form.baud_rate = "57600".into();
                form.data_bits = "7".into();
                form.parity = "even".into();
                form.stop_bits = "two".into();
                form.flow_control = "hardware".into();
                form.encoding = "utf-8".into();
                form.line_ending = "lf".into();
            }
            ConnectionKind::Telnet => {
                form.host = "10.0.0.9".into();
                form.port = "2323".into();
                form.encoding = "utf-8".into();
            }
        }
        form
    }

    fn assert_schema_valid(yaml: &str, name: &str) {
        let report = dotterm_profile::validate_text(
            yaml,
            dotterm_profile::Format::Yaml,
            name,
            &dotterm_profile::SemanticContext::default(),
        );
        let errors: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .map(|d| format!("{}: {}", d.code, d.message))
            .collect();
        assert!(errors.is_empty(), "{name} produced invalid YAML: {errors:#?}\n{yaml}");
    }

    #[test]
    fn modal_tabs_only_expose_supported_fields() {
        use ConnectionTab::*;
        assert_eq!(tabs_for_kind(ConnectionKind::Local), &[General]);
        assert_eq!(
            tabs_for_kind(ConnectionKind::Ssh),
            &[General, Auth, Security]
        );
        assert_eq!(
            tabs_for_kind(ConnectionKind::Wsl),
            &[General, Environment]
        );
        assert_eq!(
            tabs_for_kind(ConnectionKind::Serial),
            &[General, SerialParams]
        );
        assert_eq!(
            tabs_for_kind(ConnectionKind::Telnet),
            &[General, Connection]
        );

        for kind in ConnectionKind::ALL {
            let tabs = tabs_for_kind(kind);
            assert_eq!(tabs[0], General, "{kind:?} starts on General");
            let mut seen: HashSet<FormField> = HashSet::new();
            for tab in tabs {
                let fields = fields_for_tab(kind, *tab);
                assert!(!fields.is_empty(), "{kind:?}/{tab:?} must not be empty");
                for field in fields {
                    assert!(!BASE_FIELDS.contains(field), "{field:?} is left-column only");
                    assert!(seen.insert(*field), "{kind:?} duplicates {field:?}");
                    assert_eq!(tab_for_field(kind, *field), Some(*tab));
                }
            }
            for base in BASE_FIELDS {
                assert_eq!(tab_for_field(kind, *base), Some(General));
                assert!(!seen.contains(base));
            }
            assert_eq!(fields_for_kind(kind).len(), BASE_FIELDS.len() + seen.len());
        }

        // Unsupported Tabby fields/tabs are never modelled for a kind.
        assert_eq!(tab_for_field(ConnectionKind::Local, FormField::Host), None);
        assert_eq!(tab_for_field(ConnectionKind::Local, FormField::Username), None);
        assert_eq!(tab_for_field(ConnectionKind::Ssh, FormField::Distro), None);
        assert_eq!(tab_for_field(ConnectionKind::Ssh, FormField::ShellPreset), None);
        assert_eq!(tab_for_field(ConnectionKind::Wsl, FormField::Host), None);
        assert_eq!(tab_for_field(ConnectionKind::Wsl, FormField::Device), None);
        assert_eq!(tab_for_field(ConnectionKind::Serial, FormField::Host), None);
        assert_eq!(tab_for_field(ConnectionKind::Telnet, FormField::Username), None);
        assert_eq!(tab_for_field(ConnectionKind::Telnet, FormField::LineEnding), None);
        assert_eq!(
            tab_for_field(ConnectionKind::Telnet, FormField::KnownHostsPolicy),
            None
        );

        for field in FormField::ALL {
            assert!(
                ConnectionKind::ALL
                    .iter()
                    .any(|kind| fields_for_kind(*kind).contains(field)),
                "field {field:?} is not rendered by any connection type"
            );
            let has_input = FormField::INPUT_FIELDS.contains(field);
            assert_eq!(has_input, !field.is_choice(), "{field:?}");
        }
        let choice_count = FormField::ALL
            .iter()
            .filter(|field| field.is_choice())
            .count();
        assert_eq!(FormField::INPUT_FIELDS.len(), FormField::ALL.len() - choice_count);
    }

    #[test]
    fn validation_errors_locate_field_tab() {
        use ConnectionTab::*;

        let mut ssh = ConnectionForm::from_template(ConnectionKind::Ssh);
        ssh.name.clear();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::Name);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(General));

        let mut ssh = populated_form(ConnectionKind::Ssh);
        ssh.private_key.clear();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::PrivateKey);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(Auth));

        let mut ssh = populated_form(ConnectionKind::Ssh);
        ssh.password_secret = "plaintext".into();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::PasswordSecret);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(Auth));

        let mut ssh = populated_form(ConnectionKind::Ssh);
        ssh.known_hosts_policy = "insecure".into();
        let err = ssh.validate().unwrap_err();
        assert_eq!(err.field, FormField::KnownHostsPolicy);
        assert_eq!(tab_for_field(ssh.kind, err.field), Some(Security));

        let mut wsl = ConnectionForm::from_template(ConnectionKind::Wsl);
        wsl.env = "NOT_A_PAIR".into();
        let err = wsl.validate().unwrap_err();
        assert_eq!(err.field, FormField::Env);
        assert_eq!(tab_for_field(wsl.kind, err.field), Some(Environment));

        let mut serial = ConnectionForm::from_template(ConnectionKind::Serial);
        serial.baud_rate = "abc".into();
        let err = serial.validate().unwrap_err();
        assert_eq!(err.field, FormField::BaudRate);
        assert_eq!(tab_for_field(serial.kind, err.field), Some(SerialParams));

        let mut telnet = ConnectionForm::from_template(ConnectionKind::Telnet);
        telnet.encoding = "gbk".into();
        let err = telnet.validate().unwrap_err();
        assert_eq!(err.field, FormField::Encoding);
        assert_eq!(tab_for_field(telnet.kind, err.field), Some(Connection));
    }

    #[test]
    fn every_form_field_round_trips_through_field_text() {
        // Each retained FormField must map 1:1 to a ConnectionForm field, so
        // hidden-tab drafts and validation focus can never write the wrong slot.
        let mut form = ConnectionForm::from_template(ConnectionKind::Ssh);
        for (idx, field) in FormField::ALL.iter().enumerate() {
            let value = format!("v{idx}-{}", field.label_key());
            form.set_field_text(*field, value.clone());
            assert_eq!(form.field_text(*field), value, "{field:?} text mapping");
        }
    }

    #[test]
    fn retained_fields_roundtrip_per_kind_with_yaml_and_validation() {
        for kind in ConnectionKind::ALL {
            let form = populated_form(kind);
            form.validate()
                .unwrap_or_else(|e| panic!("{kind:?} form invalid: {e:?}"));
            let id = format!("rt-{}", kind.as_str());
            let yaml = form.to_yaml_new(&id);
            assert_schema_valid(&yaml, &format!("{id}.yaml"));
            let value: Value = serde_yaml::from_str(&yaml).unwrap();
            assert_eq!(value["name"], "Roundtrip");
            assert_eq!(value["icon"], "server");
            assert_eq!(value["icon_color"], "#A1B2C3");
            assert_eq!(value["tags"][0], "work");
            assert_eq!(value["tags"][1], "ops");

            let mut expected = form.clone();
            expected.id = id.clone();
            let parsed = ConnectionForm::from_yaml(kind, &yaml);
            assert_eq!(parsed, expected, "{kind:?} new-config roundtrip");
            assert_eq!(parsed.field_text(FormField::Id), id);

            // Edit path: applying the form to the generated template keeps it
            // comment-free and round-trips every retained field through from_yaml.
            let template = new_connection_template(&id, kind.as_str());
            let edited = form.apply_to_existing(&template);
            assert!(
                !edited.lines().any(|line| line.trim_start().starts_with('#')),
                "{kind:?} template must stay comment-free"
            );
            assert_schema_valid(&edited, &format!("{id}-edited.yaml"));
            let parsed_edit = ConnectionForm::from_yaml(kind, &edited);
            assert_eq!(parsed_edit, expected, "{kind:?} edit roundtrip");
            let edit_value: Value = serde_yaml::from_str(&edited).unwrap();
            let conn = &edit_value["connection"];

            match kind {
                ConnectionKind::Ssh => {
                    assert_eq!(conn["host"], "rt.example.com");
                    assert_eq!(conn["port"], 2200);
                    assert_eq!(conn["username"], "deploy");
                    assert_eq!(conn["auth"]["method"], "private_key");
                    assert_eq!(conn["auth"]["private_keys"][0], "~/.ssh/id_rsa_rt");
                    assert_eq!(conn["auth"]["passphrase_secret"], "secret://ssh/rt/passphrase");
                    assert_eq!(conn["auth"]["password_secret"], "secret://ssh/rt/password");
                    assert_eq!(conn["known_hosts"]["policy"], "strict");
                    assert_eq!(conn["known_hosts"]["path"], "~/.ssh/known_hosts_rt");
                }
                ConnectionKind::Local => {
                    assert_eq!(conn["shell"]["preset"], "pwsh");
                    assert_eq!(conn["shell"]["program"], "pwsh.exe");
                    assert_eq!(conn["shell"]["args"][0], "-NoLogo");
                    assert_eq!(conn["shell"]["args"][1], "-NoProfile");
                    assert_eq!(conn["cwd"], "~/projects");
                    assert_eq!(conn["env"]["EDITOR"], "nvim");
                    assert_eq!(conn["env"]["LANG"], "zh_CN.UTF-8");
                }
                ConnectionKind::Wsl => {
                    assert_eq!(conn["distro"], "Ubuntu-24.04");
                    assert_eq!(conn["username"], "dev");
                    assert_eq!(conn["shell"]["preset"], "bash");
                    assert_eq!(conn["shell"]["program"], "/bin/bash");
                    assert_eq!(conn["shell"]["args"][0], "-l");
                    assert_eq!(conn["cwd"], "~/wsl-projects");
                    assert_eq!(conn["env"]["EDITOR"], "vim");
                }
                ConnectionKind::Serial => {
                    assert_eq!(conn["device"], "COM7");
                    assert_eq!(conn["baud_rate"], 57600);
                    assert_eq!(conn["data_bits"], 7);
                    assert_eq!(conn["parity"], "even");
                    assert_eq!(conn["stop_bits"], "two");
                    assert_eq!(conn["flow_control"], "hardware");
                    assert_eq!(conn["encoding"], "utf-8");
                    assert_eq!(conn["line_ending"], "lf");
                }
                ConnectionKind::Telnet => {
                    assert_eq!(conn["host"], "10.0.0.9");
                    assert_eq!(conn["port"], 2323);
                    assert_eq!(conn["encoding"], "utf-8");
                }
            }
        }
    }

    #[test]
    fn unsupported_telnet_fields_are_never_written() {
        let mut form = populated_form(ConnectionKind::Telnet);
        form.username = "ignored".into();
        form.line_ending = "crlf".into();
        form.known_hosts_policy = "strict".into();
        form.validate().unwrap();
        let yaml = form.to_yaml_new("rt-telnet");
        let value: Value = serde_yaml::from_str(&yaml).unwrap();
        let conn = &value["connection"];
        assert!(conn.get("username").is_none());
        assert!(conn.get("line_ending").is_none());
        assert!(conn.get("known_hosts").is_none());
        let parsed = ConnectionForm::from_yaml(ConnectionKind::Telnet, &yaml);
        assert!(parsed.username.is_empty());
        assert_eq!(parsed.line_ending, "auto");
        assert_eq!(parsed.known_hosts_policy, "accept-new");
    }

    #[test]
    fn clearing_optional_fields_removes_keys_for_every_kind() {
        // SSH: cleared optional fields are removed, required host stays.
        let yaml = populated_form(ConnectionKind::Ssh).to_yaml_new("rt-ssh");
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Ssh, &yaml);
        form.host = "other.example.com".into();
        form.port.clear();
        form.username.clear();
        form.auth_method = "agent".into();
        form.private_key.clear();
        form.passphrase_secret.clear();
        form.password_secret.clear();
        form.known_hosts_path.clear();
        form.tags.clear();
        form.icon.clear();
        form.icon_color.clear();
        let out = form.apply_to_existing(&yaml);
        assert_schema_valid(&out, "rt-ssh-cleared.yaml");
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["host"], "other.example.com");
        assert!(value["connection"].get("port").is_none());
        assert!(value["connection"].get("username").is_none());
        assert!(value["connection"]["auth"].get("private_key").is_none());
        assert!(value["connection"]["auth"].get("passphrase_secret").is_none());
        assert!(value["connection"]["auth"].get("password_secret").is_none());
        assert!(value["connection"]["known_hosts"].get("path").is_none());
        assert!(value.get("tags").is_none());
        assert!(value.get("icon").is_none());
        assert!(value.get("icon_color").is_none());

        // Serial: cleared framing keys are removed; empty baud falls back to 115200.
        let yaml = populated_form(ConnectionKind::Serial).to_yaml_new("rt-serial");
        let mut form = ConnectionForm::from_yaml(ConnectionKind::Serial, &yaml);
        form.baud_rate.clear();
        form.data_bits.clear();
        form.parity.clear();
        form.stop_bits.clear();
        form.flow_control.clear();
        form.encoding.clear();
        form.line_ending.clear();
        let out = form.apply_to_existing(&yaml);
        assert_schema_valid(&out, "rt-serial-cleared.yaml");
        let value: Value = serde_yaml::from_str(&out).unwrap();
        assert_eq!(value["connection"]["baud_rate"], 115200);
        for key in ["data_bits", "parity", "stop_bits", "flow_control", "encoding", "line_ending"] {
            assert!(value["connection"].get(key).is_none(), "{key} removed");
        }

        // Local/WSL: clearing args/env/cwd/program removes keys, preset remains.
        for kind in [ConnectionKind::Local, ConnectionKind::Wsl] {
            let id = format!("rt-{}", kind.as_str());
            let yaml = populated_form(kind).to_yaml_new(&id);
            let mut form = ConnectionForm::from_yaml(kind, &yaml);
            form.shell_args.clear();
            form.cwd.clear();
            form.env.clear();
            form.shell_program.clear();
            form.shell_preset = "auto".into();
            let out = form.apply_to_existing(&yaml);
            assert_schema_valid(&out, &format!("{id}-cleared.yaml"));
            let value: Value = serde_yaml::from_str(&out).unwrap();
            assert_eq!(value["connection"]["shell"]["preset"], "auto");
            assert!(value["connection"]["shell"].get("program").is_none());
            assert!(value["connection"]["shell"].get("args").is_none());
            assert!(value["connection"].get("cwd").is_none());
            assert!(value["connection"].get("env").is_none());
        }
    }

    #[test]
    fn parser_helpers_handle_tags_args_and_env() {
        assert_eq!(parse_tags(" work, linux,，work "), vec!["work", "linux"]);
        assert_eq!(parse_args_lines(" -NoLogo\n\n -NoProfile \n"), vec!["-NoLogo", "-NoProfile"]);
        assert_eq!(
            parse_env_lines("EDITOR=nvim\n# comment\nPATH=C:\\Windows;=x").unwrap(),
            vec![
                ("EDITOR".to_string(), "nvim".to_string()),
                ("PATH".to_string(), "C:\\Windows;=x".to_string())
            ]
        );
        assert!(parse_env_lines("NO_EQUALS").is_err());
        assert!(parse_env_lines("=value").is_err());
        assert!(is_valid_secret_ref("secret://ssh/dev/password"));
        assert!(!is_valid_secret_ref("secret://ssh/dev"));
        assert!(!is_valid_secret_ref("hunter2"));
        assert!(is_valid_hex_color("#A1B2C3"));
        assert!(is_valid_hex_color("#A1B2C380"));
        assert!(!is_valid_hex_color("A1B2C3"));
    }

    #[test]
    fn legacy_connection_types_and_scalar_shell_are_rejected() {
        assert_eq!(ConnectionKind::from_connection_type("local"), Some(ConnectionKind::Local));
        assert_eq!(ConnectionKind::from_connection_type("ssh"), Some(ConnectionKind::Ssh));
        assert_eq!(ConnectionKind::from_connection_type("powershell"), None);
        assert_eq!(ConnectionKind::from_connection_type("pwsh"), None);
        // Scalar `connection.shell: bash` is not parsed as a shell preset.
        let yaml = "schema_version: 1\nid: sh\nkind: terminal\nconnection:\n  type: local\n  shell: bash\n";
        let form = ConnectionForm::from_yaml(ConnectionKind::Local, yaml);
        assert_eq!(form.shell_preset, "auto");
        assert!(form.shell_program.is_empty());
    }
}
