# The site beside the text

A site is a folder with an `akapit.toml`. `akapit init` writes one from what it finds:

```toml
[site]
dev = "pnpm dev"                 # how to start the dev server
url = "http://localhost:4321"    # where it listens

[[collection]]
name = "Blog"
dir = "src/content/blog"
route = "/{slug}"                # the page of a file in dir
template = """
---
title: "{title}"
date: {date}
draft: true
---

"""
```

If the file is already open in Akapit, its page appears without reopening it. After changing
`akapit.toml` by hand, `akapit site reload` reads it again.

In a route, `{slug}` is the front matter `slug`, or the file name without `.md`, and `{path}`
is the file's path inside `dir`. In a template, `{title}`, `{slug}` and `{date}` are filled in.

Opening the Site view starts the dev server if nothing answers at `url` yet. A server Akapit
started stops when Akapit quits; one you started yourself is left alone, and if it goes away
Akapit starts its own. The page reloads through the dev server's own hot reload as the text saves,
and scrolls to the section the caret is in. Clicking a paragraph in the page puts the caret
at that spot in the text. The collections are also what the sidebar lists.
