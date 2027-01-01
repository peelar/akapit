//! The control socket: how the `akapit` command line talks to the running app.
//!
//! One request per connection, as a line of JSON, answered by one line of JSON:
//! `{"cmd":"open","path":"/abs/post.md"}` then `{"ok":true,…}` or `{"ok":false,"error":"…"}`.

use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(tag = "cmd", rename_all = "kebab-case")]
pub enum Request {
    /// Show a file or folder. With `wait`, the answer comes when the file is closed.
    Open {
        #[serde(default)]
        path: Option<PathBuf>,
        #[serde(default)]
        line: Option<usize>,
        #[serde(default)]
        wait: bool,
    },
    /// Create a file from the collection's template and open it.
    New {
        title: String,
        #[serde(default)]
        collection: Option<String>,
        /// The folder the command was run in, to find the site when no file is open.
        #[serde(default)]
        cwd: Option<PathBuf>,
    },
    Status,
    /// The text in the editor, including changes not yet saved.
    Text,
    Selection,
    Replace {
        text: String,
        #[serde(default)]
        target: Target,
    },
    /// Propose a change for the writer to accept or reject. `text` replaces the one place
    /// `find` occurs, else the selection, or with `all` the whole text.
    Suggest {
        text: String,
        #[serde(default)]
        find: Option<String>,
        #[serde(default)]
        all: bool,
        #[serde(default)]
        why: Option<String>,
        #[serde(default)]
        from: Option<String>,
    },
    /// Leave a note on the one place `find` occurs, else on the paragraph at `line`, else on
    /// the selection or the caret's paragraph.
    Note {
        text: String,
        #[serde(default)]
        find: Option<String>,
        #[serde(default)]
        line: Option<usize>,
        #[serde(default)]
        from: Option<String>,
    },
    /// The pending suggestions and notes. With `wait`, the answer comes when the writer adds
    /// or settles one.
    Review {
        #[serde(default)]
        wait: bool,
    },
    /// Accept, or reject and resolve, the items with these ids, or with `all` every suggestion.
    Settle {
        #[serde(default)]
        ids: Vec<u32>,
        #[serde(default)]
        all: bool,
        accept: bool,
    },
    /// Any command the app has, by id. `Commands` lists them.
    Run { id: String },
    Commands,
    /// Switch theme, or list themes when `name` is absent.
    Theme {
        #[serde(default)]
        name: Option<String>,
    },
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Target {
    /// The selected text, or the caret position when nothing is selected.
    #[default]
    Selection,
    All,
}

pub fn ok(mut fields: Value) -> Value {
    if !fields.is_object() {
        fields = json!({});
    }
    fields["ok"] = Value::Bool(true);
    fields
}

pub fn error(message: impl Into<String>) -> Value {
    json!({ "ok": false, "error": message.into() })
}

/// Where the app listens. `AKAPIT_SOCKET` overrides it, so tests and a second instance can have
/// their own.
pub fn socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("AKAPIT_SOCKET") {
        return path.into();
    }
    match std::env::var_os("XDG_RUNTIME_DIR") {
        Some(dir) => PathBuf::from(dir).join("akapit.sock"),
        None => crate::settings::config_dir().join("akapit.sock"),
    }
}

/// Sends one request and waits for its answer. An `Err` of kind `NotFound` or
/// `ConnectionRefused` means the app is not running.
pub fn request(socket: &Path, request: &Request) -> io::Result<Value> {
    let mut stream = UnixStream::connect(socket)?;
    let mut line = serde_json::to_string(request).map_err(io::Error::other)?;
    line.push('\n');
    stream.write_all(line.as_bytes())?;
    let mut answer = String::new();
    BufReader::new(stream).read_line(&mut answer)?;
    if answer.is_empty() {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "Akapit closed the connection without answering"));
    }
    serde_json::from_str(&answer).map_err(io::Error::other)
}

/// Sends the answer to one request, and says whether the client was still there to take it. It
/// may be called long after the request arrived.
pub type Reply = Box<dyn FnOnce(Value) -> bool + Send>;

