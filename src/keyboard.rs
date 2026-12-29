use crate::hid_reports::ReportSizes;
use crate::lighting::Color;
use hidapi::{DeviceInfo, HidApi, HidDevice};
use std::{error::Error, io, thread, time::Duration};

const VENDOR: u16 = 0x3151;
const WIRED: u16 = 0x4015;
const RECEIVER: u16 = 0x4011;
const REPORT_LEN: usize = 65;
const CMK75: u32 = 1086;
const GET_MODEL: u8 = 0x8f;
const GET_LIGHT: u8 = 0x87;
const SET_LIGHT: u8 = 0x07;
const DIRECT_MODE: u8 = 0x15;
const DIRECT_COLOR: u8 = 0x0e;

pub fn matches(info: &DeviceInfo) -> bool {
    info.vendor_id() == VENDOR
        && info.product_id() == WIRED
        && matches!(info.interface_number(), -1 | 2)
        && (info.usage_page(), info.usage()) == (0xffff, 2)
}

pub fn generic_input(info: &DeviceInfo) -> bool {
    (info.usage_page(), info.usage()) == (1, 6)
}

pub fn scan() -> Result<(), Box<dyn Error>> {
    let api = HidApi::new()?;
    let mut found = false;
    if api
        .device_list()
        .any(|info| info.vendor_id() == VENDOR && info.product_id() == RECEIVER)
    {
        println!("3151:4011 · ROYUAN 2.4 GHz receiver · use USB cable for lighting control");
        found = true;
    }
    let mut wired: Vec<_> = api.device_list().filter(|info| matches(info)).collect();
    wired.sort_by_key(|info| info.path());
    for (index, info) in wired.into_iter().enumerate() {
        found = true;
        let capability = info
            .open_device(&api)
            .map_err(io::Error::other)
            .and_then(inspect);
        match capability {
            Ok(info) => println!("keyboard:{index}  3151:4015  {}", info.description()),
            Err(error) => println!("keyboard:{index}  3151:4015  RGB unconfirmed ({error})"),
        }
    }
    let mut generic: Vec<_> = api
        .device_list()
        .filter(|info| {
            generic_input(info)
                && !(info.vendor_id() == VENDOR && matches!(info.product_id(), WIRED | RECEIVER))
        })
        .collect();
    generic.sort_by_key(|info| (info.vendor_id(), info.product_id()));
    generic.dedup_by_key(|info| (info.vendor_id(), info.product_id()));
    for info in generic {
        found = true;
        println!(
            "{:04x}:{:04x}  {}  HID keyboard collection, RGB unknown",
            info.vendor_id(),
            info.product_id(),
            info.product_string().unwrap_or("HID keyboard")
        );
    }
    if !found {
        println!("No keyboard HID endpoint found.");
    }
    Ok(())
}

pub struct Info {
    model: u32,
    light: Option<[u8; 7]>,
}

impl Info {
    fn description(&self) -> String {
        match self.light {
            Some([mode, _, brightness, _, r, g, b]) => format!(
                "FL-Esports CMK75 · model {} · 1 RGB zone · mode {mode}, brightness {brightness}, color #{r:02X}{g:02X}{b:02X}",
                self.model
            ),
            None => format!("ROYUAN model {} · RGB unknown", self.model),
        }
    }

    pub fn supported(&self) -> bool {
        self.light.is_some()
    }
}

pub fn inspect(device: HidDevice) -> io::Result<Info> {
    inspect_ref(&device)
}

pub struct Controller {
    device: HidDevice,
    original: [u8; 7],
    mode_changed: bool,
    last: Option<Color>,
}

