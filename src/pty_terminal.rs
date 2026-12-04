use portable_pty::{native_pty_system, CommandBuilder, PtySize};
use std::io::{Read, Write};
use std::sync::{Arc, Mutex};

pub struct PtyTerminal {
    writer: Arc<Mutex<Option<Box<dyn Write + Send>>>>,
}

impl PtyTerminal {
    pub fn new() -> Self {
        Self {
            writer: Arc::new(Mutex::new(None)),
        }
    }

    pub fn spawn_command<F, D>(&self, cmd_line: &str, on_line: F, on_exit: D)
    where
        F: Fn(String, bool) + Send + Sync + 'static,
        D: Fn(bool) + Send + Sync + 'static,
    {
        let pty_system = native_pty_system();
        let pair = match pty_system.openpty(PtySize {
            rows: 24,
            cols: 100,
            pixel_width: 0,
            pixel_height: 0,
        }) {
            Ok(p) => p,
            Err(e) => {
                on_line(format!("PTY open error: {e}"), false);
                on_exit(false);
                return;
            }
        };

        let mut cmd = CommandBuilder::new("bash");
        cmd.args(["-lc", cmd_line]);

        let mut child = match pair.slave.spawn_command(cmd) {
            Ok(c) => c,
            Err(e) => {
                on_line(format!("PTY spawn error: {e}"), false);
                on_exit(false);
                return;
            }
        };
        drop(pair.slave);

        if let Ok(w) = pair.master.take_writer() {
            *self.writer.lock().unwrap() = Some(w);
        }

        let mut reader = match pair.master.try_clone_reader() {
            Ok(r) => r,
            Err(e) => {
                on_line(format!("PTY reader error: {e}"), false);
                on_exit(false);
                return;
            }
        };

        let writer_ref = Arc::clone(&self.writer);
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let mut pending = String::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let chunk = strip_ansi(&String::from_utf8_lossy(&buf[..n]));
                        pending.push_str(&chunk);
                        loop {
                            let next_nl = pending.find('\n');
                            let next_cr = pending.find('\r');
                            match (next_nl, next_cr) {
                                (Some(nl), Some(cr)) if cr < nl => {
                                    if cr + 1 == nl {
                                        let line = pending[..cr].to_string();
                                        pending.drain(..=nl);
                                        if !line.trim().is_empty() {
                                            on_line(line, false);
                                        }
                                    } else {
                                        let line = pending[..cr].to_string();
                                        pending.drain(..=cr);
                                        if !line.trim().is_empty() {
                                            on_line(line, true);
                                        }
                                    }
                                }
                                (Some(nl), _) => {
                                    let line = pending[..nl].trim_end_matches('\r').to_string();
                                    pending.drain(..=nl);
                                    if !line.trim().is_empty() {
                                        on_line(line, false);
                                    }
                                }
                                (None, Some(cr)) => {
                                    let line = pending[..cr].to_string();
                                    pending.drain(..=cr);
                                    if !line.trim().is_empty() {
                                        on_line(line, true);
                                    }
                                }
                                (None, None) => break,
                            }
                        }
                        // Flush live partial progress chunks (e.g. `7z` / `aria2c` / `curl`) even without \n or \r
                        let pending_lower = pending.to_lowercase();
                        if pending.len() >= 4
                            && (pending.contains('%')
                                || pending_lower.contains("extracting")
                                || pending_lower.contains("downloading"))
                        {
                            let status = pending.trim().to_string();
                            pending.clear();
                            if !status.is_empty() {
                                on_line(status, true);
                            }
                        } else if pending_lower.contains("password")
                            || pending_lower.contains("passphrase")
                            || pending_lower.contains("[sudo]")
                            || pending.ends_with(": ")
                            || pending.ends_with(':')
                            || pending.ends_with("$ ")
                        {
                            let prompt = pending.trim().to_string();
                            pending.clear();
                            if !prompt.is_empty() {
                                on_line(prompt, false);
                            }
                        }
                    }
                }
            }
            if !pending.trim().is_empty() {
                on_line(pending.trim().to_string(), false);
            }
            let ok = child.wait().map(|s| s.success()).unwrap_or(false);
            *writer_ref.lock().unwrap() = None;
            on_exit(ok);
        });
    }

    pub fn send_line(&self, input: &str) -> Result<(), String> {
        let mut guard = self.writer.lock().unwrap();
        let w = guard
            .as_mut()
            .ok_or_else(|| "No active terminal session. Click Approve & Setup or run a command first.".to_string())?;
        let line = format!("{input}\n");
        w.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
        w.flush().map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn has_session(&self) -> bool {
        self.writer.lock().unwrap().is_some()
    }

    pub fn start_interactive_shell<F>(&self, cwd: &str, on_line: F)
    where
        F: Fn(String, bool) + Send + Sync + 'static,
    {
        if self.has_session() {
            return;
        }
        let pty_system = native_pty_system();
        let Ok(pair) = pty_system.openpty(PtySize {
            rows: 24,
            cols: 110,
            pixel_width: 0,
            pixel_height: 0,
        }) else {
            return;
        };

        let mut cmd = CommandBuilder::new("bash");
        cmd.args(["--norc", "-i"]);
        if !cwd.is_empty() && std::path::Path::new(cwd).is_dir() {
            cmd.cwd(cwd);
        }
        cmd.env("TERM", "xterm-256color");
        cmd.env("PS1", "nuxcode$ ");

        let Ok(mut child) = pair.slave.spawn_command(cmd) else {
            return;
        };
        drop(pair.slave);

        if let Ok(w) = pair.master.take_writer() {
            *self.writer.lock().unwrap() = Some(w);
        }

        let Ok(mut reader) = pair.master.try_clone_reader() else {
            return;
        };
        let writer_ref = Arc::clone(&self.writer);
        std::thread::spawn(move || {
            let mut buf = [0u8; 2048];
            let mut pending = String::new();
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => {
                        let chunk = strip_ansi(&String::from_utf8_lossy(&buf[..n]));
                        pending.push_str(&chunk);
                        while let Some(nl) = pending.find('\n') {
                            let line = pending[..nl].trim_end_matches('\r').to_string();
                            pending.drain(..=nl);
                            if !line.trim().is_empty() {
                                on_line(line, false);
                            }
                        }
                    }
                }
            }
            let _ = child.wait();
            *writer_ref.lock().unwrap() = None;
        });
    }
}

fn strip_ansi(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&nc) = chars.peek() {
                    chars.next();
                    if ('@'..='~').contains(&nc) {
                        break;
                    }
                }
            } else if chars.peek() == Some(&']') {
                chars.next();
                while let Some(nc) = chars.next() {
                    if nc == '\x07' {
                        break;
                    }
                }
            }
        } else if c == '\x08' {
            if !out.ends_with('\n') && !out.ends_with('\r') {
                out.pop();
            }
        } else {
            out.push(c);
        }
    }
    out
}
