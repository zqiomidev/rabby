use super::harness::HeadlessConnectionsEnv;
use gpui_kit::AppContext as _;
use gpui_kit::test::TestWindowExt as _;
use gpui_kit::TestAppContext;

#[gpui_kit::test]
fn connections_page_opens_and_creates_ssh_profile(cx: &mut TestAppContext) {
    let mut env = HeadlessConnectionsEnv::new(cx);
    env.open_settings_connections(cx);

    let new_btn = env.find(cx, "connections-new");
    assert!(new_btn.visible(), "connections-new should be visible");
    assert!(new_btn.bounds().size.width > gpui_kit::px(0.));
    assert!(
        env.try_find(cx, "connections-filter-box").is_some(),
        "filter box should be rendered"
    );

    env.click(cx, "connections-new");
    assert!(
        env.exists(cx, "connections-new-profile"),
        "new menu should open with 新配置"
    );
    env.click(cx, "connections-new-profile");
    assert!(
        env.exists(cx, "connections-picker-row-0"),
        "picker overlay should open with template rows"
    );
    env.click(cx, "connections-picker-row-0");
    assert!(
        env.exists(cx, "cu-input:modal.host"),
        "new SSH modal should open with General fields"
    );
    assert!(env.exists(cx, "connection-modal-save"));

    env.click_and_type(cx, "cu-input:modal.name", "E2E SSH UI");
    env.click_and_type(cx, "cu-input:modal.host", "10.9.8.7");
    env.click_and_type(cx, "cu-input:modal.port", "2222");
    env.click_and_type(cx, "cu-input:modal.username", "deploy");
    env.click(cx, "connection-modal-save");

    env.wait_element(cx, "connection-modal-save", false, 8000, "SSH modal saved and closed");
    let id = env.wait_profile(cx, "SSH profile E2E SSH UI", |content| {
        content.contains("name: E2E SSH UI")
    });
    let content = env.profile_content(&id).expect("profile content");
    assert!(content.contains("host: 10.9.8.7"), "{content}");
    assert!(content.contains("port: 2222"), "{content}");
    assert!(content.contains("username: deploy"), "{content}");
    assert!(
        env.profile_ids().contains(&id),
        "created profile should appear in list"
    );
    // Re-enter after save: modal closes; list shows the new row after Core refresh.
    env.wait_element(cx, &format!("conn-row-{id}"), true, 5000, "new row rendered in list");
}

#[gpui_kit::test]
fn probe_a11y_author_id(cx: &mut TestAppContext) {
    let mut env = HeadlessConnectionsEnv::new(cx);
    env.open_settings_connections(cx);
    let json = cx
        .update_window(env.window, |_, window, cx| {
            window.render_frame(cx);
            window.debug_a11y_tree_json()
        })
        .unwrap();
    match json {
        Some(text) => {
            eprintln!("A11Y_JSON_HEAD: {}", &text.chars().take(1200).collect::<String>());
            eprintln!("A11Y_JSON_HAS_AUTHOR: {}", text.contains("author"));
            eprintln!("A11Y_JSON_HAS_OPEN_GLOBAL: {}", text.contains("open-global"));
        }
        None => eprintln!("A11Y_JSON_NONE"),
    }
}
