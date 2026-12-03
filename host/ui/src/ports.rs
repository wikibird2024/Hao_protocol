//! Finds serial ports, so nobody has to type /dev/ttyUSB0 by hand.

use std::fs;
use std::path::Path;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SerialPort {
    pub path: String,
    /// The USB name from /dev/serial/by-id, when there is one ("usb-Espressif_USB_JTAG...").
    pub description: String,
}

impl SerialPort {
    pub fn label(&self) -> String {
        if self.description.is_empty() {
            self.path.clone()
        } else {
            format!("{}  ·  {}", self.path, self.description)
        }
    }
}

/// USB serial adapters and boards with native USB (ttyUSB*, ttyACM*), sorted by path.
pub fn find_serial_ports() -> Vec<SerialPort> {
    find_in(Path::new("/dev"), Path::new("/dev/serial/by-id"))
}

fn find_in(dev_dir: &Path, by_id_dir: &Path) -> Vec<SerialPort> {
    let mut ports: Vec<SerialPort> = fs::read_dir(dev_dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            (name.starts_with("ttyUSB") || name.starts_with("ttyACM"))
                .then(|| SerialPort { path: entry.path().to_string_lossy().into_owned(), description: String::new() })
        })
        .collect();
    for entry in fs::read_dir(by_id_dir).into_iter().flatten().flatten() {
        let Ok(target) = fs::canonicalize(entry.path()) else { continue };
        let Some(target_name) = target.file_name() else { continue };
        let id_name = entry.file_name().to_string_lossy().into_owned();
        for port in &mut ports {
            if Path::new(&port.path).file_name() == Some(target_name) {
                port.description = id_name.trim_end_matches("-if00-port0").trim_end_matches("-if00").to_string();
            }
        }
    }
    ports.sort_by(|left, right| left.path.cmp(&right.path));
    ports
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_usb_ports_and_their_names() {
        let root = std::env::temp_dir().join(format!("haolink-ports-{}", std::process::id()));
        let dev_dir = root.join("dev");
        let by_id_dir = root.join("by-id");
        fs::create_dir_all(&dev_dir).unwrap();
        fs::create_dir_all(&by_id_dir).unwrap();
        for name in ["ttyUSB0", "ttyACM1", "ttyS0", "null"] {
            fs::write(dev_dir.join(name), b"").unwrap();
        }
        std::os::unix::fs::symlink(dev_dir.join("ttyACM1"), by_id_dir.join("usb-Espressif_JTAG_1234-if00")).unwrap();
        let ports = find_in(&dev_dir, &by_id_dir);
        fs::remove_dir_all(&root).unwrap();
        let paths: Vec<String> = ports.iter().map(|port| port.path.rsplit('/').next().unwrap().to_string()).collect();
        assert_eq!(paths, ["ttyACM1", "ttyUSB0"]);
        assert_eq!(ports[0].description, "usb-Espressif_JTAG_1234");
        assert_eq!(ports[1].description, "");
    }
}
