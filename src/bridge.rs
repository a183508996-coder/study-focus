use anyhow::{Result, anyhow};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tiny_http::{Header, Method, Response, Server};

type Snapshot = Arc<Mutex<(Value, HashMap<String, Instant>)>>;

pub struct Bridge {
    state: Snapshot,
    done: Arc<AtomicBool>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Bridge {
    pub fn bind(port: u16, token: String) -> Result<Self> {
        let server = Server::http(("127.0.0.1", port)).map_err(|error| {
            anyhow!("无法打开浏览器连接端口 {port}，请先退出旧版或其他实例：{error}")
        })?;
        let state = Arc::new(Mutex::new((
            json!({"active":false, "phase":"idle"}),
            HashMap::new(),
        )));
        let done = Arc::new(AtomicBool::new(false));
        let shared = state.clone();
        let finished = done.clone();
        let expected = format!("Bearer {token}");
        let worker = thread::spawn(move || {
            while !finished.load(Ordering::Relaxed) {
                let Ok(Some(request)) = server.recv_timeout(Duration::from_millis(100)) else {
                    continue;
                };
                let header = |key: &str| {
                    request
                        .headers()
                        .iter()
                        .find(|item| item.field.as_str().as_str().eq_ignore_ascii_case(key))
                        .map(|item| item.value.as_str())
                };
                let origin = header("Origin");
                let valid_origin = origin.is_none_or(|value| {
                    value.strip_prefix("chrome-extension://").is_some_and(|id| {
                        id.len() == 32 && id.bytes().all(|byte| (b'a'..=b'p').contains(&byte))
                    })
                });
                let (path, query) = request.url().split_once('?').unwrap_or((request.url(), ""));
                let (status, body) = if !valid_origin {
                    (403, String::new())
                } else if path != "/v1/state" {
                    (404, String::new())
                } else if request.method() == &Method::Options {
                    (204, String::new())
                } else if !header("Authorization")
                    .is_some_and(|value| bool::from(value.as_bytes().ct_eq(expected.as_bytes())))
                {
                    (401, String::new())
                } else if request.method() != &Method::Get {
                    (405, String::new())
                } else {
                    let mut guard = shared.lock().unwrap();
                    if let Some(browser) = query
                        .split('&')
                        .find_map(|entry| entry.strip_prefix("browser="))
                        && matches!(browser, "chrome" | "msedge")
                    {
                        guard.1.insert(browser.to_owned(), Instant::now());
                    }
                    (200, guard.0.to_string())
                };
                let mut response = Response::from_string(body)
                    .with_status_code(status)
                    .with_header(Header::from_bytes("Cache-Control", "no-store").unwrap())
                    .with_header(
                        Header::from_bytes("Content-Type", "application/json; charset=utf-8")
                            .unwrap(),
                    );
                if let Some(origin) = origin.filter(|_| valid_origin) {
                    response = response
                        .with_header(
                            Header::from_bytes("Access-Control-Allow-Origin", origin).unwrap(),
                        )
                        .with_header(Header::from_bytes("Vary", "Origin").unwrap())
                        .with_header(
                            Header::from_bytes("Access-Control-Allow-Headers", "Authorization")
                                .unwrap(),
                        )
                        .with_header(
                            Header::from_bytes("Access-Control-Allow-Methods", "GET, OPTIONS")
                                .unwrap(),
                        );
                }
                let _ = request.respond(response);
            }
        });
        Ok(Self {
            state,
            done,
            worker: Some(worker),
        })
    }

    pub fn publish(&self, value: Value) {
        self.state.lock().unwrap().0 = value;
    }

    pub fn connected(&self, browser: &str) -> bool {
        self.state
            .lock()
            .unwrap()
            .1
            .get(browser)
            .is_some_and(|time| time.elapsed().as_secs() < 75)
    }
}

impl Drop for Bridge {
    fn drop(&mut self) {
        self.done.store(true, Ordering::Relaxed);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}
