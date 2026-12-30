use crate::invalid;
use crate::lighting::Color;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io;

#[cfg(any(windows, test))]
#[path = "lcd_turing.rs"]
mod turing;
#[cfg(windows)]
#[path = "lcd_windows.rs"]
mod windows;

pub const MAX_DISPLAYS: usize = 8;
pub(crate) const WARNING_PREFIX: &str = "LCD warning: ";
const TURING35_ID: &str = "USB35INCHIPSV2";
const SAMPLE_EDGE: usize = 160;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Target {
    Desktop {
        id: String,
        #[serde(default)]
        allow_primary: bool,
    },
    Turing35 {
        id: String,
    },
}

impl Target {
    pub fn key(&self) -> &str {
        match self {
            Self::Desktop { id, .. } | Self::Turing35 { id } => id,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Placement {
    pub target: Target,
    pub rect: [u16; 4],
    #[serde(default)]
    pub rotation: u16,
}

pub fn validate(placements: &[Placement], [cw, ch]: [u16; 2]) -> io::Result<()> {
    if placements.len() > MAX_DISPLAYS {
        return Err(invalid("a canvas supports up to eight LCD outputs"));
    }
    let mut targets = HashSet::new();
    for placement in placements {
        let [x, y, w, h] = placement.rect.map(u32::from);
        if w < 2 || h < 2 || x + w > u32::from(cw) || y + h > u32::from(ch) {
            return Err(invalid(
                "each LCD needs a rectangle of at least 2 × 2 inside the canvas",
            ));
        }
        if !matches!(placement.rotation, 0 | 90 | 180 | 270) {
            return Err(invalid("LCD rotation must be 0, 90, 180, or 270 degrees"));
        }
        let key = placement.target.key();
        if matches!(&placement.target, Target::Turing35 { id } if !id.eq_ignore_ascii_case(TURING35_ID))
        {
            return Err(invalid("unrecognized Turing 3.5″ Rev A LCD identifier"));
        }
        if key.len() > 512 || key.trim().is_empty() || !targets.insert(key.to_ascii_lowercase()) {
            return Err(invalid("each LCD needs a unique output identifier"));
        }
    }
    Ok(())
}

pub struct Panel {
    pub placement: Placement,
    pub width: usize,
    pub height: usize,
}

impl Panel {
    pub fn new(placement: &Placement) -> Self {
        let [_, _, w, h] = placement.rect.map(usize::from);
        let [w, h] = if placement.rotation.is_multiple_of(180) {
            [w, h]
        } else {
            [h, w]
        };
        let scale = w.max(h).max(SAMPLE_EDGE);
        Self {
            placement: placement.clone(),
            width: (w * SAMPLE_EDGE / scale).max(2),
            height: (h * SAMPLE_EDGE / scale).max(2),
        }
    }

    pub fn pixels(&self) -> usize {
        self.width * self.height
    }

    pub fn points(&self, canvas: [u16; 2]) -> impl Iterator<Item = [f64; 2]> + '_ {
        let [x, y, w, h] = self.placement.rect.map(f64::from);
        (0..self.pixels()).map(move |index| {
            let u = (index % self.width) as f64 / (self.width - 1) as f64;
            let v = (index / self.width) as f64 / (self.height - 1) as f64;
            let [u, v] = match self.placement.rotation {
                90 => [v, 1.0 - u],
                180 => [1.0 - u, 1.0 - v],
                270 => [1.0 - v, u],
                _ => [u, v],
            };
            [
                (x + (w - 1.0) * u) / f64::from(canvas[0] - 1),
                (y + (h - 1.0) * v) / f64::from(canvas[1] - 1),
            ]
        })
    }
}

#[derive(Serialize)]
pub struct Device {
    pub kind: &'static str,
    pub index: usize,
    pub id: String,
    pub name: String,
    pub width: i32,
    pub height: i32,
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

pub fn inventory() -> io::Result<Vec<Device>> {
    #[cfg(not(windows))]
    return Ok(Vec::new());
    #[cfg(windows)]
    {
        let mut found: Vec<_> = crate::screen::displays()?
            .into_iter()
            .filter_map(|display| {
                Some(Device {
                    kind: "desktop",
                    id: display.id?,
                    name: display.name,
                    index: display.index,
                    width: display.width,
                    height: display.height,
                    x: display.x,
                    y: display.y,
                    primary: display.primary,
                })
            })
            .collect();
        if turing::port().is_ok() {
            found.push(Device {
                kind: "turing35",
                id: TURING35_ID.to_owned(),
                name: "Turing Smart Screen 3.5″ (Rev A)".to_owned(),
                index: found.len(),
                width: 320,
                height: 480,
                x: 0,
                y: 0,
                primary: false,
            });
        }
        Ok(found)
    }
}

pub struct Outputs {
    #[cfg(windows)]
    displays: Vec<windows::Output>,
    #[cfg(windows)]
    has_fallback: bool,
}

impl Outputs {
    pub fn open(
        panels: &[Panel],
        capture: Option<&crate::screen::Display>,
        led_outputs: bool,
    ) -> io::Result<Self> {
        #[cfg(windows)]
        {
            let has_fallback = led_outputs
                || panels
                    .iter()
                    .any(|panel| matches!(panel.placement.target, Target::Desktop { .. }));
            Ok(Self {
                displays: windows::open(panels, capture, has_fallback)?,
                has_fallback,
            })
        }
        #[cfg(not(windows))]
        {
            let _ = (panels, capture, led_outputs);
            Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "physical LCD output is currently available on Windows",
            ))
        }
    }

    pub fn present(&mut self, colors: &[Color]) -> io::Result<bool> {
        #[cfg(windows)]
        {
            windows::poll(&self.displays);
            if crate::STOP.load(std::sync::atomic::Ordering::Relaxed) {
                return Ok(false);
            }
            let mut colors = colors;
            let mut ready = true;
            for display in &mut self.displays {
                let part;
                (part, colors) = colors.split_at(display.pixels());
                ready &= display.present(part, self.has_fallback)?;
            }
            Ok(ready)
        }
        #[cfg(not(windows))]
        {
            let _ = colors;
            Ok(false)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn panel(rect: [u16; 4], rotation: u16) -> Panel {
        Panel::new(&Placement {
            target: Target::Desktop {
                id: format!("display-{}", rect[0]),
                allow_primary: false,
            },
            rect,
            rotation,
        })
    }

    #[test]
    fn adjacent_panels_use_a_single_coordinate_space_even_when_rotated() {
        let left = panel([0, 0, 100, 50], 0);
        let right = panel([100, 0, 100, 50], 90);
        let size = [200, 50];
        assert_eq!(left.points(size).nth(99), Some([99.0 / 199.0, 0.0]));
        assert_eq!(right.points(size).nth(49), Some([100.0 / 199.0, 0.0]));
        assert_eq!(right.points(size).last(), Some([1.0, 0.0]));
        assert_eq!(right.points(size).next(), Some([100.0 / 199.0, 1.0]));
        assert!(validate(&[left.placement.clone(), right.placement], size).is_ok());
        assert!(validate(&[left.placement.clone(), left.placement], size).is_err());
    }
}
