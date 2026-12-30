//! The wire contract, as whole replies: JSON-RPC envelope plus `result` or `error`.
//!
//! Objects are compared after parsing, so key order is not part of the contract. Each exchange
//! also checks the framing: exactly one compact line, terminated by `\n`.
//!
//! The tests cover the positive contract, malformed request validation and selected compatibility
//! decisions.

use serde_json::{Value, json};
use std::io::Cursor;
use sunrise_mcp::Server;

const SERVER: Server = Server::new("test-server", "1.2.3", "Do the thing.");

fn app(method: &str, params: &Value) -> Result<Value, (i64, String)> {
    match method {
        "tools/list" => Ok(json!({ "tools": [{ "name": "state" }] })),
        "tools/call" if params["name"] == "broken" => Err((-32602, "name is required".to_string())),
        "tools/call" => Ok(json!({
            "content": [{ "type": "text", "text": "ok" }],
            "isError": false,
        })),
        other => Err((-32601, format!("Method not found: {other}"))),
    }
}

/// The bytes one request line produces on the wire.
fn wire(line: &str) -> Vec<u8> {
    wire_with(line, app)
}

fn wire_with<F>(line: &str, app: F) -> Vec<u8>
where
    F: FnMut(&str, &Value) -> Result<Value, (i64, String)>,
{
    let mut out = Vec::new();
    SERVER
        .serve_on(Cursor::new(format!("{line}\n")), &mut out, app)
        .expect("in-memory wire");
    out
}

/// One request in, one parsed reply out; asserts the one-line framing.
fn reply(line: &str) -> Value {
    let out = wire(line);
    let text = std::str::from_utf8(&out).expect("wire output is UTF-8");
    let body = text.strip_suffix('\n').expect("reply ends with LF");
    let parsed = serde_json::from_str(body).expect("one JSON object");

    // Only whitespace outside strings would make the JSON non-compact. Do not pin key order.
    let mut in_string = false;
    let mut bytes = body.bytes();
    while let Some(byte) = bytes.next() {
        match byte {
            b'\\' if in_string => {
                let _ = bytes.next(); // An escaped quote does not end the string.
            }
            b'"' => in_string = !in_string,
            b' ' | b'\t' | b'\r' | b'\n' if !in_string => {
                panic!("expected compact JSON followed by one LF: {text:?}");
            }
            _ => {}
        }
    }
    parsed
}

fn request(id: i64, method: &str, params: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params })
}

/// The `_meta` a modern request must carry.
fn modern(mut params: Value, version: &str, capabilities: Value) -> Value {
    params["_meta"] = json!({
        "io.modelcontextprotocol/protocolVersion": version,
        "io.modelcontextprotocol/clientCapabilities": capabilities,
    });
    params
}

fn server_info() -> Value {
    json!({ "name": "test-server", "version": "1.2.3" })
}

#[test]
fn legacy_initialize_goldens() {
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "protocolVersion": "2025-06-18",
            "capabilities": { "tools": {} },
            "serverInfo": server_info(),
            "instructions": "Do the thing.",
        },
    });
    for params in [
        json!({ "protocolVersion": "2025-06-18" }),
        json!({ "protocolVersion": "2026-07-28" }),
        json!({ "protocolVersion": 7 }),
        json!({}),
    ] {
        let line = request(1, "initialize", params).to_string();
        assert_eq!(reply(&line), expected, "{line}");
    }
}

#[test]
fn modern_tools_list_golden() {
    let line = request(1, "tools/list", modern(json!({}), "2026-07-28", json!({}))).to_string();
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "resultType": "complete",
            "tools": [{ "name": "state" }],
            "ttlMs": 30_000,
            "cacheScope": "public",
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
        },
    });
    assert_eq!(reply(&line), expected);
}

#[test]
fn modern_tools_call_golden() {
    let line = request(
        1,
        "tools/call",
        modern(json!({ "name": "state" }), "2026-07-28", json!({})),
    )
    .to_string();
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "resultType": "complete",
            "content": [{ "type": "text", "text": "ok" }],
            "isError": false,
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
        },
    });
    assert_eq!(reply(&line), expected);
}

#[test]
fn discover_golden() {
    let line = request(1, "server/discover", json!({})).to_string();
    let expected = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": {
            "resultType": "complete",
            "supportedVersions": ["2026-07-28", "2025-06-18"],
            "capabilities": { "tools": {} },
            "_meta": { "io.modelcontextprotocol/serverInfo": server_info() },
            "instructions": "Do the thing.",
            "ttlMs": 3_600_000,
            "cacheScope": "public",
        },
    });
    assert_eq!(reply(&line), expected);
}

