use super::super::*;
use serde_yaml::Value;

    #[test]
    fn patch_plugin_enabled_preserves_comments_and_other_entries() {
        let base = "schema_version: 1\nid: global\nkind: global\n# keep global comment\nplugins:\n  entries:\n    com.example.wasm:\n      # keep wasm comment\n      enabled: true # keep inline\n      operations: []\n    com.example.ext:\n      enabled: true\n      operations: []\n";
        let disabled = patch_plugin_enabled(base, "com.example.wasm", false);
        assert!(disabled.contains("# keep global comment"), "{disabled}");
        assert!(disabled.contains("# keep wasm comment"), "{disabled}");
        assert!(disabled.contains("enabled: false # keep inline"), "{disabled}");
        let parsed: Value = serde_yaml::from_str(&disabled).unwrap();
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.wasm"]["enabled"].as_bool(),
            Some(false)
        );
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.ext"]["enabled"].as_bool(),
            Some(true)
        );

        // Missing section/entry is created without touching other content.
        let created = patch_plugin_enabled(
            "schema_version: 1\nid: global\n# trailing\n",
            "com.example.wasm2",
            false,
        );
        assert!(created.contains("# trailing"), "{created}");
        let parsed: Value = serde_yaml::from_str(&created).unwrap();
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.wasm2"]["enabled"].as_bool(),
            Some(false)
        );
    }

    #[test]
    fn wasm_defaults_parse_patch_and_memory_conversion() {
        assert_eq!(parse_wasm_defaults(": not yaml : ["), WasmDefaults::default());
        assert_eq!(parse_wasm_defaults(""), WasmDefaults::default());

        let parsed = parse_wasm_defaults(
            "plugins:\n  wasm:\n    timeout_ms: 2500\n    max_memory_bytes: 33554432\n    max_fuel: 12345678\n",
        );
        assert_eq!(parsed.timeout_ms, 2500);
        assert_eq!(parsed.max_memory_bytes, 32 * 1024 * 1024);
        assert_eq!(parsed.max_fuel, 12_345_678);

        // Out-of-range or malformed values keep built-in defaults.
        let invalid = parse_wasm_defaults(
            "plugins:\n  wasm:\n    timeout_ms: 5\n    max_memory_bytes: 1\n    max_fuel: nope\n",
        );
        assert_eq!(invalid, WasmDefaults::default());

        assert_eq!(parse_wasm_memory_mib("16"), Some(16 * 1024 * 1024));
        assert_eq!(parse_wasm_memory_mib("1.5"), Some(1572864));
        assert_eq!(parse_wasm_memory_mib(" 64 "), Some(64 * 1024 * 1024));
        assert_eq!(parse_wasm_memory_mib("0"), None);
        assert_eq!(parse_wasm_memory_mib("65"), None);
        assert_eq!(parse_wasm_memory_mib("abc"), None);
        assert_eq!(format_wasm_memory_mib(16 * 1024 * 1024), "16");
        assert_eq!(format_wasm_memory_mib(1572864), "1.5");

        let base = "schema_version: 1\nid: global\nkind: global\n# keep global comment\nplugins:\n  # keep plugins comment\n  entries:\n    com.example.wasm:\n      # keep entry comment\n      enabled: true\n";
        let patched = patch_wasm_default_max_memory_bytes(base, 32 * 1024 * 1024);
        let patched = patch_wasm_default_max_fuel(&patched, 250_000_000);
        let patched = patch_wasm_default_timeout_ms(&patched, 2500);
        assert!(patched.contains("# keep global comment"), "{patched}");
        assert!(patched.contains("# keep plugins comment"), "{patched}");
        assert!(patched.contains("# keep entry comment"), "{patched}");
        let parsed: Value = serde_yaml::from_str(&patched).unwrap();
        assert_eq!(
            parsed["plugins"]["wasm"]["max_memory_bytes"].as_u64(),
            Some(32 * 1024 * 1024)
        );
        assert_eq!(parsed["plugins"]["wasm"]["max_fuel"].as_u64(), Some(250_000_000));
        assert_eq!(parsed["plugins"]["wasm"]["timeout_ms"].as_u64(), Some(2500));
        assert_eq!(
            parsed["plugins"]["entries"]["com.example.wasm"]["enabled"].as_bool(),
            Some(true)
        );
        let resolved = parse_wasm_defaults(&patched);
        assert_eq!(resolved.timeout_ms, 2500);
        assert_eq!(resolved.max_memory_bytes, 32 * 1024 * 1024);
        assert_eq!(resolved.max_fuel, 250_000_000);

        // Missing plugins section is created at the end without losing comments.
        let created = patch_wasm_default_timeout_ms(
            "schema_version: 1\nid: global\n# trailing\n",
            1200,
        );
        assert!(created.contains("# trailing"), "{created}");
        let parsed: Value = serde_yaml::from_str(&created).unwrap();
        assert_eq!(parsed["plugins"]["wasm"]["timeout_ms"].as_u64(), Some(1200));
    }

