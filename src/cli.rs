//! The `akapit` command line: it starts the app, or tells the running one what to do.

use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::ipc::{self, Request, Target};
use crate::site;
use crate::state::{Launch, ViewMode};

/// A release is built with its own version (`package.sh`), any other build has the manifest's.
pub const VERSION: &str = match option_env!("AKAPIT_VERSION") {
    Some(version) => version,
    None => env!("CARGO_PKG_VERSION"),
};

pub const HELP: &str = "\
Akapit: a Markdown editor for writing posts, driven from the window or from here.

Usage: akapit [PATH]                 Open a file or folder (starts Akapit if needed)
       akapit <command> [--json]

Files
  open PATH [--line N] [--wait]      Open a file or folder. --wait returns when the file is closed
  new TITLE [--in COLLECTION]        Create a post from the site's template and open it
  save                               Save now

What the writer sees (these need Akapit running)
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

Review: changes the writer accepts or rejects, and notes on a passage
  suggest [--find PASSAGE | --all] [--why REASON] [--as NAME] [TEXT]
                                     Propose TEXT (or stdin) in place of PASSAGE, of the selection,
                                     or with --all of the whole text. Each change in it becomes
                                     one suggestion beside the text; the file stays as it is
  note [--find PASSAGE | --line N] [--as NAME] TEXT
                                     Leave a note on PASSAGE, on the paragraph at line N, or on
                                     the selection or the caret's paragraph
  review [--wait]                    Pending suggestions and notes with their ids, and what became
                                     of the last ones. --wait returns once the writer adds a note
                                     or accepts, rejects or resolves something, and at once when
                                     they did since an agent last read the review
  accept ID... | all                 Accept suggestions
  reject ID... | all                 Reject suggestions
  resolve ID...                      Resolve notes

Setup and checks
  init [DIR] [--force]               Write an akapit.toml for the site in DIR
  skill [install [DIR] | install --global]
                                     Print the instructions that teach an agent to drive Akapit,
                                     or install them as a skill in DIR (default: here) or for
                                     every project
  snap OUT.png [PATH] [--view V] [--theme T] [--focus] [--size WxH]
                                     Render the window to a PNG without opening it

Every command takes --json for machine-readable output. Edits made to the file on disk show up
in the editor at once, and the editor saves as you type, so an agent can also just edit the file.
PASSAGE is quoted exactly as `akapit text` prints it and has to occur once.
";

