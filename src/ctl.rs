//! Control socket: lets programs in the terminal drive the app (`superterm open FILE`).
//! Protocol: one line per connection, `open ABS_PATH` or `send TEXT` (TEXT uses `\n \r \t \e \\` escapes).
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};

pub enum Cmd {
    Open(PathBuf),
    Send(Vec<u8>),
}

pub fn sock_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join(format!("superterm-{}.sock", std::process::id()))
}

fn unescape(s: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut it = s.chars();
    while let Some(c) = it.next() {
        let c = if c != '\\' {
            c
        } else {
            match it.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                Some('t') => '\t',
                Some('e') => '\x1b',
                Some(o) => o,
                None => '\\',
            }
        };
        out.extend(c.to_string().into_bytes());
    }
    out
}

fn parse(line: &str) -> Option<Cmd> {
    let (verb, arg) = line.trim_end_matches('\n').split_once(' ')?;
    match verb {
        "open" => Some(Cmd::Open(arg.into())),
        "send" => Some(Cmd::Send(unescape(arg))),
        _ => None,
    }
}

/// Accepts connections on a thread; valid commands arrive on the returned channel.
pub fn listen(path: &Path) -> std::io::Result<smol::channel::Receiver<Cmd>> {
    let _ = std::fs::remove_file(path);
    let l = UnixListener::bind(path)?;
    let (tx, rx) = smol::channel::unbounded();
    std::thread::spawn(move || {
        for s in l.incoming().flatten() {
            let _ = s.set_read_timeout(Some(std::time::Duration::from_millis(200)));
            let mut line = String::new();
            if BufReader::new(s).read_line(&mut line).is_ok() {
                if let Some(cmd) = parse(&line) {
                    if tx.send_blocking(cmd).is_err() {
                        return;
                    }
                }
            }
        }
    });
    Ok(rx)
}

/// Sends one command line to the app named by `SUPERTERM_SOCK`.
pub fn client(line: &str) -> Result<(), String> {
    let sock = std::env::var("SUPERTERM_SOCK")
        .map_err(|_| "SUPERTERM_SOCK unset: not inside a superterm")?;
    let mut s = UnixStream::connect(&sock).map_err(|e| format!("{sock}: {e}"))?;
    writeln!(s, "{line}").map_err(|e| e.to_string())
}
