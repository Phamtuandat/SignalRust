use crate::invalid;
use std::io;

pub type Color = [u8; 3];
pub const HUE_CYCLE: usize = 768;

#[derive(Clone, Copy)]
pub enum Effect {
    Solid(Color),
    Rainbow,
}

impl Effect {
    pub fn parse(text: &str) -> io::Result<Self> {
        if text == "rainbow" {
            return Ok(Self::Rainbow);
        }
        let hex = text.strip_prefix('#').unwrap_or(text);
        if hex.len() != 6 || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
            return Err(invalid("use a six-digit RGB hex color or 'rainbow'"));
        }
        let color = u32::from_str_radix(hex, 16).map_err(io::Error::other)?;
        Ok(Self::Solid([
            (color >> 16) as u8,
            (color >> 8) as u8,
            color as u8,
        ]))
    }

    pub fn shade(self, position: usize, phase: usize) -> Color {
        match self {
            Self::Solid(color) => color,
            Self::Rainbow => {
                let hue = (position + phase) % HUE_CYCLE;
                let ramp = hue as u8;
                match hue / 256 {
                    0 => [255 - ramp, ramp, 0],
                    1 => [0, 255 - ramp, ramp],
                    _ => [ramp, 0, 255 - ramp],
                }
            }
        }
    }

    pub fn draw_linear(self, pixels: &mut [Color], phase: usize) {
        match self {
            Self::Solid(color) => pixels.fill(color),
            Self::Rainbow => {
                let span = pixels.len();
                for (index, color) in pixels.iter_mut().enumerate() {
                    *color = self.shade(index * HUE_CYCLE / span, phase);
                }
            }
        }
    }
}
