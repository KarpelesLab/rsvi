//! rsvi: a vim-style modal editor for the terminal. No mouse.
#![allow(dead_code)]

mod key;
mod term;

fn main() {
    println!("rsvi {}", env!("CARGO_PKG_VERSION"));
}
