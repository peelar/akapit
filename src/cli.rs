//! The `margin` command line: it starts the app, or tells the running one what to do.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ipc::{self, Request, Target};
use crate::site;
use crate::state::{Launch, ViewMode};

pub const HELP: &str = "\
Margin: a Markdown editor for writing posts, driven from the window or from here.

Usage: margin [PATH]                 Open a file or folder (starts Margin if needed)
       margin <command> [--json]

Files
  open PATH [--line N] [--wait]      Open a file or folder. --wait returns when the file is closed
  new TITLE [--in COLLECTION]        Create a post from the site's template and open it
  save                               Save now

What the writer sees (these need Margin running)
  status                             File, title, word count, caret, section, view, site page
  text                               The text in the editor, unsaved changes included
  selection                          The selected text
  replace [--all] [TEXT]             Replace the selection (or everything) with TEXT or stdin
  view write|preview|site            Editor alone, beside the rendered Markdown, or beside the site
  focus [on|off]                     Focus mode
  theme [NAME]                       Switch theme, or list themes
  site start|stop|reload|browser     The site's dev server and page
  run ID                             Any command by id
  commands                           List command ids, titles and shortcuts
  quit

Setup and checks
  init [DIR] [--force]               Write a margin.toml for the site in DIR
  snap OUT.png [PATH] [--view V] [--theme T] [--focus] [--size WxH]
                                     Render the window to a PNG without opening it

Every command takes --json for machine-readable output. Edits made to the file on disk show up
in the editor at once, and the editor saves as you type, so an agent can also just edit the file.
";

#[derive(Debug, PartialEq)]
pub enum Invocation {
    /// Run the app in this process. `rune_args` are for the framework's own flags.
    Gui { launch: Launch, rune_args: Vec<String> },
    /// Tell the running app something, starting it first when `start` is set.
    Send { request: Request, start: bool, json: bool },
    Init { dir: PathBuf, force: bool },
    /// Render to a PNG in a child process, so the child's own arguments say it is headless.
    Snap { args: Vec<String> },
    Print(String),
    Fail(String),
}

