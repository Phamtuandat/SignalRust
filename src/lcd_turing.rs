//! Turing Smart Screen 3.5-inch Rev A USB serial output.
//! Protocol notes: https://github.com/slipalison/bezel/blob/main/docs/reverse-engineering/protocol-turing-rev-a.md

#[cfg(windows)]
use super::TURING35_ID;
use crate::lighting::Color;

const WIDTH: usize = 320;
const HEIGHT: usize = 480;
const ROWS_PER_WRITE: usize = 4;

fn bitmap_header() -> [u8; 6] {
    let area = ((WIDTH - 1) as u64) << 10 | (HEIGHT - 1) as u64;
    let mut header = [0; 6];
    header[..5].copy_from_slice(&area.to_be_bytes()[3..]);
    header[5] = 0xc5;
    header
}

fn encode_rows(data: &mut [u8], colors: &[Color], width: usize, height: usize, row: usize) {
    for (i, bytes) in data.as_chunks_mut::<2>().0.iter_mut().enumerate() {
        let x = (i % WIDTH) * (width - 1) / (WIDTH - 1);
        let y = (row + i / WIDTH) * (height - 1) / (HEIGHT - 1);
        let [r, g, b] = colors[y * width + x].map(u16::from);
        let rgb565 = (r >> 3) << 11 | (g >> 2) << 5 | b >> 3;
        bytes.copy_from_slice(&rgb565.to_le_bytes());
    }
}

#[cfg(windows)]
mod transport {
    use super::*;
    use crate::{invalid, lcd::Panel};
    use serialport::{FlowControl, SerialPortType};
    use std::io::{self, Write};
    use std::sync::{Arc, Condvar, Mutex};
    use std::thread::{self, JoinHandle};
    use std::time::{Duration, Instant};

    pub(in crate::lcd) fn port() -> io::Result<String> {
        let ports = serialport::available_ports().map_err(io::Error::other)?;
        let mut matches = ports.into_iter().filter_map(|port| {
            let SerialPortType::UsbPort(usb) = port.port_type else {
                return None;
            };
            (usb.vid == 0x1a86
                && usb.pid == 0x5722
                && usb
                    .serial_number
                    .is_some_and(|serial| serial.eq_ignore_ascii_case(TURING35_ID)))
            .then_some(port.port_name)
        });
        let port = matches
            .next()
            .ok_or_else(|| invalid("Turing 3.5″ Rev A LCD is disconnected"))?;
        if matches.next().is_some() {
            return Err(invalid(
                "More than one Turing Rev A reports the same USB serial number",
            ));
        }
        Ok(port)
    }

    pub(in crate::lcd) struct UsbOutput {
        shared: Arc<(Mutex<Frames>, Condvar)>,
        worker: Option<JoinHandle<()>>,
        pixels: usize,
    }

    struct Frames {
        colors: Vec<Color>,
        pending: bool,
        ready: bool,
        stopped: bool,
        error: Option<String>,
    }

    impl UsbOutput {
        pub fn open(panel: &Panel, id: &str) -> io::Result<Self> {
            if !id.eq_ignore_ascii_case(TURING35_ID) {
                return Err(invalid("Unrecognized Turing 3.5″ Rev A LCD identifier"));
            }
            let mut device = serialport::new(port()?, 115_200)
                .flow_control(FlowControl::Hardware)
                .timeout(Duration::from_millis(500))
                .dtr_on_open(true)
                .open()
                .map_err(io::Error::other)?;
            let pixels = panel.pixels();
            let width = panel.width;
            let height = panel.height;
            let shared = Arc::new((
                Mutex::new(Frames {
                    colors: vec![[0; 3]; pixels],
                    pending: false,
                    ready: false,
                    stopped: false,
                    error: None,
                }),
                Condvar::new(),
            ));
            let state = Arc::clone(&shared);
            let worker = thread::Builder::new()
                .name("signalrust-usb-lcd".into())
                .spawn(move || {
                    let (lock, wake) = &*state;
                    let mut frame = vec![[0; 3]; pixels];
                    let mut rows = [0; WIDTH * ROWS_PER_WRITE * 2];
                    let mut ready = false;
                    loop {
                        {
                            let mut inbox = wake
                                .wait_while(lock.lock().unwrap(), |inbox| {
                                    !inbox.pending && !inbox.stopped
                                })
                                .unwrap();
                            if inbox.stopped {
                                return;
                            }
                            std::mem::swap(&mut inbox.colors, &mut frame);
                            inbox.pending = false;
                        }
                        let result = (|| -> io::Result<()> {
                            if !ready {
                                let mut orientation = [0; 16];
                                orientation[5..7].copy_from_slice(&[0x79, 100]);
                                orientation[7..9].copy_from_slice(&(WIDTH as u16).to_be_bytes());
                                orientation[9..11].copy_from_slice(&(HEIGHT as u16).to_be_bytes());
                                device.write_all(&orientation)?;
                            }
                            device.write_all(&bitmap_header())?;
                            let started = Instant::now();
                            for row in (0..HEIGHT).step_by(ROWS_PER_WRITE) {
                                encode_rows(&mut rows, &frame, width, height, row);
                                device.write_all(&rows)?;
                                if started.elapsed() > Duration::from_secs(3) {
                                    return Err(io::Error::new(
                                        io::ErrorKind::TimedOut,
                                        "LCD frame transfer timed out",
                                    ));
                                }
                            }
                            Ok(())
                        })();
                        let mut inbox = lock.lock().unwrap();
                        if let Err(error) = result {
                            inbox.error = Some(error.to_string());
                            return;
                        }
                        ready = true;
                        inbox.ready = true;
                    }
                })?;
            Ok(Self {
                shared,
                worker: Some(worker),
                pixels,
            })
        }

        pub fn pixels(&self) -> usize {
            self.pixels
        }

        pub fn present(&mut self, colors: &[Color]) -> io::Result<bool> {
            let (lock, wake) = &*self.shared;
            let mut inbox = lock.lock().unwrap();
            if let Some(error) = inbox.error.take() {
                return Err(io::Error::other(format!("Turing USB LCD: {error}")));
            }
            inbox.colors.copy_from_slice(colors);
            inbox.pending = true;
            wake.notify_one();
            Ok(inbox.ready)
        }
    }

    impl Drop for UsbOutput {
        fn drop(&mut self) {
            let (lock, wake) = &*self.shared;
            lock.lock().unwrap().stopped = true;
            wake.notify_one();
            if let Some(worker) = self.worker.take() {
                let _ = worker.join();
            }
        }
    }
}

#[cfg(windows)]
pub(super) use transport::{UsbOutput, port};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_full_panel_header_and_little_endian_rgb565() {
        assert_eq!(bitmap_header(), [0, 0, 4, 0xfd, 0xdf, 0xc5]);
        assert_eq!(HEIGHT % ROWS_PER_WRITE, 0);
        let mut row = [0; WIDTH * 2];
        encode_rows(&mut row, &[[255, 0, 0], [0, 0, 255]], 2, 1, 0);
        assert_eq!(row[..2], [0, 0xf8]);
        assert_eq!(row[WIDTH * 2 - 2..], [0x1f, 0]);
    }
}
