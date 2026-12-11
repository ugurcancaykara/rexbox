//! The command line: commands sent to the running app over its socket, commands that only read or change
//! the settings, and the app's log.

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::Command,
    sync::OnceLock,
    time::{Duration, Instant},
};

use crate::library::*;

pub fn socket_path() -> PathBuf {
    PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("Library/Caches/rexbox/rexbox.sock")
}

/// ~/Library/Caches/rexbox/rexbox.log, which starts fresh at each launch.
pub fn log_path() -> PathBuf {
    socket_path().with_file_name("rexbox.log")
}

/// Appends a line to the log, starting with the milliseconds since launch.
pub fn log(message: impl std::fmt::Display) {
    static START: OnceLock<Instant> = OnceLock::new();
    let start = START.get_or_init(Instant::now);
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(log_path()) {
        let _ = writeln!(file, "{:>7}ms {message}", start.elapsed().as_millis());
    }
}

/// Sends one line to the app and returns its reply, or None when the app isn't running.
pub fn ask(line: &str) -> Option<String> {
    let mut stream = UnixStream::connect(socket_path()).ok()?;
    writeln!(stream, "{line}").ok()?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).ok()?;
    Some(reply.trim_end_matches('\n').to_string())
}

/// Opens the app bundle this binary lives in, in the background, and waits for its socket.
pub fn launch_app() -> bool {
    let exe = std::env::current_exe().ok();
    let bundle = exe
        .as_deref()
        .and_then(|exe| exe.ancestors().nth(3))
        .filter(|bundle| bundle.extension().is_some_and(|ext| ext == "app"));
    let Some(bundle) = bundle else {
        eprintln!("rexbox: run the copy inside the .app bundle");
        return false;
    };
    if !Command::new("/usr/bin/open").arg("-g").arg(bundle).status().is_ok_and(|s| s.success()) {
        return false;
    }
    for _ in 0..50 {
        if UnixStream::connect(socket_path()).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    false
}

pub fn run_client(args: &[String]) -> i32 {
    // `--key KEY` tells the app which key Rex binds to `toggle`, so the panel can match it (see `Chord`).
    let (key, args) = match args {
        [flag, key, rest @ ..] if flag == "--key" => (Some(key.as_str()), rest),
        _ => (None, args),
    };
    let Some(command) = args.first() else { return usage() };
    let argument = args.get(1).map(|a| expand(a));
    match (command.as_str(), argument) {
        // One line per playlist: path, name, music folder and song count, separated by tabs. FOLDER limits
        // it to one folder.
        ("list", folder) => {
            let folders = match folder {
                Some(folder) => vec![folder],
                None => Settings::load().folders,
            };
            let mut out = std::io::stdout().lock();
            for p in playlists(&folders) {
                let line = format!("{}\t{}\t{}\t{}", p.path.display(), p.name, tilde(&p.folder), p.songs);
                if writeln!(out, "{line}").is_err() {
                    break; // the reader stopped reading
                }
            }
            0
        }
        ("folders", _) => {
            for folder in Settings::load().folders {
                println!("{}\t{}", folder.display(), tilde(&folder));
            }
            0
        }
        ("add-folder", Some(folder)) => report(Settings::add_folder(&folder)),
        ("remove-folder", Some(folder)) => report(Settings::remove_folder(&folder)),
        ("status", None) => {
            println!("{}", ask("status").unwrap_or_else(|| "stopped".into()));
            0
        }
        // These need the app, so they start it if it isn't running. add-folder without DIR opens the folder
        // chooser.
        (command @ ("toggle" | "show" | "browse" | "play" | "add-folder"), folder) => {
            let line = match folder {
                Some(folder) if command == "play" => format!("play {}", folder.display()),
                _ if command == "play" => return usage(),
                _ => command.to_string(),
            };
            let send = || {
                if let Some(key) = key {
                    ask(&format!("key {key}"))?;
                }
                ask(&line)
            };
            let mut reply = send();
            if reply.is_none() && launch_app() {
                reply = send();
            }
            let reply = reply.unwrap_or_else(|| "error: the app didn't start".into());
            println!("{reply}");
            if reply.starts_with("error") { 1 } else { 0 }
        }
        ("debug-add", Some(folder)) => {
            println!("{}", ask(&format!("debug-add {}", folder.display())).unwrap_or_else(|| "not running".into()));
            0
        }
        ("hide" | "pause" | "resume" | "next" | "prev" | "stop" | "quit" | "debug" | "debug-lock", None) => {
            println!("{}", ask(command).unwrap_or_else(|| "not running".into()));
            0
        }
        _ => usage(),
    }
}

fn usage() -> i32 {
    println!(
        "usage: rexbox [--key KEY] toggle|show|hide|browse|play DIR|pause|resume|next|prev|stop|status|quit\n\
         \x20      rexbox list [FOLDER]|folders|add-folder [DIR]|remove-folder DIR"
    );
    2
}

fn report(result: Result<String, String>) -> i32 {
    match result {
        Ok(message) => {
            println!("{message}");
            0
        }
        Err(message) => {
            println!("error: {message}");
            1
        }
    }
}