pub fn parse(args: &[String], cwd: &Path) -> Invocation {
    let json = args.iter().any(|a| a == "--json");
    let args: Vec<&str> = args.iter().map(String::as_str).filter(|a| *a != "--json").collect();
    let absolute = |path: &str| cwd.join(path);
    let send = |request, start| Invocation::Send { request, start, json };
    let run = |id: &str| send(Request::Run { id: id.to_string() }, false);
    let Some((&first, rest)) = args.split_first() else {
        return send(Request::Open { path: None, line: None, wait: false }, true);
    };
    match first {
        "help" | "--help" | "-h" => Invocation::Print(HELP.into()),
        "--version" | "-V" => Invocation::Print(format!("margin {}\n", env!("CARGO_PKG_VERSION"))),
        "open" => {
            let (flags, paths) = split_flags(rest, &["--line"]);
            let line = match flag_value(&flags, "--line").map(str::parse::<usize>) {
                Some(Ok(line)) => Some(line),
                Some(Err(_)) => return Invocation::Fail("--line takes a line number.".into()),
                None => None,
            };
            let [path] = paths[..] else { return Invocation::Fail("Usage: margin open PATH [--line N] [--wait]".into()) };
            send(Request::Open { path: Some(absolute(path)), line, wait: flags.iter().any(|(f, _)| *f == "--wait") }, true)
        }
        "new" => {
            let (flags, words) = split_flags(rest, &["--in"]);
            if words.is_empty() {
                return Invocation::Fail("Usage: margin new TITLE [--in COLLECTION]".into());
            }
            send(Request::New { title: words.join(" "), collection: flag_value(&flags, "--in").map(str::to_string), cwd: Some(cwd.to_path_buf()) }, true)
        }
        "status" => send(Request::Status, false),
        "text" => send(Request::Text, false),
        "selection" => send(Request::Selection, false),
        "commands" => send(Request::Commands, false),
        "replace" => {
            let (flags, words) = split_flags(rest, &[]);
            let target = if flags.iter().any(|(f, _)| *f == "--all") { Target::All } else { Target::Selection };
            let text = match words[..] {
                [] | ["-"] => {
                    let mut text = String::new();
                    if let Err(e) = io::stdin().read_to_string(&mut text) {
                        return Invocation::Fail(format!("Could not read the text from stdin: {e}"));
                    }
                    text
                }
                _ => words.join(" "),
            };
            send(Request::Replace { text, target }, false)
        }
        "view" => match rest.first().and_then(|v| ViewMode::from_id(v)) {
            Some(view) => run(&format!("view.{}", view.id())),
            None => Invocation::Fail("Usage: margin view write|preview|site".into()),
        },
        "focus" => match rest.first().copied() {
            None | Some("toggle") => run("focus.toggle"),
            Some("on") => run("focus.on"),
            Some("off") => run("focus.off"),
            Some(_) => Invocation::Fail("Usage: margin focus [on|off]".into()),
        },
        "theme" => send(Request::Theme { name: rest.first().map(|name| name.to_string()) }, false),
        "site" => match rest.first().copied() {
            Some(action @ ("start" | "stop" | "reload" | "browser")) => run(&format!("site.{action}")),
            _ => Invocation::Fail("Usage: margin site start|stop|reload|browser".into()),
        },
        "save" => run("file.save"),
        "quit" => run("app.quit"),
        "run" => match rest.first() {
            Some(id) => run(id),
            None => Invocation::Fail("Usage: margin run ID. `margin commands` lists the ids.".into()),
        },
        "init" => {
            let (flags, dirs) = split_flags(rest, &[]);
            Invocation::Init { dir: dirs.first().map_or_else(|| cwd.to_path_buf(), |d| absolute(d)), force: flags.iter().any(|(f, _)| *f == "--force") }
        }
        "snap" => {
            let (flags, positional) = split_flags(rest, &["--view", "--theme", "--size"]);
            let Some((out, path)) = positional.split_first() else {
                return Invocation::Fail("Usage: margin snap OUT.png [PATH] [--view V] [--theme T] [--focus] [--size WxH]".into());
            };
            // A second of virtual time lets the first frame's timers and glides finish.
            let mut args = vec!["--snap".to_string(), absolute(out).to_string_lossy().into_owned(), "--settle".to_string(), "--at".to_string(), "1".to_string()];
            if let Some(path) = path.first() {
                args.extend(["--open".to_string(), absolute(path).to_string_lossy().into_owned()]);
            }
            for (flag, value) in flags {
                args.push(flag.to_string());
                args.extend(value.map(str::to_string));
            }
            Invocation::Snap { args }
        }
        flag if flag.starts_with("--") => gui_with_flags(&args, cwd),
        // A bare word that names nothing on disk is more likely a mistyped command than a new
        // file, which `margin open` still creates.
        word if rest.is_empty() && !word.contains(['/', '.']) && !absolute(word).exists() => {
            Invocation::Fail(format!("`{word}` is not a margin command or a file here. Run `margin help` to see the commands."))
        }
        path if rest.is_empty() => send(Request::Open { path: Some(absolute(path)), line: None, wait: false }, true),
        other => Invocation::Fail(format!("`{other}` is not a margin command. Run `margin help` to see them.")),
    }
}

/// Splits arguments into `--flags` (with the value of those listed in `valued`) and the rest.
fn split_flags<'a>(args: &[&'a str], valued: &[&str]) -> (Vec<(&'a str, Option<&'a str>)>, Vec<&'a str>) {
    let (mut flags, mut rest) = (Vec::new(), Vec::new());
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        if arg.starts_with("--") {
            flags.push((arg, if valued.contains(&arg) { iter.next() } else { None }));
        } else {
            rest.push(arg);
        }
    }
    (flags, rest)
}

fn flag_value<'a>(flags: &[(&str, Option<&'a str>)], name: &str) -> Option<&'a str> {
    flags.iter().find(|(flag, _)| *flag == name).and_then(|(_, value)| *value)
}

/// A headless run: Margin's own flags say what to show, and the rest go to the framework
/// (`--snap out.png`, `--tree`, `--script steps.json`, `--size 1200x800`).
fn gui_with_flags(args: &[&str], cwd: &Path) -> Invocation {
    let mut launch = Launch { headless: true, ..Launch::default() };
    let mut rune_args = Vec::new();
    let mut iter = args.iter().copied();
    while let Some(arg) = iter.next() {
        match arg {
            "--open" => launch.open = iter.next().map(|p| cwd.join(p)),
            "--view" => launch.view = iter.next().and_then(ViewMode::from_id),
            "--theme" => launch.theme = iter.next().map(str::to_string),
            "--focus" => launch.focus = true,
            "--palette" => launch.palette = true,
            other => rune_args.push(other.to_string()),
        }
    }
    Invocation::Gui { launch, rune_args }
}

