//! rsvi: a vim-style modal editor for the terminal. No mouse.
#![allow(dead_code)]

mod buffer;
mod key;
mod motion;
mod syntax;
mod vimre;
mod term;

fn main() {
    println!("rsvi {}", env!("CARGO_PKG_VERSION"));
}
