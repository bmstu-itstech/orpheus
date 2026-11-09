//! Test fixture: a minimal process plugin speaking Orpheus JSON-RPC over stdio.
//!
//! Usage: `orpheus-echo-plugin [normal|crash|crash-after-init|hang|garbage]`.
//!
//! * appends one line to `spawns.log` (in the plugin folder = cwd) on every start, and writes
//!   its pid to `pid`;
//! * on `initialize`: sends `register` for `echo.wait`, logs the granted capabilities and
//!   answers with `registered = ["echo.say", "echo.cmd"]`;
//! * `echo.say` → `running`, then `cue.finished`;
//! * `echo.wait` → `running`, finishes on `cue.stop`;
//! * `echo.cmd` → sends `params.command` via `command.send`; the result decides
//!   `cue.finished` / `cue.failed`.

use std::collections::HashMap;
use std::io::{BufReader, Write};

use sd_plugin_api::framing::{FrameReader, write_frame};
use sd_plugin_api::rpc::{Message, MessageLimits, RequestId, methods};
use serde_json::{Value, json};

fn send(out: &mut impl Write, m: &Message) {
    let _ = write_frame(out, &m.to_bytes());
}

fn main() {
    let mode = std::env::args().nth(1).unwrap_or_else(|| "normal".into());
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open("spawns.log")
    {
        let _ = writeln!(f, "{mode}");
    }
    let _ = std::fs::write("pid", std::process::id().to_string());
    if mode == "crash" {
        std::process::exit(3);
    }
    let stdin = std::io::stdin();
    let mut reader = FrameReader::new(BufReader::new(stdin.lock()));
    let mut out = std::io::stdout().lock();
    let limits = MessageLimits::default();
    let mut next_id = 1000i64;
    let mut cmd_cues: HashMap<i64, String> = HashMap::new();
    loop {
        let body = match reader.read_frame() {
            Ok(b) => b,
            Err(e) if e.is_recoverable() => continue,
            Err(_) => return,
        };
        let Ok(msg) = Message::from_slice(&body, &limits) else {
            continue;
        };
        match msg {
            Message::Request(r) => match r.method.as_str() {
                methods::INITIALIZE => {
                    next_id += 1;
                    send(
                        &mut out,
                        &Message::request(
                            RequestId::Num(next_id),
                            methods::REGISTER,
                            json!({"cue_kinds": [{"id": "echo.wait", "title": "Wait for stop"}]}),
                        ),
                    );
                    let granted = r.params.get("granted").cloned().unwrap_or(Value::Null);
                    let settings = r.params.get("settings").cloned().unwrap_or(Value::Null);
                    send(
                        &mut out,
                        &Message::notification(
                            methods::LOG,
                            json!({"level": "info", "message": format!("granted={granted} settings={settings}")}),
                        ),
                    );
                    send(
                        &mut out,
                        &Message::ok(
                            r.id,
                            json!({"plugin_version": "0.1.0", "registered": ["echo.say", "echo.cmd"]}),
                        ),
                    );
                    match mode.as_str() {
                        "crash-after-init" => {
                            std::thread::sleep(std::time::Duration::from_millis(30));
                            std::process::exit(4);
                        }
                        "hang" => loop {
                            std::thread::sleep(std::time::Duration::from_secs(3600));
                        },
                        "garbage" => {
                            let _ = out.write_all(b"this is not a header\r\n\r\n");
                            let _ = write_frame(&mut out, b"{not json");
                            let _ = write_frame(&mut out, br#"{"jsonrpc":"1.0","method":"x"}"#);
                            let _ = write_frame(
                                &mut out,
                                br#"{"jsonrpc":"2.0","id":5,"method":"no.such.method"}"#,
                            );
                            let _ = out.flush();
                        }
                        _ => {}
                    }
                }
                methods::PING => send(&mut out, &Message::ok(r.id, json!({}))),
                methods::SHUTDOWN => {
                    send(&mut out, &Message::ok(r.id, json!({})));
                    return;
                }
                methods::CUE_START => {
                    let cue = r.params["cue_id"].as_str().unwrap_or_default().to_owned();
                    let kind = r.params["kind"].as_str().unwrap_or_default().to_owned();
                    send(&mut out, &Message::ok(r.id, json!({"state": "running"})));
                    match kind.as_str() {
                        "echo.say" => send(
                            &mut out,
                            &Message::notification(methods::CUE_FINISHED, json!({"cue_id": cue})),
                        ),
                        "echo.cmd" => {
                            next_id += 1;
                            cmd_cues.insert(next_id, cue);
                            let command = r.params["params"]["command"].clone();
                            send(
                                &mut out,
                                &Message::request(
                                    RequestId::Num(next_id),
                                    methods::COMMAND_SEND,
                                    command,
                                ),
                            );
                        }
                        _ => {}
                    }
                }
                methods::CUE_STOP => {
                    let cue = r.params["cue_id"].clone();
                    send(&mut out, &Message::ok(r.id, json!({})));
                    send(
                        &mut out,
                        &Message::notification(methods::CUE_FINISHED, json!({"cue_id": cue})),
                    );
                }
                _ => send(&mut out, &Message::ok(r.id, json!({}))),
            },
            Message::Response(resp) => {
                if let Some(RequestId::Num(id)) = resp.id {
                    if let Some(cue) = cmd_cues.remove(&id) {
                        match resp.result {
                            Ok(_) => send(
                                &mut out,
                                &Message::notification(
                                    methods::CUE_FINISHED,
                                    json!({"cue_id": cue}),
                                ),
                            ),
                            Err(e) => send(
                                &mut out,
                                &Message::notification(
                                    methods::CUE_FAILED,
                                    json!({"cue_id": cue, "reason": e.message}),
                                ),
                            ),
                        }
                    }
                }
            }
            Message::Notification(_) => {}
        }
    }
}
