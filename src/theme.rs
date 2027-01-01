//! Themes: a few colours and fonts in a TOML file. The built-in ones are the same format as the
//! ones a user drops in `themes/` in the config folder, where a file named like a built-in
//! replaces it.

use std::path::Path;
use std::rc::Rc;

use rune::color::hex;
use rune::{Color, Family, FontFace, TextStyle};
use rune_kit::{Kit, MarkdownStyle, PaletteSeed};
use serde::Deserialize;

const BUILT_IN: &[(&str, &str)] = &[
    ("paper", include_str!("../themes/paper.toml")),
    ("ink", include_str!("../themes/ink.toml")),
    ("chalk", include_str!("../themes/chalk.toml")),
    ("graphite", include_str!("../themes/graphite.toml")),
    ("riso", include_str!("../themes/riso.toml")),
];

/// The blog serves Source Serif 4 in two subsets. A separate family name keeps the
/// embedded faces from changing Paper, Ink, or a writer's installed fonts.
pub fn register_fonts() {
    rune::text::add_static_font(include_bytes!("../assets/fonts/Archivo/ArchivoExtraCondensed-Black.ttf"));
    let latin = FontFace::new().unicode_ranges([
        0..=0xff, 0x131..=0x131, 0x152..=0x153, 0x2bb..=0x2bc, 0x2c6..=0x2c6, 0x2da..=0x2da, 0x2dc..=0x2dc,
        0x300..=0x304, 0x308..=0x309, 0x323..=0x323, 0x329..=0x329, 0x2000..=0x206f, 0x20ac..=0x20ac,
        0x2122..=0x2122, 0x2191..=0x2191, 0x2193..=0x2193, 0x2212..=0x2212, 0x2215..=0x2215,
    ]);
    let extended = FontFace::new().unicode_ranges([0x100..=0x36f, 0x1d00..=0x1eff, 0x20a0..=0x20bf, 0x2113..=0x2113]);
    rune::text::add_static_font_with(include_bytes!("../assets/fonts/SourceSerif4/riso-serif-latin-normal.ttf"), latin.clone());
    rune::text::add_static_font_with(include_bytes!("../assets/fonts/SourceSerif4/riso-serif-latin-italic.ttf"), latin);
    rune::text::add_static_font_with(include_bytes!("../assets/fonts/SourceSerif4/riso-serif-latin-ext-normal.ttf"), extended.clone());
    rune::text::add_static_font_with(include_bytes!("../assets/fonts/SourceSerif4/riso-serif-latin-ext-italic.ttf"), extended);
}

const DEFAULT_FONT: &str = "Iowan Old Style, Charter, Georgia";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ThemeFile {
    name: String,
    #[serde(default)]
    dark: bool,
    background: String,
    text: String,
    accent: String,
    /// Secondary text. Derived from `text` and `background` when left out, like the rest below.
    muted: Option<String>,
    heading: Option<String>,
    heading_weight: Option<f32>,
    link_underline: Option<String>,
    code_background: Option<String>,
    display_font: Option<String>,
    display_shadow: Option<String>,
    link: Option<String>,
    selection: Option<String>,
    /// The writing font and the font of code, as family names or comma-separated lists.
    font: Option<String>,
    mono: Option<String>,
}

pub struct Theme {
    /// The file name without `.toml`: what `akapit theme <id>` takes.
    pub id: String,
    pub name: String,
    pub dark: bool,
    pub bg: Color,
    pub text: Color,
    pub accent: Color,
    pub muted: Color,
    /// Syntax characters and other text that should stay out of the way.
    pub faint: Color,
    pub heading: Color,
    pub heading_weight: f32,
    pub link_underline: Option<Color>,
    pub display_font: Option<Family>,
    pub display_shadow: Option<Color>,
    pub link: Color,
    pub selection: Color,
    pub code_bg: Color,
    pub font: Family,
    pub mono: Family,
    /// The component tokens derived from the three main colours, for the app's chrome.
    pub kit: Kit,
}

