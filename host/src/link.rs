//! Byte links to a device: TCP (std) and a serial port (Linux termios through libc).

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::time::Duration;

pub trait Link {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()>;
    /// Reads what has arrived, waiting at most `timeout`. Ok(0) means nothing arrived in time.
    fn read_some(&mut self, buffer: &mut [u8], timeout: Duration) -> io::Result<usize>;
}

pub struct TcpLink {
    stream: TcpStream,
}

impl TcpLink {
    pub fn connect(address: &str) -> io::Result<Self> {
        let stream = TcpStream::connect(address)?;
        stream.set_nodelay(true)?;
        Ok(TcpLink { stream })
    }
}

impl Link for TcpLink {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.stream.write_all(bytes) // one call per frame: the frame stays in one piece (Part 1 §11.2)
    }

    fn read_some(&mut self, buffer: &mut [u8], timeout: Duration) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(timeout.max(Duration::from_millis(1))))?;
        match self.stream.read(buffer) {
            Ok(0) => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "device closed the connection")),
            Ok(count) => Ok(count),
            Err(error) if matches!(error.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => Ok(0),
            Err(error) => Err(error),
        }
    }
}

/// A serial port in raw mode. ⚪ Not yet checked with a real board.
pub struct SerialLink {
    fd: libc::c_int,
}

fn baud_constant(baud: u32) -> Option<libc::speed_t> {
    Some(match baud {
        9_600 => libc::B9600,
        19_200 => libc::B19200,
        38_400 => libc::B38400,
        57_600 => libc::B57600,
        115_200 => libc::B115200,
        230_400 => libc::B230400,
        460_800 => libc::B460800,
        921_600 => libc::B921600,
        _ => return None,
    })
}

impl SerialLink {
    pub fn open(path: &str, baud: u32) -> io::Result<Self> {
        let speed = baud_constant(baud)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("baud {baud} not supported")))?;
        let c_path = std::ffi::CString::new(path).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        // SAFETY: plain POSIX calls on a file descriptor this struct owns; termios is fully set by tcgetattr.
        unsafe {
            let fd = libc::open(c_path.as_ptr(), libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC);
            if fd < 0 {
                return Err(io::Error::last_os_error());
            }
            let link = SerialLink { fd };
            let mut settings: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut settings) != 0 {
                return Err(io::Error::last_os_error());
            }
            libc::cfmakeraw(&mut settings);
            settings.c_cflag |= libc::CLOCAL | libc::CREAD;
            settings.c_cc[libc::VMIN] = 0;
            settings.c_cc[libc::VTIME] = 0;
            if libc::cfsetispeed(&mut settings, speed) != 0
                || libc::cfsetospeed(&mut settings, speed) != 0
                || libc::tcsetattr(fd, libc::TCSANOW, &settings) != 0
            {
                return Err(io::Error::last_os_error());
            }
            libc::tcflush(fd, libc::TCIOFLUSH);
            Ok(link)
        }
    }
}

impl Link for SerialLink {
    fn write_all(&mut self, bytes: &[u8]) -> io::Result<()> {
        let mut sent = 0;
        while sent < bytes.len() {
            // SAFETY: the pointer and length come from a valid slice.
            let count = unsafe { libc::write(self.fd, bytes[sent..].as_ptr().cast(), bytes.len() - sent) };
            if count < 0 {
                return Err(io::Error::last_os_error());
            }
            sent += count as usize;
        }
        Ok(())
    }

    fn read_some(&mut self, buffer: &mut [u8], timeout: Duration) -> io::Result<usize> {
        let mut wait = libc::pollfd { fd: self.fd, events: libc::POLLIN, revents: 0 };
        let timeout_ms = timeout.as_millis().min(i32::MAX as u128) as libc::c_int;
        // SAFETY: one valid pollfd; then a read into a valid buffer.
        unsafe {
            let ready = libc::poll(&mut wait, 1, timeout_ms);
            if ready < 0 {
                return Err(io::Error::last_os_error());
            }
            if ready == 0 {
                return Ok(0);
            }
            let count = libc::read(self.fd, buffer.as_mut_ptr().cast(), buffer.len());
            if count < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(count as usize)
        }
    }
}

impl Drop for SerialLink {
    fn drop(&mut self) {
        // SAFETY: the descriptor is owned by this struct and closed once.
        unsafe {
            libc::close(self.fd);
        }
    }
}
