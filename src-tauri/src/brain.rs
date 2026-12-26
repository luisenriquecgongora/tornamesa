//! The optional AI helper. Models belong to SyntheticBrain, the model manager our apps share: Tornamesa asks
//! it which model is active and uses that one, so there is never a second copy in memory. It works the way
//! Yapper and the companion do. Never while a deck plays: the music comes first.
//!
//! SyntheticBrain was called Brainito; its app id, file names and `/health` answer still say so.
use crate::live::{lock, playing, Live};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, ErrorKind};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const PORT: u16 = 11_436;
const APP_ID: &str = "com.plaatoos.brainito";
const EXE: &str = "brainito-desktop.exe";
/// How Tornamesa appears in SyntheticBrain's history, which takes it from the Referer.
const NAME: &str = "tornamesa";
/// Another app that used the model this recently is likely to want it again.
const IN_USE_S: f64 = 600.0;

/// Where SyntheticBrain answers, and its access key. The key is read when needed, only ever sent to
/// this computer, and never shown or logged.
#[derive(Clone)]
struct Gateway {
    url: String,
    token: Option<String>,
}

/// The model Tornamesa had loaded, to be freed again.
#[derive(Default)]
pub struct Brain(Arc<Mutex<Option<String>>>);

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BrainNow {
    installed: bool,
    running: bool,
    /// The model active in SyntheticBrain, and whether it is downloaded.
    model: String,
    ready: bool,
    /// Bytes on disk, about what it takes in memory.
    size: u64,
    /// Already in memory, for example for Yapper.
    loaded: bool,
    /// Its licence allows commercial use.
    allowed: bool,
}

fn folder() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|h| h.join("Library").join("Application Support"))
    } else {
        std::env::var_os("XDG_DATA_HOME").map(PathBuf::from).or_else(|| home().map(|h| h.join(".local").join("share")))
    };
    base.map(|b| b.join(APP_ID))
}

fn program() -> Option<PathBuf> {
    let base = |n: &str| std::env::var_os(n).map(PathBuf::from);
    let local = base("LOCALAPPDATA").into_iter().flat_map(|d| [d.join("SyntheticBrain"), d.join("Programs").join("SyntheticBrain")]);
    local.chain(base("ProgramFiles").map(|d| d.join("SyntheticBrain"))).map(|d| d.join(EXE)).find(|p| p.is_file())
}

fn port(settings: &str) -> u16 {
    serde_json::from_str::<Value>(settings).ok().and_then(|v| v["port"].as_u64()).and_then(|p| u16::try_from(p).ok()).filter(|p| *p > 0).unwrap_or(PORT)
}

fn key(text: &str) -> Option<String> {
    let t = text.trim();
    ((32..=128).contains(&t.len()) && t.chars().all(|c| c.is_ascii_hexdigit())).then(|| t.to_string())
}

/// Non-commercial models are left out, as in Yapper. Unknown licences pass.
fn commercial(licence: &str) -> bool {
    let l = licence.to_lowercase();
    !["research license", "non-commercial", "noncommercial", "non commercial", "cc-by-nc", "cc by-nc"].iter().any(|m| l.contains(m))
}

fn agent(seconds: u64) -> ureq::Agent {
    // No redirects and no proxy: nothing may leave this computer.
    ureq::Agent::config_builder().max_redirects(0).proxy(None).timeout_connect(Some(Duration::from_secs(2))).timeout_global(Some(Duration::from_secs(seconds))).build().into()
}

fn why(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(401 | 403) => "SyntheticBrain did not accept Tornamesa. Restart SyntheticBrain and try again.".into(),
        ureq::Error::StatusCode(c) => format!("SyntheticBrain answered with error {c}"),
        ureq::Error::ConnectionFailed => "SyntheticBrain is not running. Open it and try again.".into(),
        ureq::Error::Io(e) if e.kind() == ErrorKind::ConnectionRefused => "SyntheticBrain is not running. Open it and try again.".into(),
        ureq::Error::Timeout(_) => "SyntheticBrain took too long to answer. Try again.".into(),
        ureq::Error::Io(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) => "SyntheticBrain took too long to answer. Try again.".into(),
        e => format!("SyntheticBrain stopped answering: {e}"),
    }
}

impl Gateway {
    fn find() -> Self {
        let read = |f: &str| folder().and_then(|d| std::fs::read_to_string(d.join(f)).ok()).unwrap_or_default();
        Gateway { url: format!("http://127.0.0.1:{}", port(&read("settings.json"))), token: key(&read("api_token")) }
    }

