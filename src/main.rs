//! Rexbox plays a folder of songs shuffled and on repeat in the background, with a floating panel and a
//! menu bar icon. It's written with GPUI so a Windows build stays possible.
//!
//! The binary is both the app and its remote: `rexbox COMMAND` talks to the running app over a Unix
//! socket and starts it when needed (see `client.rs`). Music folders are kept in
//! ~/Library/Application Support/rexbox/settings.json, and every folder of songs in them, down to three
//! levels, is a playlist.

mod app;
mod client;
mod library;
mod mac;
mod panel;
mod player;
mod tray;

use std::{
    cell::{Cell, RefCell},
    io::{BufRead, BufReader, Write},
    os::unix::net::{UnixListener, UnixStream},
    rc::Rc,
    sync::mpsc as std_mpsc,
    time::{Duration, Instant},
};

use futures::{StreamExt, channel::mpsc};
use gpui::{App, QuitMode, WindowingRequest, prelude::*};
use souvlaki::{MediaControlEvent, MediaControls, PlatformConfig};

use crate::{app::*, client::*, mac::*, player::*, tray::*};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).filter(|a| !a.starts_with("-psn_")).collect();
    if !args.is_empty() {
        std::process::exit(run_client(&args));
    }
    if UnixStream::connect(socket_path()).is_ok() {
        return; // already running
    }

    let path = socket_path();
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = std::fs::remove_file(log_path());
    log(format_args!("started, pid {}", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(err) => {
            eprintln!("rexbox: can't listen on {}: {err}", path.display());
            log(format_args!("can't listen on {}: {err}", path.display()));
            std::process::exit(1);
        }
    };
    let (command_tx, mut command_rx) = mpsc::unbounded::<(String, std_mpsc::Sender<String>)>();
    std::thread::spawn(move || {
        for mut conn in listener.incoming().flatten() {
            // A client that connects and sends nothing would otherwise hold up every later command.
            let _ = conn.set_read_timeout(Some(Duration::from_secs(2)));
            let mut line = String::new();
            if BufReader::new(&conn).read_line(&mut line).is_err() {
                continue;
            }
            let line = line.trim().to_string();
            if line.is_empty() {
                let _ = writeln!(conn); // an empty line checks that the app is up
                continue;
            }
            let received = Instant::now();
            let (reply_tx, reply_rx) = std_mpsc::channel();
            if command_tx.unbounded_send((line.clone(), reply_tx)).is_err() {
                break;
            }
            let reply = reply_rx.recv_timeout(Duration::from_secs(8)).unwrap_or_else(|_| "error: no reply".into());
            log(format_args!("{line}: {reply} ({} ms)", received.elapsed().as_millis()));
            // Rust ignores SIGPIPE, so a client that hung up only makes this write fail.
            let _ = writeln!(conn, "{reply}");
        }
    });
    let (media_tx, mut media_rx) = mpsc::unbounded::<MediaControlEvent>();
    let (tray_tx, mut tray_rx) = mpsc::unbounded::<TrayAction>();
    let (pause_tx, mut pause_rx) = mpsc::unbounded::<&'static str>();

    gpui_platform::application()
        .with_assets(Assets)
        .with_windowing(WindowingRequest::Headless) // no Dock icon or app menu
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            let player = cx.new(|_| Player::new());
            // Start opening the audio output now, on another thread.
            player.update(cx, |p, _| p.request_output());
            let config = PlatformConfig { display_name: "Rexbox", dbus_name: "rexbox", hwnd: None };
            let controls = MediaControls::new(config).ok().and_then(|mut controls| {
                let attached = controls.attach(move |event| {
                    let _ = media_tx.unbounded_send(event);
                });
                attached.ok().map(|_| controls)
            });
            if controls.is_none() {
                log("media controls failed");
            }
            player.update(cx, |p, _| p.controls = controls);

            let requests = tray_tx.clone();
            match Tray::new(move |action| {
                let _ = tray_tx.unbounded_send(action);
            }) {
                Ok(tray) => {
                    let tray = Rc::new(RefCell::new(tray));
                    tray.borrow_mut().update(player.read(cx));
                    cx.observe(&player, move |player, cx| tray.borrow_mut().update(player.read(cx))).detach();
                }
                Err(err) => log(format_args!("no menu bar icon: {err}")),
            }

            watch_lock_and_sleep(move |reason| {
                let _ = pause_tx.unbounded_send(reason);
            });

            let state: Shared = Rc::new(RefCell::new(State {
                player: player.clone(),
                window: None,
                offset: Rc::new(Cell::new(OFFSET)),
                owner: None,
                away: false,
                return_to: Rc::new(Cell::new(None)),
                requests,
                toggle_key: Rc::new(RefCell::new(None)),
            }));
            // Walk the music folders now, so the list is ready when it opens.
            player.update(cx, |p, cx| p.refresh_library(cx));

            let commands = state.clone();
            cx.spawn(async move |cx| {
                while let Some((line, reply)) = command_rx.next().await {
                    let answer = handle(&line, &commands, cx).await;
                    let _ = reply.send(answer);
                }
            })
            .detach();

            let media_player = player.clone();
            cx.spawn(async move |cx| {
                while let Some(event) = media_rx.next().await {
                    cx.update(|cx| {
                        media_player.update(cx, |p, cx| {
                            match event {
                                MediaControlEvent::Toggle if p.playing() => p.pause_from_outside(),
                                MediaControlEvent::Toggle => p.resume(),
                                MediaControlEvent::Play => p.resume(),
                                MediaControlEvent::Pause => p.pause_from_outside(),
                                MediaControlEvent::Next => p.next(),
                                MediaControlEvent::Previous => p.prev(),
                                MediaControlEvent::Stop => p.stop(),
                                _ => {}
                            }
                            cx.notify();
                        })
                    });
                }
            })
            .detach();

            let (tray_player, tray_state) = (player.clone(), state.clone());
            cx.spawn(async move |cx| {
                while let Some(action) = tray_rx.next().await {
                    let action: fn(&mut Player) = match action {
                        TrayAction::PlayPause => Player::toggle_pause,
                        TrayAction::Next => Player::next,
                        TrayAction::Prev => Player::prev,
                        TrayAction::Show => {
                            show(&tray_state, false, true, cx).await;
                            continue;
                        }
                        TrayAction::AddFolder => {
                            let state = tray_state.clone();
                            cx.spawn(async move |cx| add_music_folders(&state, cx).await).detach();
                            continue;
                        }
                        TrayAction::Quit => {
                            quit(cx);
                            continue;
                        }
                    };
                    cx.update(|cx| {
                        tray_player.update(cx, |p, cx| {
                            action(p);
                            cx.notify();
                        })
                    });
                }
            })
            .detach();

            let paused_player = player.clone();
            cx.spawn(async move |cx| {
                while let Some(reason) = pause_rx.next().await {
                    cx.update(|cx| {
                        paused_player.update(cx, |p, cx| {
                            p.pause_for(reason);
                            cx.notify();
                        })
                    });
                }
            })
            .detach();

            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(250)).await;
                    cx.update(|cx| {
                        player.update(cx, |p, cx| {
                            p.tick();
                            // Once a second, and only while it matters.
                            if p.ticks.is_multiple_of(4) {
                                p.microphone(if p.watches_microphone() { microphone_in_use() } else { None });
                            }
                            if !p.stopped() {
                                cx.notify();
                            }
                        })
                    });
                    follow_owner(&state, cx);
                }
            })
            .detach();
        });
}
