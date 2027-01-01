    use super::*;
    use crate::util::parse_args;
    use std::collections::BTreeMap;

    #[test]
    fn tool_router_exposes_all_34_tools_with_strict_schemas() {
        let router = McpServer::tool_router();
        let tools = router.list_all();
        let names: Vec<&str> = tools.iter().map(|t| t.name.as_ref()).collect();
        for expected in [
            "terminal_status",
            "profile_list",
            "profile_show",
            "profile_validate",
            "profile_save",
            "session_open",
            "session_list",
            "session_focus",
            "session_reconnect",
            "session_logging",
            "session_close",
            "session_input",
            "session_resize",
            "session_snapshot",
            "session_wait",
            "session_read",
            "session_history",
            "session_stats",
            "log_list",
            "log_read",
            "log_search",
            "command_run",
            "sftp_open", "sftp_close", "sftp_list", "sftp_mkdir", "sftp_rename",
            "sftp_delete", "sftp_upload", "sftp_download", "sftp_transfers", "sftp_cancel",
            "scp_upload", "scp_download",
        ] {
            assert!(names.contains(&expected), "missing tool {expected}: {names:?}");
        }
        assert_eq!(names.len(), 34, "only the 34 catalog tools may be exposed: {names:?}");

        let tool = |name: &str| {
            tools
                .iter()
                .find(|t| t.name == name)
                .unwrap_or_else(|| panic!("tool {name} missing"))
        };
        for name in ["terminal_status", "profile_list", "session_list"] {
            let schema = &tool(name).input_schema;
            assert_eq!(schema.get("type").unwrap(), "object");
            assert_eq!(schema.get("properties").unwrap(), &json!({}));
        }
        fn required(schema: &JsonObject) -> Vec<String> {
            schema
                .get("required")
                .and_then(|r| r.as_array())
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        }
        // profile_* params come from the shared core-client structs.
        let show = &tool("profile_show").input_schema;
        assert_eq!(required(show), vec!["id"]);
        assert_eq!(show["properties"]["id"]["type"], "string");
        let save = &tool("profile_save").input_schema;
        assert_eq!(required(save), vec!["id", "expected_revision", "content"]);
        let open = &tool("session_open").input_schema;
        assert_eq!(required(open), vec!["profile_id"]);
        assert!(open["properties"].get("background").is_some());

        // session_* tools keep session_id optional so --profile default works.
        let wait = &tool("session_wait").input_schema;
        assert_eq!(required(wait), vec!["text"]);
        assert!(wait["properties"].get("session_id").is_some());
        let input = &tool("session_input").input_schema;
        assert!(required(input).is_empty());
        for field in ["session_id", "data", "base64", "target", "background"] {
            assert!(
                input["properties"].get(field).is_some(),
                "session_input schema missing {field}"
            );
        }
        let close = &tool("session_close").input_schema;
        assert!(required(close).is_empty());
        assert!(close["properties"].get("background").is_some());
        let focus = &tool("session_focus").input_schema;
        assert!(required(focus).is_empty());
        assert!(focus["properties"].get("session_id").is_some());
        let reconnect = &tool("session_reconnect").input_schema;
        assert!(required(reconnect).is_empty());
        assert!(reconnect["properties"].get("session_id").is_some());
        let logging = &tool("session_logging").input_schema;
        assert!(required(logging).is_empty());
        assert!(logging["properties"].get("session_id").is_some());
        assert!(logging["properties"].get("enabled").is_some());
        let snapshot = &tool("session_snapshot").input_schema;
        assert!(required(snapshot).is_empty());

        let run = &tool("command_run").input_schema;
        assert_eq!(required(run), vec!["profile_id", "command_id"]);
        assert!(run["properties"].get("background").is_some());

        let sftp_open = &tool("sftp_open").input_schema;
        assert_eq!(required(sftp_open), Vec::<String>::new());
        assert!(sftp_open["properties"].get("session_id").is_some());
        let sftp_upload = &tool("sftp_upload").input_schema;
        assert_eq!(required(sftp_upload), vec!["local_paths", "remote_dir"]);
        assert!(sftp_upload["properties"].get("overwrite").is_some());
        let scp_upload = &tool("scp_upload").input_schema;
        assert_eq!(required(scp_upload), vec!["local_paths", "remote_target"]);
        assert!(scp_upload["properties"].get("recursive").is_some());
        assert!(scp_upload["properties"].get("preserve_times").is_some());
        let scp_download = &tool("scp_download").input_schema;
        assert_eq!(required(scp_download), vec!["remote_paths", "local_target"]);
    }

    #[test]
    fn session_param_structs_parse_strictly() {
        let mut args = JsonObject::new();
        args.insert("session_id".into(), json!("s1"));
        let parsed: SessionSnapshotParams = parse_args(args).unwrap();
        assert_eq!(parsed.session_id.as_deref(), Some("s1"));

        let mut missing = JsonObject::new();
        missing.insert("text".into(), json!("READY"));
        let parsed: SessionWaitParams = parse_args(missing).unwrap();
        assert!(parsed.session_id.is_none());
        assert_eq!(parsed.text, "READY");

        let mut unknown = JsonObject::new();
        unknown.insert("text".into(), json!("READY"));
        unknown.insert("bogus".into(), json!(1));
        assert_eq!(
            parse_args::<SessionWaitParams>(unknown).unwrap_err().code,
            "invalid_argument"
        );
    }

    #[test]
    fn command_run_params_accept_canonical_fields() {
        let mut args = JsonObject::new();
        args.insert("profile_id".into(), json!("p"));
        args.insert("command_id".into(), json!("c"));
        args.insert("args".into(), json!({"name": "world"}));
        let parsed: rabby_core_client::CommandRunParams = parse_args(args).unwrap();
        assert_eq!(parsed.args.unwrap_or_default().get("name").map(String::as_str), Some("world"));
        let _ = BTreeMap::<String, String>::new();
    }

    #[test]
    fn server_context_background_default_is_inherited_by_tools() {
        let ctx = ServerContext::new("sock", TransportMode::Stdio);
        assert!(!ctx.effective_background(false));
        assert!(ctx.effective_background(true));
        let ctx = ctx.with_background(true);
        assert!(ctx.effective_background(false));
        assert!(ctx.effective_background(true));
    }

    #[test]
    fn server_context_records_and_forgets_sessions() {
        let ctx = ServerContext::new("sock", TransportMode::Stdio);
        assert_eq!(ctx.default_session(), None);
        assert!(!ctx.close_on_exit());
        ctx.note_session_opened("s1");
        ctx.note_session_opened("s1");
        ctx.note_session_opened("s2");
        assert_eq!(ctx.opened_sessions(), vec!["s1".to_string(), "s2".to_string()]);
        ctx.set_default_session("s2");
        ctx.forget_session("s2");
        assert_eq!(ctx.opened_sessions(), vec!["s1".to_string()]);
        assert_eq!(ctx.default_session(), None);
    }

    #[tokio::test]
    async fn resolve_session_id_prefers_param_then_default() {
        let ctx = Arc::new(ServerContext::new("sock", TransportMode::Stdio));
        let server = McpServer::from_context(Arc::clone(&ctx));
        // Explicit ids and the local default never touch Core.
        ctx.set_default_session("default-1");
        assert_eq!(server.resolve_session_id(None).await.unwrap(), "default-1");
        assert_eq!(server.resolve_session_id(Some("  ")).await.unwrap(), "default-1");
        assert_eq!(server.resolve_session_id(Some("explicit")).await.unwrap(), "explicit");
        // No default -> query Core focus; a missing Core surfaces as
        // core_unavailable (never launches Core).
        ctx.clear_default_session();
        let err = server.resolve_session_id(None).await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
    }

    #[tokio::test]
    async fn authorize_reports_core_unavailable_without_launching_core() {
        // Nonexistent socket: no Core process may be spawned; error is
        // structured core_unavailable (not core_not_found).
        let socket = format!(
            "pt-mcp-cc-missing-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        );
        let server = McpServer::new(socket.clone());
        let err = server.authorize("session_list").await.unwrap_err();
        assert_eq!(err.code, "core_unavailable");
        assert!(err.message.contains(&socket));
    }

    #[tokio::test]
    async fn cancellable_stops_pending_wait_and_reports_cancelled() {
        let ct = tokio_util::sync::CancellationToken::new();
        let cancel = ct.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(30)).await;
            cancel.cancel();
        });
        let started = std::time::Instant::now();
        let err = cancellable(&ct, async {
            std::future::pending::<Result<Value, ToolError>>().await
        })
        .await
        .unwrap_err();
        assert_eq!(err.code, "cancelled");
        assert!(started.elapsed() < std::time::Duration::from_secs(1));
        // A completed future is unaffected.
        let ok = cancellable(&tokio_util::sync::CancellationToken::new(), async {
            Ok::<_, ToolError>(Value::from(7))
        })
        .await
        .unwrap();
        assert_eq!(ok, Value::from(7));
    }