impl Controller {
    pub fn new(device: HidDevice) -> io::Result<Self> {
        let info = inspect_ref(&device)?;
        let original = info.light.ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::Unsupported,
                format!(
                    "RGB control is not available for ROYUAN model {}",
                    info.model
                ),
            )
        })?;
        Ok(Self {
            device,
            original,
            mode_changed: false,
            last: None,
        })
    }

    pub fn start(&mut self) -> io::Result<()> {
        if self.original[0] != DIRECT_MODE {
            self.mode_changed = true;
            self.send(report(SET_LIGHT, &[DIRECT_MODE, 4, 4, 7, 0, 0, 0], 9))?;
            if query(&self.device, GET_LIGHT)?[2] != DIRECT_MODE {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "keyboard did not enter direct lighting mode",
                ));
            }
        }
        Ok(())
    }

    pub fn render(&mut self, color: Color) -> io::Result<()> {
        if self.last != Some(color) {
            self.send(report(DIRECT_COLOR, &color, 8))?;
            self.last = Some(color);
        }
        Ok(())
    }

    pub fn restore(&self) -> io::Result<()> {
        if self.mode_changed {
            return self.send(report(SET_LIGHT, &self.original, 9));
        }
        if self.last.is_some() {
            // Direct mode exposes the saved base color, rather than another app's live frame.
            return self.send(report(DIRECT_COLOR, &self.original[4..7], 8));
        }
        Ok(())
    }

    fn send(&self, data: [u8; REPORT_LEN]) -> io::Result<()> {
        self.device
            .send_feature_report(&data)
            .map_err(io::Error::other)
    }
}

fn inspect_ref(device: &HidDevice) -> io::Result<Info> {
    let sizes = ReportSizes::read(device)?;
    if sizes.unnumbered_feature != REPORT_LEN || sizes.max_feature != REPORT_LEN {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "expected the 65-byte ROYUAN feature report",
        ));
    }
    let reply = query(device, GET_MODEL)?;
    let model = model_id(&reply).ok_or_else(|| {
        io::Error::new(io::ErrorKind::InvalidData, "invalid ROYUAN model response")
    })?;
    let light = if model == CMK75 {
        let report = query(device, GET_LIGHT)?;
        Some(report[2..9].try_into().unwrap())
    } else {
        None
    };
    Ok(Info { model, light })
}

fn query(device: &HidDevice, opcode: u8) -> io::Result<[u8; REPORT_LEN]> {
    device
        .send_feature_report(&report(opcode, &[], 8))
        .map_err(io::Error::other)?;
    for _ in 0..4 {
        thread::sleep(Duration::from_millis(30));
        let mut result = [0; REPORT_LEN];
        let size = device
            .get_feature_report(&mut result)
            .map_err(io::Error::other)?;
        if size >= 9 && result[0] == 0 && result[1] == opcode {
            return Ok(result);
        }
    }
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!("no matching ROYUAN response for {opcode:#04x}"),
    ))
}

fn model_id(reply: &[u8; REPORT_LEN]) -> Option<u32> {
    let model = u32::from_le_bytes(reply[2..6].try_into().ok()?);
    (model > 0 && model < u16::MAX.into()).then_some(model)
}

fn report(opcode: u8, payload: &[u8], checksum: usize) -> [u8; REPORT_LEN] {
    let mut report = [0; REPORT_LEN];
    report[1] = opcode;
    report[2..2 + payload.len()].copy_from_slice(payload);
    let sum = report[1..checksum]
        .iter()
        .fold(0u8, |a, b| a.wrapping_add(*b));
    report[checksum] = 255 - sum;
    report
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifies_cmk75_from_captured_reply() {
        let mut reply = [0; REPORT_LEN];
        reply[..12].copy_from_slice(&[0, 0x8f, 0x3e, 4, 0, 0, 0, 0, 0x70, 0, 0, 0]);
        assert_eq!(model_id(&reply), Some(CMK75));
        reply[2..6].fill(0xff);
        assert_eq!(model_id(&reply), None);
    }

    #[test]
    fn matches_reference_direct_setup_and_pads_color_report() {
        let setup = report(SET_LIGHT, &[DIRECT_MODE, 4, 4, 7, 0, 0, 0], 9);
        assert_eq!(&setup[..10], &[0, 7, 0x15, 4, 4, 7, 0, 0, 0, 0xd4]);
        let color = report(DIRECT_COLOR, &[255, 20, 50], 8);
        assert_eq!(&color[..9], &[0, 0x0e, 255, 20, 50, 0, 0, 0, 172]);
        assert!(color[9..].iter().all(|&byte| byte == 0));
    }
}
