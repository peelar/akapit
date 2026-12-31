//! The site a Markdown file belongs to: where its page lives and how to run the dev server.
//!
//! A site is a folder with an `akapit.toml`:
//!
//! ```toml
//! [site]
//! dev = "pnpm dev"
//! url = "http://localhost:4321"
//!
//! [[collection]]
//! name = "Essays"
//! dir = "src/content/blog"
//! route = "/{slug}"
//! ```

use std::collections::VecDeque;
use std::io::{BufRead, BufReader, Read};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Deserialize;

pub const CONFIG_FILE: &str = "akapit.toml";

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct SiteConfig {
    pub site: Server,
    #[serde(default, rename = "collection")]
    pub collections: Vec<Collection>,
}

#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Server {
    /// The command that starts the dev server, run in the site's folder.
    pub dev: String,
    /// Where the dev server listens.
    pub url: String,
}

/// A folder of Markdown files that become pages.
#[derive(Deserialize, Clone, Debug, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Collection {
    pub name: String,
    pub dir: PathBuf,
    /// The page of a file in this folder. `{slug}` is the front matter `slug` or the file name
    /// without `.md`; `{path}` is the file's path inside the folder without `.md`.
    #[serde(default = "root_route")]
    pub route: String,
    /// The text of a new file. `{title}`, `{slug}` and `{date}` are filled in.
    pub template: Option<String>,
}

fn root_route() -> String {
    "/".into()
}

pub const DEFAULT_TEMPLATE: &str = "---\ntitle: \"{title}\"\ndate: {date}\ndraft: true\n---\n\n";

#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    pub root: PathBuf,
    pub config: SiteConfig,
}

impl Site {
    /// The site that holds `path`: the nearest folder above it with an `akapit.toml`.
    pub fn find(path: &Path) -> Option<Result<Site, String>> {
        let root = path.ancestors().find(|dir| dir.join(CONFIG_FILE).is_file())?;
        Some(Site::load(root))
    }

    pub fn load(root: &Path) -> Result<Site, String> {
        let file = root.join(CONFIG_FILE);
        let text = std::fs::read_to_string(&file).map_err(|e| format!("{}: {e}", file.display()))?;
        let config = toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(Site { root: root.to_path_buf(), config })
    }

    pub fn collection_of(&self, file: &Path) -> Option<&Collection> {
        self.config.collections.iter().find(|c| file.starts_with(self.root.join(&c.dir)))
    }

    pub fn collection_named(&self, name: &str) -> Option<&Collection> {
        self.config.collections.iter().find(|c| c.name.eq_ignore_ascii_case(name))
    }

    /// The dev server address of `file`'s page, or of the home page for a file outside every
    /// collection.
    pub fn url_for(&self, file: &Path, front_slug: Option<&str>) -> String {
        let base = self.config.site.url.trim_end_matches('/');
        let Some(collection) = self.collection_of(file) else { return format!("{base}/") };
        let inside = file.strip_prefix(self.root.join(&collection.dir)).unwrap_or(file).with_extension("");
        let stem = inside.file_name().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let route = collection
            .route
            .replace("{slug}", front_slug.unwrap_or(&stem))
            .replace("{path}", &inside.to_string_lossy().replace('\\', "/"));
        format!("{base}/{}", route.trim_start_matches('/'))
    }
}

