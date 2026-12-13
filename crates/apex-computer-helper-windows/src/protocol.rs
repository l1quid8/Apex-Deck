//! Bounded newline-delimited JSON-RPC for both control and MCP.
use serde_json::Value;

/// The daemon's request lines (a status read, a turn registration).
pub const REQUEST_LINE_LIMIT: usize = 400 * 1024;
/// Replies carry base64 screenshots: 5 MiB of image is 6.7 MiB of base64.
pub const SCREENSHOT_RESPONSE_LINE_LIMIT: usize = ((5 * 1024 * 1024 + 2) / 3) * 4 + 256 * 1024;

use std::io::{self, BufRead, Read};

pub fn frame(input: &mut impl BufRead, limit: usize) -> io::Result<Option<Value>> {
    let mut line = Vec::new();
    let count = input.take(limit as u64 + 1).read_until(b'\n', &mut line)?;
    if count == 0 {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized or truncated frame",
        ));
    }
    Ok(Some(serde_json::from_slice(&line)?))
}
pub fn required(input: &mut impl BufRead) -> io::Result<Value> {
    frame(input, REQUEST_LINE_LIMIT)?.ok_or_else(|| io::ErrorKind::UnexpectedEof.into())
}

/// Writes one frame plus its newline in a single call, so two threads never
/// interleave halves of two replies.
pub fn write_frame(writer: &mut impl std::io::Write, value: &Value) -> std::io::Result<()> {
    let mut bytes = serde_json::to_vec(value)
        .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
    bytes.push(b'\n');
    writer.write_all(&bytes)?;
    writer.flush()
}

/// A JSON-RPC success reply.
pub fn result_reply(id: &Value, result: Value) -> Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result})
}

/// A JSON-RPC error reply carrying one refusal code.
pub fn refusal_reply(id: &Value, code: &str) -> Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": -32000, "message": code}})
}

/// A refused tool call. `isError` keeps the code visible to the agent instead
/// of turning a refusal into an empty success.
pub fn tool_error(code: &str) -> Value {
    serde_json::json!({"isError": true, "content": [{"type": "text", "text": code}]})
}

#[test]
fn frame_limits_apply_before_json_parsing() {
    let mut input = &b"null\n[]\n"[..];
    assert_eq!(frame(&mut input, 4).unwrap(), Some(Value::Null));
    assert_eq!(frame(&mut input, 4).unwrap(), Some(serde_json::json!([])));
    assert!(frame(&mut input, 4).unwrap().is_none());
    assert!(frame(&mut &b"null\n"[..], 3).is_err());
    assert!(frame(&mut &b"null"[..], 4).is_err());
}
