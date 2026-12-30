//! JSON Pointer lookup helper for semantic validation diagnostics.

use serde_json::Value;

pub(super) fn pointer_lookup<'a>(root: &'a Value, pointer: &str) -> Option<&'a Value> {
    let mut cur = root;
    for seg in pointer.split('/').skip(1) {
        let unescaped = seg.replace("~1", "/").replace("~0", "~");
        cur = if let Ok(idx) = unescaped.parse::<usize>() {
            cur.get(idx)?
        } else {
            cur.get(unescaped.as_str())?
        };
    }
    Some(cur)
}
