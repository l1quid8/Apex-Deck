//! The relay never exposes a transport method to MCP callers.
use crate::{auth::*, channel, pipe, protocol::*};
use serde_json::{json, Value};
use std::io::{self, BufReader};
use zeroize::Zeroizing;

pub fn denied() -> io::Error {
    io::Error::new(
        io::ErrorKind::PermissionDenied,
        "invalid computer use session",
    )
}

fn nonce(value: &Value) -> io::Result<Vec<u8>> {
    value
        .as_str()
        .filter(|s| s.len() == NONCE_LEN * 2)
        .and_then(unhex)
        .ok_or_else(denied)
}

fn proof(value: &Value, expected: String) -> io::Result<()> {
    if value.as_str().is_some_and(|s| proofs_match(&expected, s)) {
        Ok(())
    } else {
        Err(denied())
    }
}

pub fn authenticate(
    stream: &mut BufReader<pipe::Connection>,
    token: &str,
    thread: &str,
    participant: &str,
) -> io::Result<()> {
    let hello = required(stream)?;
    if hello["threadId"] != thread || hello["participantId"] != participant {
        return Err(denied());
    }
    let client = nonce(&hello["nonce"])?;
    let server = random_bytes::<NONCE_LEN>();
    write_frame(
        stream.get_mut(),
        &json!({"nonce":hex(&server),"proof":server_proof(token.as_bytes(),&client,&server)}),
    )?;
    proof(
        &required(stream)?["proof"],
        client_proof(token.as_bytes(), &client, &server),
    )
}

pub fn run() -> io::Result<()> {
    let env = |name| std::env::var(name).map_err(|_| denied());
    let token = Zeroizing::new(env("APEX_COMPUTER_TURN_TOKEN")?);
    if !valid_token(&token) {
        return Err(denied());
    }
    let mut stream = BufReader::new(pipe::connect(&channel::pipe_name(&token))?);
    let client = random_bytes::<NONCE_LEN>();
    write_frame(
        stream.get_mut(),
        &json!({"nonce":hex(&client),"threadId":env("APEX_COMPUTER_THREAD_ID")?,"participantId":env("APEX_COMPUTER_PARTICIPANT_ID")?}),
    )?;
    let answer = required(&mut stream)?;
    let server = nonce(&answer["nonce"])?;
    proof(
        &answer["proof"],
        server_proof(token.as_bytes(), &client, &server),
    )?;
    write_frame(
        stream.get_mut(),
        &json!({"proof":client_proof(token.as_bytes(),&client,&server)}),
    )?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    while let Some(request) = frame(&mut input, REQUEST_LINE_LIMIT)? {
        if request.get("id").is_none() {
            continue;
        }
        write_frame(stream.get_mut(), &request)?;
        let reply = frame(&mut stream, SCREENSHOT_RESPONSE_LINE_LIMIT)?
            .ok_or(io::ErrorKind::UnexpectedEof)?;
        write_frame(&mut output, &reply)?;
    }
    Ok(())
}
