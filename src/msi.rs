use crate::hid_reports::ReportSizes;
use crate::lighting::Color;
use hidapi::{DeviceInfo, HidDevice};
use std::io;
use std::thread;
use std::time::{Duration, Instant};

pub const MAX_LEDS_PER_HEADER: usize = 120;
const SETTINGS_ID: u8 = 0x52;
const SETTINGS_LEN: usize = 185;
const COLORS_ID: u8 = 0x53;
const COLORS_LEN: usize = 725;
const DIRECT: u8 = 0x25;
const STATIC: u8 = 0x01;
const JRGB1: usize = 0x01;
const JARGB: [usize; 2] = [0x1f, 0x2a];
const ONBOARD1: usize = 0x4a;
type Settings = [u8; SETTINGS_LEN];
type ColorReport = [u8; COLORS_LEN];

pub fn matches(info: &DeviceInfo) -> bool {
    info.vendor_id() == 0x1462
        && info.product_id() == 0x7d99
        && matches!(info.interface_number(), -1 | 0 | 2)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mode {
    Zones,
    Combined,
    Separate,
}

impl Mode {
    fn select(sizes: &ReportSizes, counts: [usize; 2], zones: bool) -> Self {
        if zones || counts == [0; 2] || sizes.colors != COLORS_LEN || sizes.gen2_output != 64 {
            Self::Zones
        } else if counts.iter().map(|&count| count.max(1)).sum::<usize>() + 2 < 235 {
            Self::Combined
        } else {
            Self::Separate
        }
    }
}

pub struct Controller {
    device: HidDevice,
    original: Settings,
    counts: [usize; 2],
    mode: Mode,
    control_rgb: bool,
    changed_settings: bool,
    disabled_gen2: [bool; 2],
    colors: ColorReport,
}

impl Controller {
    pub fn new(
        device: HidDevice,
        counts: [usize; 2],
        control_rgb: bool,
        zones: bool,
    ) -> io::Result<Self> {
        let sizes = ReportSizes::read(&device)?;
        let original = read_settings(&device, &sizes)?;
        Ok(Self {
            device,
            original,
            counts,
            mode: Mode::select(&sizes, counts, zones),
            control_rgb,
            changed_settings: false,
            disabled_gen2: [false; 2],
            colors: [0; COLORS_LEN],
        })
    }

    pub fn per_led(&self) -> bool {
        self.mode != Mode::Zones
    }

    pub fn start(&mut self) -> io::Result<()> {
        if !self.per_led() {
            return Ok(());
        }

        // Read every active port before switching any to the legacy ARGB wire mode.
        let mut gen2_enabled = [false; 2];
        for (port, enabled) in gen2_enabled.iter_mut().enumerate() {
            if self.counts[port] > 0 {
                match self.gen2_enabled(port as u8) {
                    Ok(state) => *enabled = state,
                    Err(error) if error.kind() == io::ErrorKind::TimedOut => {
                        self.mode = Mode::Zones;
                        return Ok(());
                    }
                    Err(error) => return Err(error),
                }
            }
        }
        for (port, enabled) in gen2_enabled.into_iter().enumerate() {
            if enabled {
                self.disabled_gen2[port] = true;
                self.set_gen2(port as u8, false)?;
                thread::sleep(Duration::from_secs(1));
            }
        }

        let settings = direct_settings(self.original, self.counts, self.mode, self.control_rgb);
        self.send_settings(&settings)
    }

    pub fn render(&mut self, strips: [&[Color]; 2], rgb: Option<Color>) -> io::Result<()> {
        debug_assert_eq!(strips.map(|strip| strip.len()), self.counts);
        if !self.per_led() {
            let settings = zone_settings(self.original, strips, rgb);
            return self.send_settings(&settings);
        }

        let rgb = rgb.unwrap_or_else(|| self.original[JRGB1 + 1..JRGB1 + 4].try_into().unwrap());
        if self.mode == Mode::Separate {
            for (index, strip) in strips.into_iter().enumerate() {
                if !strip.is_empty() {
                    self.send_colors(0x04, index as u8, strip)?;
                    thread::sleep(Duration::from_millis(1));
                }
            }
            return self.send_colors(0x06, 0, &[rgb]);
        }

        combined_report(&mut self.colors, strips, rgb);
        self.device
            .send_feature_report(&self.colors)
            .map_err(io::Error::other)
    }

    pub fn restore(&mut self) -> io::Result<()> {
        let mut result = Ok(());
        for (port, was_enabled) in self.disabled_gen2.into_iter().enumerate() {
            if was_enabled {
                result = result.and(self.set_gen2(port as u8, true));
            }
        }
        if self.changed_settings {
            result = result.and(
                self.device
                    .send_feature_report(&self.original)
                    .map_err(io::Error::other),
            );
        }
        result
    }

    fn send_settings(&mut self, settings: &Settings) -> io::Result<()> {
        self.changed_settings = true;
        self.device
            .send_feature_report(settings)
            .map_err(io::Error::other)
    }

    fn send_colors(&mut self, command: u8, port: u8, colors: &[Color]) -> io::Result<()> {
        begin_colors(&mut self.colors, command, port);
        copy_colors(&mut self.colors[5..], colors);
        self.device
            .send_feature_report(&self.colors)
            .map_err(io::Error::other)
    }

    fn gen2_enabled(&self, port: u8) -> io::Result<bool> {
        let mut report = [0; 64];
        for _ in 0..16 {
            if self
                .device
                .read_timeout(&mut report, 0)
                .map_err(io::Error::other)?
                == 0
            {
                break;
            }
        }
        self.send_gen2_command(0x80, port, 0)?;
        let started = Instant::now();
        while started.elapsed() < Duration::from_millis(300) {
            let size = self
                .device
                .read_timeout(&mut report, 50)
                .map_err(io::Error::other)?;
            if let Some(enabled) = parse_gen2_mode(&report[..size], port) {
                return Ok(enabled);
            }
        }
        Err(io::Error::new(
            io::ErrorKind::TimedOut,
            "MSI ARGB Gen2 mode query timed out",
        ))
    }

    fn set_gen2(&self, port: u8, enable: bool) -> io::Result<()> {
        self.send_gen2_command(0x84, port, u8::from(enable))
    }

    fn send_gen2_command(&self, command: u8, port: u8, value: u8) -> io::Result<()> {
        let mut report = [0; 64];
        report[..8].copy_from_slice(&[1, command, 0, 0, 0, 0, port, value]);
        if self.device.write(&report).map_err(io::Error::other)? < report.len() {
            return Err(io::Error::new(
                io::ErrorKind::WriteZero,
                "short MSI output report",
            ));
        }
        Ok(())
    }
}

fn parse_gen2_mode(report: &[u8], port: u8) -> Option<bool> {
    // MS-7D99 can use a common 0x5a acknowledgement while echoing the port and reserved bytes.
    let (reply_port, mode) = match report {
        [1, 0x80, _, _, _, _, reply_port, mode, ..] => (*reply_port, *mode),
        [1, 0x5a, 0, 0, 0, 0, reply_port, mode, ..] if report.len() == 64 => (*reply_port, *mode),
        _ => return None,
    };
    if reply_port == port {
        match mode {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    } else {
        None
    }
}

pub fn confirm_settings(device: &HidDevice, sizes: &ReportSizes) -> io::Result<()> {
    read_settings(device, sizes).map(|_| ())
}

fn read_settings(device: &HidDevice, sizes: &ReportSizes) -> io::Result<Settings> {
    if sizes.settings != SETTINGS_LEN || sizes.max_feature > 4096 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected a 185-byte MSI settings report",
        ));
    }
    let mut buffer = [0; 4096];
    buffer[0] = SETTINGS_ID;
    let read = device
        .get_feature_report(&mut buffer[..sizes.max_feature])
        .map_err(io::Error::other)?;
    if read < SETTINGS_LEN || buffer[0] != SETTINGS_ID {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "unexpected MSI settings response",
        ));
    }
    let mut settings: Settings = buffer[..SETTINGS_LEN].try_into().unwrap();
    // A settings snapshot can be replayed without saving it to flash.
    settings[SETTINGS_LEN - 1] = 0;
    Ok(settings)
}