/// Listens on `socket` and hands each request to `handler` on a background thread. Fails with
/// `AddrInUse` when another instance already answers there.
pub fn serve(socket: &Path, handler: impl Fn(Request, Reply) + Send + Sync + 'static) -> io::Result<()> {
    if UnixStream::connect(socket).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "Akapit is already running"));
    }
    // A socket file nobody answers on was left by an instance that did not exit cleanly.
    std::fs::remove_file(socket).ok();
    if let Some(dir) = socket.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let listener = UnixListener::bind(socket)?;
    let handler = std::sync::Arc::new(handler);
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let handler = handler.clone();
            std::thread::spawn(move || answer(stream, &*handler));
        }
    });
    Ok(())
}

fn answer(stream: UnixStream, handler: &dyn Fn(Request, Reply)) {
    let Ok(mut writer) = stream.try_clone() else { return };
    let mut line = String::new();
    if BufReader::new(stream).read_line(&mut line).is_err() {
        return;
    }
    let reply: Reply = Box::new(move |value: Value| {
        writeln!(writer, "{value}").is_ok()
    });
    match serde_json::from_str::<Request>(&line) {
        Ok(request) => handler(request, reply),
        Err(e) => {
            reply(error(format!("Could not read the request: {e}")));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    fn temp_socket(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("akapit-{name}-{}.sock", std::process::id()))
    }

    #[test]
    fn requests_have_a_stable_wire_shape() {
        let open = Request::Open { path: Some("/a/post.md".into()), line: Some(12), wait: false };
        assert_eq!(serde_json::to_value(&open).unwrap(), json!({"cmd": "open", "path": "/a/post.md", "line": 12, "wait": false}));
        // Hand-written requests can leave optional fields out.
        assert_eq!(serde_json::from_str::<Request>(r#"{"cmd":"open","path":"/a/post.md"}"#).unwrap(), Request::Open { path: Some("/a/post.md".into()), line: None, wait: false });
        assert_eq!(serde_json::from_str::<Request>(r#"{"cmd":"replace","text":"x"}"#).unwrap(), Request::Replace { text: "x".into(), target: Target::Selection });
        assert_eq!(serde_json::from_str::<Request>(r#"{"cmd":"replace","text":"x","target":"all"}"#).unwrap(), Request::Replace { text: "x".into(), target: Target::All });
    }

    #[test]
    fn a_request_reaches_the_handler_and_its_answer_comes_back() {
        let socket = temp_socket("roundtrip");
        serve(&socket, |request, reply| {
            reply(match request {
                Request::Run { id } => ok(json!({ "ran": id })),
                _ => error("unexpected"),
            });
        })
        .unwrap();
        let answer = request(&socket, &Request::Run { id: "focus.on".into() }).unwrap();
        assert_eq!(answer, json!({"ok": true, "ran": "focus.on"}));

        // A second instance must not take over a socket that is being served.
        let second = serve(&socket, |_, reply| _ = reply(ok(json!({}))));
        assert_eq!(second.unwrap_err().kind(), io::ErrorKind::AddrInUse);
        std::fs::remove_file(&socket).ok();
    }

    #[test]
    fn an_answer_can_come_later_and_bad_requests_are_refused() {
        let socket = temp_socket("later");
        let parked: &'static Mutex<Option<Reply>> = Box::leak(Box::default());
        serve(&socket, move |_, reply| *parked.lock().unwrap() = Some(reply)).unwrap();

        let client = {
            let socket = socket.clone();
            std::thread::spawn(move || request(&socket, &Request::Open { path: None, line: None, wait: true }))
        };
        let reply = loop {
            if let Some(reply) = parked.lock().unwrap().take() {
                break reply;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert!(!client.is_finished(), "the client waits until the app answers");
        reply(ok(json!({ "closed": true })));
        assert_eq!(client.join().unwrap().unwrap(), json!({"ok": true, "closed": true}));

        let mut stream = UnixStream::connect(&socket).unwrap();
        stream.write_all(b"{\"cmd\":\"no-such\"}\n").unwrap();
        let mut line = String::new();
        BufReader::new(stream).read_line(&mut line).unwrap();
        let refused: Value = serde_json::from_str(&line).unwrap();
        assert_eq!(refused["ok"], false);

        // A stale socket file from a dead instance is replaced.
        let stale = temp_socket("stale");
        drop(UnixListener::bind(&stale).unwrap());
        assert!(serve(&stale, |_, reply| _ = reply(ok(json!({})))).is_ok());
        std::fs::remove_file(&socket).ok();
        std::fs::remove_file(&stale).ok();
    }
}
