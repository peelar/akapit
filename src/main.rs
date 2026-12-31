//! Margin: a Markdown editor for writing posts. One binary is both the app and the command
//! line that drives it.

mod cli;
mod commands;
mod disk;
mod doc;
mod front;
mod ipc;
mod md;
mod palette;
mod props;
mod settings;
mod site;
mod state;
mod theme;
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
    // The command line starts the app as a child of its own with `MARGIN_GUI` set, so the
    // terminal that ran `margin post.md` gets its prompt back. An app bundle sets it too.
    let invocation = if std::env::var_os("MARGIN_GUI").is_some() {
        let open = std::env::var_os("MARGIN_OPEN").map(PathBuf::from).or_else(|| args.first().filter(|a| !a.starts_with('-')).map(|a| cwd.join(a)));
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
    let spec = AppSpec { min_size: Some((520.0, 360.0)), poll: Some(State::poll), ..AppSpec::without_init("Margin", (1180.0, 760.0), view::view) };
    let mut app = App::new(spec);
    let handle = app.handle();

    if !launch.headless {
        let requests = handle.clone();
        let served = ipc::serve(&ipc::socket_path(), move |request, reply| requests.update(move |s: &mut State, tx| s.request(request, reply, tx)));
        if let Err(error) = served {
            // Without the socket the window still works; only the command line cannot reach it.
            eprintln!("margin: the command line cannot reach this window: {error}");
        }
    }

    for item in commands::menu_items() {
        app = app.menu_item(item);
    }
    app.init(move || State::new(Some(handle), &launch))
        .args(rune_args)
        .titlebar(Titlebar::new(view::TOP))
        .on_key_capture(commands::on_key)
        .on_open_files(open_files)
        .on_close(|s: &mut State, _: &mut Tx| s.release_waiters())
        .run();
}

/// Files opened with the app from Finder or dropped on its Dock icon.
fn open_files(s: &mut State, paths: &[PathBuf], tx: &mut Tx) {
    let Some(path) = paths.last() else { return };
    if let Err(error) = s.open(path, tx) {
        s.show_toast(error, tx);
    }
}