fn direct_settings(
    mut settings: Settings,
    counts: [usize; 2],
    mode: Mode,
    control_rgb: bool,
) -> Settings {
    if control_rgb {
        settings[JRGB1..JRGB1 + 9].copy_from_slice(&[STATIC, 0, 0, 0, 0x08, 0, 0, 0, 0x80]);
    }
    let separate = mode == Mode::Separate;
    for (offset, count) in JARGB.into_iter().zip(counts) {
        if count == 0 && separate {
            continue;
        }
        // Combined reports carry a one-LED slot even for an empty header.
        settings[offset] = if separate { DIRECT } else { STATIC };
        settings[offset + 1..offset + 4].fill(0);
        settings[offset + 4] = 0x29;
        settings[offset + 5..offset + 8].fill(0);
        settings[offset + 8] = 0x80;
        settings[offset + 10] = count.max(1) as u8;
    }
    settings[ONBOARD1] = DIRECT;
    settings[ONBOARD1 + 4] = 0xa9;
    settings[ONBOARD1 + 8] = if separate { 0xb1 } else { 0xbf };
    settings
}

fn zone_settings(mut settings: Settings, strips: [&[Color]; 2], rgb: Option<Color>) -> Settings {
    let colors = [rgb, strips[0].first().copied(), strips[1].first().copied()];
    for (offset, color) in [JRGB1, JARGB[0], JARGB[1]].into_iter().zip(colors) {
        if let Some(color) = color {
            settings[offset] = STATIC;
            settings[offset + 1..offset + 4].copy_from_slice(&color);
            settings[offset + 4] = 0x28;
            settings[offset + 8] |= 0x80;
        }
    }
    settings
}

