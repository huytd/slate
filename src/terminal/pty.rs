//! Minimal PTY child management: openpty, spawn a shell as session leader
//! with a controlling terminal, pump bytes in/out on threads, resize via
//! `TIOCSWINSZ`, and reap the child on a waiter thread.
//!
//! This replaces `alacritty_terminal`'s tty + event-loop machinery now that
//! the VT parser itself lives in libghostty-vt.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::path::PathBuf;
use std::process::{Command, Stdio};

#[allow(dead_code)]
pub enum PtyEvent {
    Data(Vec<u8>),
    Exited(i32),
}

pub struct SpawnOpts {
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: HashMap<String, String>,
    pub cols: u16,
    pub rows: u16,
}

pub struct PtyChild {
    master: File,
    pid: i32,
    writer_tx: flume::Sender<Vec<u8>>,
}

fn set_cloexec(fd: i32) {
    unsafe {
        let flags = libc::fcntl(fd, libc::F_GETFD);
        if flags >= 0 {
            libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC);
        }
    }
}

fn set_winsize(fd: i32, cols: u16, rows: u16) {
    let winsz = libc::winsize { ws_row: rows, ws_col: cols, ws_xpixel: 0, ws_ypixel: 0 };
    unsafe {
        libc::ioctl(fd, libc::TIOCSWINSZ, &winsz as *const libc::winsize);
    }
}

impl PtyChild {
    pub fn spawn(opts: SpawnOpts) -> io::Result<(PtyChild, flume::Receiver<PtyEvent>)> {
        let (mut master_fd, mut slave_fd) = (-1i32, -1i32);
        let mut winsz = libc::winsize {
            ws_row: opts.rows.max(1),
            ws_col: opts.cols.max(1),
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let rc = unsafe {
            libc::openpty(
                &mut master_fd,
                &mut slave_fd,
                std::ptr::null_mut::<libc::c_char>(),
                // Null termios: sane cooked-mode defaults (echo, canonical,
                // signals). TUI apps set raw mode themselves.
                std::ptr::null_mut::<libc::termios>(),
                &mut winsz,
            )
        };
        if rc != 0 {
            return Err(io::Error::last_os_error());
        }
        set_cloexec(master_fd);
        set_cloexec(slave_fd);
        // SAFETY: fds just created by openpty above.
        let master = unsafe { File::from_raw_fd(master_fd) };
        let slave = unsafe { File::from_raw_fd(slave_fd) };

        let mut cmd = Command::new(&opts.program);
        cmd.args(&opts.args)
            .current_dir(&opts.cwd)
            .envs(&opts.env)
            .stdin(Stdio::from(slave.try_clone()?))
            .stdout(Stdio::from(slave.try_clone()?))
            .stderr(Stdio::from(slave));
        let master_fd_for_child = master.as_raw_fd();
        unsafe {
            <Command as std::os::unix::process::CommandExt>::pre_exec(&mut cmd, move || {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                if libc::ioctl(0, libc::TIOCSCTTY as libc::c_ulong, 0) == -1 {
                    return Err(io::Error::last_os_error());
                }
                libc::close(master_fd_for_child);
                Ok(())
            });
        }
        let mut child = cmd.spawn()?;
        let pid = child.id() as i32;

        let (ev_tx, ev_rx) = flume::unbounded::<PtyEvent>();

        // Reader thread: PTY output -> events. `reader_done` disconnects when
        // the reader stops (EOF/EIO once every slave fd is closed), so the
        // waiter can deliver all output before `Exited`.
        let (reader_done_tx, reader_done) = flume::bounded::<()>(0);
        {
            let mut rd = master.try_clone()?;
            let tx = ev_tx.clone();
            std::thread::spawn(move || {
                let _done = reader_done_tx;
                let mut buf = [0u8; 16384];
                loop {
                    match rd.read(&mut buf) {
                        Ok(0) => break,
                        Ok(n) => {
                            if tx.send(PtyEvent::Data(buf[..n].to_vec())).is_err() {
                                break;
                            }
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break,
                    }
                }
            });
        }
        // Waiter thread: reap the child, report exit status.
        {
            let tx = ev_tx.clone();
            std::thread::spawn(move || {
                let status = loop {
                    match child.wait() {
                        Ok(s) => break s.code().unwrap_or(-1),
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                        Err(_) => break -1,
                    }
                };
                // Let the reader drain the child's final output first. Bounded:
                // a background job that inherited the tty keeps it open.
                let _ = reader_done.recv_timeout(std::time::Duration::from_millis(250));
                let _ = tx.send(PtyEvent::Exited(status));
            });
        }
        drop(ev_tx);

        // Writer thread: queued UI writes -> PTY.
        let (writer_tx, writer_rx) = flume::unbounded::<Vec<u8>>();
        {
            let mut wr = master.try_clone()?;
            std::thread::spawn(move || {
                while let Ok(bytes) = writer_rx.recv() {
                    if wr.write_all(&bytes).is_err() {
                        break;
                    }
                }
            });
        }

        Ok((PtyChild { master, pid, writer_tx }, ev_rx))
    }

    pub fn writer_sender(&self) -> flume::Sender<Vec<u8>> {
        self.writer_tx.clone()
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        set_winsize(self.master.as_raw_fd(), cols.max(1), rows.max(1));
    }

    pub fn shutdown(&self) {
        unsafe {
            // Signal the child's whole process group (the shell may have
            // started TUIs in their own groups; SIGHUP to the group plus
            // the session leader covers the common cases).
            let pgid = libc::getpgid(self.pid);
            if pgid > 1 {
                libc::kill(-pgid, libc::SIGHUP);
            }
            libc::kill(self.pid, libc::SIGHUP);
        }
    }
}

impl Drop for PtyChild {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    #[test]
    fn spawn_echo_and_exit() {
        let mut env = HashMap::new();
        env.insert("TERM".to_string(), "xterm-256color".to_string());
        let (_child, rx) = PtyChild::spawn(SpawnOpts {
            program: "/bin/sh".to_string(),
            args: vec!["-c".to_string(), "printf 'hello-from-pty\\n'; exit 3".to_string()],
            cwd: std::env::temp_dir(),
            env,
            cols: 80,
            rows: 24,
        })
        .expect("spawn");
        let mut data = Vec::new();
        let mut exit = None;
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::time::Instant::now() < deadline {
            match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(PtyEvent::Data(b)) => data.extend_from_slice(&b),
                Ok(PtyEvent::Exited(code)) => {
                    exit = Some(code);
                    // Drain any trailing output queued before the exit.
                    while let Ok(PtyEvent::Data(b)) = rx.try_recv() {
                        data.extend_from_slice(&b);
                    }
                    break;
                }
                Err(flume::RecvTimeoutError::Timeout) => continue,
                Err(flume::RecvTimeoutError::Disconnected) => break,
            }
        }
        let text = String::from_utf8_lossy(&data);
        assert!(text.contains("hello-from-pty"), "output was: {text:?}");
        assert_eq!(exit, Some(3));
    }
}
