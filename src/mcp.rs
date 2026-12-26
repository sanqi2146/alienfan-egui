//! Built-in pure-Rust MCP Streamable HTTP Server (JSON-RPC 2.0 on `127.0.0.1:6743/mcp`).
//! Provides closed-loop diagnostics and control tools without touching the UI layout.

use crate::lighting::{LightCmd, LightConfig, LightEffect, SharedLightDiag};
use eframe::egui;
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

pub const DEFAULT_ADDR: &str = "127.0.0.1:6743";
const LED_COUNT: usize = 144;

#[derive(Clone, Debug, Default, Serialize)]
pub struct AppDiagSnapshot {
    pub version: String,
    pub mode: String,
    pub cpu_temp: Option<f32>,
    pub gpu_temp: Option<f32>,
    pub fans: Vec<(u32, Option<u32>)>,
    pub tcc_current: Option<u32>,
    pub curve_active: bool,
    pub kbd_illumination: Option<bool>,
    pub kbd_timeout_ac: Option<String>,
    pub kbd_timeout_batt: Option<String>,
    pub openrgb_running: bool,
    pub openrgb_status: String,
    pub light_effect: String,
    pub light_primary: [u8; 3],
    pub light_brightness: u8,
    pub light_speed: u8,
}

pub type SharedAppSnapshot = Arc<Mutex<AppDiagSnapshot>>;

pub enum McpAction {
    SetOpenRgb(bool),
}

fn parse_effect(name: &str) -> LightEffect {
    match name.trim().to_ascii_lowercase().as_str() {
        "solid" | "color" => LightEffect::Solid,
        "pulse" | "breath" | "breathing" => LightEffect::Pulse,
        "morph" | "dualwave" | "dual_wave" => LightEffect::Morph,
        "blink" | "flash" => LightEffect::Blink,
        "spectrum" | "rainbow" => LightEffect::Spectrum,
        "default_blue" | "defaultblue" | "blue" => LightEffect::DefaultBlue,
        "off" => LightEffect::Off,
        _ => LightEffect::Solid,
    }
}

fn tool_definitions() -> Value {
    json!({
        "tools": [
            {
                "name": "gbox_status",
                "description": "Read G-Box live status including temps, fans, TCC, curve, BIOS keyboard state, OpenRGB status, and HID lighting diagnostics.",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "gbox_hid_probe",
                "description": "Probe live status bytes from every detected HID lighting device (V5/V4).",
                "inputSchema": { "type": "object", "properties": {} }
            },
            {
                "name": "gbox_set_light",
                "description": "Apply a lighting effect/color/brightness/speed directly via the lighting worker and return diagnostics.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "effect": { "type": "string", "description": "solid | pulse | morph | blink | spectrum | default_blue | off" },
                        "r": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "g": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "b": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "r2": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "g2": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "b2": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "brightness": { "type": "integer", "minimum": 0, "maximum": 100 },
                        "speed": { "type": "integer", "minimum": 1, "maximum": 100 }
                    },
                    "required": ["effect"]
                }
            },
            {
                "name": "gbox_send_direct_frame",
                "description": "Send a synchronous 144-LED solid direct frame and return per-device results and timing.",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "r": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "g": { "type": "integer", "minimum": 0, "maximum": 255 },
                        "b": { "type": "integer", "minimum": 0, "maximum": 255 }
                    }
                }
            },
            {
                "name": "gbox_openrgb_toggle",
                "description": "Enable or disable the built-in OpenRGB SDK server (127.0.0.1:6742).",
                "inputSchema": {
                    "type": "object",
                    "properties": {
                        "enabled": { "type": "boolean" }
                    },
                    "required": ["enabled"]
                }
            }
        ]
    })
}

