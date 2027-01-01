//! The palette: one list for going to a file, a heading, a command or a theme, and the prompt
//! that asks for a new post's title.

use std::path::PathBuf;

use rune::{FileDialogOptions, TextEdit, Tx};
use rune_kit::headless::score_combobox_match;

use crate::commands::{self, COMMANDS};
use crate::state::{Palette, PaletteItem, PaletteMode, State};

impl Palette {
    /// Ranks the items against what has been typed. A new post's title is not a filter, so
    /// there every place it could go stays listed.
    pub fn refilter(&mut self, query: &str) {
        let query = query.trim().to_lowercase();
        if query.is_empty() || self.mode == PaletteMode::NewPost {
            self.hits = (0..self.items.len()).collect();
        } else {
            let mut scored: Vec<(i32, usize)> = self.items.iter().enumerate().filter_map(|(i, item)| score_combobox_match(&query, &item.label).map(|score| (score, i))).collect();
            // The sort is stable, so equal matches keep the order files, headings, commands.
            scored.sort_by_key(|a| std::cmp::Reverse(a.0));
            self.hits = scored.into_iter().map(|(_, i)| i).collect();
        }
        self.active = 0;
    }
}

impl State {
    pub fn open_palette(&mut self, mode: PaletteMode) {
        let items = match mode {
            PaletteMode::Go => self.place_items().into_iter().chain(self.command_items()).collect(),
            PaletteMode::Commands => self.command_items(),
            PaletteMode::NewPost => self.new_post_items(),
        };
        self.palette_query = TextEdit::new("");
        self.palette_query.focused = true;
        let mut palette = Palette { mode, items, hits: Vec::new(), active: 0 };
        palette.refilter("");
        self.palette = Some(palette);
    }

    /// Asks for a title, with `collection` as the place the post goes unless another is picked.
    pub fn open_new_post(&mut self, collection: &str) {
        self.open_palette(PaletteMode::NewPost);
        if let Some(palette) = &mut self.palette {
            let wanted = format!("new:{collection}");
            palette.items.sort_by_key(|item| item.id != wanted);
        }
    }

    pub fn refilter_palette(&mut self) {
        if let Some(palette) = &mut self.palette {
            palette.refilter(&self.palette_query.text);
        }
    }

    pub fn close_palette(&mut self, tx: &mut Tx) {
        self.palette = None;
        tx.focus("editor", false);
    }

    /// Places to go: the files in the sidebar and the headings of the open one.
    fn place_items(&self) -> Vec<PaletteItem> {
        let mut items = Vec::new();
        for section in &self.sections {
            for entry in &section.entries {
                let draft = if entry.draft { " · Draft" } else { "" };
                items.push(PaletteItem { id: format!("file:{}", entry.path.display()), label: entry.title.clone(), detail: format!("{}{draft}", section.title) });
            }
        }
        for heading in &self.doc.scan.headings {
            items.push(PaletteItem { id: format!("head:{}", heading.at), label: heading.title.clone(), detail: format!("Heading {}", heading.level) });
        }
        items
    }

    /// Things to do: the commands a menu or a shortcut offers, except the ones that open this
    /// list, and the themes. The rest are variants for the command line (`akapit focus on`).
    fn command_items(&self) -> Vec<PaletteItem> {
        let mut items: Vec<PaletteItem> = COMMANDS
            .iter()
            .filter(|command| !command.id.starts_with("palette.") && !(command.menu.is_empty() && command.keys.is_empty()))
            .map(|command| PaletteItem { id: format!("cmd:{}", command.id), label: command.title.to_string(), detail: commands::shortcut_label(command) })
            .collect();
        items.push(PaletteItem { id: "theme:auto".into(), label: "Theme: Follow System".into(), detail: String::new() });
        for theme in &self.themes.all {
            let detail = if theme.dark { "Dark" } else { "Light" };
            items.push(PaletteItem { id: format!("theme:{}", theme.id), label: format!("Theme: {}", theme.name), detail: detail.into() });
        }
        items
    }

    /// Where a new post can go: each collection of the site, the open file's first, or the
    /// folder at hand when there is no site.
    fn new_post_items(&self) -> Vec<PaletteItem> {
        let Some(site) = self.site.as_ref().filter(|site| !site.config.collections.is_empty()) else {
            if self.session.folder.is_none() && self.doc.path.is_none() {
                return vec![PaletteItem { id: "choose-folder:".into(), label: "Choose Folder…".into(), detail: String::new() }];
            }
            let detail = self.session.folder.as_ref().map_or_else(|| "Next to the open file".into(), |dir| dir.file_name().unwrap_or(dir.as_os_str()).to_string_lossy().into_owned());
            return vec![PaletteItem { id: "new:".into(), label: "Create here".into(), detail }];
        };
        let current = self.doc.path.as_deref().and_then(|p| site.collection_of(p)).map(|c| c.name.clone());
        let mut items: Vec<PaletteItem> = site
            .config
            .collections
            .iter()
            .map(|c| PaletteItem { id: format!("new:{}", c.name), label: format!("Create in {}", c.name), detail: c.dir.display().to_string() })
            .collect();
        items.sort_by_key(|item| current.as_ref().is_none_or(|name| item.id != format!("new:{name}")));
        items
    }

    /// Acts on the highlighted row.
    pub fn palette_choose(&mut self, tx: &mut Tx) {
        let Some(palette) = self.palette.take() else { return };
        let Some(item) = palette.hits.get(palette.active).map(|&i| &palette.items[i]) else {
            return self.close_palette(tx);
        };
        let (kind, rest) = item.id.split_once(':').unwrap_or((&item.id, ""));
        let result = match kind {
            "file" => self.open(&PathBuf::from(rest), tx),
            "head" => {
                self.doc.edit.set_caret(rest.parse().unwrap_or(0));
                tx.focus("editor", false);
                self.reveal_caret(tx);
                Ok(())
            }
            "cmd" => commands::run(self, rest, tx),
            "theme" => self.set_theme(rest),
            "new" | "choose-folder" => {
                let title = self.palette_query.text.trim().to_string();
                if title.is_empty() {
                    // Nothing typed yet: keep asking.
                    self.palette = Some(palette);
                    return;
                }
                if kind == "choose-folder" {
                    // Keep the title in place if the picker is cancelled or the file already exists.
                    self.palette = Some(palette);
                    let options = FileDialogOptions {
                        title: "Choose a Folder for the New Post".into(),
                        confirm_label: Some("Create Post".into()),
                        ..Default::default()
                    };
                    tx.open_folder(options, move |s: &mut State, result, tx| match result {
                        Ok(Some(dir)) => match s.create_post(&title, &dir, None, tx) {
                            Ok(_) => s.palette = None,
                            Err(error) => s.show_toast(error, tx),
                        },
                        Ok(None) => {}
                        Err(error) => s.show_toast(error.to_string(), tx),
                    });
                    return;
                }
                self.new_post(&title, Some(rest).filter(|name| !name.is_empty()), None, tx).map(|_| ())
            }
            _ => Ok(()),
        };
        if let Err(error) = result {
            self.show_toast(error, tx);
        }
        if self.palette.is_none() {
            tx.focus("editor", false);
        }
    }
}
