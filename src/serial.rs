//! Finding the board's serial port. Talking to it is esptool's and
//! esp-idf-monitor's job; this only picks which port they get.

use miette::{IntoDiagnostic, Result, WrapErr};
use serialport::{SerialPortType, UsbPortInfo};

/// Flash baud rate when `-b` is not given; `idf.py`'s default.
pub const DEFAULT_FLASH_BAUD: u32 = 460_800;

/// USB-to-UART bridges found on Espressif and common third-party boards,
/// plus Espressif's own USB devices (USB-Serial-JTAG, USB-OTG CDC).
const KNOWN: &[(u16, Option<u16>, &str)] = &[
    (0x303a, None, "Espressif USB"),
    (0x10c4, Some(0xea60), "CP210x"),
    (0x1a86, Some(0x7523), "CH340"),
    (0x1a86, Some(0x55d3), "CH343"),
    (0x1a86, Some(0x55d4), "CH9102"),
    (0x0403, Some(0x6001), "FT232"),
    (0x0403, Some(0x6010), "FT2232"),
    (0x0403, Some(0x6014), "FT232H"),
    (0x0403, Some(0x6015), "FT231X"),
];

/// A serial port and the USB device behind it.
#[derive(Debug, Clone)]
pub struct PortChoice {
    pub name: String,
    pub usb: UsbPortInfo,
}

impl PortChoice {
    /// Espressif's USB-Serial-JTAG peripheral, which has its own OpenOCD
    /// board file.
    pub fn is_usb_serial_jtag(&self) -> bool {
        self.usb.vid == 0x303a && self.usb.pid == 0x1001
    }

    pub fn describe(&self) -> String {
        let kind = KNOWN
            .iter()
            .find(|(v, p, _)| *v == self.usb.vid && p.is_none_or(|p| p == self.usb.pid))
            .map(|(_, _, k)| *k);
        match (self.is_usb_serial_jtag(), kind) {
            (true, _) => format!("{} (USB-Serial-JTAG)", self.name),
            (false, Some(k)) => format!("{} ({k})", self.name),
            (false, None) if self.usb.vid != 0 => {
                format!("{} ({:04x}:{:04x})", self.name, self.usb.vid, self.usb.pid)
            }
            (false, None) => self.name.clone(),
        }
    }
}

fn no_usb() -> UsbPortInfo {
    UsbPortInfo {
        vid: 0,
        pid: 0,
        serial_number: None,
        manufacturer: None,
        product: None,
    }
}

fn is_known(usb: &UsbPortInfo) -> bool {
    KNOWN
        .iter()
        .any(|(v, p, _)| *v == usb.vid && p.is_none_or(|p| p == usb.pid))
}

/// Every USB serial port, without macOS's `/dev/tty.*` twins of `/dev/cu.*`
/// (opening a tty.* waits for carrier detect).
fn usb_ports() -> Result<Vec<PortChoice>> {
    let ports = serialport::available_ports()
        .into_diagnostic()
        .wrap_err("listing serial ports")?;
    let mut out: Vec<PortChoice> = ports
        .into_iter()
        .filter(|p| !p.port_name.starts_with("/dev/tty."))
        .filter_map(|p| match p.port_type {
            SerialPortType::UsbPort(usb) => Some(PortChoice {
                name: p.port_name,
                usb,
            }),
            _ => None,
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp(&b.name));
    out.dedup_by(|a, b| a.name == b.name);
    Ok(out)
}

/// The port to use: `-p`/`IDF_PORT`, else the one known board on USB.
pub fn select_port(requested: Option<&str>, no_input: bool) -> Result<PortChoice> {
    let ports = usb_ports()?;
    if let Some(name) = requested {
        // Keep the USB IDs when the port is one we can see; `debug` uses
        // them to spot the chip's own USB-Serial-JTAG.
        let usb = ports
            .iter()
            .find(|p| p.name == name || p.name == name.replacen("/dev/tty.", "/dev/cu.", 1))
            .map(|p| p.usb.clone())
            .unwrap_or_else(no_usb);
        return Ok(PortChoice {
            name: name.to_owned(),
            usb,
        });
    }
    let known: Vec<PortChoice> = ports.iter().filter(|p| is_known(&p.usb)).cloned().collect();
    match known.as_slice() {
        [one] => Ok(one.clone()),
        [] => {
            let others: Vec<String> = ports.iter().map(PortChoice::describe).collect();
            let help = if others.is_empty() {
                "Connect the board over USB, or pass -p <PORT> (or set IDF_PORT).".to_owned()
            } else {
                format!(
                    "Other USB serial ports: {}. Pass one with -p <PORT> (or set IDF_PORT).",
                    others.join(", ")
                )
            };
            Err(miette::miette!(help = help, "no ESP board found on USB"))
        }
        many if no_input || !stdin_is_terminal() => {
            let list: Vec<String> = many.iter().map(PortChoice::describe).collect();
            Err(miette::miette!(
                help = "Pick one with -p <PORT> (or set IDF_PORT).",
                "several boards found: {}",
                list.join(", ")
            ))
        }
        many => prompt(many),
    }
}

fn stdin_is_terminal() -> bool {
    use std::io::IsTerminal;
    std::io::stdin().is_terminal() && std::io::stderr().is_terminal()
}

fn prompt(ports: &[PortChoice]) -> Result<PortChoice> {
    use std::io::{BufRead, Write};
    let mut err = std::io::stderr();
    let _ = writeln!(err, "Several boards are connected:");
    for (i, p) in ports.iter().enumerate() {
        let _ = writeln!(err, "  {}) {}", i + 1, p.describe());
    }
    let _ = write!(err, "Which one? [1-{}] ", ports.len());
    let _ = err.flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .into_diagnostic()?;
    match line.trim().parse::<usize>() {
        Ok(n) if (1..=ports.len()).contains(&n) => Ok(ports[n - 1].clone()),
        _ => Err(miette::miette!("no port selected")),
    }
}