/// Carries out everything except running the app itself.
pub fn execute(invocation: Invocation) -> ExitCode {
    match invocation {
        Invocation::Gui { .. } => unreachable!("the app is started by main"),
        Invocation::Print(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Invocation::Fail(message) => fail(&message, 2),
        Invocation::Init { dir, force } => init(&dir, force),
        Invocation::Snap { args } => match std::env::current_exe().and_then(|exe| Command::new(exe).args(args).status()) {
            Ok(status) if status.success() => ExitCode::SUCCESS,
            Ok(_) => ExitCode::FAILURE,
            Err(e) => fail(&format!("Could not render: {e}"), 1),
        },
        Invocation::Send { request, start, json } => {
            let socket = ipc::socket_path();
            let answer = match ipc::request(&socket, &request) {
                Err(e) if not_running(&e) && start => start_app(&socket, &request).and_then(|()| ipc::request(&socket, &request)),
                other => other,
            };
            match answer {
                Ok(answer) if answer["ok"] == true => {
                    print_answer(&request, &answer, json);
                    ExitCode::SUCCESS
                }
                Ok(answer) if json => {
                    println!("{answer}");
                    ExitCode::FAILURE
                }
                Ok(answer) => fail(answer["error"].as_str().unwrap_or("Margin could not do that."), 1),
                Err(e) if not_running(&e) => fail("Margin is not running. Start it with `margin` or `margin open FILE`.", 3),
                Err(e) => fail(&format!("Could not reach Margin: {e}"), 1),
            }
        }
    }
}

fn fail(message: &str, code: u8) -> ExitCode {
    eprintln!("{message}");
    ExitCode::from(code)
}

fn not_running(error: &io::Error) -> bool {
    matches!(error.kind(), io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused)
}

/// Starts the app as its own process and waits until it answers. The file to open rides along
/// so the first frame already shows it.
fn start_app(socket: &Path, request: &Request) -> io::Result<()> {
    // The real path, not a symlink to it, so macOS sees the app bundle the binary sits in.
    let mut command = Command::new(std::env::current_exe()?.canonicalize()?);
    command.env("MARGIN_GUI", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Request::Open { path: Some(path), .. } = request {
        command.env("MARGIN_OPEN", path);
    }
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if ipc::request(socket, &Request::Status).is_ok() {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!("Margin stopped while starting ({status})")));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "Margin did not start within 20 seconds"))
}

fn print_answer(request: &Request, answer: &Value, json: bool) {
    if json {
        return println!("{answer}");
    }
    let field = |name: &str| answer[name].as_str().unwrap_or_default().to_string();
    match request {
        Request::Text | Request::Selection => print!("{}", field("text")),
        Request::Commands => {
            for command in answer["commands"].as_array().into_iter().flatten() {
                println!("{:<18} {:<28} {}", command["id"].as_str().unwrap_or_default(), command["title"].as_str().unwrap_or_default(), command["keys"].as_str().unwrap_or_default());
            }
        }
        Request::Theme { name: None } => {
            println!("auto{}", if answer["theme"] == "auto" { "  (current)" } else { "" });
            for theme in answer["themes"].as_array().into_iter().flatten() {
                let current = if theme["id"] == answer["theme"] { "  (current)" } else { "" };
                println!("{}{current}", theme["id"].as_str().unwrap_or_default());
            }
        }
        Request::Open { wait: true, .. } => {}
        _ => print_status(answer),
    }
}

fn print_status(status: &Value) {
    let text = |value: &Value| match value {
        Value::String(s) => s.clone(),
        Value::Null => "none".into(),
        other => other.to_string(),
    };
    println!("file     {}", text(&status["file"]));
    println!("title    {}{}", text(&status["title"]), if status["draft"] == true { " (draft)" } else { "" });
    println!("words    {} ({} min), {}", status["words"], status["minutes"], if status["saved"] == true { "saved" } else { "edited" });
    println!("caret    line {}, column {}", status["line"], status["column"]);
    let section: Vec<String> = status["section"].as_array().into_iter().flatten().map(text).collect();
    if !section.is_empty() {
        println!("section  {}", section.join(" > "));
    }
    println!("view     {}{}", text(&status["view"]), if status["focus"] == true { ", focus mode" } else { "" });
    println!("theme    {}", text(&status["theme"]));
    if status["site"].is_object() {
        println!("site     {} ({})", text(&status["site"]["page"]), text(&status["site"]["server"]));
    }
}

