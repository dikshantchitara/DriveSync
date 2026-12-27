use crate::rclone::start_sync;
use crate::state::AppHandle;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

pub const HTTP_PORT: u16 = 48219;

pub fn post_local(path: &str, json_body: &str) {
    let url = format!("http://127.0.0.1:{HTTP_PORT}{path}");
    let _ = ureq::post(&url)
        .timeout(Duration::from_millis(2500))
        .set("Content-Type", "application/json")
        .send_string(json_body);
}

pub fn start_ipc_server(state: AppHandle, ctx_wakeup: std::sync::Arc<std::sync::Mutex<Option<egui::Context>>>) {
    thread::spawn(move || {
        let Ok(listener) = TcpListener::bind(("127.0.0.1", HTTP_PORT)) else {
            return;
        };
        for stream in listener.incoming().flatten() {
            let st = state.clone();
            let wakeup = ctx_wakeup.clone();
            thread::spawn(move || handle_client(stream, st, wakeup));
        }
    });
}

/// Headers and body can arrive in separate packets, and a lost body would turn an
/// automatic start into one that overrides the user's pause.
fn read_request(stream: &mut TcpStream) -> String {
    let mut data = Vec::new();
    let mut buf = [0u8; 4096];
    while data.len() < 64 * 1024 {
        let text = String::from_utf8_lossy(&data);
        if let Some((head, body)) = text.split_once("\r\n\r\n") {
            let want = head
                .lines()
                .filter_map(|l| l.split_once(':'))
                .find(|(k, _)| k.eq_ignore_ascii_case("content-length"))
                .and_then(|(_, v)| v.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if body.len() >= want {
                break;
            }
        }
        match stream.read(&mut buf) {
            Ok(n) if n > 0 => data.extend_from_slice(&buf[..n]),
            _ => break,
        }
    }
    String::from_utf8_lossy(&data).into_owned()
}

fn handle_client(
    mut stream: TcpStream,
    state: AppHandle,
    ctx_wakeup: std::sync::Arc<std::sync::Mutex<Option<egui::Context>>>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    let req = read_request(&mut stream);
    // Browsers send Origin on cross-site posts; our own launcher never does.
    if req.to_ascii_lowercase().contains("\r\norigin:") {
        return;
    }
    let first_line = req.lines().next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_path = parts.next().unwrap_or("/");
    let path = raw_path.split('?').next().unwrap_or("/");

    let body = req.split("\r\n\r\n").nth(1).unwrap_or("{}");

    let (status, resp_json) = match (method, path) {
        ("GET", "/api/state") => {
            let s = state.lock().unwrap();
            let payload = serde_json::json!({
                "connected": s.is_connected(),
                "activeRemote": s.config.remote,
                "sync": s.sync,
                "networkOnline": s.network_online,
            });
            ("200 OK", payload.to_string())
        }
        ("POST", "/api/focus") => {
            let hwnd = {
                let mut s = state.lock().unwrap();
                s.request_focus = true;
                s.main_hwnd
            };
            crate::win::show_and_focus_hwnd(hwnd);
            if let Ok(guard) = ctx_wakeup.lock() {
                if let Some(ctx) = guard.as_ref() {
                    ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                    ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
                    ctx.request_repaint();
                }
            }
            ("200 OK", r#"{"ok":true}"#.to_string())
        }
        ("POST", "/api/sync/start") => {
            let v: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
            let dry = v.get("dryRun").and_then(|x| x.as_bool()).unwrap_or(false);
            let fresh = v.get("fresh").and_then(|x| x.as_bool()).unwrap_or(false);
            let automatic = v.get("automatic").and_then(|x| x.as_bool()).unwrap_or(false);
            let blocked = if automatic {
                state.lock().unwrap().auto_start_blocked()
            } else {
                false
            };
            if blocked {
                ("200 OK", r#"{"ok":true,"started":false}"#.to_string())
            } else {
                start_sync(state.clone(), dry, fresh, !automatic);
                ("200 OK", r#"{"ok":true,"started":true}"#.to_string())
            }
        }
        _ => ("404 Not Found", r#"{"ok":false,"error":"Not found"}"#.to_string()),
    };

    let http = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_json}",
        resp_json.len()
    );
    let _ = stream.write_all(http.as_bytes());
}
