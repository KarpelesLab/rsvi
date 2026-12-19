//! rsvi: a vim-style modal editor for the terminal. No mouse.

#![allow(clippy::needless_range_loop)]

mod buffer;
mod cmdline;
mod editor;
mod ex;
mod insert;
mod key;
mod motion;
mod normal;
mod syntax;
mod term;
#[cfg(test)]
mod tests;
mod uni;
mod upgrade;
mod vimre;

use editor::Editor;
use std::io::{IsTerminal, Read};
use std::path::PathBuf;

const USAGE: &str = "\
Usage: rsvi [options] [file ...]

  +N            start at line N (+ alone: last line)
  +/pattern     start at the first match of pattern
  +command, -c command
                run an ex command after loading the first file
  -R            open files read-only
  -u file       use this rc file instead of ~/.rsvirc (-u NONE: none)
  -             read text from standard input
  -h, --help    show this help
  --version     show the version
  --upgrade     install the latest release in place of this binary
                (--upgrade-force: even if it is not newer)

Type :help inside the editor for a command reference.";

fn rc_path() -> Option<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let xdg = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| home.clone().map(|h| h.join(".config")));
    [
        home.map(|h| h.join(".rsvirc")),
        xdg.map(|x| x.join("rsvi/rsvirc")),
    ]
    .into_iter()
    .flatten()
    .find(|p| p.is_file())
}

fn main() {
    let mut files: Vec<String> = Vec::new();
    let mut cmds: Vec<String> = Vec::new();
    let mut readonly = false;
    let mut rc: Option<Option<PathBuf>> = None;
    let mut args = std::env::args().skip(1);
    let mut only_files = false;
    while let Some(a) = args.next() {
        if only_files {
            files.push(a);
            continue;
        }
        match a.as_str() {
            "--" => only_files = true,
            "-h" | "--help" => {
                println!("{USAGE}");
                return;
            }
            "--version" => {
                println!("rsvi {}", env!("CARGO_PKG_VERSION"));
                return;
            }
            "--upgrade" | "--upgrade-force" => match upgrade::run(a == "--upgrade-force") {
                Ok(msg) => {
                    println!("{msg}");
                    return;
                }
                Err(e) => {
                    eprintln!("rsvi: {e}");
                    std::process::exit(1);
                }
            },
            "-R" => readonly = true,
            "-c" => cmds.extend(args.next()),
            "-u" => {
                rc = Some(match args.next().as_deref() {
                    Some("NONE") | None => None,
                    Some(p) => Some(PathBuf::from(p)),
                })
            }
            "+" => cmds.push("$".into()),
            "-" => files.push(a),
            s if s.starts_with('+') => cmds.push(s[1..].to_string()),
            s if s.starts_with('-') => {
                eprintln!("rsvi: unknown option {s}\n{USAGE}");
                std::process::exit(2);
            }
            _ => files.push(a),
        }
    }

    let stdin_text = if files.iter().any(|f| f == "-") {
        let mut data = Vec::new();
        let _ = std::io::stdin().read_to_end(&mut data);
        Some(data)
    } else {
        None
    };
    if !std::io::stdout().is_terminal() {
        eprintln!("rsvi: output is not a terminal");
        std::process::exit(1);
    }
    let term = match term::Term::new() {
        Ok(t) => t,
        Err(e) => {
            eprintln!("rsvi: cannot open the terminal: {e}");
            std::process::exit(1);
        }
    };
    let hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        term::emergency_restore();
        hook(info);
    }));

    let mut ed = Editor::new(term);
    ed.term.enter();
    ed.layout_rects();
    let mut errors: Vec<String> = Vec::new();
    if let Some(p) = rc.unwrap_or_else(rc_path)
        && let Err(e) = ed.source(&p)
    {
        errors.push(e);
    }
    let mut first = true;
    for f in &files {
        let id = if f == "-" {
            let id = ed.new_buf();
            if let (Some(b), Some(data)) = (ed.bufs.get_mut(&id), &stdin_text) {
                b.set_bytes(data);
            }
            Ok(id)
        } else {
            ed.open_file(&editor::expand_home(f))
        };
        match id {
            Ok(id) => {
                if readonly && let Some(b) = ed.bufs.get_mut(&id) {
                    b.readonly = true;
                }
                if first {
                    let msg = ed.msg.take();
                    ed.switch_buf(id);
                    ed.msg = msg;
                    first = false;
                }
            }
            Err(e) => errors.push(e),
        }
    }
    if files.len() > 1 {
        ed.info(format!("{} files to edit", files.len()));
    }
    for c in cmds {
        if let Err(e) = ed.exec_ex(&c)
            && !e.is_empty()
        {
            errors.push(e);
        }
    }
    ed.commit_undo();
    if !errors.is_empty() {
        ed.pager(errors);
    }
    ed.run();
    ed.term.leave();
    std::process::exit(ed.exit_code);
}
