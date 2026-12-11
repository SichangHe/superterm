//! Child shell on a pty.
use std::ffi::CString;
use std::io;
use std::os::fd::RawFd;
use std::path::Path;

#[derive(Clone, Copy)]
pub struct Pty {
    pub fd: RawFd,
}

impl Pty {
    /// Forks `$SHELL` (or `/bin/sh`) on a new pty with `SUPERTERM_SOCK` set to `sock`.
    pub fn spawn(cols: u16, rows: u16, sock: &Path) -> io::Result<Pty> {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        let shell = CString::new(shell).map_err(io::Error::other)?;
        let sock = CString::new(sock.as_os_str().as_encoded_bytes()).map_err(io::Error::other)?;
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        let mut fd = 0;
        // SAFETY: the child only calls async-signal-safe functions before `execv`.
        let pid = unsafe { libc::forkpty(&mut fd, std::ptr::null_mut(), std::ptr::null(), &ws) };
        if pid < 0 {
            return Err(io::Error::last_os_error());
        }
        if pid == 0 {
            // SAFETY: child process; all pointers are NUL-terminated and outlive the calls.
            unsafe {
                libc::setenv(c"SUPERTERM_SOCK".as_ptr(), sock.as_ptr(), 1);
                libc::setenv(c"TERM".as_ptr(), c"xterm-256color".as_ptr(), 1);
                libc::setenv(c"COLORTERM".as_ptr(), c"truecolor".as_ptr(), 1);
                libc::execv(shell.as_ptr(), [shell.as_ptr(), std::ptr::null()].as_ptr());
                libc::_exit(127);
            }
        }
        // SAFETY: `fd` is the freshly opened master.
        unsafe { libc::fcntl(fd, libc::F_SETFL, libc::O_NONBLOCK) };
        Ok(Pty { fd })
    }

    /// Reads available bytes; `Ok(None)` means EOF (shell exited), empty means would-block.
    pub fn read(&self) -> io::Result<Option<Vec<u8>>> {
        let mut buf = [0u8; 65536];
        // SAFETY: `buf` is valid for its length.
        let n = unsafe { libc::read(self.fd, buf.as_mut_ptr().cast(), buf.len()) };
        match n {
            0 => Ok(None),
            n if n > 0 => Ok(Some(buf[..n as usize].to_vec())),
            _ => match io::Error::last_os_error() {
                e if e.kind() == io::ErrorKind::WouldBlock => Ok(Some(vec![])),
                // Linux reports EIO on the master once the child is gone.
                e if e.raw_os_error() == Some(libc::EIO) => Ok(None),
                e => Err(e),
            },
        }
    }

    pub fn write(&self, mut bytes: &[u8]) {
        while !bytes.is_empty() {
            // SAFETY: `bytes` is valid for its length.
            let n = unsafe { libc::write(self.fd, bytes.as_ptr().cast(), bytes.len()) };
            if n <= 0 {
                return; // Dropping input when the pty buffer is full is fine for a prototype.
            }
            bytes = &bytes[n as usize..];
        }
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let ws = libc::winsize {
            ws_row: rows,
            ws_col: cols,
            ws_xpixel: 0,
            ws_ypixel: 0,
        };
        // SAFETY: `fd` is a pty master and `ws` is valid.
        unsafe { libc::ioctl(self.fd, libc::TIOCSWINSZ, &ws) };
    }
}

impl Pty {
    /// Blocks until the master is readable or hung up.
    pub fn wait_readable(&self) {
        let mut p = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
        // SAFETY: `p` is a valid pollfd and nfds is 1.
        unsafe { libc::poll(&mut p, 1, -1) };
    }
}
