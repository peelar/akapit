//! Akapit: a Markdown editor for writing posts. One binary is both the app and the command
//! line that drives it.

mod cli;
mod commands;
mod disk;
mod doc;
mod find;
mod front;
mod ipc;
mod md;
mod palette;
mod props;
mod review;
mod settings;
mod site;
mod skill;
mod state;
mod theme;
mod update;
mod view;
mod webview;

use std::path::PathBuf;
use std::process::ExitCode;

use rune::{App, AppSpec, Titlebar, Tx};

use cli::Invocation;
use state::{Launch, State};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cwd = std::env::current_dir().unwrap_or_default();
    // The command line starts the app as a child of its own with `AKAPIT_GUI` set, so the
    // terminal that ran `akapit post.md` gets its prompt back. An app bundle sets it too.
    let invocation = if std::env::var_os("AKAPIT_GUI").is_some() {
        let open = std::env::var_os("AKAPIT_OPEN").map(PathBuf::from).or_else(|| args.first().filter(|a| !a.starts_with('-')).map(|a| cwd.join(a)));
        Invocation::Gui { launch: Launch { open, ..Launch::default() }, rune_args: Vec::new() }
    } else {
        cli::parse(&args, &cwd)
    };
    match invocation {
        Invocation::Gui { launch, rune_args } => {
            gui(launch, rune_args);
            ExitCode::SUCCESS
        }
        other => cli::execute(other),
    }
}

fn gui(launch: Launch, rune_args: Vec<String>) {
    if !launch.headless {
        rune::prewarm_gpu();
    }
    theme::register_fonts();
    let spec = AppSpec { min_size: Some((520.0, 360.0)), poll: Some(State::poll), ..AppSpec::without_init("Akapit", (1180.0, 760.0), view::view) };
    let mut app = App::new(spec);
    let handle = app.handle();

    let mut primary = false;
    if !launch.headless {
        let requests = handle.clone();
        let served = ipc::serve(&ipc::socket_path(), move |request, reply| requests.update(move |s: &mut State, tx| s.request(request, reply, tx)));
        primary = served.is_ok();
        if let Err(error) = served {
            // Without the socket the window still works; only the command line cannot reach it.
            eprintln!("akapit: the command line cannot reach this window: {error}");
        }
    }

    for item in commands::menu_items() {
        app = app.menu_item(item);
    }
    app.init(move || {
        let mut state = State::new(Some(handle), &launch);
        if primary {
            state.update = update::Update::installed(&state.config_dir);
        }
        state
    })
        .args(rune_args)
        .titlebar(Titlebar::new(view::TOP))
        .on_key_capture(commands::on_key)
        .on_open_files(open_files)
        .on_focus(|s: &mut State, focused, tx| {
            if let Some(update) = &mut s.update {
                update.focus(focused, tx);
            }
        })
        .on_close(|s: &mut State, _: &mut Tx| s.release_waiters())
        // However the app ends (the menu, the Dock, `akapit quit`, its window closing), the dev
        // server it started ends with it.
        .on_quit(|s: &mut State, _: &mut Tx| {
            s.stop_server();
            s.update = None;
        })
        .run();
}

/// Files opened with the app from Finder or dropped on its Dock icon.
fn open_files(s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
    let Some(path) = paths.last() else { return };
    if let Err(error) = s.open(path, tx) {
        s.show_toast(error, tx);
    }
}
