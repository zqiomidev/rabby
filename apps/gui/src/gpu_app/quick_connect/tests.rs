//! Unit tests for the quick-connect pure logic.

use std::collections::HashSet;

    use super::*;
    use rabby_profile::{validate_text, Format, SemanticContext};

    fn parse(query: &str) -> Option<QuickConnect> {
        parse_quick_connect_with_default_user(query, None, "dev")
    }

    fn parse_kind(query: &str, kind: QuickKind) -> Option<QuickConnect> {
        parse_quick_connect_with_default_user(query, Some(kind), "dev")
    }

    fn assert_valid(profile_id: &str, yaml: &str) {
        assert!(
            crate::profile_templates::validate_profile_id(profile_id),
            "invalid id {profile_id}"
        );
        let report = validate_text(
            yaml,
            Format::Yaml,
            &format!("{profile_id}.yaml"),
            &SemanticContext::default(),
        );
        let errors: Vec<_> = report
            .diagnostics
            .iter()
            .filter(|d| d.severity == "error")
            .collect();
        assert!(errors.is_empty(), "YAML diagnostics: {errors:?}\n{yaml}");
        assert!(report.profile.is_some(), "profile failed to parse:\n{yaml}");
    }

    #[test]
    fn parses_ssh_queries_and_ipv6() {
        let q = parse("ssh deploy@example.com:2222").unwrap();
        assert_eq!(q.kind, QuickKind::Ssh);
        assert_eq!(q.host.as_deref(), Some("example.com"));
        assert_eq!(q.port, Some(2222));
        assert_eq!(q.user.as_deref(), Some("deploy"));
        assert_eq!(q.display_name(), "deploy@example.com:2222");
        assert_eq!(q.base_id(), "ssh-deploy-example-com");

        let bare = parse("deploy@example.com").unwrap();
        assert_eq!(bare.port, Some(22));
        assert_eq!(bare.user.as_deref(), Some("deploy"));
        assert_eq!(bare.display_name(), "deploy@example.com");

        // No user falls back to the local OS user (`root` when unknown).
        let no_user = parse("example.com").unwrap();
        assert_eq!(no_user.kind, QuickKind::Ssh);
        assert_eq!(no_user.user.as_deref(), Some("dev"));
        assert_eq!(no_user.port, Some(22));

        let ipv6 = parse("[2001:db8::1]:2200").unwrap();
        assert_eq!(ipv6.host.as_deref(), Some("2001:db8::1"));
        assert_eq!(ipv6.port, Some(2200));
        assert_eq!(ipv6.display_name(), "dev@[2001:db8::1]:2200");

        let ipv6_no_port = parse("[::1]").unwrap();
        assert_eq!(ipv6_no_port.host.as_deref(), Some("::1"));
        assert_eq!(ipv6_no_port.port, Some(22));

        let raw_ipv6 = parse("fe80::1").unwrap();
        assert_eq!(raw_ipv6.host.as_deref(), Some("fe80::1"));
        assert_eq!(raw_ipv6.port, Some(22));

        for bad in [
            "",
            "ssh ",
            "ssh user@",
            "user@host:0",
            "host:abc",
            "host:99999",
            "host:",
            "[::1]x",
            "-badhost",
            "a b",
            "[::1]:",
        ] {
            assert!(parse(bad).is_none(), "expected invalid: {bad:?}");
        }
        // Forced provider ignores a foreign prefix and rejects mismatched syntax.
        assert!(parse_kind("ssh a@b:22", QuickKind::Ssh).is_some());
        assert!(parse_kind("serial COM3@9600", QuickKind::Ssh).is_none());
    }

    #[test]
    fn parses_telnet_and_serial_queries() {
        let telnet = parse("telnet admin@switch.local:2323").unwrap();
        assert_eq!(telnet.kind, QuickKind::Telnet);
        assert_eq!(telnet.host.as_deref(), Some("switch.local"));
        assert_eq!(telnet.port, Some(2323));
        assert_eq!(telnet.display_name(), "switch.local:2323");
        assert_eq!(telnet.base_id(), "telnet-switch-local");
        let telnet_default = parse("telnet 127.0.0.1").unwrap();
        assert_eq!(telnet_default.port, Some(23));
        assert_eq!(telnet_default.display_name(), "127.0.0.1");
        assert!(parse("telnet").is_none());

        let serial = parse("COM3@115200").unwrap();
        assert_eq!(serial.kind, QuickKind::Serial);
        assert_eq!(serial.device.as_deref(), Some("COM3"));
        assert_eq!(serial.baud_rate, Some(115_200));
        assert_eq!(serial.base_id(), "serial-com3");

        let colon = parse("com3:9600").unwrap();
        assert_eq!(colon.device.as_deref(), Some("COM3"));
        assert_eq!(colon.baud_rate, Some(9600));

        let prefixed = parse("serial COM3@9600").unwrap();
        assert_eq!(prefixed.device.as_deref(), Some("COM3"));
        assert_eq!(prefixed.baud_rate, Some(9600));

        let bare = parse("COM3").unwrap();
        assert_eq!(bare.kind, QuickKind::Serial);
        assert_eq!(bare.device.as_deref(), Some("COM3"));
        assert_eq!(bare.baud_rate, None);
        assert_eq!(bare.display_name(), "COM3");

        let unix = parse("/dev/ttyUSB0@9600").unwrap();
        assert_eq!(unix.kind, QuickKind::Serial);
        assert_eq!(unix.device.as_deref(), Some("/dev/ttyUSB0"));
        assert_eq!(unix.baud_rate, Some(9600));
        assert_eq!(unix.base_id(), "serial-dev-ttyusb0");

        for bad in ["COM3@", "COM3@abc", "COM3:0", "serial ", "COM3 9600"] {
            assert!(parse(bad).is_none(), "expected invalid serial: {bad:?}");
        }
        assert_eq!(default_quick_kind("COM4"), QuickKind::Serial);
        assert_eq!(default_quick_kind("user@host"), QuickKind::Ssh);
        assert_eq!(default_quick_kind("telnet host"), QuickKind::Telnet);
        assert_eq!(
            parse_quick_connect_as("COM3", QuickKind::Serial)
                .unwrap()
                .baud_rate,
            None
        );
    }

    #[test]
    fn builds_valid_profile_yaml_for_every_kind() {
        let ssh = parse("ssh deploy@example.com:2222").unwrap();
        let ssh_yaml = build_profile_yaml(&ssh, "ssh-deploy-example-com");
        assert_valid("ssh-deploy-example-com", &ssh_yaml);
        assert!(ssh_yaml.contains("method: password"));
        assert!(ssh_yaml.contains("secret://ssh/ssh-deploy-example-com/password"));
        assert!(ssh_yaml.contains("host: \"example.com\""));
        assert!(ssh_yaml.contains("port: 2222"));
        assert!(ssh_yaml.contains("username: \"deploy\""));

        let telnet = parse("telnet switch.local:2323").unwrap();
        let telnet_yaml = build_profile_yaml(&telnet, "telnet-switch-local");
        assert_valid("telnet-switch-local", &telnet_yaml);
        assert!(telnet_yaml.contains("type: telnet"));
        assert!(telnet_yaml.contains("host: \"switch.local\""));
        assert!(telnet_yaml.contains("port: 2323"));
        assert!(telnet_yaml.contains("input_mode: readline"));
        assert!(telnet_yaml.contains("output_newlines: crlf"));

        let serial = parse("COM3@9600").unwrap();
        let serial_yaml = build_profile_yaml(&serial, "serial-com3");
        assert_valid("serial-com3", &serial_yaml);
        assert!(serial_yaml.contains("type: serial"));
        assert!(serial_yaml.contains("device: \"COM3\""));
        assert!(serial_yaml.contains("baud_rate: 9600"));
        assert!(!serial_yaml.contains("line_ending"));

        // Parsing the generated YAML round-trips connection metadata.
        let conn = parse_profile_connection(&ssh_yaml);
        assert_eq!(conn.kind, Some(QuickKind::Ssh));
        assert_eq!(conn.host.as_deref(), Some("example.com"));
        assert_eq!(conn.port, Some(2222));
        assert_eq!(conn.user.as_deref(), Some("deploy"));
        assert_eq!(conn.auth_method.as_deref(), Some("password"));
        assert_eq!(
            conn.password_secret.as_deref(),
            Some("secret://ssh/ssh-deploy-example-com/password")
        );
    }

    #[test]
    fn patches_auto_serial_yaml_preserving_comments() {
        let auto = "# auto header comment\nschema_version: 1\nid: auto-serial-com3\nkind: terminal\nname: USB-SERIAL CH340 (COM3)\nicon: \"serial\"\nconnection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n  data_bits: 8\n# keep this comment\nterminal:\n  encoding: utf-8\n";
        let patched = patch_serial_baud_and_id(auto, "serial-com3", 9600);
        assert!(patched.contains("# auto header comment"));
        assert!(patched.contains("# keep this comment"));
        assert!(patched.contains("id: \"serial-com3\""));
        assert!(patched.contains("  baud_rate: 9600"));
        assert!(patched.contains("  device: COM3"));
        assert!(!patched.contains("baud_rate: 115200"));
        assert_valid("serial-com3", &patched);
        let conn = parse_profile_connection(&patched);
        assert_eq!(conn.device.as_deref(), Some("COM3"));
        assert_eq!(conn.baud_rate, Some(9600));

        let no_baud =
            "schema_version: 1\nid: auto-serial-com4\nkind: terminal\nconnection:\n  type: serial\n  device: COM4\n";
        let inserted = patch_serial_baud_and_id(no_baud, "serial-com4", 57600);
        assert!(inserted.contains("  baud_rate: 57600"));
        assert_valid("serial-com4", &inserted);

        let draft = ProfileDraft::SerialFromAuto {
            base_content: auto.to_string(),
            device: "COM3".to_string(),
            name: "USB-SERIAL CH340 (COM3)".to_string(),
            baud_rate: 9600,
        };
        assert_eq!(draft.base_id(), "serial-com3");
        let yaml = draft.yaml_for_id("serial-com3-2");
        assert!(yaml.contains("id: \"serial-com3-2\""));
        assert_valid("serial-com3-2", &yaml);
    }

    #[test]
    fn generates_safe_unique_ids() {
        assert_eq!(slug("Dev@Example.COM"), "dev-example-com");
        assert_eq!(slug("100%"), "100");
        assert_eq!(slug("中文"), "conn");
        assert_eq!(parse("ssh a@b.c").unwrap().base_id(), "ssh-a-b-c");
        let base = parse("ssh b.c").unwrap().base_id();
        assert_eq!(base, "ssh-dev-b-c");
        let mut existing = HashSet::new();
        existing.insert(base.clone());
        existing.insert(format!("{base}-2"));
        assert_eq!(unique_profile_id(&base, &existing), format!("{base}-3"));
        assert_eq!(next_suffixed_id(&base, &existing, 3), format!("{base}-3"));
        // Long hosts are truncated to stay within Core's 128-char id limit.
        let long_host = format!("{}.example.com", "a".repeat(180));
        let long = parse(&format!("user@{long_host}")).unwrap();
        let id = long.base_id();
        assert!(id.len() <= 100, "{}", id.len());
        assert_valid(&id, &build_profile_yaml(&long, &id));
    }

    #[test]
    fn round_trips_connections_to_quick_strings() {
        let conn = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  port: 2222\n  username: dev\n",
        );
        assert_eq!(quick_connect_string(&conn).as_deref(), Some("dev@example.com:2222"));
        let root = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  username: root\n",
        );
        assert_eq!(quick_connect_string(&root).as_deref(), Some("example.com"));
        let ipv6 = parse_profile_connection(
            "connection:\n  type: ssh\n  host: \"2001:db8::1\"\n  port: 2200\n  username: root\n",
        );
        assert_eq!(quick_connect_string(&ipv6).as_deref(), Some("[2001:db8::1]:2200"));
        let telnet = parse_profile_connection(
            "connection:\n  type: telnet\n  host: switch.local\n  port: 23\n",
        );
        assert_eq!(quick_connect_string(&telnet).as_deref(), Some("switch.local"));
        let serial_default = parse_profile_connection(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n",
        );
        assert_eq!(quick_connect_string(&serial_default).as_deref(), Some("COM3"));
        let serial_custom = parse_profile_connection(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 9600\n",
        );
        assert_eq!(quick_connect_string(&serial_custom).as_deref(), Some("COM3@9600"));
        let local = parse_profile_connection("connection:\n  type: local\n");
        assert_eq!(quick_connect_string(&local), None);
    }

    #[test]
    fn matches_existing_profiles_for_reuse() {
        let ssh = parse("ssh dev@example.com:2222").unwrap();
        let conn = parse_profile_connection(
            "connection:\n  type: ssh\n  host: EXAMPLE.com\n  port: 2222\n  username: dev\n",
        );
        assert!(matches_quick(&conn, &ssh));
        let other_user = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  port: 2222\n  username: root\n",
        );
        assert!(!matches_quick(&other_user, &ssh));
        let other_port = parse("dev@example.com").unwrap();
        assert!(!matches_quick(&conn, &other_port));

        let serial = parse("COM3@9600").unwrap();
        let serial_conn = parse_profile_connection(
            "connection:\n  type: serial\n  device: com3\n  baud_rate: 9600\n",
        );
        assert!(matches_quick(&serial_conn, &serial));
        let other_baud = parse("COM3@115200").unwrap();
        assert!(!matches_quick(&serial_conn, &other_baud));

        let telnet = parse("telnet host:23").unwrap();
        let telnet_conn =
            parse_profile_connection("connection:\n  type: telnet\n  host: host\n");
        assert!(matches_quick(&telnet_conn, &telnet));
    }

    #[test]
    fn password_prompt_decisions_and_secret_ref_extraction() {
        let conn = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  username: dev\n  auth:\n    method: password\n    password_secret: secret://ssh/dev-example/password\n",
        );
        let missing = "cannot resolve SSH secret 'secret://ssh/dev-example/password': secret 'secret://ssh/dev-example/password' not found in OS keychain";
        let info = password_prompt_for_error(&conn, "fallback", "ssh_secret_error", missing)
            .expect("missing password prompts");
        assert_eq!(info.secret_ref, "secret://ssh/dev-example/password");
        assert_eq!(info.user, "dev");
        assert_eq!(info.host, "example.com");
        assert!(!info.wrong_password);

        let wrong = "SSH authentication failed for dev@example.com:22 (password): server rejected the credentials";
        let info = password_prompt_for_error(&conn, "fallback", "ssh_auth_failed", wrong)
            .expect("wrong password re-prompts");
        assert!(info.wrong_password);

        // Jump-host secret errors do not prompt for the target profile's password.
        let jump = "cannot resolve SSH secret 'secret://ssh/bastion/password (jump host 'bastion')': not found";
        assert!(password_prompt_for_error(&conn, "fallback", "ssh_secret_error", jump).is_none());

        // Agent / private-key auth never prompts for an SSH password.
        let agent = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  auth:\n    method: agent\n",
        );
        assert!(password_prompt_for_error(&agent, "fallback", "ssh_secret_error", missing).is_none());
        assert!(password_prompt_for_error(&agent, "fallback", "ssh_auth_failed", wrong).is_none());
        let key = parse_profile_connection(
            "connection:\n  type: ssh\n  host: example.com\n  auth:\n    method: private_key\n    passphrase_secret: secret://ssh/key/passphrase\n",
        );
        assert!(password_prompt_for_error(&key, "fallback", "ssh_secret_error", missing).is_none());

        // Other error codes and non-SSH connections never prompt.
        assert!(
            password_prompt_for_error(&conn, "fallback", "ssh_connect_failed", "refused").is_none()
        );
        let serial = parse_profile_connection(
            "connection:\n  type: serial\n  device: COM3\n  baud_rate: 115200\n",
        );
        assert!(
            password_prompt_for_error(&serial, "fallback", "ssh_secret_error", missing).is_none()
        );

        assert_eq!(
            extract_secret_ref("prefix 'secret://ssh/a/b' suffix").as_deref(),
            Some("secret://ssh/a/b")
        );
        assert_eq!(extract_secret_ref("no secret here"), None);
    }