/// An `akapit.toml` for the site in `root`, guessed from what is there: the package manager from
/// its lockfile, the port from the framework, every folder under `src/content` or `content`
/// that holds Markdown, and each folder's route from the pages the site defines.
pub fn detect_config(root: &Path) -> String {
    let has = |name: &str| root.join(name).exists();
    let runner = if has("pnpm-lock.yaml") {
        "pnpm"
    } else if has("bun.lock") || has("bun.lockb") {
        "bun"
    } else if has("yarn.lock") {
        "yarn"
    } else {
        "npm run"
    };
    let any = |stem: &str| ["js", "mjs", "ts", "cjs", "mts"].iter().any(|ext| has(&format!("{stem}.{ext}")));
    let (dev, port) = if any("astro.config") {
        (format!("{runner} dev"), 4321)
    } else if any("next.config") {
        (format!("{runner} dev"), 3000)
    } else if has("hugo.toml") || has("hugo.yaml") {
        ("hugo server -D".into(), 1313)
    } else if has("_config.yml") {
        ("bundle exec jekyll serve --livereload".into(), 4000)
    } else if any("eleventy.config") || has(".eleventy.js") {
        (format!("{runner} start"), 8080)
    } else {
        (format!("{runner} dev"), 5173)
    };

    // A page file named like `[slug].astro` stands for many pages. One in a folder named after
    // the collection routes that collection; one at the top routes the first collection that
    // has no folder of its own; a collection with neither shows on the home page.
    let pages = root.join("src/pages");
    let has_dynamic_page = |dir: &Path| {
        std::fs::read_dir(dir).is_ok_and(|entries| {
            entries.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().into_owned();
                name.starts_with('[') && [".astro", ".md", ".mdx", ".tsx", ".jsx", ".svelte", ".vue"].iter().any(|ext| name.ends_with(ext))
            })
        })
    };
    let mut top_page_free = has_dynamic_page(&pages);

    let mut out = format!("[site]\ndev = \"{dev}\"\nurl = \"http://localhost:{port}\"\n");
    for base in ["src/content", "content"] {
        let Ok(entries) = std::fs::read_dir(root.join(base)) else { continue };
        let mut dirs: Vec<PathBuf> = entries.flatten().map(|e| e.path()).filter(|p| p.is_dir() && holds_markdown(p)).collect();
        dirs.sort();
        for dir in dirs {
            let name = dir.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let mut title = name.clone();
            title[..1].make_ascii_uppercase();
            let route = if !pages.is_dir() || has_dynamic_page(&pages.join(&name)) {
                format!("/{name}/{{slug}}")
            } else if std::mem::take(&mut top_page_free) {
                "/{slug}".to_string()
            } else {
                "/".to_string()
            };
            out += &format!(
                "\n[[collection]]\nname = \"{title}\"\ndir = \"{base}/{name}\"\n# The page of a file in this folder, guessed from the site's pages. Change it if it is wrong.\nroute = \"{route}\"\n# What a new file starts with. {{title}}, {{slug}} and {{date}} are filled in.\n# template = \"\"\"\n# ---\n# title: \"{{title}}\"\n# date: {{date}}\n# draft: true\n# ---\n#\n# \"\"\"\n"
            );
        }
    }
    out
}

fn holds_markdown(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| entries.flatten().any(|e| e.path().extension().is_some_and(|ext| ext == "md")))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ServerEvent {
    /// The server answers at its address. `reused` when it was already running.
    Ready { reused: bool },
    Failed(String),
}

const LOG_LINES: usize = 200;

/// A dev server started by, or found running for, one site. Dropping it stops the server if this
/// app started it.
pub struct DevServer {
    stop: Arc<AtomicBool>,
    child_pid: Arc<Mutex<Option<u32>>>,
    log: Arc<Mutex<VecDeque<String>>>,
}