fn call_tool(
    name: &str,
    args: &Value,
    app_snap: &SharedAppSnapshot,
    light_diag: &SharedLightDiag,
    light_tx: &mpsc::Sender<LightCmd>,
    action_tx: &mpsc::Sender<McpAction>,
    ctx: &egui::Context,
) -> (Value, bool) {
    match name {
        "gbox_status" => {
            let app = app_snap.lock().map(|g| g.clone()).unwrap_or_default();
            let light = light_diag.lock().map(|g| g.clone()).unwrap_or_default();
            (json!({ "app": app, "light": light }), false)
        }
        "gbox_hid_probe" => {
            let (tx, rx) = mpsc::channel();
            if light_tx.send(LightCmd::Probe(tx)).is_err() {
                return (json!({ "error": "light worker unavailable" }), true);
            }
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(snap) => (serde_json::to_value(snap).unwrap_or(Value::Null), false),
                Err(_) => (json!({ "error": "probe timeout" }), true),
            }
        }
        "gbox_set_light" => {
            let effect = args
                .get("effect")
                .and_then(|v| v.as_str())
                .map(parse_effect)
                .unwrap_or(LightEffect::Solid);
            let u8_arg = |k: &str, def: u8| -> u8 {
                args.get(k)
                    .and_then(|v| v.as_u64())
                    .map(|v| v.min(255) as u8)
                    .unwrap_or(def)
            };
            let cfg = LightConfig {
                effect,
                primary: [u8_arg("r", 0xA8), u8_arg("g", 0x68), u8_arg("b", 0xFF)],
                secondary: [u8_arg("r2", 0x38), u8_arg("g2", 0xBD), u8_arg("b2", 0xF8)],
                brightness: u8_arg("brightness", 100).min(100),
                speed: u8_arg("speed", 55).clamp(1, 100),
            };
            if light_tx.send(LightCmd::Apply(cfg)).is_err() {
                return (json!({ "error": "light worker unavailable" }), true);
            }
            std::thread::sleep(Duration::from_millis(120));
            let light = light_diag.lock().map(|g| g.clone()).unwrap_or_default();
            (json!({ "applied": format!("{:?}", effect), "light": light }), false)
        }
        "gbox_send_direct_frame" => {
            let u8_arg = |k: &str, def: u8| -> u8 {
                args.get(k)
                    .and_then(|v| v.as_u64())
                    .map(|v| v.min(255) as u8)
                    .unwrap_or(def)
            };
            let rgb = [u8_arg("r", 255), u8_arg("g", 0), u8_arg("b", 0)];
            let colors = vec![rgb; LED_COUNT];
            let (tx, rx) = mpsc::channel();
            if light_tx.send(LightCmd::DirectFrameSync { colors, reply: tx }).is_err() {
                return (json!({ "error": "light worker unavailable" }), true);
            }
            match rx.recv_timeout(Duration::from_secs(2)) {
                Ok(snap) => (json!({ "rgb": rgb, "light": snap }), false),
                Err(_) => (json!({ "error": "direct frame timeout" }), true),
            }
        }
        "gbox_openrgb_toggle" => {
            let enabled = args
                .get("enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let _ = action_tx.send(McpAction::SetOpenRgb(enabled));
            ctx.request_repaint();
            std::thread::sleep(Duration::from_millis(80));
            let app = app_snap.lock().map(|g| g.clone()).unwrap_or_default();
            (
                json!({
                    "requested": enabled,
                    "openrgb_running": app.openrgb_running,
                    "openrgb_status": app.openrgb_status
                }),
                false,
            )
        }
        _ => (json!({ "error": format!("unknown tool: {name}") }), true),
    }
}

fn write_http(stream: &mut TcpStream, status: &str, content_type: &str, body: &str) {
    let bytes = body.as_bytes();
    let resp = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        bytes.len()
    );
    let _ = stream.write_all(resp.as_bytes());
    let _ = stream.write_all(bytes);
    let _ = stream.flush();
}

fn read_http_request(stream: &mut TcpStream) -> Option<(String, String, String)> {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let mut buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 2048];
    let header_end = loop {
        match stream.read(&mut tmp) {
            Ok(0) => return None,
            Ok(n) => {
                buf.extend_from_slice(&tmp[..n]);
                if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos + 4;
                }
                if buf.len() > 64 * 1024 {
                    return None;
                }
            }
            Err(_) => return None,
        }
    };
    let head = String::from_utf8_lossy(&buf[..header_end]).into_owned();
    let mut lines = head.split("\r\n");
    let req_line = lines.next()?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next()?.to_owned();
    let path = parts.next()?.to_owned();
    let mut content_len = 0usize;
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            if k.trim().eq_ignore_ascii_case("content-length") {
                content_len = v.trim().parse().unwrap_or(0);
            }
        }
    }
    let mut body = buf[header_end..].to_vec();
    while body.len() < content_len && body.len() < 1024 * 1024 {
        match stream.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => body.extend_from_slice(&tmp[..n]),
            Err(_) => break,
        }
    }
    body.truncate(content_len);
    Some((method, path, String::from_utf8_lossy(&body).into_owned()))
}

