# rsvi

A vim-style modal text editor for the terminal, written in Rust.

Keyboard only: rsvi never asks the terminal for mouse events, and discards
any it is sent.

## Install

[Releases](https://github.com/KarpelesLab/rsvi/releases) carry ready-made
binaries:

- Linux (x86_64, aarch64, i686, armv7): static, libc-free binaries built with
  [fullrust](https://github.com/KarpelesLab/fullrust). They need no glibc or
  any other library and run on any Linux kernel.
- macOS (aarch64, x86_64).

```bash
v=v0.1.0  # the release to install
curl -fL "https://github.com/KarpelesLab/rsvi/releases/download/$v/rsvi-$v-linux-x86_64.tar.gz" | tar xz rsvi
```

`SHA256SUMS` in each release lists the checksums of the archives.

### Updating

A release binary updates itself: run `rsvi --upgrade`, or `:upgrade` inside the
editor. It asks GitHub for the latest release, downloads the binary built for
the same target, checks it against the SHA-256 digest GitHub reports for it,
and replaces the executable in place. A running editor is not restarted; the
new version is used from the next start. `:upgrade!` (`--upgrade-force`)
reinstalls the latest release even when it is not newer.

Nothing is checked or downloaded unless you ask. A binary you built yourself
finds no release for its target and is left alone; `cargo build
--no-default-features` leaves the updater (and its network code) out
entirely.

## Build

    cargo build --release

Requires Rust 1.95 or later. Runs on Linux and macOS.

The terminal layer (raw mode, input decoding, rendering) is written from
scratch on top of [oscall](https://github.com/KarpelesLab/oscall); there is
no curses or terminal library underneath. Everything Unicode (segmentation,
widths, case mapping, character names, collation) comes from
[intl](https://github.com/KarpelesLab/intlrs). Self-update is
[rsupd](https://github.com/KarpelesLab/rsupd). The only other direct
dependency is `regex`.

## Usage

    rsvi [options] [file ...]

    +N              start at line N (+ alone: last line)
    +/pattern       start at the first match of pattern
    +cmd, -c cmd    run an ex command after loading the first file
    -R              open files read-only
    -u file         use this rc file (-u NONE: none)
    -               read text from standard input
    --upgrade       install the latest release in place of this binary

Type `:help` inside the editor for the command reference.

## What is there

- Normal, insert, replace, visual (character, line, block) and command-line
  modes; counts, registers, marks, the jump list.
- Operators `d c y > < g~ gu gU g? gq !` with motions and the text objects
  `iw aw iW aW is as ip ap i" a" i' a' i( a( i[ a[ i{ a{ i< a<`.
- Undo and redo without limit, `.` repeat, macros (`q`, `@`).
- Search with `/ ? n N * #`, and `:s`, `:g`, `:v` using Vim pattern syntax.
- Ex commands with ranges: `:w :q :e :r :d :m :t :j :normal :sort :!` and more.
- Several buffers, horizontal and vertical splits.
- Syntax highlighting for Rust, C/C++, Go, Python, JavaScript/TypeScript,
  shell, Makefile, TOML, JSON, YAML, Markdown and Vim script.
- The system clipboard as registers `"+` and `"*` (through `wl-copy`,
  `xclip`, `xsel` or `pbcopy`, whichever is installed).
- Mappings (`:map`, `:nmap`, `:vmap`, `:imap`) and options (`:set`).
- Text in any script: the cursor moves by grapheme cluster (a letter with its
  accents, a flag or an emoji sequence is one character), word motions know
  where kanji, kana and hangul words break, sentence motions follow the
  Unicode rules, case changes are full Unicode mappings, `ga` names code
  points and `:sort l` sorts in dictionary order.
- Latin-1 and CRLF files are kept as they are.

## Configuration

Ex commands are read at startup from `~/.rsvirc`, or from
`$XDG_CONFIG_HOME/rsvi/rsvirc`. For example:

    set number autoindent
    set expandtab shiftwidth=4 softtabstop=4
    set hlsearch incsearch ignorecase smartcase
    nmap Q :q<CR>
    imap jk <Esc>

The defaults follow classic Vim: no autoindent, no search highlighting,
8-column tabs.

## Not supported

- The mouse, by design.
- Back references inside a pattern, `\zs`, `\ze` and lookaround (patterns
  are translated for the `regex` crate). `\1` in a `:s` replacement works.
- The `=` operator, tag text objects, folds,
  tab pages, Vim script.