impl Theme {
    fn parse(id: &str, source: &str) -> Result<Theme, String> {
        let file: ThemeFile = toml::from_str(source).map_err(|e| e.message().to_string())?;
        let color = |key: &str, value: &str| hex(value).ok_or_else(|| format!("`{key}` is not a colour like #rrggbb: {value}"));
        let optional = |key: &str, value: &Option<String>| value.as_deref().map(|v| color(key, v)).transpose();
        let (bg, text, accent) = (color("background", &file.background)?, color("text", &file.text)?, color("accent", &file.accent)?);
        let kit = Kit::from_palette(PaletteSeed { bg, fg: text, accent });
        Ok(Theme {
            id: id.to_string(),
            name: file.name,
            dark: file.dark,
            bg,
            text,
            accent,
            muted: optional("muted", &file.muted)?.unwrap_or(kit.c.text_muted),
            faint: kit.c.text_faint,
            heading: optional("heading", &file.heading)?.unwrap_or(text),
            link: optional("link", &file.link)?.unwrap_or(accent),
            selection: optional("selection", &file.selection)?.unwrap_or(accent.alpha(0.28)),
            heading_weight: file.heading_weight.unwrap_or(700.0).clamp(100.0, 900.0),
            link_underline: optional("link_underline", &file.link_underline)?,
            code_bg: optional("code_background", &file.code_background)?.unwrap_or_else(|| text.alpha(if file.dark { 0.08 } else { 0.055 })),
            display_font: file.display_font.as_deref().map(Family::intern),
            display_shadow: optional("display_shadow", &file.display_shadow)?,
            font: Family::intern(file.font.as_deref().unwrap_or(DEFAULT_FONT)),
            mono: file.mono.as_deref().map_or(Family::SystemMono, Family::intern),
            kit,
        })
    }
}

/// The size and face of the text being written, from the settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Typography {
    pub size: f32,
    /// Line height as a multiple of `size`.
    pub line_height: f32,
    /// Overrides the theme's writing font.
    pub font: Option<Family>,
}

/// Heading sizes as multiples of the body size, for levels 1 to 6. The editor and the preview
/// share them so a heading looks the same on both sides.
pub const HEADING_SCALE: [f32; 6] = [1.7, 1.38, 1.17, 1.0, 1.0, 1.0];

impl Theme {
    pub fn body(&self, t: &Typography) -> TextStyle {
        TextStyle::new(t.size, 400.0).family(t.font.unwrap_or(self.font)).lh((t.size * t.line_height).round())
    }

    /// How the rendered preview looks in this theme.
    pub fn markdown_style(&self, t: &Typography) -> MarkdownStyle {
        let body = self.body(t);
        let heading = |level: usize| {
            let size = (t.size * HEADING_SCALE[level - 1]).round();
            TextStyle::new(size, self.heading_weight).family(body.family).lh((size * 1.25).round())
        };
        let code_size = (t.size * 0.86).round();
        MarkdownStyle::from_kit(&self.kit)
            .body_font(body)
            .heading_font(1, heading(1))
            .heading_font(2, heading(2))
            .heading_font(3, heading(3))
            .heading_font(4, heading(4))
            .heading_margin(1, t.size * 1.6, t.size * 0.6)
            .heading_margin(2, t.size * 1.8, t.size * 0.5)
            .heading_margin(3, t.size * 1.4, t.size * 0.4)
            .paragraph_margin(0.0, t.size * 0.9)
            .code_block_font(TextStyle::new(code_size, 400.0).family(self.mono).lh((code_size * 1.55).round()))
            .text(self.text)
            .muted(self.muted)
            .link(self.link)
            .heading_color(self.heading)
            .inline_code_bg(self.code_bg)
            .code_block(self.code_bg, Color::TRANSPARENT)
            .quote(self.accent, 3.0, t.size, self.muted)
            .rule(self.kit.c.border_base)
            .selection(self.selection)
    }
}

pub struct Themes {
    pub all: Vec<Rc<Theme>>,
}

