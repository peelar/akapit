//! Every action the app has, in one table. The menu bar, the keyboard, the palette and
//! `margin run <id>` all go through [`run`], so anything a person can do, an agent can too.

use std::sync::OnceLock;

use rune::{Chord, Key, KeyEvent, MenuItem, Shortcut, Tx};

use crate::state::{PaletteMode, State, ViewMode};

pub struct Command {
    pub id: &'static str,
    pub title: &'static str,
    /// The shortcut as a chord, or empty. `mod` is ⌘ on macOS and Ctrl elsewhere.
    pub keys: &'static str,
    /// The menu bar menu that lists it, or empty for palette-only commands.
    pub menu: &'static str,
}

const fn command(id: &'static str, title: &'static str, keys: &'static str, menu: &'static str) -> Command {
    Command { id, title, keys, menu }
}

pub const COMMANDS: &[Command] = &[
    command("palette.open", "Go to File or Command…", "mod+p", "File"),
    command("file.new", "New Post…", "mod+n", "File"),
    command("file.save", "Save", "mod+s", "File"),
    command("properties.add", "Add Property", "", "File"),
    command("file.reveal", "Reveal in Finder", "", "File"),
    command("file.copy-path", "Copy File Path", "", "File"),
    command("settings.open", "Open Settings", "mod+comma", "File"),
    command("palette.commands", "Command Palette…", "mod+shift+p", "View"),
    command("view.write", "Editor Only", "mod+1", "View"),
    command("view.preview", "Preview Beside", "mod+2", "View"),
    command("view.site", "Site Beside", "mod+3", "View"),
    command("focus.toggle", "Focus Mode", "mod+shift+f", "View"),
    command("focus.on", "Enter Focus Mode", "", ""),
    command("focus.off", "Leave Focus Mode", "", ""),
    command("sidebar.toggle", "Show or Hide Sidebar", "mod+backslash", "View"),
    command("text.bigger", "Bigger Text", "mod+equal", "View"),
    command("text.smaller", "Smaller Text", "mod+minus", "View"),
    command("text.reset", "Actual Size", "mod+0", "View"),
    command("theme.next", "Next Theme", "mod+shift+t", "View"),
    command("format.bold", "Bold", "mod+b", "Format"),
    command("format.italic", "Italic", "mod+i", "Format"),
    command("format.code", "Code", "mod+e", "Format"),
    command("format.link", "Link", "mod+k", "Format"),
    command("site.reload", "Reload Page", "mod+r", "Site"),
    command("site.browser", "Open Page in Browser", "mod+shift+b", "Site"),
    command("site.start", "Start Dev Server", "", "Site"),
    command("site.stop", "Stop Dev Server", "", "Site"),
    command("app.quit", "Quit Margin", "mod+q", ""),
];

pub fn run(s: &mut State, id: &str, tx: &mut Tx) -> Result<(), String> {
    match id {
        "palette.open" => match s.palette {
            Some(_) => s.palette = None,
            None => s.open_palette(PaletteMode::Go),
        },
        "palette.commands" => match s.palette {
            Some(_) => s.palette = None,
            None => s.open_palette(PaletteMode::Commands),
        },
        "file.new" => s.open_palette(PaletteMode::NewPost),
        "properties.add" => {
            s.set_focus_mode(false, tx);
            s.adding_property = true;
            tx.scroll_to("editor-scroll", 0.0, 0.0);
            tx.focus_when_shown("prop-add", false);
        }
        "file.save" => s.save_now(),
        "file.reveal" => {
            let path = s.doc.path.clone().ok_or("This text has no file yet.")?;
            tx.reveal_path(&path).map_err(|e| e.to_string())?;
        }
        "file.copy-path" => {
            let path = s.doc.path.clone().ok_or("This text has no file yet.")?;
            tx.copy(path.to_string_lossy());
            s.show_toast("Copied the file path", tx);
        }
        "settings.open" => {
            let file = s.config_dir.join("settings.toml");
            if !file.exists() {
                std::fs::create_dir_all(&s.config_dir).and_then(|()| std::fs::write(&file, crate::settings::SETTINGS_TEMPLATE)).map_err(|e| e.to_string())?;
            }
            s.open(&file, tx)?;
        }
        "view.write" => s.set_view(ViewMode::Write, tx),
        "view.preview" => s.set_view(ViewMode::Preview, tx),
        "view.site" => s.set_view(ViewMode::Site, tx),
        "focus.toggle" => s.set_focus_mode(!s.focus_mode, tx),
        "focus.on" => s.set_focus_mode(true, tx),
        "focus.off" => s.set_focus_mode(false, tx),
        "sidebar.toggle" => s.toggle_sidebar(),
        "text.bigger" => s.zoom(1.0),
        "text.smaller" => s.zoom(-1.0),
        "text.reset" => s.zoom(0.0),
        "theme.next" => {
            let ids: Vec<String> = s.themes.all.iter().map(|t| t.id.clone()).collect();
            let at = ids.iter().position(|id| *id == s.session.theme);
            let next = at.map_or(0, |i| (i + 1) % ids.len());
            s.set_theme(&ids[next])?;
            let name = s.themes.all[next].name.clone();
            s.show_toast(format!("Theme: {name}"), tx);
        }
        "format.bold" => edit(s, tx, |s| s.doc.toggle_wrap("**")),
        "format.italic" => edit(s, tx, |s| s.doc.toggle_wrap("_")),
        "format.code" => edit(s, tx, |s| s.doc.toggle_wrap("`")),
        "format.link" => edit(s, tx, |s| s.doc.insert_link()),
        "site.reload" => s.web.reload(),
        "site.browser" => {
            let url = s.page_url().ok_or("This file is not part of a site. Run `margin init` in the site's folder to set one up.")?;
            tx.open_url(&url).map_err(|e| e.to_string())?;
        }
        "site.start" => {
            if s.site.is_none() {
                return Err(s.site_error.clone().unwrap_or_else(|| "This file is not part of a site. Run `margin init` in the site's folder to set one up.".into()));
            }
            s.ensure_server();
        }
        "site.stop" => s.stop_server(),
        "app.quit" => {
            s.release_waiters();
            tx.quit();
        }
        _ => return Err(format!("No command named {id}. `margin commands` lists them.")),
    }
    Ok(())
}

