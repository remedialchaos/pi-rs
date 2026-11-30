//! HTTP headers that MCP 2026-07-28 mirrors from the request body: `Mcp-Method`, `Mcp-Name`, and
//! `Mcp-Param-*` for tool arguments a tool's input schema marks with `x-mcp-header`.

use std::collections::HashSet;

use base64::{Engine, engine::general_purpose::STANDARD};
use indexmap::IndexMap;
use serde_json::{Map, Value};

/// One tool argument mirrored into a header: the `properties` path to it and the header name part.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ToolHeaderBinding {
    pub path: Vec<String>,
    pub header: String,
}

/// A tool's header bindings, or why its `x-mcp-header` annotations are invalid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToolHeaderBindings {
    Valid(Vec<ToolHeaderBinding>),
    Invalid(String),
}

const HEADER_ANNOTATION: &str = "x-mcp-header";
const MAX_SCHEMA_DEPTH: usize = 64;

fn is_data_keyword(key: &str) -> bool {
    matches!(key, "const" | "default" | "enum" | "examples")
}

fn is_primitive_type(kind: &str) -> bool {
    matches!(kind, "string" | "integer" | "boolean")
}

/// RFC 9110 token characters: `!#$%&'*+-.^_`|~0-9A-Za-z`.
fn is_header_token(value: &str) -> bool {
    !value.is_empty()
        && value.bytes().all(|byte| {
            matches!(
                byte,
                b'!' | b'#'
                    | b'$'
                    | b'%'
                    | b'&'
                    | b'\''
                    | b'*'
                    | b'+'
                    | b'-'
                    | b'.'
                    | b'^'
                    | b'_'
                    | b'`'
                    | b'|'
                    | b'~'
                    | b'0'..=b'9'
                    | b'A'..=b'Z'
                    | b'a'..=b'z'
            )
        })
}

fn is_base64_sentinel(value: &str) -> bool {
    value
        .strip_prefix("=?base64?")
        .is_some_and(|rest| rest.ends_with("?="))
}

/// A header value for `value`: as is when it is plain ASCII without leading or trailing
/// whitespace, otherwise Base64 of its UTF-8 in the `=?base64?...?=` form. Values that look like
/// that form are encoded too, so they are not mistaken for it.
pub fn encode_header_value(value: &str) -> String {
    let plain = !value.starts_with(' ')
        && !value.ends_with(' ')
        && !is_base64_sentinel(value)
        && value.bytes().all(|byte| (0x20..=0x7e).contains(&byte));
    if plain {
        value.to_string()
    } else {
        format!("=?base64?{}?=", STANDARD.encode(value.as_bytes()))
    }
}

/// `Mcp-Method`, and `Mcp-Name` for the methods that name a tool, prompt, or resource.
pub fn standard_request_headers(method: &str, params: Option<&Value>) -> IndexMap<String, String> {
    let mut headers = IndexMap::new();
    headers.insert("Mcp-Method".to_string(), method.to_string());
    let name = match method {
        "resources/read" => params
            .and_then(Value::as_object)
            .and_then(|object| object.get("uri"))
            .and_then(Value::as_str),
        "tools/call" | "prompts/get" => params
            .and_then(Value::as_object)
            .and_then(|object| object.get("name"))
            .and_then(Value::as_str),
        _ => None,
    };
    if let Some(name) = name {
        headers.insert("Mcp-Name".to_string(), encode_header_value(name));
    }
    headers
}

/// The arguments a tool mirrors into headers (wire input). Annotations are valid only on `string`,
/// `integer`, and `boolean` properties reached from the schema root through `properties` alone,
/// with non-empty token names that are unique ignoring case. Clients on HTTP exclude tools with an
/// invalid annotation.
pub fn tool_header_bindings(input_schema: &Value) -> ToolHeaderBindings {
    let Some(root) = input_schema.as_object() else {
        return ToolHeaderBindings::Valid(Vec::new());
    };
    let mut bindings = Vec::new();
    let mut seen = HashSet::new();
    let mut problem: Option<String> = None;

    if let Some(properties) = root.get("properties").and_then(Value::as_object) {
        for (name, property) in properties {
            let path = vec![name.clone()];
            visit_schema(
                property,
                Some(&path),
                1,
                &mut bindings,
                &mut seen,
                &mut problem,
            );
        }
    }
    for (key, value) in root {
        if key == HEADER_ANNOTATION {
            if problem.is_none() {
                problem = Some(format!("{HEADER_ANNOTATION} on the schema root"));
            }
        } else if key != "properties" && !is_data_keyword(key) {
            visit_schema(value, None, 1, &mut bindings, &mut seen, &mut problem);
        }
    }

    match problem {
        Some(reason) => ToolHeaderBindings::Invalid(reason),
        None => ToolHeaderBindings::Valid(bindings),
    }
}