fn handle_request(
    mut stream: TcpStream,
    app_snap: &SharedAppSnapshot,
    light_diag: &SharedLightDiag,
    light_tx: &mpsc::Sender<LightCmd>,
    action_tx: &mpsc::Sender<McpAction>,
    ctx: &egui::Context,
) {
    let Some((method, path, body)) = read_http_request(&mut stream) else {
        return;
    };

    if method == "GET" && path == "/health" {
        write_http(&mut stream, "200 OK", "application/json", r#"{"ok":true}"#);
        return;
    }

    if method != "POST" || path != "/mcp" {
        write_http(&mut stream, "404 Not Found", "application/json", r#"{"error":"not found"}"#);
        return;
    }

    let req: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(e) => {
            let err = json!({
                "jsonrpc": "2.0",
                "id": Value::Null,
                "error": { "code": -32700, "message": format!("parse error: {e}") }
            });
            write_http(&mut stream, "400 Bad Request", "application/json", &err.to_string());
            return;
        }
    };

    let id = req.get("id").cloned();
    let rpc_method = req.get("method").and_then(|v| v.as_str()).unwrap_or("");
    let params = req.get("params").cloned().unwrap_or_else(|| json!({}));

    if rpc_method.starts_with("notifications/") || id.is_none() {
        write_http(&mut stream, "202 Accepted", "application/json", "");
        return;
    }

    let resp = match rpc_method {
        "initialize" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "protocolVersion": "2024-11-05",
                "capabilities": { "tools": {} },
                "serverInfo": {
                    "name": "g-box",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }
        }),
        "tools/list" => json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": tool_definitions()
        }),
        "tools/call" => {
            let tname = params.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let targs = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
            let (payload, is_err) =
                call_tool(tname, &targs, app_snap, light_diag, light_tx, action_tx, ctx);
            json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "content": [{ "type": "text", "text": payload.to_string() }],
                    "isError": is_err
                }
            })
        }
        _ => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": { "code": -32601, "message": format!("method not found: {rpc_method}") }
        }),
    };

    write_http(&mut stream, "200 OK", "application/json", &resp.to_string());
}

pub fn spawn_mcp_server(
    ctx: egui::Context,
    app_snap: SharedAppSnapshot,
    light_diag: SharedLightDiag,
    light_tx: mpsc::Sender<LightCmd>,
    action_tx: mpsc::Sender<McpAction>,
) {
    std::thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(DEFAULT_ADDR) else {
            return;
        };
        for stream in listener.incoming().flatten() {
            handle_request(stream, &app_snap, &light_diag, &light_tx, &action_tx, &ctx);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn post_mcp(addr: std::net::SocketAddr, body: &Value) -> (String, String) {
        let payload = body.to_string();
        let req = format!(
            "POST /mcp HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            payload.len()
        );
        let mut s = TcpStream::connect(addr).unwrap();
        s.write_all(req.as_bytes()).unwrap();
        let mut resp = String::new();
        s.read_to_string(&mut resp).unwrap();
        let (head, rest) = resp.split_once("\r\n\r\n").unwrap();
        (head.lines().next().unwrap().to_owned(), rest.to_owned())
    }

    #[test]
    fn mcp_http_jsonrpc_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let app_snap: SharedAppSnapshot = Arc::new(Mutex::new(AppDiagSnapshot {
            version: "1.5.0".to_owned(),
            mode: "Balanced".to_owned(),
            ..Default::default()
        }));
        let light_diag: SharedLightDiag = Arc::new(Mutex::new(Default::default()));
        let (light_tx, _light_rx) = mpsc::channel();
        let (action_tx, _action_rx) = mpsc::channel();
        let ctx = egui::Context::default();

        let srv = std::thread::spawn(move || {
            for _ in 0..3 {
                let (stream, _) = listener.accept().unwrap();
                handle_request(stream, &app_snap, &light_diag, &light_tx, &action_tx, &ctx);
            }
        });

        let (st1, b1) = post_mcp(addr, &json!({ "jsonrpc": "2.0", "id": 1, "method": "initialize" }));
        assert!(st1.contains("200 OK"));
        let v1: Value = serde_json::from_str(&b1).unwrap();
        assert_eq!(v1["result"]["serverInfo"]["name"], "g-box");

        let (st2, b2) = post_mcp(addr, &json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }));
        assert!(st2.contains("200 OK"));
        let v2: Value = serde_json::from_str(&b2).unwrap();
        assert_eq!(v2["result"]["tools"].as_array().unwrap().len(), 5);

        let (st3, b3) = post_mcp(
            addr,
            &json!({
                "jsonrpc": "2.0",
                "id": 3,
                "method": "tools/call",
                "params": { "name": "gbox_status", "arguments": {} }
            }),
        );
        assert!(st3.contains("200 OK"));
        let v3: Value = serde_json::from_str(&b3).unwrap();
        assert_eq!(v3["result"]["isError"], false);
        let text = v3["result"]["content"][0]["text"].as_str().unwrap();
        let inner: Value = serde_json::from_str(text).unwrap();
        assert_eq!(inner["app"]["version"], "1.5.0");

        srv.join().unwrap();
    }
}
