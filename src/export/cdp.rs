//! A minimal Chrome DevTools Protocol client: one page target over a WebSocket, one command at a
//! time. Events are skipped, except the page's exceptions and console errors, which are printed.

use serde_json::{Value, json};
use std::net::TcpStream;
use tungstenite::{Message, WebSocket};

type Result<T> = std::result::Result<T, String>;

pub struct Page {
    ws: WebSocket<TcpStream>,
    next: u64,
}

impl Page {
    pub fn connect(url: &str) -> Result<Page> {
        let rest = url.strip_prefix("ws://").ok_or_else(|| format!("DevTools: not a ws:// URL: {url}"))?;
        let host = rest.split('/').next().unwrap_or("");
        let stream = TcpStream::connect(host).map_err(|e| format!("DevTools {host}: {e}"))?;
        let (ws, _) = tungstenite::client(url, stream).map_err(|e| format!("DevTools WebSocket: {e}"))?;
        Ok(Page { ws, next: 1 })
    }

    /// Sends a command and waits for its result.
    pub fn call(&mut self, method: &str, params: Value) -> Result<Value> {
        let id = self.next;
        self.next += 1;
        let msg = json!({"id": id, "method": method, "params": params}).to_string();
        self.ws.send(Message::text(msg)).map_err(|e| format!("DevTools {method}: {e}"))?;
        loop {
            let m = self.ws.read().map_err(|e| format!("DevTools {method}: {e}"))?;
            let Message::Text(t) = m else { continue };
            let v: Value = serde_json::from_str(t.as_str()).map_err(|e| format!("DevTools {method}: {e}"))?;
            if v["id"].as_u64() == Some(id) {
                if let Some(e) = v.get("error") {
                    return Err(format!("DevTools {method}: {}", e["message"].as_str().unwrap_or("error")));
                }
                return Ok(v["result"].clone());
            }
            event(&v);
        }
    }

    /// Evaluates an expression in the page, awaiting a promise; its value.
    pub fn eval(&mut self, expr: &str) -> Result<Value> {
        let r = self.call("Runtime.evaluate", json!({"expression": expr, "awaitPromise": true, "returnByValue": true}))?;
        if let Some(d) = r.get("exceptionDetails") {
            let text = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or("exception");
            return Err(format!("export: {expr}: {text}"));
        }
        Ok(r["result"]["value"].clone())
    }

    /// The page as Chrome draws it, as PNG.
    pub fn screenshot(&mut self) -> Result<Vec<u8>> {
        let r = self.call("Page.captureScreenshot", json!({"format": "png", "fromSurface": true, "optimizeForSpeed": true}))?;
        super::decode_png(r["data"].as_str().ok_or("DevTools screenshot: no data")?)
    }
}

fn event(v: &Value) {
    match v["method"].as_str() {
        Some("Runtime.exceptionThrown") => {
            let d = &v["params"]["exceptionDetails"];
            let text = d["exception"]["description"].as_str().or(d["text"].as_str()).unwrap_or("?");
            eprintln!("Export: page exception: {text}");
        }
        Some("Runtime.consoleAPICalled") if v["params"]["type"] == "error" => {
            let args: Vec<String> = v["params"]["args"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|a| a["value"].as_str().map_or_else(|| a["description"].to_string(), String::from))
                .collect();
            eprintln!("Export: console error: {}", args.join(" "));
        }
        _ => {}
    }
}
