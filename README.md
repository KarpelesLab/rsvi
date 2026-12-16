# rsvi

A vim-style modal text editor for the terminal, written in Rust.

Keyboard only: rsvi never asks the terminal for mouse events.

## Build

    cargo build --release

Requires Rust 1.95 or later. Runs on Linux and macOS.

The terminal layer (raw mode, input decoding, rendering) is written from
scratch on top of [oscall](https://github.com/KarpelesLab/oscall).
