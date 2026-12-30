pub mod playback;
mod project;

use crate::invalid;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::error::Error;
use std::io::{self, Read};
use std::net::{Ipv4Addr, SocketAddrV4};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender};
use std::time::Duration;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

#[derive(Clone, Serialize)]
pub struct Status {
    pub config: PathBuf,
    pub playback: &'static str,
    pub message: String,
    pub preferences: Option<Preferences>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Preferences {
    pub minimize_on_close: bool,
    pub start_with_windows: bool,
}

pub enum Command {
    Status,
    Play,
    Stop,
    Profile(PathBuf),
    Preferences(Preferences),
}

pub struct Message {
    pub command: Command,
    pub reply: SyncSender<Result<Status, String>>,
}

pub struct Studio {
    url: String,
    stopped: Arc<AtomicBool>,
    opened: Arc<AtomicUsize>,
}

impl Studio {
    pub fn open(directory: PathBuf) -> io::Result<(Self, Receiver<Message>)> {
        let server =
            Server::http(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0)).map_err(io::Error::other)?;
        let authority = server.server_addr().to_string();
        let mut random = [0u8; 24];
        getrandom::fill(&mut random).map_err(|error| io::Error::other(error.to_string()))?;
        let token: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        let url = format!("http://{authority}/#{token}");
        let (commands, receiver) = mpsc::sync_channel(16);
        let stopped = Arc::new(AtomicBool::new(false));
        let running = Arc::clone(&stopped);
        let opened = Arc::new(AtomicUsize::new(0));
        let page_requests = Arc::clone(&opened);
        std::thread::Builder::new()
            .name("signalrust-studio".into())
            .spawn(move || {
                let project = Controller {
                    directory,
                    authority,
                    token,
                    commands,
                    opened: page_requests,
                };
                while !running.load(Ordering::Relaxed) {
                    match server.recv_timeout(Duration::from_millis(250)) {
                        Ok(Some(mut request)) => {
                            let result = project.handle(&mut request);
                            let _ = request.respond(result);
                        }
                        Ok(None) => (),
                        Err(_) => break,
                    }
                }
            })?;
        Ok((
            Self {
                url,
                stopped,
                opened,
            },
            receiver,
        ))
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    pub fn opened(&self) -> usize {
        self.opened.load(Ordering::Relaxed)
    }
}

impl Drop for Studio {
    fn drop(&mut self) {
        self.stopped.store(true, Ordering::Relaxed);
    }
}

struct Controller {
    directory: PathBuf,
    authority: String,
    token: String,
    commands: SyncSender<Message>,
    opened: Arc<AtomicUsize>,
}

type Reply = Response<std::io::Cursor<Vec<u8>>>;

impl Controller {
    fn handle(&self, request: &mut Request) -> Reply {
        if header(request, "Host") != Some(self.authority.as_str()) {
            return error(403, "Invalid local address");
        }
        let origin = format!("http://{}", self.authority);
        if header(request, "Origin").is_some_and(|value| value != origin) {
            return error(403, "Invalid origin");
        }
        if *request.method() == Method::Get {
            match request.url() {
                "/" => {
                    self.opened.fetch_add(1, Ordering::Relaxed);
                    return html(include_str!("../../ui/studio/index.html"), false);
                }
                "/studio.css" => {
                    return data(
                        200,
                        "text/css; charset=utf-8",
                        include_bytes!("../../ui/studio/studio.css").to_vec(),
                    );
                }
                "/studio.js" => {
                    return data(
                        200,
                        "text/javascript; charset=utf-8",
                        include_bytes!("../../ui/studio/studio.js").to_vec(),
                    );
                }
                "/layout-editor" => return html(&project::editor(), true),
                _ => (),
            }
        }
        if header(request, "X-SignalRust-Token") != Some(self.token.as_str()) {
            return error(403, "Open Studio from SignalRust to connect to the app");
        }
        self.api(request)
            .unwrap_or_else(|issue| error(400, &issue.to_string()))
    }

    fn api(&self, request: &mut Request) -> io::Result<Reply> {
        match (request.method(), request.url()) {
            (Method::Get, "/api/status") => json_response(self.command(Command::Status)?),
            (Method::Get, "/api/project") => {
                let status = self.command(Command::Status)?;
                json_response(project::read_project(&self.directory, status))
            }
            (Method::Get, "/api/effects") => {
                let path = self.command(Command::Status)?.config;
                json_response(project::effects(&path)?)
            }
            (Method::Get, "/api/devices") => {
                let idle = self.command(Command::Status)?.playback == "stopped";
                json_response(crate::devices::inventory(idle)?)
            }
            (Method::Get, "/api/layout") => {
                let path = self.command(Command::Status)?.config;
                json_response(project::layout(&path)?)
            }
            (Method::Post, "/api/layout") => {
                let draft = body(request)?;
                let path = self.command(Command::Status)?.config;
                project::save_layout(&path, draft)?;
                json_response(json!({ "saved": true }))
            }
            (Method::Post, "/api/preview") => {
                let draft = body(request)?;
                let path = self.command(Command::Status)?.config;
                Ok(data(200, "image/png", project::preview(&path, draft)?))
            }
            (Method::Post, "/api/playback") => {
                let draft = body(request)?;
                let path = self.command(Command::Status)?.config;
                project::apply(&path, draft)?;
                json_response(json!({ "saved": true }))
            }
            (Method::Post, "/api/start") => json_response(self.command(Command::Play)?),
            (Method::Post, "/api/stop") => json_response(self.command(Command::Stop)?),
            (Method::Post, "/api/profile") => {
                let name: String = body(request)?;
                let path = project::profile(&self.directory, &name)?;
                json_response(self.command(Command::Profile(path))?)
            }
            (Method::Post, "/api/preferences") => {
                json_response(self.command(Command::Preferences(body(request)?))?)
            }
            _ => Ok(error(404, "Route not found")),
        }
    }

