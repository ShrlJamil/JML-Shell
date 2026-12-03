//! A tiny command socket so keybinds and scripts can drive the
//! running shell: the binary re-invoked with a flag forwards the
//! command here instead of starting a second shell.
//!
//! Protocol: one short line per connection, e.g.
//! "toggle-start-menu". The socket lives in XDG_RUNTIME_DIR,
//! like Hyprland's own IPC sockets.

use std::io::{Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::PathBuf;

pub fn socket_path() -> PathBuf {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    dir.join("jml-shell.sock")
}

/// Client side: deliver one command to the running shell.
pub fn send_command(command: &str) -> std::io::Result<()> {
    let mut stream = UnixStream::connect(socket_path())?;
    stream.write_all(command.as_bytes())?;
    stream.write_all(b"\n")?;
    Ok(())
}

/// Server side: accept commands on a thread and forward them
/// into the given channel. A socket file left behind by a dead
/// shell is removed first; if a live shell already owns the
/// socket (or binding fails), this instance serves nothing.
pub fn serve(tx: async_channel::Sender<String>) {
    std::thread::spawn(move || {
        let path = socket_path();
        if path.exists() {
            if UnixStream::connect(&path).is_ok() {
                return;
            }
            let _ = std::fs::remove_file(&path);
        }
        let listener = match UnixListener::bind(&path) {
            Ok(l) => l,
            Err(_) => return,
        };
        for connection in listener.incoming() {
            let Ok(mut stream) = connection else { continue };
            let _ = stream.set_read_timeout(Some(std::time::Duration::from_millis(500)));
            let mut buf = [0u8; 4096];
            let Ok(n) = stream.read(&mut buf) else { continue };
            let command = String::from_utf8_lossy(&buf[..n]).trim().to_string();
            if !command.is_empty() {
                let _ = tx.send_blocking(command);
            }
        }
    });
}
