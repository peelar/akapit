# Themes and settings

Settings are in `~/.config/akapit/settings.toml` (⌘, opens it), and saving the file applies
it: the themes for light and dark mode, the font, its size and line height, the text width,
autosave and typewriter scrolling.

A theme is a TOML file. Four are built in (`paper`, `ink`, `chalk`, `graphite`). A file in
`~/.config/akapit/themes/` adds a theme, or replaces a built-in one of the same name:

```toml
name = "Paper"
background = "#f6f3ea"
text = "#1b1b2f"
accent = "#ff48b0"
# Optional: dark = true, muted, heading, link, selection, font, mono
```