    fn command(&self, command: Command) -> io::Result<Status> {
        let (reply, result) = mpsc::sync_channel(1);
        self.commands
            .try_send(Message { command, reply })
            .map_err(io::Error::other)?;
        result
            .recv_timeout(Duration::from_secs(4))
            .map_err(io::Error::other)?
            .map_err(io::Error::other)
    }
}

fn body<T: serde::de::DeserializeOwned>(request: &mut Request) -> io::Result<T> {
    const MAX: usize = 256 * 1024;
    if request.body_length().is_some_and(|length| length > MAX) {
        return Err(invalid("Request exceeds 256 KiB"));
    }
    let mut bytes = Vec::new();
    request
        .as_reader()
        .take((MAX + 1) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX {
        return Err(invalid("Request exceeds 256 KiB"));
    }
    serde_json::from_slice(&bytes).map_err(io::Error::other)
}

fn header<'a>(request: &'a Request, name: &str) -> Option<&'a str> {
    request
        .headers()
        .iter()
        .find(|item| item.field.as_str().as_str().eq_ignore_ascii_case(name))
        .map(|item| item.value.as_str())
}

fn json_response(value: impl Serialize) -> io::Result<Reply> {
    Ok(data(200, "application/json", serde_json::to_vec(&value)?))
}

fn error(code: u16, message: &str) -> Reply {
    let body: Value = json!({ "error": message });
    data(code, "application/json", body.to_string().into_bytes())
}

fn data(code: u16, kind: &str, bytes: Vec<u8>) -> Reply {
    Response::from_data(bytes)
        .with_status_code(StatusCode(code))
        .with_header(make_header("Content-Type", kind))
        .with_header(make_header("Cache-Control", "no-store"))
        .with_header(make_header("X-Content-Type-Options", "nosniff"))
        .with_header(make_header("Referrer-Policy", "no-referrer"))
}

fn html(page: &str, editor: bool) -> Reply {
    let policy = if editor {
        "default-src 'none'; script-src 'unsafe-inline'; style-src 'unsafe-inline'; frame-ancestors 'self'; base-uri 'none'"
    } else {
        "default-src 'self'; img-src 'self' blob: data:; frame-ancestors 'none'; base-uri 'none'"
    };
    data(200, "text/html; charset=utf-8", page.as_bytes().to_vec())
        .with_header(make_header("Content-Security-Policy", policy))
        .with_header(make_header("X-Frame-Options", "SAMEORIGIN"))
}

fn make_header(name: &str, value: &str) -> Header {
    Header::from_bytes(name.as_bytes(), value.as_bytes()).expect("valid HTTP header")
}

pub(crate) fn standalone(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let config = match (args.next().as_deref(), args.next()) {
        (None, None) => PathBuf::from("config.toml"),
        (Some("--config"), Some(config)) if args.next().is_none() => PathBuf::from(config),
        _ => return Err(invalid("use studio [--config FILE]").into()),
    };
    let config = std::path::absolute(config)?;
    let directory = config.parent().unwrap_or_else(|| Path::new(".")).to_owned();
    let (studio, requests) = Studio::open(directory)?;
    let mut status = Status {
        config,
        playback: "stopped",
        message: String::new(),
        preferences: None,
    };
    let executable = std::env::current_exe()?;
    let mut player: Option<playback::Playback> = None;
    let mut restart = false;
    crate::STOP.store(false, Ordering::Relaxed);
    ctrlc::set_handler(|| crate::STOP.store(true, Ordering::Relaxed))?;
    println!("{}", studio.url());
    while !crate::STOP.load(Ordering::Relaxed) {
        if let Some(current) = &mut player
            && let Some(message) = current.completed()?
        {
            player = None;
            status.message = message;
            status.playback = "stopped";
        }
        if let Some(current) = &mut player
            && current.refresh_ready()
        {
            status.playback = "playing";
            status.message = "Lighting running.".into();
        }
        if player.is_none() && std::mem::take(&mut restart) {
            match playback::Playback::start(&executable, &status.config) {
                Ok(next) => {
                    player = Some(next);
                    status.playback = "starting";
                    status.message.clear();
                }
                Err(issue) => {
                    status.message = issue.to_string();
                    status.playback = "stopped";
                }
            }
        }
        if let Ok(request) = requests.recv_timeout(Duration::from_millis(150)) {
            let outcome = match request.command {
                Command::Status => Ok(()),
                Command::Profile(path) if player.is_none() => {
                    status.config = path;
                    Ok(())
                }
                Command::Profile(_) => Err("Stop lighting before changing the profile"),
                Command::Preferences(_) => {
                    Err("Windows tray settings are unavailable in this session")
                }
                Command::Play | Command::Stop => {
                    restart = matches!(request.command, Command::Play);
                    if let Some(current) = &mut player {
                        current.stop();
                        status.playback = "stopping";
                    } else if restart {
                        status.playback = "starting";
                        status.message.clear();
                    } else {
                        status.playback = "stopped";
                    }
                    Ok(())
                }
            };
            let _ = request
                .reply
                .send(outcome.map(|()| status.clone()).map_err(str::to_owned));
        }
    }
    if let Some(mut existing) = player {
        existing.stop();
        while existing.completed()?.is_none() {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    Ok(())
}
