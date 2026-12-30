use crate::devices::Family;
use crate::lcd;
use crate::lighting::{Color, Effect, HUE_CYCLE};
use crate::{invalid, msi, node_pro};
use serde::{Deserialize, Serialize};
use std::error::Error;
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;

const MAX_LAYOUT_BYTES: u64 = 256 * 1024;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum Port {
    Jargb1,
    Jargb2,
    Jrgb1,
    Channel1,
    Channel2,
}

impl Port {
    fn slot(self, device: Family) -> Option<usize> {
        match (device, self) {
            (Family::Msi, Self::Jargb1) | (Family::Corsair, Self::Channel1) => Some(0),
            (Family::Msi, Self::Jargb2) | (Family::Corsair, Self::Channel2) => Some(1),
            (Family::Msi, Self::Jrgb1) => Some(2),
            _ => None,
        }
    }
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Zone {
    port: Port,
    leds: usize,
    path: Vec<[u16; 2]>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct KeyboardPlacement {
    center: [u16; 2],
    width: u16,
    #[serde(default)]
    rotation: i16,
    #[serde(default)]
    flip: bool,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Canvas {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<Family>,
    size: [u16; 2],
    brightness: u8,
    #[serde(default)]
    zones: Vec<Zone>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    keyboard: Option<KeyboardPlacement>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    displays: Vec<lcd::Placement>,
}

pub struct MappedCanvas {
    pub device: Option<Family>,
    pub counts: [usize; 3],
    pub keyboard: bool,
    brightness: u16,
    positions: Vec<u16>,
    coordinates: Vec<[f64; 2]>,
    pub size: [u16; 2],
    pub panels: Vec<lcd::Panel>,
}

impl Canvas {
    pub fn read(path: &Path) -> Result<Self, Box<dyn Error>> {
        let mut bytes = Vec::new();
        File::open(path)?
            .take(MAX_LAYOUT_BYTES + 1)
            .read_to_end(&mut bytes)?;
        if bytes.len() as u64 > MAX_LAYOUT_BYTES {
            return Err(invalid("layout file exceeds 256 KiB").into());
        }
        Ok(serde_json::from_slice(&bytes)?)
    }

    pub fn map(&self) -> std::io::Result<MappedCanvas> {
        if self
            .size
            .into_iter()
            .any(|dimension| !(2..=4096).contains(&dimension))
        {
            return Err(invalid(
                "canvas width and height must be between 2 and 4096",
            ));
        }
        if self.brightness > 100 || self.zones.len() > 3 {
            return Err(invalid(
                "canvas needs at most 3 strip zones and a brightness between 0 and 100",
            ));
        }
        lcd::validate(&self.displays, self.size)?;
        if self.device == Some(Family::Keyboard) && self.keyboard.is_none() {
            return Err(invalid("keyboard canvas needs a keyboard placement"));
        }
        if matches!(self.device, Some(Family::Msi | Family::Corsair)) && self.zones.is_empty() {
            return Err(invalid(
                "MSI and Corsair canvas layouts need at least one strip zone",
            ));
        }
        if self.device.is_none()
            && (self.displays.is_empty() || self.keyboard.is_some() || !self.zones.is_empty())
        {
            return Err(invalid(
                "an LCD-only canvas needs at least one LCD and no LED devices",
            ));
        }
        if let Some(board) = &self.keyboard
            && (board.center[0] >= self.size[0]
                || board.center[1] >= self.size[1]
                || !(8..=self.size[0].max(self.size[1])).contains(&board.width)
                || !(-180..=180).contains(&board.rotation))
        {
            return Err(invalid(
                "keyboard center must be inside the canvas, width must be in bounds, and rotation must be -180..=180",
            ));
        }
        let mut zones = [None; 3];
        for zone in &self.zones {
            let device = self
                .device
                .ok_or_else(|| invalid("LED zones require a controller"))?;
            let slot = zone
                .port
                .slot(device)
                .ok_or_else(|| invalid("port does not belong to the selected device"))?;
            if zones[slot].replace(zone).is_some() {
                return Err(invalid("each port can appear only once in a canvas"));
            }
            let max_leds = match (device, slot) {
                (_, 2) => 1,
                (Family::Msi, _) => msi::MAX_LEDS_PER_HEADER,
                (Family::Corsair, _) => node_pro::MAX_LEDS,
                (Family::Keyboard, _) => unreachable!("keyboard has no strip ports"),
            };
            if !(1..=max_leds).contains(&zone.leds) {
                return Err(invalid(format!(
                    "{:?} requires between 1 and {max_leds} LEDs",
                    zone.port
                )));
            }
            if zone.path.is_empty()
                || zone.path.len() > 512
                || zone
                    .path
                    .iter()
                    .any(|p| p[0] >= self.size[0] || p[1] >= self.size[1])
            {
                return Err(invalid("each path needs 1–512 points inside the canvas"));
            }
        }

        let counts = zones.map(|zone| zone.map_or(0, |zone| zone.leds));
        if self.device == Some(Family::Corsair) {
            node_pro::Layout::new(counts[0], counts[1])?;
        }
        let mut positions =
            Vec::with_capacity(counts.iter().sum::<usize>() + usize::from(self.keyboard.is_some()));
        let mut coordinates = Vec::with_capacity(positions.capacity());
        for zone in zones.into_iter().flatten() {
            let path: Vec<_> = zone.path.iter().map(|p| p.map(f64::from)).collect();
            let distances: Vec<_> = path
                .windows(2)
                .map(|pair| (pair[1][0] - pair[0][0]).hypot(pair[1][1] - pair[0][1]))
                .collect();
            let total: f64 = distances.iter().sum();
            for led in 0..zone.leds {
                let fraction = if zone.leds == 1 {
                    0.0
                } else {
                    led as f64 / (zone.leds - 1) as f64
                };
                let [x, y] = sample_path(&path, &distances, total * fraction);
                positions.push(self.position([x, y]));
                coordinates.push(self.normalized([x, y]));
            }
        }
        if let Some(board) = self.keyboard {
            positions.push(self.position(board.center.map(f64::from)));
            coordinates.push(self.normalized(board.center.map(f64::from)));
        }

        Ok(MappedCanvas {
            device: self.device,
            counts,
            keyboard: self.keyboard.is_some(),
            brightness: u16::from(self.brightness),
            positions,
            coordinates,
            size: self.size,
            panels: self.displays.iter().map(lcd::Panel::new).collect(),
        })
    }

    fn position(&self, [x, y]: [f64; 2]) -> u16 {
        let position =
            x * 560.0 / f64::from(self.size[0] - 1) + y * 208.0 / f64::from(self.size[1] - 1);
        position.floor() as u16
    }

    fn normalized(&self, point: [f64; 2]) -> [f64; 2] {
        std::array::from_fn(|axis| point[axis] / f64::from(self.size[axis] - 1))
    }

    pub fn write_keyboard_layout(output: &Path) -> Result<(), Box<dyn Error>> {
        let layout: Self = serde_json::from_str(include_str!("../layouts/cmk75.json"))?;
        layout.map()?;
        let file = File::options().write(true).create_new(true).open(output)?;
        serde_json::to_writer_pretty(file, &layout)?;
        Ok(())
    }

    pub fn write_preview(&self, effect_name: &str, output: &Path) -> Result<(), Box<dyn Error>> {
        self.map()?;
        Effect::parse(effect_name)?;
        let payload =
            serde_json::to_string(&serde_json::json!({"layout":self,"effect":effect_name}))?
                .replace('<', "\\u003c");
        let html = include_str!("../ui/canvas.html").replace("<!-- CANVAS_DATA -->", &payload);
        let mut file = File::options().write(true).create_new(true).open(output)?;
        file.write_all(html.as_bytes())?;
        Ok(())
    }
}

impl MappedCanvas {
    pub fn coordinates(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.coordinates.iter().copied()
    }

    pub fn output_points(&self) -> impl Iterator<Item = [f64; 2]> + '_ {
        self.coordinates()
            .chain(self.panels.iter().flat_map(|panel| panel.points(self.size)))
    }

    pub fn brightness(&self) -> u16 {
        self.brightness
    }

    pub fn draw(&self, effect: Effect, phase: usize, pixels: &mut [Color]) {
        let phase = phase % HUE_CYCLE;
        for (&position, pixel) in self.positions.iter().zip(pixels) {
            *pixel = effect
                .shade(usize::from(position), phase)
                .map(|channel| (u16::from(channel) * self.brightness / 100) as u8);
        }
    }
}

fn sample_path(path: &[[f64; 2]], distances: &[f64], mut remaining: f64) -> [f64; 2] {
    for (pair, &distance) in path.windows(2).zip(distances) {
        if distance > 0.0 && remaining <= distance {
            let t = remaining / distance;
            return std::array::from_fn(|axis| pair[0][axis] + (pair[1][axis] - pair[0][axis]) * t);
        }
        remaining -= distance;
    }
    *path.last().unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn two_zones() -> Canvas {
        serde_json::from_str(
            r#"{
            "device":"msi", "size":[101,101], "brightness":50,
            "zones":[
                {"port":"jargb2","leds":1,"path":[[100,0]]},
                {"port":"jargb1","leds":4,"path":[[0,0],[100,0],[100,50]]}
            ]
        }"#,
        )
        .unwrap()
    }

    #[test]
    fn maps_by_output_order_and_distance_along_path() {
        let mapped = two_zones().map().unwrap();
        assert_eq!(mapped.counts, [4, 1, 0]);
        assert_eq!(mapped.positions, [0, 280, 560, 664, 560]);
        let mut pixels = [[0; 3]; 5];
        mapped.draw(Effect::Rainbow, 0, &mut pixels);
        assert_eq!(pixels[0], [127, 0, 0]);
        assert_eq!(pixels[2], pixels[4]);
        mapped.draw(Effect::Rainbow, 128, &mut pixels);
        assert_ne!(pixels[0], [127, 0, 0]);
    }

    #[test]
    fn rejects_duplicate_ports_wrong_family_and_out_of_bounds() {
        let mut input = two_zones();
        input.zones[1].port = Port::Jargb2;
        assert!(input.map().is_err());
        input.zones[1].port = Port::Channel1;
        assert!(input.map().is_err());
        input.zones[1].port = Port::Jargb1;
        input.zones[1].path[0] = [101, 0];
        assert!(input.map().is_err());
    }

    #[test]
    fn keyboard_samples_centre_on_same_canvas_as_strips() {
        let mut input = two_zones();
        input.keyboard = Some(KeyboardPlacement {
            center: [100, 0],
            width: 80,
            rotation: 90,
            flip: true,
        });
        let mapped = input.map().unwrap();
        assert!(mapped.keyboard);
        assert_eq!(mapped.positions, [0, 280, 560, 664, 560, 560]);
        let mut pixels = [[0; 3]; 6];
        mapped.draw(Effect::Rainbow, 0, &mut pixels);
        assert_eq!(pixels[4], pixels[5]);
    }

    #[test]
    fn keyboard_only_layout_validates_placement() {
        let mut layout: Canvas =
            serde_json::from_str(include_str!("../layouts/cmk75.json")).unwrap();
        assert!(layout.map().unwrap().keyboard);
        layout.keyboard.as_mut().unwrap().rotation = 181;
        assert!(layout.map().is_err());
    }
}
