use crate::lighting::Color;
use hidapi::{DeviceInfo, HidDevice};
use std::io;
use std::thread;
use std::time::Duration;

pub const MAX_LEDS: usize = 204;
const REPORT_SIZE: usize = 65;
const LEDS_PER_REPORT: usize = 50;
const DIRECT_COLOR: u8 = 0x32;
const COMMIT: u8 = 0x33;
const START_DIRECT: u8 = 0x34;
const SET_MODE: u8 = 0x38;
const HARDWARE_MODE: u8 = 1;
const SOFTWARE_MODE: u8 = 2;

type Report = [u8; REPORT_SIZE];

#[derive(Clone, Copy)]
pub struct Layout([usize; 2]);

impl Layout {
    pub fn new(first: usize, second: usize) -> io::Result<Self> {
        let total = first.saturating_add(second);
        if !(1..=MAX_LEDS).contains(&total) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("specify 1–{MAX_LEDS} LEDs total across the two channels"),
            ));
        }
        Ok(Self([first, second]))
    }

    pub fn len(self) -> usize {
        self.0.iter().sum()
    }
}

pub fn matches(info: &DeviceInfo) -> bool {
    info.vendor_id() == 0x1b1c
        && info.product_id() == 0x0c0b
        && matches!(info.interface_number(), -1 | 0 | 2)
}

pub struct Controller {
    device: HidDevice,
    arduino: bool,
    response: [u8; 17],
}

impl Controller {
    pub fn new(device: HidDevice, arduino: bool) -> Self {
        Self {
            device,
            arduino,
            response: [0; 17],
        }
    }

    pub fn render(&mut self, layout: Layout, pixels: &[Color]) -> io::Result<()> {
        for _ in 0..128 {
            let read = self
                .device
                .read_timeout(&mut self.response, 0)
                .map_err(io::Error::other)?;
            if read == 0 {
                break;
            }
        }
        write_frame(
            layout,
            pixels,
            self.arduino,
            Duration::from_millis(1),
            |report| self.send(report),
        )
    }

    pub fn restore(&mut self, layout: Layout) -> io::Result<()> {
        let mut result = Ok(());
        for (channel, count) in layout.0.into_iter().enumerate() {
            if count == 0 {
                continue;
            }
            let mut report = [0; REPORT_SIZE];
            report[1..4].copy_from_slice(&[SET_MODE, channel as u8, HARDWARE_MODE]);
            result = result.and(self.send(&report));
        }
        result
    }

    fn send(&mut self, report: &Report) -> io::Result<()> {
        let written = self.device.write(report).map_err(io::Error::other)?;
        if written != report.len() {
            return Err(io::Error::new(io::ErrorKind::WriteZero, "short HID write"));
        }
        let timeout = if self.arduino { 100 } else { 0 };
        let read = self
            .device
            .read_timeout(&mut self.response, timeout)
            .map_err(io::Error::other)?;
        if self.arduino && read == 0 {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Arduino did not reply to a HID report",
            ));
        }
        Ok(())
    }
}

pub fn write_frame<E>(
    layout: Layout,
    pixels: &[Color],
    arduino: bool,
    channel_delay: Duration,
    mut send: impl FnMut(&Report) -> Result<(), E>,
) -> Result<(), E> {
    assert_eq!(pixels.len(), layout.len());
    let mut report = [0; REPORT_SIZE];
    let mut channel_start = 0;
    for (channel, count) in layout.0.into_iter().enumerate() {
        if count == 0 {
            continue;
        }
        let channel = channel as u8;
        report.fill(0);
        report[1..4].copy_from_slice(&[SET_MODE, channel, SOFTWARE_MODE]);
        send(&report)?;

        if arduino {
            report[1..4].copy_from_slice(&[START_DIRECT, channel, 0]);
            send(&report)?;
        }

        let channel_end = channel_start + count;
        for (chunk_index, chunk) in pixels[channel_start..channel_end]
            .chunks(LEDS_PER_REPORT)
            .enumerate()
        {
            let first = (chunk_index * LEDS_PER_REPORT) as u8;
            for plane in 0..3 {
                report.fill(0);
                report[1..6].copy_from_slice(&[
                    DIRECT_COLOR,
                    channel,
                    first,
                    chunk.len() as u8,
                    plane as u8,
                ]);
                for (slot, color) in report[6..].iter_mut().zip(chunk) {
                    *slot = color[plane];
                }
                send(&report)?;
            }
        }
        channel_start = channel_end;
        if !channel_delay.is_zero() {
            thread::sleep(channel_delay);
        }
    }

    report.fill(0);
    report[1..3].copy_from_slice(&[COMMIT, 0xff]);
    send(&report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_planes_and_resets_offsets_between_channels() {
        let layout = Layout::new(51, 1).unwrap();
        let pixels: [Color; 52] = std::array::from_fn(|i| [i as u8, 0xa5, 0x5a]);
        let mut reports = Vec::new();
        write_frame(layout, &pixels, false, Duration::ZERO, |report| {
            reports.push(*report);
            Ok::<_, ()>(())
        })
        .unwrap();

        assert_eq!(reports.len(), 12);
        assert_eq!(&reports[0][..4], &[0, 0x38, 0, 2]);
        assert_eq!(&reports[1][..6], &[0, 0x32, 0, 0, 50, 0]);
        assert_eq!(&reports[1][6..56], &(0..50).collect::<Vec<_>>());
        assert_eq!(&reports[2][5..8], &[1, 0xa5, 0xa5]);
        assert_eq!(&reports[3][5..8], &[2, 0x5a, 0x5a]);
        assert_eq!(&reports[4][..8], &[0, 0x32, 0, 50, 1, 0, 50, 0]);
        assert_eq!(&reports[7][..4], &[0, 0x38, 1, 2]);
        assert_eq!(&reports[8][..8], &[0, 0x32, 1, 0, 1, 0, 51, 0]);
        assert_eq!(&reports[11][..4], &[0, 0x33, 0xff, 0]);
    }

    #[test]
    fn arduino_starts_configured_channel_and_skips_empty_channel() {
        let mut reports = Vec::new();
        write_frame(
            Layout::new(0, 1).unwrap(),
            &[[1, 2, 3]],
            true,
            Duration::ZERO,
            |report| {
                reports.push(*report);
                Ok::<_, ()>(())
            },
        )
        .unwrap();
        assert_eq!(reports.len(), 6);
        assert_eq!(&reports[0][..4], &[0, 0x38, 1, 2]);
        assert_eq!(&reports[1][..4], &[0, 0x34, 1, 0]);
        assert!(reports[1][3..].iter().all(|&byte| byte == 0));
        assert_eq!(&reports[2][..7], &[0, 0x32, 1, 0, 1, 0, 1]);
    }

    #[test]
    fn aborts_before_commit_after_a_transport_error() {
        let mut attempts = 0;
        let result = write_frame(
            Layout::new(1, 0).unwrap(),
            &[[1, 2, 3]],
            false,
            Duration::ZERO,
            |_| {
                attempts += 1;
                Err("device disconnected")
            },
        );
        assert_eq!(result, Err("device disconnected"));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn validates_total_led_count() {
        assert!(Layout::new(0, 0).is_err());
        assert!(Layout::new(204, 1).is_err());
        assert!(Layout::new(usize::MAX, 2).is_err());
        assert_eq!(Layout::new(120, 84).unwrap().len(), MAX_LEDS);
    }
}