fn edit(s: &mut State, tx: &mut Tx, change: impl FnOnce(&mut State)) {
    change(s);
    s.text_changed(tx);
    tx.focus("editor", false);
}

fn chords() -> &'static [(Chord, &'static str)] {
    static CHORDS: OnceLock<Vec<(Chord, &'static str)>> = OnceLock::new();
    CHORDS.get_or_init(|| COMMANDS.iter().filter(|c| !c.keys.is_empty()).filter_map(|c| Chord::parse(c.keys).ok().map(|chord| (chord, c.id))).collect())
}

/// The shortcut of a command the way the platform writes it (`⌘S`), or empty.
pub fn shortcut_label(command: &Command) -> String {
    chords().iter().find(|(_, id)| *id == command.id).map(|(chord, _)| chord.label()).unwrap_or_default()
}

/// Sees every key before the focused control does. On macOS the menu bar takes the shortcuts
/// first; this is what makes them work everywhere else, and in scripted runs.
pub fn on_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    if s.palette.is_some() {
        return palette_key(s, ev, tx);
    }
    if ev.key == Key::Escape && ev.mods.is_empty() && s.focus_mode {
        s.set_focus_mode(false, tx);
        return true;
    }
    let Some((_, id)) = chords().iter().find(|(chord, _)| chord.matches_tx(ev, tx)) else { return false };
    // Formatting belongs to the editor; elsewhere the keys keep their usual meaning.
    if id.starts_with("format.") && tx.focused() != Some("editor") {
        return false;
    }
    if let Err(error) = run(s, id, tx) {
        s.show_toast(error, tx);
    }
    true
}

fn palette_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let Some(palette) = &mut s.palette else { return false };
    let count = palette.hits.len();
    match &ev.key {
        Key::Down if count > 0 => palette.active = (palette.active + 1) % count,
        Key::Up if count > 0 => palette.active = (palette.active + count - 1) % count,
        Key::Enter => s.palette_choose(tx),
        Key::Escape => s.close_palette(tx),
        // The list is driven from the field, so focus stays in it.
        Key::Tab => {}
        _ if ev.is_command('p') => s.close_palette(tx),
        _ => return false,
    }
    true
}

/// Return in a property's field goes on to the next one, as Tab does.
pub fn property_key(_: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let next = ev.key == Key::Enter && ev.mods.is_empty();
    if next {
        tx.focus_next_in("properties", false);
    }
    next
}

/// Return in the field that adds a property adds it.
pub fn add_property_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let add = ev.key == Key::Enter && ev.mods.is_empty();
    if add {
        s.add_property(tx);
    }
    add
}

/// Keys the editor handles itself before its default: lists continue on Return, and Tab
/// indents instead of moving focus away from the text.
pub fn editor_key(s: &mut State, ev: &KeyEvent, tx: &mut Tx) -> bool {
    let handled = match &ev.key {
        Key::Enter if ev.mods.is_empty() => s.doc.continue_list(),
        Key::Tab if ev.mods.is_empty() => {
            s.doc.indent(false);
            true
        }
        Key::Tab if ev.mods.shift => {
            s.doc.indent(true);
            true
        }
        _ => false,
    };
    if handled {
        s.text_changed(tx);
    }
    handled
}

/// The menu bar: every command that names a menu, with its shortcut.
pub fn menu_items() -> Vec<MenuItem<State>> {
    COMMANDS
        .iter()
        .filter(|c| !c.menu.is_empty())
        .map(|c| {
            let id = c.id;
            let item = MenuItem::with_action(c.title, move |s: &mut State, tx: &mut Tx| {
                if let Err(error) = run(s, id, tx) {
                    s.show_toast(error, tx);
                }
            })
            .id(c.id)
            .menu(c.menu);
            match c.keys.parse::<Shortcut>() {
                Ok(shortcut) if !c.keys.is_empty() => item.key_equivalent(shortcut),
                _ => item,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_parses_and_none_is_used_twice() {
        let with_keys: Vec<&Command> = COMMANDS.iter().filter(|c| !c.keys.is_empty()).collect();
        for command in &with_keys {
            assert!(Chord::parse(command.keys).is_ok(), "{} has a shortcut that does not parse: {}", command.id, command.keys);
            assert!(command.keys.parse::<Shortcut>().is_ok(), "{} has a shortcut the menu bar cannot take: {}", command.id, command.keys);
        }
        let mut keys: Vec<&str> = with_keys.iter().map(|c| c.keys).collect();
        keys.sort_unstable();
        let before = keys.len();
        keys.dedup();
        assert_eq!(keys.len(), before, "two commands share a shortcut");
        let mut ids: Vec<&str> = COMMANDS.iter().map(|c| c.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), COMMANDS.len(), "two commands share an id");
    }
}
