//! `packages/mcp/test/http-headers.test.ts`.

use indexmap::IndexMap;
use pi_rs_mcp::{
    ToolHeaderBinding, ToolHeaderBindings, encode_header_value, standard_request_headers,
    tool_header_bindings, tool_param_headers,
};
use serde_json::json;

fn map(pairs: &[(&str, &str)]) -> IndexMap<String, String> {
    pairs
        .iter()
        .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
        .collect()
}

#[test]
fn encodes_header_values_per_2026_07_28_spec() {
    let cases = [
        ("us-west1", "us-west1"),
        ("us west 1", "us west 1"),
        ("", ""),
        ("Hello, 世界", "=?base64?SGVsbG8sIOS4lueVjA==?="),
        (" padded ", "=?base64?IHBhZGRlZCA=?="),
        ("line1\nline2", "=?base64?bGluZTEKbGluZTI=?="),
        ("\tindented", "=?base64?CWluZGVudGVk?="),
        ("=?base64?literal?=", "=?base64?PT9iYXNlNjQ/bGl0ZXJhbD89?="),
    ];
    for (value, encoded) in cases {
        assert_eq!(encode_header_value(value), encoded, "value: {value:?}");
    }
}

#[test]
fn standard_request_headers_name_method_and_target() {
    assert_eq!(
        standard_request_headers("tools/list", Some(&json!({}))),
        map(&[("Mcp-Method", "tools/list")])
    );
    assert_eq!(
        standard_request_headers("tools/call", Some(&json!({ "name": "my-tool" }))),
        map(&[("Mcp-Method", "tools/call"), ("Mcp-Name", "my-tool")])
    );
    assert_eq!(
        standard_request_headers("prompts/get", Some(&json!({ "name": "greet" }))),
        map(&[("Mcp-Method", "prompts/get"), ("Mcp-Name", "greet")])
    );
    assert_eq!(
        standard_request_headers(
            "resources/read",
            Some(&json!({ "uri": "file:///a%20b.txt" }))
        ),
        map(&[
            ("Mcp-Method", "resources/read"),
            ("Mcp-Name", "file:///a%20b.txt"),
        ])
    );
    assert_eq!(
        standard_request_headers("tools/call", Some(&json!({ "name": "café" })))
            .get("Mcp-Name")
            .map(String::as_str),
        Some("=?base64?Y2Fmw6k=?=")
    );
}

#[test]
fn tool_header_bindings_collects_nested_properties_and_ignores_instance_data() {
    let bindings = tool_header_bindings(&json!({
        "type": "object",
        "properties": {
            "region": { "type": "string", "x-mcp-header": "Region" },
            "options": {
                "type": "object",
                "properties": {
                    "verbose": { "type": ["boolean", "null"], "x-mcp-header": "Verbose" }
                }
            },
            "count": { "type": "integer", "x-mcp-header": "Count" },
            "query": { "type": "string" }
        }
    }));
    assert_eq!(
        bindings,
        ToolHeaderBindings::Valid(vec![
            ToolHeaderBinding {
                path: vec!["region".to_string()],
                header: "Region".to_string(),
            },
            ToolHeaderBinding {
                path: vec!["options".to_string(), "verbose".to_string()],
                header: "Verbose".to_string(),
            },
            ToolHeaderBinding {
                path: vec!["count".to_string()],
                header: "Count".to_string(),
            },
        ])
    );

    assert_eq!(
        tool_header_bindings(&json!({
            "type": "object",
            "properties": {
                "config": { "type": "object", "default": { "x-mcp-header": "nope" } }
            }
        })),
        ToolHeaderBindings::Valid(vec![])
    );
}

#[test]
fn tool_header_bindings_rejects_invalid_annotations() {
    let cases = [
        (
            "empty",
            json!({ "value": { "type": "string", "x-mcp-header": "" } }),
        ),
        (
            "object",
            json!({ "data": { "type": "object", "x-mcp-header": "Data" } }),
        ),
        (
            "array",
            json!({ "items": { "type": "array", "items": { "type": "string" }, "x-mcp-header": "Items" } }),
        ),
        (
            "null",
            json!({ "nil": { "type": "null", "x-mcp-header": "Nil" } }),
        ),
        (
            "number",
            json!({ "ratio": { "type": "number", "x-mcp-header": "Ratio" } }),
        ),
        ("untyped", json!({ "value": { "x-mcp-header": "Value" } })),
        (
            "duplicate",
            json!({
                "field1": { "type": "string", "x-mcp-header": "Region" },
                "field2": { "type": "string", "x-mcp-header": "Region" }
            }),
        ),
        (
            "duplicate ignoring case",
            json!({
                "field1": { "type": "string", "x-mcp-header": "MyField" },
                "field2": { "type": "string", "x-mcp-header": "myfield" }
            }),
        ),
        (
            "space",
            json!({ "value": { "type": "string", "x-mcp-header": "My Region" } }),
        ),
        (
            "colon",
            json!({ "value": { "type": "string", "x-mcp-header": "Region:Primary" } }),
        ),
        (
            "non-ASCII",
            json!({ "value": { "type": "string", "x-mcp-header": "Région" } }),
        ),
        (
            "control character",
            json!({ "value": { "type": "string", "x-mcp-header": "Region\t1" } }),
        ),
        (
            "array items",
            json!({ "list": { "type": "array", "items": { "type": "string", "x-mcp-header": "Item" } } }),
        ),
        (
            "composition",
            json!({ "value": { "anyOf": [{ "type": "string", "x-mcp-header": "Value" }] } }),
        ),
    ];
    for (label, properties) in cases {
        let result = tool_header_bindings(&json!({ "type": "object", "properties": properties }));
        assert!(
            matches!(result, ToolHeaderBindings::Invalid(_)),
            "expected invalid for case {label}, got {result:?}"
        );
    }

    assert!(matches!(
        tool_header_bindings(&json!({
            "type": "object",
            "$defs": { "id": { "type": "string", "x-mcp-header": "Id" } }
        })),
        ToolHeaderBindings::Invalid(_)
    ));
    assert!(matches!(
        tool_header_bindings(&json!({ "type": "object", "x-mcp-header": "Root" })),
        ToolHeaderBindings::Invalid(_)
    ));
}

#[test]
fn tool_param_headers_mirrors_primitives_and_omits_others() {
    let bindings = vec![
        ToolHeaderBinding {
            path: vec!["region".to_string()],
            header: "Region".to_string(),
        },
        ToolHeaderBinding {
            path: vec!["priority".to_string()],
            header: "Priority".to_string(),
        },
        ToolHeaderBinding {
            path: vec!["verbose".to_string()],
            header: "Verbose".to_string(),
        },
        ToolHeaderBinding {
            path: vec!["options".to_string(), "mode".to_string()],
            header: "Mode".to_string(),
        },
    ];
    assert_eq!(
        tool_param_headers(
            &bindings,
            Some(&json!({
                "region": " us-west1",
                "priority": 42,
                "verbose": false,
                "options": { "mode": "fast" }
            }))
        ),
        map(&[
            ("Mcp-Param-Region", "=?base64?IHVzLXdlc3Qx?="),
            ("Mcp-Param-Priority", "42"),
            ("Mcp-Param-Verbose", "false"),
            ("Mcp-Param-Mode", "fast"),
        ])
    );

    assert_eq!(
        tool_param_headers(
            &bindings,
            Some(&json!({ "region": null, "priority": 1.5, "options": "flat" }))
        ),
        map(&[])
    );
    assert_eq!(tool_param_headers(&bindings, None), map(&[]));
}