#[test]
fn legacy_tool_results_stay_unframed() {
    let list = reply(&request(1, "tools/list", json!({})).to_string());
    assert_eq!(
        list,
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "result": { "tools": [{ "name": "state" }] },
        })
    );
    let call = reply(&request(2, "tools/call", json!({ "name": "state" })).to_string());
    assert_eq!(
        call,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "content": [{ "type": "text", "text": "ok" }],
                "isError": false,
            },
        })
    );
}

#[test]
fn error_goldens() {
    let unknown = request(1, "tools/list", modern(json!({}), "1900-01-01", json!({}))).to_string();
    assert_eq!(
        reply(&unknown),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": {
                "code": -32022,
                "message": "Unsupported protocol version",
                "data": { "supported": ["2026-07-28", "2025-06-18"], "requested": "1900-01-01" },
            },
        })
    );

    let mut missing = json!({});
    missing["_meta"] = json!({ "io.modelcontextprotocol/protocolVersion": "2026-07-28" });
    assert_eq!(
        reply(&request(1, "tools/list", missing).to_string()),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": {
                "code": -32602,
                "message": "_meta.io.modelcontextprotocol/clientCapabilities is required",
            },
        })
    );

    let null_id = json!({ "jsonrpc": "2.0", "id": null, "method": "tools/list" }).to_string();
    assert_eq!(
        reply(&null_id),
        json!({
            "jsonrpc": "2.0",
            "id": null,
            "error": {
                "code": -32600,
                "message": "A request's id is a string or an integer, not null",
            },
        })
    );

    assert_eq!(
        reply(&request(1, "nope/nope", json!({})).to_string()),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32601, "message": "Method not found: nope/nope" },
        })
    );

    let app_error = request(1, "tools/call", json!({ "name": "broken" })).to_string();
    assert_eq!(
        reply(&app_error),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32602, "message": "name is required" },
        })
    );
}

#[test]
fn ping_goldens_per_revision() {
    assert_eq!(
        reply(&request(1, "ping", json!({})).to_string()),
        json!({ "jsonrpc": "2.0", "id": 1, "result": {} })
    );
    assert_eq!(
        reply(&request(1, "ping", modern(json!({}), "2026-07-28", json!({}))).to_string()),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32601, "message": "Method not found: ping" },
        })
    );
}

#[test]
fn parse_error_is_one_line_with_code_and_null_id() {
    // `serde_json`'s message is not ours to freeze; the code and id are.
    let reply = reply("{not json");
    assert_eq!(reply["jsonrpc"], "2.0");
    assert_eq!(reply["id"], Value::Null);
    assert_eq!(reply["error"]["code"], json!(-32700));
    assert!(reply["error"]["message"].is_string());
    assert!(reply["error"].get("data").is_none());
}

#[test]
fn notifications_get_no_line() {
    for line in [
        json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }),
        json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }),
    ] {
        assert!(wire(&line.to_string()).is_empty(), "{line}");
    }
}

#[test]
fn scalar_messages_and_empty_objects_are_invalid_requests_but_batches_are_ignored() {
    for line in [r#""a string""#, "42", "true", "null", "{}"] {
        assert_eq!(reply(line)["error"]["code"], json!(-32600), "{line}");
    }

    let batch = r#"[{"jsonrpc":"2.0","id":1,"method":"tools/list"}]"#;
    assert!(wire(batch).is_empty(), "{batch}");
}

#[test]
fn malformed_tool_call_envelopes_do_not_invoke_the_application() {
    let malformed = [
        json!({ "id": 1, "method": "tools/call", "params": {} }),
        json!({ "jsonrpc": "1.0", "id": 2, "method": "tools/call", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 3, "method": false, "params": {} }),
        json!({ "jsonrpc": "2.0", "id": true, "method": "tools/call", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": null, "method": "tools/call", "params": {} }),
        json!({ "jsonrpc": "2.0", "id": 4, "method": "tools/call", "params": 42 }),
    ];
    let mut calls = 0;
    {
        let mut callback = |method: &str, params: &Value| {
            calls += 1;
            app(method, params)
        };

        for line in malformed.map(|message| message.to_string()) {
            let out = wire_with(&line, &mut callback);
            let text = std::str::from_utf8(&out).expect("wire output is UTF-8");
            let body = text
                .strip_suffix('\n')
                .expect("invalid request gets a reply");
            let response: Value = serde_json::from_str(body).expect("one JSON object");
            assert_eq!(response["error"]["code"], json!(-32600), "{line}");
        }
    }

    assert_eq!(
        calls, 0,
        "malformed requests must not reach the tool callback"
    );
}

#[test]
fn a_response_object_without_a_method_is_an_invalid_request() {
    let line = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": { "content": [] },
    });
    assert_eq!(
        reply(&line.to_string()),
        json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32600, "message": "The method field must be a string" },
        })
    );
}