fn visit_schema(
    schema: &Value,
    path: Option<&[String]>,
    depth: usize,
    bindings: &mut Vec<ToolHeaderBinding>,
    seen: &mut HashSet<String>,
    problem: &mut Option<String>,
) {
    if problem.is_some() || depth > MAX_SCHEMA_DEPTH {
        return;
    }
    if let Some(items) = schema.as_array() {
        for item in items {
            visit_schema(item, None, depth + 1, bindings, seen, problem);
        }
        return;
    }
    let Some(object) = schema.as_object() else {
        return;
    };
    if object.contains_key(HEADER_ANNOTATION) {
        let Some(current_path) = path else {
            *problem = Some(format!("{HEADER_ANNOTATION} outside of nested properties"));
            return;
        };
        match read_annotation(object, seen) {
            Ok(header) => {
                seen.insert(header.to_ascii_lowercase());
                bindings.push(ToolHeaderBinding {
                    path: current_path.to_vec(),
                    header,
                });
            }
            Err(reason) => {
                *problem = Some(reason);
                return;
            }
        }
    }
    for (key, value) in object {
        if key == "properties"
            && let Some(current_path) = path
            && let Some(properties) = value.as_object()
        {
            for (name, property) in properties {
                let mut next_path = current_path.to_vec();
                next_path.push(name.clone());
                visit_schema(
                    property,
                    Some(&next_path),
                    depth + 1,
                    bindings,
                    seen,
                    problem,
                );
            }
        } else if key != HEADER_ANNOTATION && !is_data_keyword(key) {
            visit_schema(value, None, depth + 1, bindings, seen, problem);
        }
    }
}

/// The header name of a property's annotation, or why the annotation is invalid.
fn read_annotation(schema: &Map<String, Value>, seen: &HashSet<String>) -> Result<String, String> {
    let invalid = |reason: &str| format!("{HEADER_ANNOTATION} {reason}");
    let Some(header) = schema
        .get(HEADER_ANNOTATION)
        .and_then(Value::as_str)
        .filter(|header| !header.is_empty())
    else {
        return Err(invalid("must be a non-empty string"));
    };
    if !is_header_token(header) {
        return Err(invalid(&format!("\"{header}\" is not a valid header name")));
    }
    if seen.contains(&header.to_ascii_lowercase()) {
        return Err(invalid(&format!("\"{header}\" is not unique")));
    }
    let valid_type = match schema.get("type") {
        Some(Value::String(kind)) => is_primitive_type(kind),
        Some(Value::Array(items)) => {
            let non_null: Vec<&Value> = items
                .iter()
                .filter(|item| item.as_str() != Some("null"))
                .collect();
            non_null.len() == 1 && non_null[0].as_str().is_some_and(is_primitive_type)
        }
        _ => false,
    };
    if !valid_type {
        return Err(invalid(&format!(
            "\"{header}\" must be on a string, integer, or boolean property"
        )));
    }
    Ok(header.to_string())
}

/// `Mcp-Param-*` headers for a tool call. Arguments that are absent, null, or not primitive get no
/// header.
pub fn tool_param_headers(
    bindings: &[ToolHeaderBinding],
    args: Option<&Value>,
) -> IndexMap<String, String> {
    let mut headers = IndexMap::new();
    for binding in bindings {
        let mut current = args;
        for key in &binding.path {
            current = current
                .and_then(Value::as_object)
                .and_then(|object| object.get(key));
        }
        if let Some(encoded) = current.and_then(param_header_value) {
            headers.insert(format!("Mcp-Param-{}", binding.header), encoded);
        }
    }
    headers
}

fn param_header_value(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(encode_header_value(text)),
        Value::Bool(flag) => Some(flag.to_string()),
        Value::Number(number) => {
            if let Some(integer) = number.as_i64() {
                Some(integer.to_string())
            } else if let Some(unsigned) = number.as_u64() {
                Some(unsigned.to_string())
            } else if let Some(float) = number.as_f64()
                && float.is_finite()
                && float.fract() == 0.0
            {
                if float == 0.0 {
                    Some("0".to_string())
                } else if float.abs() < ((1i64 << 53) as f64) {
                    Some((float as i64).to_string())
                } else {
                    Some(format!("{float}"))
                }
            } else {
                None
            }
        }
        _ => None,
    }
}
