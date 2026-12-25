//! The optional AI helper. Talks only to a model on this computer (Brainito, or Ollama itself), only
//! when asked, and never while a deck plays: the music comes first.
use crate::live::{playing, Live};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::time::Duration;

#[derive(Debug, Clone, Deserialize)]
pub struct Place {
    /// Such as `http://127.0.0.1:11436/ollama`.
    url: String,
    /// Brainito asks for one; Ollama does not.
    token: String,
}

#[derive(Debug, Serialize)]
pub struct Model {
    name: String,
    /// Bytes, about what it needs in memory.
    size: u64,
}

/// Only this computer: a song list must not be sent anywhere else by a typing mistake.
fn local(url: &str) -> Result<String, String> {
    let url = url.trim().trim_end_matches('/');
    let host = url.strip_prefix("http://").and_then(|r| r.split('/').next()).unwrap_or_default();
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "80"));
    if ["127.0.0.1", "localhost", "[::1]"].contains(&name) && port.parse::<u16>().is_ok() {
        Ok(url.to_string())
    } else {
        Err("the AI helper only talks to this computer: the address has to start with http://127.0.0.1".into())
    }
}

fn agent() -> ureq::Agent {
    // No redirects and no proxy: an answer must not lead anywhere else.
    ureq::Agent::config_builder().max_redirects(0).proxy(None).timeout_connect(Some(Duration::from_secs(3))).timeout_global(Some(Duration::from_secs(300))).build().into()
}

fn why(e: ureq::Error) -> String {
    match e {
        ureq::Error::StatusCode(401 | 403) => "Brainito did not accept the access key. Copy it again from Brainito's settings.".into(),
        ureq::Error::StatusCode(c) => format!("the AI answered with error {c}"),
        _ => "no AI is running at this address. Open Brainito (or Ollama) and try again.".into(),
    }
}

/// The models that are installed.
#[tauri::command]
pub async fn brain_models(place: Place) -> Result<Vec<Model>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let url = format!("{}/api/tags", local(&place.url)?);
        let mut r = agent().get(&url).header("Authorization", &format!("Bearer {}", place.token.trim())).call().map_err(why)?;
        let v: Value = r.body_mut().read_json().map_err(|e| e.to_string())?;
        let models = v["models"].as_array().cloned().unwrap_or_default();
        Ok(models.iter().filter_map(|m| Some(Model { name: m["name"].as_str()?.into(), size: m["size"].as_u64().unwrap_or(0) })).collect())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Asks once and gives back the answer, shaped by `schema`. Gives up as soon as a deck starts, and
/// the model leaves the memory afterwards.
#[tauri::command]
pub async fn brain_ask(live: tauri::State<'_, Live>, place: Place, model: String, system: String, prompt: String, schema: Value) -> Result<String, String> {
    let session = live.inner().share();
    tauri::async_runtime::spawn_blocking(move || ask(&place, &model, &system, &prompt, schema, &|| playing(&session))).await.map_err(|e| e.to_string())?
}

fn ask(place: &Place, model: &str, system: &str, prompt: &str, schema: Value, busy: &dyn Fn() -> bool) -> Result<String, String> {
    const BUSY: &str = "music is playing, and the AI must not take memory from it. Stop the decks and try again.";
    let url = format!("{}/api/chat", local(&place.url)?);
    if busy() {
        return Err(BUSY.into());
    }
    let send = |body: Value| agent().post(&url).header("Authorization", &format!("Bearer {}", place.token.trim())).send_json(body);
    let messages = json!([{ "role": "system", "content": system }, { "role": "user", "content": prompt }]);
    let r = send(json!({ "model": model, "messages": messages, "format": schema, "stream": true, "keep_alive": 0, "options": { "temperature": 0.2, "num_ctx": 4096 } })).map_err(why)?;
    let mut answer = String::new();
    for line in BufReader::new(r.into_body().into_reader()).lines() {
        let line = line.map_err(|_| "the AI stopped in the middle of its answer".to_string())?;
        if busy() {
            // Hanging up stops the answer; an empty question with no time to live frees the memory.
            let _ = send(json!({ "model": model, "messages": [], "keep_alive": 0 }));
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;
    use std::io::{Read, Write};

    #[test]
    fn only_this_computer_is_asked() {
        assert_eq!(local("http://127.0.0.1:11436/ollama/ ").unwrap(), "http://127.0.0.1:11436/ollama");
        assert!(local("http://localhost:11434").is_ok());
        for bad in ["http://example.com", "https://127.0.0.1", "http://127.0.0.1.example.com", "http://127.0.0.1@example.com:80", "http://127.0.0.1:80@example.com", ""] {
            assert!(local(bad).is_err(), "{bad}");
        }
    }

    /// A stand-in for the model: answers one request after the other with these lines.
    fn stand_in(lines: &'static str) -> (Place, std::sync::mpsc::Receiver<String>) {
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", server.local_addr().unwrap());
        let (send, heard) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for mut c in server.incoming().flatten() {
                let mut buf = vec![0; 65_536];
                let mut n = 0;
                loop {
                    n += c.read(&mut buf[n..]).unwrap_or(0);
                    let text = String::from_utf8_lossy(&buf[..n]).to_string();
                    let want = text.to_lowercase().split("content-length: ").nth(1).and_then(|r| r.split("\r\n").next()?.parse::<usize>().ok()).unwrap_or(0);
                    let chunks = text.to_lowercase().contains("transfer-encoding: chunked");
                    if chunks && !text.ends_with("0\r\n\r\n") {
                        continue;
                    }
                    if text.split_once("\r\n\r\n").is_some_and(|(_, b)| b.len() >= want) {
                        let _ = send.send(text.replace("\": ", "\":"));
                        break;
                    }
                }
                let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{lines}", lines.len());
            }
        });
        (Place { url, token: "key".into() }, heard)
    }
    const LINES: &str = "{\"message\":{\"content\":\"{\\\"a\\\":\"}}\n{\"message\":{\"content\":\"1}\"},\"done\":true}\n";

    #[test]
    fn an_answer_is_put_together_and_the_model_does_not_stay() {
        let (place, heard) = stand_in(LINES);
        assert_eq!(ask(&place, "m", "s", "p", json!({}), &|| false).unwrap(), r#"{"a":1}"#);
        let sent = heard.recv().unwrap();
        assert!(sent.contains(r#""keep_alive":0"#) && sent.contains("Bearer key"));
    }

    #[test]
    fn music_comes_before_the_ai() {
        let (place, heard) = stand_in(LINES);
        assert!(ask(&place, "m", "s", "p", json!({}), &|| true).unwrap_err().contains("music is playing"));
        assert!(heard.try_recv().is_err(), "nothing was even asked");
        // A deck starts while the answer is coming.
        let looks = Cell::new(0);
        let started = || looks.replace(looks.get() + 1) > 0;
        assert!(ask(&place, "m", "s", "p", json!({}), &started).is_err());
        assert!(heard.recv().unwrap().contains(r#""stream":true"#) && heard.recv().unwrap().contains(r#""messages":[]"#), "and frees the memory");
    }
}