#[derive(Debug, PartialEq)]
pub enum Invocation {
    /// Run the app in this process. `rune_args` are for the framework's own flags.
    Gui { launch: Launch, rune_args: Vec<String> },
    /// Tell the running app something, starting it first when `start` is set.
    Send { request: Request, start: bool, json: bool },
    Init { dir: PathBuf, force: bool },
    /// Install the agent skill under `dir`, or print it when there is no `dir`.
    Skill { dir: Option<PathBuf> },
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
        "--version" | "-V" => Invocation::Print(format!("akapit {VERSION}\n")),
        "open" => {
            let (flags, paths) = split_flags(rest, &["--line"]);
            let line = match flag_value(&flags, "--line").map(str::parse::<usize>) {
                Some(Ok(line)) => Some(line),
                Some(Err(_)) => return Invocation::Fail("--line takes a line number.".into()),
                None => None,
            };
            let [path] = paths[..] else { return Invocation::Fail("Usage: akapit open PATH [--line N] [--wait]".into()) };
            send(Request::Open { path: Some(absolute(path)), line, wait: flags.iter().any(|(f, _)| *f == "--wait") }, true)
        }
        "new" => {
            let (flags, words) = split_flags(rest, &["--in"]);
            if words.is_empty() {
                return Invocation::Fail("Usage: akapit new TITLE [--in COLLECTION]".into());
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
            match text_or_stdin(&words) {
                Ok(text) => send(Request::Replace { text, target }, false),
                Err(fail) => fail,
            }
        }
        "suggest" => {
            let (flags, words) = split_flags(rest, &["--find", "--why", "--as"]);
            let (find, all) = (flag_value(&flags, "--find").map(str::to_string), flags.iter().any(|(f, _)| *f == "--all"));
            if find.is_some() && all {
                return Invocation::Fail("Pass --find or --all, not both.".into());
            }
            match text_or_stdin(&words) {
                Ok(text) => send(Request::Suggest { text, find, all, why: flag_value(&flags, "--why").map(str::to_string), from: flag_value(&flags, "--as").map(str::to_string) }, false),
                Err(fail) => fail,
            }
        }
        "note" => {
            let (flags, words) = split_flags(rest, &["--find", "--line", "--as"]);
            let line = match flag_value(&flags, "--line").map(str::parse::<usize>) {
                Some(Ok(line)) => Some(line),
                Some(Err(_)) => return Invocation::Fail("--line takes a line number.".into()),
                None => None,
            };
            match text_or_stdin(&words) {
                Ok(text) => send(Request::Note { text, find: flag_value(&flags, "--find").map(str::to_string), line, from: flag_value(&flags, "--as").map(str::to_string) }, false),
                Err(fail) => fail,
            }
        }
        "review" => send(Request::Review { wait: rest.contains(&"--wait") }, false),
        "accept" | "reject" | "resolve" => {
            let all = rest == ["all"] && first != "resolve";
            let ids: Result<Vec<u32>, _> = rest.iter().filter(|_| !all).map(|id| id.trim_start_matches('#').parse::<u32>()).collect();
            match ids {
                Ok(ids) if all || !ids.is_empty() => send(Request::Settle { ids, all, accept: first == "accept" }, false),
                _ if first == "resolve" => Invocation::Fail("Usage: akapit resolve ID... `akapit review` lists the ids.".into()),
                _ => Invocation::Fail(format!("Usage: akapit {first} ID... | all. `akapit review` lists the ids.")),
            }
        }
        "skill" => match rest {
            [] => Invocation::Skill { dir: None },
            ["install"] => Invocation::Skill { dir: Some(cwd.join(crate::skill::PROJECT_DIR)) },
            ["install", "--global"] => match crate::skill::global_dir() {
                Some(dir) => Invocation::Skill { dir: Some(dir) },
                None => Invocation::Fail("There is no home folder to install the skill in.".into()),
            },
            ["install", dir] if !dir.starts_with("--") => Invocation::Skill { dir: Some(absolute(dir).join(crate::skill::PROJECT_DIR)) },
            _ => Invocation::Fail("Usage: akapit skill [install [DIR] | install --global]".into()),
        },
        "view" => match rest.first().and_then(|v| ViewMode::from_id(v)) {
            Some(view) => run(&format!("view.{}", view.id())),
            None => Invocation::Fail("Usage: akapit view write|preview|site".into()),
        },
        "focus" => match rest.first().copied() {
            None | Some("toggle") => run("focus.toggle"),
            Some("on") => run("focus.on"),
            Some("off") => run("focus.off"),
            Some(_) => Invocation::Fail("Usage: akapit focus [on|off]".into()),
        },
        "theme" => send(Request::Theme { name: rest.first().map(|name| name.to_string()) }, false),
        "site" => match rest.first().copied() {
            Some(action @ ("start" | "stop" | "reload" | "browser")) => run(&format!("site.{action}")),
            _ => Invocation::Fail("Usage: akapit site start|stop|reload|browser".into()),
        },
        "save" => run("file.save"),
        "quit" => run("app.quit"),
        "run" => match rest.first() {
            Some(id) => run(id),
            None => Invocation::Fail("Usage: akapit run ID. `akapit commands` lists the ids.".into()),
        },
        "init" => {
            let (flags, dirs) = split_flags(rest, &[]);
            Invocation::Init { dir: dirs.first().map_or_else(|| cwd.to_path_buf(), |d| absolute(d)), force: flags.iter().any(|(f, _)| *f == "--force") }
        }
        "snap" => {
            let (flags, positional) = split_flags(rest, &["--view", "--theme", "--size"]);
            let Some((out, path)) = positional.split_first() else {
                return Invocation::Fail("Usage: akapit snap OUT.png [PATH] [--view V] [--theme T] [--focus] [--size WxH]".into());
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
        // file, which `akapit open` still creates.
        word if rest.is_empty() && !word.contains(['/', '.']) && !absolute(word).exists() => {
            Invocation::Fail(format!("`{word}` is not an akapit command or a file here. Run `akapit help` to see the commands."))
        }
        path if rest.is_empty() => send(Request::Open { path: Some(absolute(path)), line: None, wait: false }, true),
        other => Invocation::Fail(format!("`{other}` is not an akapit command. Run `akapit help` to see them.")),
    }
}

/// The words of a command as one text, or what is piped in when there are none (or just `-`).
fn text_or_stdin(words: &[&str]) -> Result<String, Invocation> {
    if !matches!(words, [] | ["-"]) {
        return Ok(words.join(" "));
    }
    let mut text = String::new();
    match io::stdin().read_to_string(&mut text) {
        Ok(_) => Ok(text),
        Err(e) => Err(Invocation::Fail(format!("Could not read the text from stdin: {e}"))),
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

/// A headless run: Akapit's own flags say what to show, and the rest go to the framework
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
        Invocation::Skill { dir: None } => {
            print!("{}", crate::skill::TEXT);
            ExitCode::SUCCESS
        }
        Invocation::Skill { dir: Some(dir) } => match crate::skill::install(&dir) {
            Ok(file) => {
                println!("Installed the skill at {}. Agents that read skills find it the next time they start.", file.display());
                ExitCode::SUCCESS
            }
            Err(e) => fail(&format!("Could not install the skill in {}: {e}", dir.display()), 1),
        },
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
                Ok(answer) => fail(answer["error"].as_str().unwrap_or("Akapit could not do that."), 1),
                Err(e) if not_running(&e) => fail("Akapit is not running. Start it with `akapit` or `akapit open FILE`.", 3),
                Err(e) => fail(&format!("Could not reach Akapit: {e}"), 1),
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
    command.env("AKAPIT_GUI", "1").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Request::Open { path: Some(path), .. } = request {
        command.env("AKAPIT_OPEN", path);
    }
    std::os::unix::process::CommandExt::process_group(&mut command, 0);
    let mut child = command.spawn()?;
    let deadline = Instant::now() + Duration::from_secs(20);
    while Instant::now() < deadline {
        if ipc::request(socket, &Request::Status).is_ok() {
            return Ok(());
        }
        if let Some(status) = child.try_wait()? {
            return Err(io::Error::other(format!("Akapit stopped while starting ({status})")));
        }
        std::thread::sleep(Duration::from_millis(15));
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "Akapit did not start within 20 seconds"))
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
        Request::Suggest { .. } | Request::Note { .. } | Request::Review { .. } | Request::Settle { .. } => print_review(answer),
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
    let (suggestions, notes) = (status["review"]["suggestions"].as_u64().unwrap_or(0), status["review"]["notes"].as_u64().unwrap_or(0));
    if suggestions + notes > 0 {
        let count = |n: u64, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        println!("review   {}, {} pending (`akapit review` lists them)", count(suggestions, "suggestion"), count(notes, "note"));
    }
    if status["site"].is_object() {
        println!("site     {} ({})", text(&status["site"]["page"]), text(&status["site"]["server"]));
    }
}

/// Pending suggestions and notes, one block each, then what became of the last ones.
fn print_review(review: &Value) {
    let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
    let indented = |text: &str, mark: &str| text.lines().map(|line| format!("    {mark}{line}")).collect::<Vec<_>>().join("\n");
    let pending = review["pending"].as_array().map(Vec::as_slice).unwrap_or_default();
    if let Some(added) = review["added"].as_array() {
        let ids: Vec<String> = added.iter().map(|id| format!("#{id}")).collect();
        println!("Added {}.\n", ids.join(", "));
    }
    for item in pending {
        println!("#{}  {} from {}, line {}", item["id"], text(&item["kind"]), text(&item["from"]), item["line"]);
        if item["kind"] == "suggestion" {
            println!("{}", indented(&text(&item["passage"]), "- "));
            println!("{}", indented(&text(&item["new"]), "+ "));
            if !text(&item["text"]).is_empty() {
                println!("{}", indented(&text(&item["text"]), "why: "));
            }
        } else {
            println!("{}", indented(&text(&item["passage"]), "> "));
            println!("{}", indented(&text(&item["text"]), ""));
        }
    }
    if pending.is_empty() {
        println!("Nothing is pending.");
    }
    let closed: Vec<String> = review["closed"].as_array().into_iter().flatten().map(|c| format!("#{} {}", c["id"], text(&c["outcome"]))).collect();
    if !closed.is_empty() {
        println!("\nSettled: {}", closed.join(", "));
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
    println!("Check the dev command, the address and each collection's route, then open a file from the site and switch to the Site view. A dev server already running at the address is used as it is.");
    // An open window finds the new site at once. Without one there is nothing to tell.
    let _ = ipc::request(&ipc::socket_path(), &Request::Run { id: "site.reload".into() });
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
            other => panic!("`akapit {line}` should send a request, got {other:?}"),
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
        assert_eq!(sent("review").0, Request::Review { wait: false });
        assert_eq!(sent("review --wait").0, Request::Review { wait: true });
        assert_eq!(sent("accept 3 #4").0, Request::Settle { ids: vec![3, 4], all: false, accept: true });
        assert_eq!(sent("reject all").0, Request::Settle { ids: vec![], all: true, accept: false });
        assert_eq!(sent("resolve 7").0, Request::Settle { ids: vec![7], all: false, accept: false });
        assert!(matches!(parse_line("resolve all"), Invocation::Fail(_)), "notes are resolved one by one");
        assert!(matches!(parse_line("accept"), Invocation::Fail(_)));
        assert!(matches!(parse_line("view sideways"), Invocation::Fail(_)));
        assert!(matches!(parse_line("frobnicate now"), Invocation::Fail(_)));
        assert!(matches!(parse_line("staus"), Invocation::Fail(_)), "a mistyped command is not a file to create");
    }

    #[test]
    fn suggestions_and_notes_say_where_they_go_and_who_they_are_from() {
        let args: Vec<String> = ["suggest", "--find", "the old words", "--why", "shorter", "--as", "Amp", "the", "new", "words"].map(str::to_string).into();
        let Invocation::Send { request, start, .. } = parse(&args, Path::new("/work")) else { panic!() };
        assert_eq!(request, Request::Suggest { text: "the new words".into(), find: Some("the old words".into()), all: false, why: Some("shorter".into()), from: Some("Amp".into()) });
        assert!(!start, "a suggestion needs a writer to see it");
        assert_eq!(sent("suggest --all The whole text").0, Request::Suggest { text: "The whole text".into(), find: None, all: true, why: None, from: None });
        assert!(matches!(parse_line("suggest --all --find x y"), Invocation::Fail(_)));
        assert_eq!(sent("note --line 12 Needs a source").0, Request::Note { text: "Needs a source".into(), find: None, line: Some(12), from: None });
        assert!(matches!(parse_line("note --line twelve x"), Invocation::Fail(_)));
    }

    #[test]
    fn the_skill_is_printed_or_installed_where_asked() {
        assert_eq!(parse_line("skill"), Invocation::Skill { dir: None });
        assert_eq!(parse_line("skill install"), Invocation::Skill { dir: Some("/work/.agents/skills/using-akapit".into()) });
        assert_eq!(parse_line("skill install ../blog"), Invocation::Skill { dir: Some("/work/../blog/.agents/skills/using-akapit".into()) });
        assert!(matches!(parse_line("skill remove"), Invocation::Fail(_)));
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
        for line in ["open a.md", "new A title", "save", "status", "text", "selection", "replace x", "suggest x", "note x", "review", "accept 1", "reject 1", "resolve 1", "view write", "focus on", "theme", "site start", "run focus.on", "commands", "quit", "init", "skill", "snap out.png"] {
            assert!(!matches!(parse_line(line), Invocation::Fail(_)), "`akapit {line}` is in the help but does not parse");
            assert!(HELP.contains(line.split(' ').next().unwrap()), "`{line}` is missing from the help");
        }
    }
}