    fn bearer(&self) -> Result<String, String> {
        self.token.as_ref().map(|t| format!("Bearer {t}")).ok_or_else(|| "SyntheticBrain has not been set up on this computer yet. Open it once.".into())
    }

    fn get(&self, path: &str) -> Result<Value, String> {
        // It looks at the hardware for some answers, which is slow just after it starts.
        let mut r = agent(60).get(format!("{}{path}", self.url)).header("Authorization", self.bearer()?).header("Referer", NAME).call().map_err(why)?;
        r.body_mut().read_json().map_err(why)
    }

    fn post(&self, path: &str, body: &Value, seconds: u64) -> Result<ureq::http::Response<ureq::Body>, String> {
        agent(seconds).post(format!("{}{path}", self.url)).header("Authorization", self.bearer()?).header("Referer", NAME).send_json(body).map_err(why)
    }

    fn running(&self) -> bool {
        let health = agent(2).get(format!("{}/health", self.url)).call().ok().and_then(|mut r| r.body_mut().read_json::<Value>().ok());
        health.is_some_and(|h| h["service"] == "brainito" || h["service"] == "syntheticbrain")
    }

    fn now(&self) -> Result<BrainNow, String> {
        if !self.running() {
            return Ok(BrainNow { installed: program().is_some(), ..Default::default() });
        }
        let v = self.get("/api/models")?;
        if v["provider_running"] == false {
            return Err("SyntheticBrain is open, but its model engine is stopped. Start it there.".into());
        }
        let model = v["active"].as_str().unwrap_or_default().to_string();
        let named = |list: &str| v[list].as_array().and_then(|l| l.iter().find(|m| m["name"] == model.as_str()).cloned());
        let installed = named("installed");
        let allowed = installed.is_none() || {
            let show = self.post("/ollama/api/show", &json!({ "model": model }), 10).ok().and_then(|mut r| r.body_mut().read_json::<Value>().ok()).unwrap_or_default();
            let text = show["license"].as_array().map_or_else(|| show["license"].as_str().unwrap_or_default().to_string(), |l| l.iter().filter_map(Value::as_str).collect::<Vec<_>>().join("\n"));
            commercial(&text)
        };
        let size = installed.as_ref().and_then(|m| m["size"].as_u64()).unwrap_or(0);
        Ok(BrainNow { installed: true, running: true, ready: installed.is_some(), size, loaded: named("loaded").is_some(), allowed, model })
    }

    /// Frees the model Tornamesa loaded, unless another app used it lately. In doubt it stays:
    /// SyntheticBrain lets go of it by itself after some idle time.
    fn release(&self, model: &str) -> Result<(), String> {
        let v = self.get("/api/history?page_size=100")?;
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0.0, |d| d.as_secs_f64());
        let runs = v["items"].as_array().ok_or("no history")?;
        let shared = runs.iter().any(|r| r["resolved_model"] == model && r["origin"] != NAME && r["created_at"].as_f64().is_none_or(|t| t >= now - IN_USE_S));
        if !shared {
            self.post("/api/models/unload", &json!({ "name": model }), 15)?;
        }
        Ok(())
    }

    fn ask(&self, ours: &Mutex<Option<String>>, system: &str, prompt: &str, schema: &Value, busy: &dyn Fn() -> bool) -> Result<String, String> {
        const BUSY: &str = "music is playing, and the AI must not take memory from it. Stop the decks and try again.";
        if busy() {
            return Err(BUSY.into());
        }
        let now = self.now()?;
        if !now.running {
            return Err("SyntheticBrain is not running. Open it and try again.".into());
        }
        if !now.ready {
            return Err(format!("the active model {} is not downloaded. Choose or download one in SyntheticBrain.", now.model));
        }
        if !now.allowed {
            return Err(format!("the licence of {} does not allow commercial use. Choose another model in SyntheticBrain.", now.model));
        }
        if !now.loaded {
            *lock(ours) = Some(now.model.clone());
        }
        // The same context as every other app, or the engine would load the model a second time.
        let context = self.get("/api/status")?["num_ctx"].as_u64().unwrap_or(8_192);
        let messages = json!([{ "role": "system", "content": system }, { "role": "user", "content": prompt }]);
        let body = json!({ "model": now.model, "messages": messages, "format": schema, "stream": true, "think": false, "options": { "temperature": 0.2, "num_ctx": context, "num_predict": 1_000 } });
        let r = self.post("/ollama/api/chat", &body, 180)?;
        let mut answer = String::new();
        for line in BufReader::new(r.into_body().into_reader()).lines() {
            let line = line.map_err(|_| "the AI stopped in the middle of its answer".to_string())?;
            if busy() {
                // Hanging up here stops the answer.
                return Err(BUSY.into());
            }
            let v: Value = serde_json::from_str(&line).unwrap_or_default();
            if let Some(e) = v["error"].as_str() {
                return Err(format!("the AI could not answer: {e}"));
            }
            answer.push_str(v["message"]["content"].as_str().unwrap_or_default());
            if v["done"] == true {
                return Ok(answer);
            }
        }
        Err("the AI stopped in the middle of its answer".into())
    }
}

