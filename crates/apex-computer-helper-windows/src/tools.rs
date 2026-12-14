//! One catalog for both discovery and admission. An unlisted method cannot
//! fall through to a native action, even on an unrestricted turn.
use crate::{native, protocol::*};
use serde_json::{json, Value};

fn catalog(read_only: bool) -> Vec<Value> {
    let mut tools = Vec::new();
    let mut add = |name: &str, description: &str, read: bool, fields: &str| {
        if read_only && !read {
            return;
        }
        let mut required = Vec::new();
        let mut properties = json!({});
        for field in fields.split_whitespace() {
            let key = field.trim_end_matches('?');
            if key == field {
                required.push(key.to_owned());
            }
            properties[key] = match key {
                "element" => json!({"type":"integer","minimum":1,"maximum":256}),
                "amount" => json!({"type":"integer","minimum":1,"maximum":20}),
                "clicks" => json!({"type":"integer","minimum":1,"maximum":3}),
                "x" | "y" | "from_x" | "from_y" | "to_x" | "to_y" => {
                    json!({"type":"integer","minimum":0})
                }
                "button" => json!({"type":"string","enum":["left","right","middle"]}),
                "direction" => json!({"type":"string","enum":["up","down","left","right"]}),
                _ => json!({"type":"string"}),
            };
        }
        tools.push(json!({"name":name,"description":description,"annotations":{"readOnlyHint":read},"inputSchema":{"type":"object","properties":properties,"required":required,"additionalProperties":false}}));
    };
    add(
        "list_apps",
        "List running applications and their app IDs.",
        true,
        "",
    );
    add(
        "request_app",
        "Ask the user for access to an app ID from list_apps.",
        true,
        "app",
    );
    add(
        "list_windows",
        "List available windows and their window IDs.",
        true,
        "",
    );
    add(
        "read_screen",
        "Inspect a window for a fresh snapshot and numbered elements.",
        true,
        "window_id?",
    );
    add(
        "get_screenshot",
        "Capture a window as an image. Pass its image_snapshot as snapshot for point actions.",
        true,
        "window_id?",
    );
    add(
        "click",
        "Click a numbered element on a fresh foreground snapshot.",
        false,
        "snapshot element button? clicks?",
    );
    add(
        "click_point",
        "Click at image coordinates.",
        false,
        "snapshot x y button? clicks?",
    );
    add(
        "drag",
        "Drag between two points in the same snapshot.",
        false,
        "snapshot from_x from_y to_x to_y",
    );
    add(
        "scroll",
        "Scroll at an element or an image point.",
        false,
        "snapshot direction amount element? x? y?",
    );
    add(
        "type_text",
        "Type into a foreground window.",
        false,
        "snapshot text element?",
    );
    add(
        "set_value",
        "Set the value of a numbered editable element.",
        false,
        "snapshot element value",
    );
    add(
        "press_key",
        "Send a key to the foreground window.",
        false,
        "snapshot key",
    );
    tools
}

pub fn dispatch(request: &Value, read_only: bool, grants: &mut native::Grants) -> Value {
    let id = &request["id"];
    let params = &request["params"];
    let result = match request["method"].as_str() {
        Some("initialize") => {
            json!({"protocolVersion":"2025-06-18","capabilities":{"tools":{}},"serverInfo":{"name":"apex-computer","version":env!("CARGO_PKG_VERSION")}})
        }
        Some("ping") => json!({}),
        Some("tools/list") => json!({"tools":catalog(read_only)}),
        Some("tools/call") => {
            let name = params["name"].as_str().unwrap_or("");
            if !catalog(read_only).iter().any(|tool| tool["name"] == name) {
                tool_error("tool_not_allowed")
            } else {
                let empty = json!({});
                let args = params.get("arguments").unwrap_or(&empty);
                if !args.is_object() {
                    tool_error("invalid_arguments")
                } else {
                    native::call(name, args, grants).unwrap_or_else(|error| tool_error(&error))
                }
            }
        }
        _ => return refusal_reply(id, "unknown_method"),
    };
    result_reply(id, result)
}

#[test]
fn read_turns_cannot_request_input_or_control() {
    let mut grants = native::Grants::default();
    for tool in catalog(false)
        .iter()
        .filter(|tool| tool["annotations"]["readOnlyHint"] == false)
    {
        let call = json!({"id":1,"method":"tools/call","params":{"name":tool["name"]}});
        assert_eq!(
            dispatch(&call, true, &mut grants)["result"],
            tool_error("tool_not_allowed")
        );
    }
    assert_eq!(catalog(true).len(), 5);
    assert_eq!(catalog(false).len(), 12);
    assert!(dispatch(
        &json!({"id":2,"method":"unified/register-turn"}),
        false,
        &mut grants
    )["error"]
        .is_object());
}
