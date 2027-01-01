<p align="center">
  <img src="assets/icon.png" alt="" width="128" height="128">
</p>

<h1 align="center">Akapit</h1>

<p align="center"><strong>A quiet Markdown editor for writing blog posts,<br>with your real site beside the text and an agent for an editor.</strong></p>

![Akapit showing a draft beside its page on the site](docs/images/site.png)

*Akapit* is Polish for "paragraph".

## Install

```sh
curl -fsSL https://github.com/peelar/akapit/releases/latest/download/install-mac.sh | sh
```

For Macs with Apple silicon. It puts Akapit in `~/Applications` and the `akapit` command in `~/.local/bin`. Add `-s -- --uninstall` after `sh` to remove it.

Then open a post, or a whole folder of them:

```sh
akapit post.md
akapit ~/blog
```

### Updates

Akapit checks for updates at launch and every five minutes. When a download is ready, click **Update** to restart now or leave Akapit in the background for two minutes. Akapit waits until changes are saved, dialogs are closed, and active jobs have finished before restarting automatically.

If your version predates automatic updates, quit Akapit and run the installer once more. Builds from source stay on the version you built.

## See the real page as you write

Akapit starts your site's dev server and shows the post's actual page next to the text, in your fonts and your layout. The page follows your caret, and clicking a paragraph in it takes you to that spot in the text.

Run `akapit init` in your site's folder to set it up. It recognizes Astro, Next.js, Hugo, Jekyll and Eleventy. [More about sites](docs/site.md)

## Let an agent edit, and keep the last word

![A suggestion from an agent, with the old words struck through and Accept and Reject buttons](docs/images/review.png)

Agents don't write into your post. They suggest, say why, and you accept or reject each change. Leave notes on a passage and the agent can answer them.

Teach your agent how with one command, run in your project:

```sh
akapit skill install
```

[More about working with an agent](docs/working-with-agents.md)

## Just the words

![Focus mode, with everything but the current paragraph dimmed](docs/images/focus.png)

Press <kbd>⇧</kbd><kbd>⌘</kbd><kbd>F</kbd> and everything but the text goes away. Markdown marks stay hidden until you touch what they mark, front matter becomes a tidy list of properties, and your work saves itself. [More about writing](docs/writing.md)

Five themes come built in, including Riso, inspired by [peelar.dev](https://peelar.dev).
[Your own theme](docs/themes.md) is a few lines of TOML.

## Build from source

You need [Rust](https://rustup.rs) and the Xcode Command Line Tools.

```sh
git clone https://github.com/peelar/akapit
cd akapit
./package.sh
```

This installs the app and the command in the same places. Akapit also runs on Linux, where the site's page opens in your browser instead of beside the text: `cargo build --release` gives you `target/release/akapit`.

Working on Akapit itself? `cargo test` runs the tests, and `cargo run -- snap window.png post.md --view preview` renders the window to an image without opening it.

Akapit is built on [Rune](https://github.com/anomalyco/rune). [MIT license](LICENSE)