impl Themes {
    /// The built-in themes plus every `*.toml` in `dir`. Files that do not parse are skipped and
    /// reported in the second value.
    pub fn load(dir: &Path) -> (Themes, Vec<String>) {
        let mut all: Vec<Rc<Theme>> = BUILT_IN.iter().map(|(id, source)| Rc::new(Theme::parse(id, source).expect("built-in themes parse"))).collect();
        let mut errors = Vec::new();
        let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "toml")).collect();
        files.sort();
        for file in files {
            let id = file.file_stem().unwrap_or_default().to_string_lossy().to_lowercase();
            let parsed = std::fs::read_to_string(&file).map_err(|e| e.to_string()).and_then(|source| Theme::parse(&id, &source));
            match parsed {
                Ok(theme) => match all.iter_mut().find(|t| t.id == id) {
                    Some(slot) => *slot = Rc::new(theme),
                    None => all.push(Rc::new(theme)),
                },
                Err(e) => errors.push(format!("themes/{id}.toml: {e}")),
            }
        }
        (Themes { all }, errors)
    }

    pub fn get(&self, id: &str) -> Option<&Rc<Theme>> {
        self.all.iter().find(|t| t.id.eq_ignore_ascii_case(id) || t.name.eq_ignore_ascii_case(id))
    }

    /// The theme for a choice: a theme id, or `auto` for the light or dark default by system
    /// appearance. A name that no longer exists falls back to the first built-in theme.
    pub fn resolve(&self, choice: &str, light: &str, dark: &str, system_dark: bool) -> &Rc<Theme> {
        let wanted = if choice == "auto" { if system_dark { dark } else { light } } else { choice };
        let fallback = if system_dark { "ink" } else { "paper" };
        self.get(wanted).or_else(|| self.get(fallback)).unwrap_or(&self.all[0])
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_in_themes_parse_and_read_well() {
        let (themes, errors) = Themes::load(Path::new("/nonexistent"));
        assert!(errors.is_empty());
        assert_eq!(themes.all.iter().map(|t| t.id.as_str()).collect::<Vec<_>>(), ["paper", "ink", "chalk", "graphite", "riso"]);
        for theme in &themes.all {
            assert!(theme.text.contrast(theme.bg) >= 7.0, "{}: body text needs strong contrast", theme.id);
            assert!(theme.muted.contrast(theme.bg) >= 4.5, "{}: secondary text must stay readable", theme.id);
            assert!(theme.heading.contrast(theme.bg) >= 4.5 && theme.link.contrast(theme.bg) >= 4.5, "{}", theme.id);
            assert_eq!(theme.dark, theme.bg.luminance() < 0.2, "{}: `dark` must match the background", theme.id);
        }
    }

    #[test]
    fn user_themes_add_to_and_replace_built_ins_and_bad_ones_are_reported() {
        let dir = std::env::temp_dir().join(format!("akapit-themes-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("Sepia.toml"), "name = \"Sepia\"\nbackground = \"#f4ecd8\"\ntext = \"#433422\"\naccent = \"#b5651d\"\n").unwrap();
        std::fs::write(dir.join("chalk.toml"), "name = \"My Chalk\"\nbackground = \"#fafafa\"\ntext = \"#111111\"\naccent = \"#d00000\"\n").unwrap();
        std::fs::write(dir.join("broken.toml"), "name = \"Broken\"\nbackground = \"beige\"\ntext = \"#000\"\naccent = \"#f00\"\n").unwrap();
        std::fs::write(dir.join("typo.toml"), "name = \"Typo\"\nbackground = \"#fff\"\ntext = \"#000\"\naccent = \"#f00\"\nhedaing = \"#00f\"\n").unwrap();
        let (themes, errors) = Themes::load(&dir);
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(themes.all.len(), BUILT_IN.len() + 1);
        assert_eq!(themes.get("sepia").unwrap().name, "Sepia");
        assert_eq!(themes.get("chalk").unwrap().name, "My Chalk");
        assert_eq!(themes.get("sepia").unwrap().link, themes.get("sepia").unwrap().accent, "link falls back to the accent");
        assert_eq!(errors.len(), 2);
        assert!(errors[0].contains("broken") && errors[0].contains("beige"), "{errors:?}");
        assert!(errors[1].contains("hedaing"), "{errors:?}");
    }

    #[test]
    fn auto_follows_the_system_and_a_missing_theme_falls_back() {
        let (themes, _) = Themes::load(Path::new("/nonexistent"));
        let pick = |choice, dark| themes.resolve(choice, "chalk", "graphite", dark).id.clone();
        assert_eq!((pick("auto", false), pick("auto", true)), ("chalk".into(), "graphite".into()));
        assert_eq!(pick("ink", false), "ink");
        assert_eq!((pick("deleted-theme", false), pick("deleted-theme", true)), ("paper".into(), "ink".into()));
    }
}
