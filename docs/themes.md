# Themes and settings

Settings are in `~/.config/akapit/settings.toml` (⌘, opens it), and saving the file applies
it: the themes for light and dark mode, the font, its size and line height, the text width,
autosave and typewriter scrolling.

The built-in themes are Paper, Ink, Chalk, Graphite and Riso. To try the typography and
two inks of [peelar.dev](https://peelar.dev), choose **Theme: Riso** in the command palette
(⇧⌘P) or run `akapit theme riso`.

A TOML file in `~/.config/akapit/themes/` adds a theme or replaces one of the same name.

```toml
name = "Paper"
background = "#f6f3ea"
text = "#1b1b2f"
accent = "#ff48b0"
# Optional: dark = true, muted, heading, heading_weight, link, link_underline,
# selection, code_background, font, mono, display_font, display_shadow
```

`heading_weight` sets the weight of Markdown headings (100–900). `display_font` and
`display_shadow` style the Akapit name on the welcome screen.