fn init(dir: &Path, force: bool) -> ExitCode {
    let file = dir.join(site::CONFIG_FILE);
    if file.exists() && !force {
        return fail(&format!("{} already exists. Pass --force to replace it.", file.display()), 1);
    }
    let config = site::detect_config(dir);
    if let Err(e) = std::fs::write(&file, &config) {
        return fail(&format!("Could not write {}: {e}", file.display()), 1);
    }
    println!("Wrote {}:\n\n{config}", file.display());
    println!("Check the dev command, the address and each collection's route, then open a file from the site and switch to the Site view.");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse_line(line: &str) -> Invocation {
        let args: Vec<String> = line.split_whitespace().map(str::to_string).collect();
        parse(&args, Path::new("/work"))
    }

    fn sent(line: &str) -> (Request, bool) {
        match parse_line(line) {
            Invocation::Send { request, start, .. } => (request, start),
            other => panic!("`margin {line}` should send a request, got {other:?}"),
        }
    }

    #[test]
    fn opening_starts_the_app_and_resolves_paths_against_the_working_folder() {
        assert_eq!(sent(""), (Request::Open { path: None, line: None, wait: false }, true));
        assert_eq!(sent("posts/a.md"), (Request::Open { path: Some("/work/posts/a.md".into()), line: None, wait: false }, true));
        assert_eq!(sent("open /abs/a.md --line 12 --wait"), (Request::Open { path: Some("/abs/a.md".into()), line: Some(12), wait: true }, true));
        assert_eq!(sent("open --wait a.md").0, Request::Open { path: Some("/work/a.md".into()), line: None, wait: true });
        assert!(matches!(parse_line("open a.md --line twelve"), Invocation::Fail(_)));
        assert!(matches!(parse_line("open"), Invocation::Fail(_)));
    }

    #[test]
    fn a_new_post_takes_a_title_of_several_words_and_a_collection() {
        let (request, start) = sent("new Staying out of the dumb zone --in Essays");
        assert_eq!(request, Request::New { title: "Staying out of the dumb zone".into(), collection: Some("Essays".into()), cwd: Some("/work".into()) });
        assert!(start);
    }

    #[test]
    fn questions_and_actions_do_not_start_the_app() {
        assert_eq!(sent("status"), (Request::Status, false));
        assert_eq!(sent("view site"), (Request::Run { id: "view.site".into() }, false));
        assert_eq!(sent("focus").0, Request::Run { id: "focus.toggle".into() });
        assert_eq!(sent("focus off").0, Request::Run { id: "focus.off".into() });
        assert_eq!(sent("site reload").0, Request::Run { id: "site.reload".into() });
        assert_eq!(sent("theme").0, Request::Theme { name: None });
        assert_eq!(sent("theme ink").0, Request::Theme { name: Some("ink".into()) });
        assert_eq!(sent("replace --all Hello there").0, Request::Replace { text: "Hello there".into(), target: Target::All });
        assert_eq!(sent("replace new words").0, Request::Replace { text: "new words".into(), target: Target::Selection });
        assert!(matches!(parse_line("view sideways"), Invocation::Fail(_)));
        assert!(matches!(parse_line("frobnicate now"), Invocation::Fail(_)));
        assert!(matches!(parse_line("staus"), Invocation::Fail(_)), "a mistyped command is not a file to create");
    }

    #[test]
    fn json_is_a_flag_anywhere_on_the_line() {
        assert!(matches!(parse_line("--json status"), Invocation::Send { request: Request::Status, json: true, .. }));
        assert!(matches!(parse_line("selection --json"), Invocation::Send { request: Request::Selection, json: true, .. }));
    }

    #[test]
    fn snap_and_raw_flags_become_a_headless_run() {
        let Invocation::Snap { args } = parse_line("snap out.png post.md --view preview --focus --size 1200x800") else { panic!() };
        assert_eq!(args, ["--snap", "/work/out.png", "--settle", "--at", "1", "--open", "/work/post.md", "--view", "preview", "--focus", "--size", "1200x800"]);

        let Invocation::Gui { launch, rune_args } = parse_line(&args.join(" ")) else { panic!() };
        assert_eq!(launch.open, Some("/work/post.md".into()));
        assert_eq!((launch.view, launch.focus, launch.headless), (Some(ViewMode::Preview), true, true));
        assert_eq!(rune_args, ["--snap", "/work/out.png", "--settle", "--at", "1", "--size", "1200x800"]);
    }

    #[test]
    fn every_command_named_in_the_help_parses() {
        for line in ["open a.md", "new A title", "save", "status", "text", "selection", "replace x", "view write", "focus on", "theme", "site start", "run focus.on", "commands", "quit", "init", "snap out.png"] {
            assert!(!matches!(parse_line(line), Invocation::Fail(_)), "`margin {line}` is in the help but does not parse");
            assert!(HELP.contains(line.split(' ').next().unwrap()), "`{line}` is missing from the help");
        }
    }
}