fn begin_colors(report: &mut ColorReport, command: u8, port: u8) {
    report.fill(0);
    report[..5].copy_from_slice(&[COLORS_ID, DIRECT, command, port, 0]);
}

fn copy_colors(destination: &mut [u8], colors: &[Color]) {
    let (pixels, _) = destination.as_chunks_mut::<3>();
    pixels[..colors.len()].copy_from_slice(colors);
}

fn combined_report(report: &mut ColorReport, strips: [&[Color]; 2], rgb: Color) {
    begin_colors(report, 0x06, 0);
    report[5..8].copy_from_slice(&rgb);
    let mut offset = 8;
    for strip in strips {
        copy_colors(&mut report[offset..], strip);
        offset += 3 * strip.len().max(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_port_mode_from_the_ms_7d99_acknowledgement_and_command_echo() {
        let mut ack = [0; 64];
        ack[..8].copy_from_slice(&[1, 0x5a, 0, 0, 0, 0, 1, 0]);
        assert_eq!(parse_gen2_mode(&ack, 0), None);
        assert_eq!(parse_gen2_mode(&ack, 1), Some(false));
        assert_eq!(parse_gen2_mode(&ack[..8], 1), None);
        ack[7] = 1;
        assert_eq!(parse_gen2_mode(&ack, 1), Some(true));
        ack[7] = 2;
        assert_eq!(parse_gen2_mode(&ack, 1), None);
        ack[..8].copy_from_slice(&[1, 0x5a, 0xcc, 0xcc, 0xcc, 0xcc, 1, 1]);
        assert_eq!(parse_gen2_mode(&ack, 1), None);
        assert_eq!(parse_gen2_mode(&[1, 0x80, 0, 0, 0, 0, 0, 1], 0), Some(true));
    }

    #[test]
    fn combined_report_keeps_empty_header_slot_and_rgb_first() {
        let mut buffer = [0xff; COLORS_LEN];
        combined_report(&mut buffer, [&[], &[[10, 11, 12], [20, 21, 22]]], [1, 2, 3]);
        assert_eq!(
            &buffer[..17],
            &[
                0x53, 0x25, 6, 0, 0, 1, 2, 3, 0, 0, 0, 10, 11, 12, 20, 21, 22
            ]
        );
        assert!(buffer[17..].iter().all(|&byte| byte == 0));
    }

    #[test]
    fn preserves_settings_for_unused_zones_and_uses_volatile_flag() {
        let mut original = [0x44; SETTINGS_LEN];
        original[0] = SETTINGS_ID;
        original[SETTINGS_LEN - 1] = 0;
        let packet = zone_settings(original, [&[], &[[123, 45, 67]]], None);
        assert_eq!(&packet[JARGB[1]..JARGB[1] + 5], &[1, 123, 45, 67, 0x28]);
        assert_eq!(&packet[..JARGB[1]], &original[..JARGB[1]]);
        assert_eq!(packet[SETTINGS_LEN - 1], 0);

        let packet = direct_settings(original, [120, 120], Mode::Separate, true);
        assert_eq!(&packet[JRGB1..JRGB1 + 5], &[STATIC, 0, 0, 0, 0x08]);
        assert_eq!(packet[JARGB[0]], DIRECT);
        assert_eq!(packet[JARGB[1] + 10], 120);
        assert_eq!(packet[ONBOARD1 + 8], 0xb1);
        assert_eq!(packet[SETTINGS_LEN - 1], 0);
    }

    #[test]
    fn direct_requires_both_report_sizes() {
        let mut sizes = ReportSizes {
            settings: 185,
            colors: 725,
            gen2_output: 64,
            max_feature: 725,
            unnumbered_feature: 0,
        };
        assert_eq!(Mode::select(&sizes, [120, 120], false), Mode::Separate);
        assert_eq!(Mode::select(&sizes, [48, 0], false), Mode::Combined);
        assert_eq!(Mode::select(&sizes, [48, 0], true), Mode::Zones);
        sizes.colors = 0;
        assert_eq!(Mode::select(&sizes, [48, 0], false), Mode::Zones);
    }
}