#[test]
fn jsonrpc_must_be_present_and_exactly_version_two() {
    let missing = r#"{"id":1,"method":"ping","params":{}}"#;
    assert_eq!(reply(missing)["error"]["code"], json!(-32600));

    for version in [json!("1.0"), json!(false), Value::Null] {
        let line = json!({ "jsonrpc": version, "id": 1, "method": "ping", "params": {} });
        let response = reply(&line.to_string());
        assert_eq!(response["error"]["code"], json!(-32600), "{line}");
    }
}

#[test]
fn request_ids_must_be_strings_or_integers() {
    for id in [json!("abc"), json!(0), json!(-3), json!(u64::MAX)] {
        let line = json!({
            "jsonrpc": "2.0",
            "id": id.clone(),
            "method": "ping",
            "params": {},
        })
        .to_string();
        let response = reply(&line);
        assert_eq!(response["id"], id, "{line}");
        assert_eq!(response["result"], json!({}), "{line}");
    }

    for id in [
        Value::Null,
        json!(true),
        json!({ "nested": 1 }),
        json!([1, 2]),
        json!(1.5),
    ] {
        let line = json!({
            "jsonrpc": "2.0",
            "id": id.clone(),
            "method": "ping",
            "params": {},
        })
        .to_string();
        let response = reply(&line);
        assert_eq!(response["error"]["code"], json!(-32600), "{line}");
        assert_eq!(response["id"], Value::Null, "{line}");
    }
}

#[test]
fn non_object_params_are_invalid_requests() {
    let line = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/list",
        "params": [1, 2],
    })
    .to_string();
    let response = reply(&line);
    assert_eq!(response["error"]["code"], json!(-32600));
    assert_eq!(response["id"], json!(1));
}

#[test]
fn invalid_notifications_get_invalid_request() {
    for line in [
        r#"{"method":"notifications/initialized"}"#,
        r#"{"jsonrpc":"2.0","method":42}"#,
        r#"{"jsonrpc":"2.0","method":"notifications/initialized","params":null}"#,
    ] {
        assert_eq!(reply(line)["error"]["code"], json!(-32600), "{line}");
    }
}

#[test]
fn omitted_params_reach_the_application_as_an_empty_object() {
    let mut app = |_: &str, params: &Value| Ok(json!({ "echo": params }));
    let line = r#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let reply = SERVER.handle_line(line, &mut app).unwrap();
    assert_eq!(
        reply,
        json!({ "jsonrpc": "2.0", "id": 1, "result": { "echo": {} } })
    );
}

#[test]
fn client_capabilities_are_checked_for_presence_only() {
    for capabilities in [Value::Null, json!(0), json!("x")] {
        let line = request(
            1,
            "tools/list",
            modern(json!({}), "2026-07-28", capabilities.clone()),
        )
        .to_string();
        let reply = reply(&line);
        assert_eq!(
            reply["result"]["resultType"], "complete",
            "capabilities {capabilities}"
        );
    }
}

#[test]
fn initialize_answers_legacy_even_with_modern_meta() {
    let line = request(
        1,
        "initialize",
        modern(
            json!({ "protocolVersion": "2026-07-28" }),
            "2026-07-28",
            json!({}),
        ),
    )
    .to_string();
    let result = &reply(&line)["result"];
    assert_eq!(result["protocolVersion"], "2025-06-18");
    assert!(result.get("resultType").is_none());
}

#[test]
fn discover_answers_modern_even_with_an_unknown_version() {
    let line = request(
        1,
        "server/discover",
        modern(json!({}), "1900-01-01", json!({})),
    )
    .to_string();
    let result = &reply(&line)["result"];
    assert_eq!(result["resultType"], "complete");
    assert_eq!(
        result["supportedVersions"],
        json!(["2026-07-28", "2025-06-18"])
    );
}

#[test]
fn a_non_object_application_result_is_left_unframed() {
    let mut app = |_: &str, _: &Value| Ok(json!("not an object"));
    let line = request(1, "tools/call", modern(json!({}), "2026-07-28", json!({}))).to_string();
    let reply = SERVER.handle_line(&line, &mut app).unwrap();
    assert_eq!(reply["result"], "not an object");
    assert!(reply["result"].get("resultType").is_none());
}