impl DevServer {
    /// Finds the server at `url` or starts `command` in `root`, off the calling thread.
    /// `on_event` is told once when the server answers or fails, and again if it stops later.
    pub fn start(root: &Path, command: &str, url: &str, on_event: impl Fn(ServerEvent) + Send + 'static) -> DevServer {
        let server = DevServer { stop: Arc::default(), child_pid: Arc::default(), log: Arc::default() };
        let (stop, child_pid, log) = (server.stop.clone(), server.child_pid.clone(), server.log.clone());
        let (root, command, url) = (root.to_path_buf(), command.to_string(), url.to_string());
        std::thread::spawn(move || {
            let Some(address) = host_port(&url) else {
                return on_event(ServerEvent::Failed(format!("Cannot read a host and port from {url}")));
            };
            if answers(&address) {
                on_event(ServerEvent::Ready { reused: true });
                // Someone else's server. When it goes away, ours takes its place.
                while answers(&address) {
                    std::thread::sleep(Duration::from_millis(1000));
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                }
            }
            let mut child = match spawn_in_shell(&root, &command) {
                Ok(child) => child,
                Err(e) => return on_event(ServerEvent::Failed(format!("Could not run `{command}`: {e}"))),
            };
            *child_pid.lock().unwrap() = Some(child.id());
            pipe_lines(child.stdout.take(), log.clone());
            pipe_lines(child.stderr.take(), log.clone());

            let started = Instant::now();
            let mut ready = false;
            loop {
                if stop.load(Ordering::Relaxed) {
                    return;
                }
                if let Ok(Some(status)) = child.try_wait() {
                    child_pid.lock().unwrap().take();
                    let tail = tail(&log, 12);
                    let what = if ready { "stopped" } else { "did not start" };
                    return on_event(ServerEvent::Failed(format!("`{command}` {what} ({status}).\n{tail}")));
                }
                if !ready && answers(&address) {
                    ready = true;
                    on_event(ServerEvent::Ready { reused: false });
                }
                if !ready && started.elapsed() > Duration::from_secs(120) {
                    return on_event(ServerEvent::Failed(format!("`{command}` did not answer at {url} within two minutes.\n{}", tail(&log, 12))));
                }
                std::thread::sleep(Duration::from_millis(if ready { 1000 } else { 120 }));
            }
        });
        server
    }

    /// The last lines the server printed.
    pub fn log_tail(&self, lines: usize) -> String {
        tail(&self.log, lines)
    }
}

impl Drop for DevServer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(pid) = self.child_pid.lock().unwrap().take() {
            // Each one by name: a package manager runs its script in a process group of its own,
            // so a signal to the shell's group would not reach the server.
            let family = family(pid).iter().map(u32::to_string).collect::<Vec<_>>();
            Command::new("kill").arg("-TERM").args(family).stderr(Stdio::null()).status().ok();
        }
    }
}

/// The process `pid` and every process started by it or by one of those.
fn family(pid: u32) -> Vec<u32> {
    let listed = Command::new("ps").args(["-axo", "pid=,ppid="]).output().map(|out| String::from_utf8_lossy(&out.stdout).into_owned()).unwrap_or_default();
    let parents: Vec<(u32, u32)> = listed.lines().filter_map(|line| line.trim().split_once(char::is_whitespace)).filter_map(|(child, parent)| Some((child.parse().ok()?, parent.trim().parse().ok()?))).collect();
    let mut family = vec![pid];
    let mut at = 0;
    while at < family.len() {
        let parent = family[at];
        family.extend(parents.iter().filter(|(_, of)| *of == parent).map(|(child, _)| *child));
        at += 1;
    }
    family
}

/// Runs `command` through the user's shell. Started from a terminal, the app already has their
/// `PATH`. Started from the Dock it has a bare one, so the shell runs as a login, interactive
/// shell to load the profile files where pnpm, node and version managers put themselves.
fn spawn_in_shell(root: &Path, command: &str) -> std::io::Result<Child> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let from_terminal = std::env::var_os("TERM").is_some();
    let flags = if from_terminal || shell.ends_with("/sh") { "-c" } else { "-ilc" };
    Command::new(shell)
        .args([flags, command])
        .current_dir(root)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0)
        .spawn()
}

fn pipe_lines(stream: Option<impl Read + Send + 'static>, log: Arc<Mutex<VecDeque<String>>>) {
    let Some(stream) = stream else { return };
    std::thread::spawn(move || {
        for line in BufReader::new(stream).lines().map_while(Result::ok) {
            let mut log = log.lock().unwrap();
            if log.len() == LOG_LINES {
                log.pop_front();
            }
            log.push_back(strip_ansi(&line));
        }
    });
}

fn tail(log: &Mutex<VecDeque<String>>, lines: usize) -> String {
    let log = log.lock().unwrap();
    let skip = log.len().saturating_sub(lines);
    log.iter().skip(skip).cloned().collect::<Vec<_>>().join("\n")
}