async fn work<T: Send + 'static>(f: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(f).await.map_err(|e| e.to_string())?
}

/// Whether SyntheticBrain is there and which model it has chosen.
#[tauri::command]
pub async fn brain_state() -> Result<BrainNow, String> {
    work(|| Gateway::find().now()).await
}

/// Opens SyntheticBrain: in the background to answer, or as a window to choose a model.
#[tauri::command]
pub async fn brain_open(window: bool) -> Result<(), String> {
    work(move || {
        let exe = program().ok_or("SyntheticBrain is not installed on this computer.")?;
        let mut c = std::process::Command::new(exe);
        if !window {
            c.arg("--background");
        }
        c.spawn().map_err(|e| format!("SyntheticBrain could not start: {e}"))?;
        for _ in 0..60 {
            if Gateway::find().running() {
                return Ok(());
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        Err("SyntheticBrain did not start. Open it from the Start menu to see why.".into())
    })
    .await
}

/// Asks once and gives back the answer, shaped by `schema`. Gives up as soon as a deck starts.
#[tauri::command]
pub async fn brain_ask(live: tauri::State<'_, Live>, brain: tauri::State<'_, Brain>, system: String, prompt: String, schema: Value) -> Result<String, String> {
    let (session, ours) = (live.share(), brain.0.clone());
    work(move || Gateway::find().ask(&ours, &system, &prompt, &schema, &|| playing(&session))).await
}

/// The job is done: free the model if Tornamesa was the one to load it.
#[tauri::command]
pub async fn brain_done(brain: tauri::State<'_, Brain>) -> Result<(), String> {
    let model = lock(&brain.0).take();
    work(move || model.map_or(Ok(()), |m| Gateway::find().release(&m))).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::{Read, Write};

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn the_gateway_is_found_the_way_our_other_apps_do() {
        assert_eq!((port(r#"{"port":12000}"#), port("{}"), port("broken"), port(r#"{"port":0}"#)), (12_000, PORT, PORT, PORT));
        assert_eq!(key(&format!("{TOKEN}\n")).as_deref(), Some(TOKEN));
        assert_eq!((key(""), key("not a key, but long enough to be one")), (None, None));
        assert!(commercial("Apache License 2.0") && commercial("") && !commercial("Qwen RESEARCH LICENSE AGREEMENT"));
    }

    /// A stand-in for SyntheticBrain. `loaded` and `others` say what is in memory and who else used it.
    fn stand_in(loaded: bool, others: bool) -> (Gateway, std::sync::mpsc::Receiver<String>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let (send, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut c in server.incoming().flatten() {
                let (mut text, mut buf) = (String::new(), [0; 4_096]);
                loop {
                    let n = c.read(&mut buf).unwrap_or(0);
                    text.push_str(&String::from_utf8_lossy(&buf[..n]));
                    let low = text.to_lowercase();
                    let want = low.split("content-length: ").nth(1).and_then(|r| r.split("\r\n").next()?.parse::<usize>().ok()).unwrap_or(0);
                    let whole = text.split_once("\r\n\r\n").is_some_and(|(_, b)| if low.contains("transfer-encoding: chunked") { b.ends_with("0\r\n\r\n") } else { b.len() >= want });
                    if n == 0 || whole {
                        break;
                    }
                }
                let path = text.split(' ').nth(1).unwrap_or_default().to_string();
                let models = json!([{ "name": "m", "size": 7 }]);
                let answer = match path.split('?').next().unwrap() {
                    "/health" => json!({ "service": "brainito" }).to_string(),
                    "/api/models" => json!({ "active": "m", "provider_running": true, "installed": models, "loaded": if loaded { models.clone() } else { json!([]) } }).to_string(),
                    "/api/status" => json!({ "num_ctx": 4_096 }).to_string(),
                    "/api/history" => json!({ "items": if others { json!([{ "resolved_model": "m", "origin": "yapper", "created_at": 9e9 }]) } else { json!([]) } }).to_string(),
                    "/ollama/api/chat" => "{\"message\":{\"content\":\"{\\\"a\\\":\"}}\n{\"message\":{\"content\":\"1}\"},\"done\":true}\n".to_string(),
                    _ => "{}".to_string(),
                };
                let _ = send.send(text.replace("\": ", "\":"));
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{answer}", answer.len());
            }
        });
        (Gateway { url, token: Some(TOKEN.into()) }, heard)
    }
    fn paths(heard: &std::sync::mpsc::Receiver<String>) -> Vec<String> {
        heard.try_iter().map(|t| t.split(' ').nth(1).unwrap_or_default().to_string()).collect()
    }

    #[test]
    fn the_active_model_answers_with_everybody_s_settings() {
        let (g, heard) = stand_in(false, false);
        let ours = Mutex::new(None);
        assert_eq!(g.ask(&ours, "s", "p", &json!({}), &|| false).unwrap(), r#"{"a":1}"#);
        let chat = heard.try_iter().find(|t| t.contains("/ollama/api/chat")).unwrap();
        assert!(chat.contains(r#""model":"m""#) && chat.contains(r#""num_ctx":4096"#) && chat.contains("tornamesa"), "{chat}");
        assert_eq!(ours.lock().unwrap().as_deref(), Some("m"), "loaded for us, so ours to free");
        g.release("m").unwrap();
        assert!(paths(&heard).iter().any(|p| p == "/api/models/unload"));
    }

    #[test]
    fn only_a_closed_gateway_is_called_not_running() {
        // A port that was just given back: nobody listens there.
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let closed = Gateway { url: format!("http://127.0.0.1:{port}"), token: Some(TOKEN.into()) };
        assert!(!closed.running());
        assert!(why(ureq::Error::Io(ErrorKind::ConnectionRefused.into())).contains("not running"));
        assert!(why(ureq::Error::Io(ErrorKind::TimedOut.into())).contains("too long"));
        assert!(why(ureq::Error::Io(ErrorKind::ConnectionReset.into())).contains("stopped answering"));
    }

    #[test]
    fn a_model_another_app_uses_stays() {
        let (g, heard) = stand_in(true, true);
        let ours = Mutex::new(None);
        g.ask(&ours, "s", "p", &json!({}), &|| false).unwrap();
        assert!(ours.lock().unwrap().is_none(), "it was there before");
        g.release("m").unwrap();
        assert!(!paths(&heard).iter().any(|p| p == "/api/models/unload"));
    }

    /// Times the real SyntheticBrain, which must be running: `TORNAMESA_BRAIN_CHECK=1 cargo test real_brain -- --nocapture`.
    #[test]
    fn real_brain() {
        if std::env::var_os("TORNAMESA_BRAIN_CHECK").is_none() {
            return;
        }
        let g = Gateway::find();
        let time = |what: &str, f: &dyn Fn() -> String| {
            let at = std::time::Instant::now();
            let said = f();
            println!("{what}: {:.1} s {said}", at.elapsed().as_secs_f32());
        };
        for path in ["/v1/models", "/api/models", "/api/status", "/ollama/api/ps", "/ollama/api/tags"] {
            time(path, &|| g.get(path).map_or_else(|e| e, |v| v.to_string().chars().take(160).collect()));
        }
        let ours = Mutex::new(None);
        let schema = json!({ "type": "object", "properties": { "genre": { "type": "string" } }, "required": ["genre"] });
        for _ in 0..2 {
            time("answer", &|| g.ask(&ours, "Answer in JSON.", "The genre of Daft Punk - One More Time?", &schema, &|| false).unwrap_or_else(|e| e));
        }
        let model = ours.lock().unwrap().take();
        time("release", &|| model.as_ref().map_or("nothing to free".into(), |m| format!("{:?}", g.release(m))));
    }

    #[test]
    fn music_comes_before_the_ai() {
        let (g, heard) = stand_in(false, false);
        let ours = Mutex::new(None);
        assert!(g.ask(&ours, "s", "p", &json!({}), &|| true).unwrap_err().contains("music is playing"));
        assert!(paths(&heard).is_empty(), "nothing was even asked");
        // A deck starts while the answer is coming.
        let looks = Cell::new(0);
        let started = || looks.replace(looks.get() + 1) > 0;
        assert!(g.ask(&ours, "s", "p", &json!({}), &started).unwrap_err().contains("music is playing"));
        assert!(ours.lock().unwrap().is_some(), "still to be freed");
    }
}
