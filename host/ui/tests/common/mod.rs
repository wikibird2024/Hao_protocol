//! The C fake device (ports/linux), shared by the test files.
#![allow(dead_code)] // each test file uses a different part

use std::io::{BufRead, BufReader};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command as Process, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::sync::Once;
use std::thread;
use std::time::{Duration, Instant};

static BUILD: Once = Once::new();

pub struct FakeDevice {
    pub child: Child,
    pub port: u16,
    /// Every line the device printed, with the time it arrived.
    lines: Receiver<(Instant, String)>,
}

impl Drop for FakeDevice {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl FakeDevice {
    pub fn start() -> Self {
        let ports_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../ports/linux");
        BUILD.call_once(|| {
            let made = Process::new("make").arg("-s").arg("-C").arg(&ports_dir).status().expect("run make");
            assert!(made.success(), "make -C ports/linux failed");
        });
        let port = TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().port();
        let mut child = Process::new(ports_dir.join("build/fake_device"))
            .args(["--port", &port.to_string()])
            .stdout(Stdio::piped())
            .spawn()
            .expect("start fake device");
        let stdout = child.stdout.take().unwrap();
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let _ = sender.send((Instant::now(), line));
            }
        });
        let deadline = Instant::now() + Duration::from_secs(3);
        while TcpStream::connect(("127.0.0.1", port)).is_err() {
            assert!(Instant::now() < deadline, "fake device did not start");
            thread::sleep(Duration::from_millis(20));
        }
        FakeDevice { child, port, lines }
    }

    /// The time of the first printed line containing `text`, waiting up to `wait`.
    pub fn wait_for_line(&self, text: &str, wait: Duration) -> Option<Instant> {
        let deadline = Instant::now() + wait;
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            match self.lines.recv_timeout(left) {
                Ok((at, line)) if line.contains(text) => return Some(at),
                Ok(_) => {}
                Err(_) => return None,
            }
        }
        None
    }

    pub fn drain_lines(&self) {
        while self.lines.try_recv().is_ok() {}
    }
}