/// Dev servers colour their output; the log is shown as plain text.
fn strip_ansi(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            if chars.next() == Some('[') {
                chars.by_ref().find(|c| c.is_ascii_alphabetic());
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// `host:port` of an `http(s)://host[:port]/…` address.
pub fn host_port(url: &str) -> Option<String> {
    let (scheme, rest) = url.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    let has_port = authority.rsplit_once(':').is_some_and(|(_, port)| port.parse::<u16>().is_ok());
    Some(if has_port { authority.to_string() } else { format!("{authority}:{}", if scheme == "https" { 443 } else { 80 }) })
}

/// Whether something accepts connections at `address`. `localhost` can mean IPv4 or IPv6 and a
/// dev server listens on one of them, so every resolved address is tried.
fn answers(address: &str) -> bool {
    let Ok(addresses) = address.to_socket_addrs() else { return false };
    addresses.into_iter().any(|a| TcpStream::connect_timeout(&a, Duration::from_millis(250)).is_ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    fn site() -> Site {
        let config: SiteConfig = toml::from_str(
            r#"
            [site]
            dev = "pnpm dev"
            url = "http://localhost:4321/"

            [[collection]]
            name = "Essays"
            dir = "src/content/blog"
            route = "/{slug}"

            [[collection]]
            name = "Docs"
            dir = "docs"
            route = "/docs/{path}/"

            [[collection]]
            name = "Feed"
            dir = "src/content/feed"
            "#,
        )
        .unwrap();
        Site { root: "/site".into(), config }
    }

    #[test]
    fn a_file_maps_to_its_page_by_the_collection_route() {
        let site = site();
        let url = |file: &str, slug| site.url_for(Path::new(file), slug);
        assert_eq!(url("/site/src/content/blog/pathfinding.md", None), "http://localhost:4321/pathfinding");
        assert_eq!(url("/site/src/content/blog/pathfinding.md", Some("custom")), "http://localhost:4321/custom");
        assert_eq!(url("/site/docs/guides/setup.md", None), "http://localhost:4321/docs/guides/setup/");
        assert_eq!(url("/site/src/content/feed/2026-07-07-paige.md", None), "http://localhost:4321/");
        assert_eq!(url("/site/README.md", None), "http://localhost:4321/");
        assert_eq!(site.collection_named("essays").map(|c| c.dir.as_path()), Some(Path::new("src/content/blog")));
    }

    #[test]
    fn a_typo_in_the_config_is_an_error_not_a_silent_default() {
        let err = toml::from_str::<SiteConfig>("[site]\ndev = \"x\"\nurl = \"http://localhost:1\"\n[[collection]]\nname = \"A\"\ndir = \"a\"\nroutes = \"/\"\n");
        assert!(err.unwrap_err().to_string().contains("routes"));
    }

    #[test]
    fn host_and_port_come_from_the_address() {
        assert_eq!(host_port("http://localhost:4321/blog").as_deref(), Some("localhost:4321"));
        assert_eq!(host_port("https://example.com/x?y").as_deref(), Some("example.com:443"));
        assert_eq!(host_port("http://[::1]:8080").as_deref(), Some("[::1]:8080"));
        assert_eq!(host_port("localhost:4321"), None);
    }

    #[test]
    fn detection_reads_the_framework_package_manager_content_folders_and_routes() {
        let root = std::env::temp_dir().join(format!("akapit-detect-{}", std::process::id()));
        for dir in ["src/content/blog", "src/content/empty", "src/content/feed", "src/content/notes", "src/pages/notes", "src/pages/og"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let files = ["pnpm-lock.yaml", "astro.config.mjs", "src/content/blog/a.md", "src/content/feed/b.md", "src/content/notes/c.md"];
        let pages = ["src/pages/[slug].astro", "src/pages/notes/[...slug].astro", "src/pages/og/[slug].png.ts"];
        for file in files.iter().chain(&pages) {
            std::fs::write(root.join(file), "").unwrap();
        }
        let text = detect_config(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let config: SiteConfig = toml::from_str(&text).unwrap();
        assert_eq!(config.site, Server { dev: "pnpm dev".into(), url: "http://localhost:4321".into() });
        let routes: Vec<(&str, &str)> = config.collections.iter().map(|c| (c.name.as_str(), c.route.as_str())).collect();
        // The top-level page goes to one collection only, and an endpoint such as an image is
        // not a page.
        assert_eq!(routes, [("Blog", "/{slug}"), ("Feed", "/"), ("Notes", "/notes/{slug}")]);
        assert!(config.collections.iter().all(|c| c.template.is_none()), "the template is only a commented example");
    }

    #[test]
    fn a_site_without_a_pages_folder_routes_each_folder_under_its_name() {
        let root = std::env::temp_dir().join(format!("akapit-detect-plain-{}", std::process::id()));
        std::fs::create_dir_all(root.join("content/posts")).unwrap();
        std::fs::write(root.join("content/posts/a.md"), "").unwrap();
        std::fs::write(root.join("hugo.toml"), "").unwrap();
        let text = detect_config(&root);
        std::fs::remove_dir_all(&root).unwrap();
        let config: SiteConfig = toml::from_str(&text).unwrap();
        assert_eq!(config.site.dev, "hugo server -D");
        assert_eq!(config.collections[0].route, "/posts/{slug}");
    }

    fn free_port() -> u16 {
        std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port()
    }

    #[test]
    fn a_server_is_started_reported_ready_and_stopped_with_its_children() {
        let port = free_port();
        let url = format!("http://127.0.0.1:{port}");
        let (tx, rx) = mpsc::channel();
        // As a package manager does, the server runs in a process group of its own. Not Python's
        // `http.server`: it looks up its host's name first, which takes half a minute on some machines.
        let serve = format!("import os, socketserver as s; os.setpgrp(); s.TCPServer.allow_reuse_address = True; s.TCPServer((\"127.0.0.1\", {port}), s.BaseRequestHandler).serve_forever()");
        let command = format!("echo starting; python3 -c '{serve}' & wait");
        let server = DevServer::start(Path::new("/tmp"), &command, &url, move |e| tx.send(e).unwrap());
        assert_eq!(rx.recv_timeout(Duration::from_secs(20)), Ok(ServerEvent::Ready { reused: false }));
        assert!(server.log_tail(5).contains("starting"));

        // A second start for the same address finds the running server instead of spawning one.
        let (tx2, rx2) = mpsc::channel();
        let found = DevServer::start(Path::new("/tmp"), "exit 7", &url, move |e| tx2.send(e).unwrap());
        assert_eq!(rx2.recv_timeout(Duration::from_secs(5)), Ok(ServerEvent::Ready { reused: true }));
        drop(found);
        assert!(answers(&format!("127.0.0.1:{port}")), "dropping a reused server leaves it running");

        // A server that was found and then goes away is replaced by one of our own.
        let (tx3, rx3) = mpsc::channel();
        let heir = DevServer::start(Path::new("/tmp"), &command, &url, move |e| tx3.send(e).unwrap());
        assert_eq!(rx3.recv_timeout(Duration::from_secs(5)), Ok(ServerEvent::Ready { reused: true }));
        drop(server);
        assert_eq!(rx3.recv_timeout(Duration::from_secs(20)), Ok(ServerEvent::Ready { reused: false }));

        drop(heir);
        let gone = (0..50).any(|_| {
            std::thread::sleep(Duration::from_millis(100));
            !answers(&format!("127.0.0.1:{port}"))
        });
        assert!(gone, "the server we started is stopped");
    }

    #[test]
    fn a_command_that_exits_reports_its_output() {
        let url = format!("http://127.0.0.1:{}", free_port());
        let (tx, rx) = mpsc::channel();
        let _server = DevServer::start(Path::new("/tmp"), "echo no such script >&2; exit 3", &url, move |e| tx.send(e).unwrap());
        let Ok(ServerEvent::Failed(message)) = rx.recv_timeout(Duration::from_secs(10)) else { panic!("expected a failure") };
        assert!(message.contains("did not start") && message.contains("no such script"), "{message}");
    }
}
