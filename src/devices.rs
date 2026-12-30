use crate::{hid_reports::ReportSizes, invalid, keyboard, msi, node_pro};
use hidapi::{DeviceInfo, HidApi, HidDevice};
use serde::{Deserialize, Serialize};
use std::{error::Error, io};

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Msi,
    Corsair,
    Keyboard,
}

impl Family {
    fn tag(self) -> &'static str {
        match self {
            Self::Msi => "msi",
            Self::Corsair => "corsair",
            Self::Keyboard => "keyboard",
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Msi => "MSI Mystic Light MS-7D99",
            Self::Corsair => "Corsair Lighting Node Pro",
            Self::Keyboard => "ROYUAN wired keyboard",
        }
    }

    fn matches(self, info: &DeviceInfo) -> bool {
        match self {
            Self::Msi => msi::matches(info),
            Self::Corsair => node_pro::matches(info),
            Self::Keyboard => keyboard::matches(info),
        }
    }

    fn endpoints(self, api: &HidApi) -> Vec<&DeviceInfo> {
        let mut devices: Vec<_> = api
            .device_list()
            .filter(|info| self.matches(info))
            .collect();
        devices.sort_by_key(|info| info.path());
        devices
    }

    pub fn open(self, index: Option<usize>) -> Result<HidDevice, Box<dyn Error>> {
        let api = HidApi::new()?;
        let endpoints = self.endpoints(&api);
        let available = |index: usize| {
            endpoints.get(index).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("{} HID endpoint {} not found", self.name(), index),
                )
            })
        };
        if let Some(index) = index {
            return Ok(available(index)?.open_device(&api)?);
        }
        if endpoints.len() <= 1 {
            return Ok(available(0)?.open_device(&api)?);
        }
        // Windows can expose several top-level collections for the same controller.
        // Prefer the single collection that exposes the documented MSI feature report.
        if self == Self::Msi {
            let mut valid = endpoints.iter().filter_map(|info| {
                let device = info.open_device(&api).ok()?;
                let reports = ReportSizes::read(&device).ok()?;
                msi::confirm_settings(&device, &reports).ok()?;
                Some(device)
            });
            if let Some(device) = valid.next()
                && valid.next().is_none()
            {
                return Ok(device);
            }
        }
        Err(invalid(format!(
            "multiple {} HID endpoints found. Use list and --device INDEX",
            self.name()
        ))
        .into())
    }
}

pub fn list(all: bool) -> Result<(), Box<dyn Error>> {
    let api = HidApi::new()?;
    let mut found = false;
    let families = [Family::Msi, Family::Corsair, Family::Keyboard];
    for family in families {
        for (index, info) in family.endpoints(&api).into_iter().enumerate() {
            found = true;
            println!(
                "{}:{index}  {}  {:04x}:{:04x}  interface {}",
                family.tag(),
                family.name(),
                info.vendor_id(),
                info.product_id(),
                info.interface_number()
            );
        }
    }
    if !found {
        println!(
            "No recognized HID control endpoints found (MSI, Corsair, or wired ROYUAN keyboard)."
        );
    }
    if all {
        for info in api
            .device_list()
            .filter(|info| !families.iter().any(|family| family.matches(info)))
        {
            println!(
                "  {:04x}:{:04x}  interface {}  {}",
                info.vendor_id(),
                info.product_id(),
                info.interface_number(),
                info.product_string().unwrap_or("unknown product")
            );
        }
    }
    Ok(())
}

#[derive(Serialize)]
pub struct Endpoint {
    pub family: Family,
    pub index: usize,
    pub name: String,
    pub usb: String,
    pub interface: i32,
}

pub fn inventory(identify_keyboard: bool) -> io::Result<Vec<Endpoint>> {
    let api = HidApi::new().map_err(io::Error::other)?;
    let mut devices = Vec::new();
    for family in [Family::Msi, Family::Corsair, Family::Keyboard] {
        for (index, info) in family.endpoints(&api).into_iter().enumerate() {
            let name = if identify_keyboard
                && family == Family::Keyboard
                && info
                    .open_device(&api)
                    .ok()
                    .and_then(|device| keyboard::inspect(device).ok())
                    .is_some_and(|info| info.supported())
            {
                "FL-Esports CMK75"
            } else {
                family.name()
            };
            devices.push(Endpoint {
                family,
                index,
                name: name.to_owned(),
                usb: format!("{:04X}:{:04X}", info.vendor_id(), info.product_id()),
                interface: info.interface_number(),
            });
        }
    }
    Ok(devices)
}

pub fn probe(index: Option<usize>) -> Result<(), Box<dyn Error>> {
    let report = probe_msi(index)?;
    println!(
        "MSI 1462:7d99 · settings=0x52/{} bytes · direct=0x53/{} bytes · ARGB mode output={} bytes",
        report.settings_bytes, report.direct_bytes, report.argb_output_bytes
    );
    if report.per_led_descriptor {
        println!("Descriptor supports per-LED ARGB streaming. JRGB1 always uses one color.");
    } else {
        println!("Descriptor supports one color per header.");
    }
    Ok(())
}

#[derive(Serialize)]
pub struct MsiReport {
    settings_bytes: usize,
    direct_bytes: usize,
    argb_output_bytes: usize,
    per_led_descriptor: bool,
}

pub fn probe_msi(index: Option<usize>) -> io::Result<MsiReport> {
    let device = Family::Msi
        .open(index)
        .map_err(|error| io::Error::other(error.to_string()))?;
    let reports =
        ReportSizes::read(&device).map_err(|error| io::Error::other(error.to_string()))?;
    msi::confirm_settings(&device, &reports)?;
    Ok(MsiReport {
        settings_bytes: reports.settings,
        direct_bytes: reports.colors,
        argb_output_bytes: reports.gen2_output,
        per_led_descriptor: reports.colors == 725 && reports.gen2_output == 64,
    })
}
