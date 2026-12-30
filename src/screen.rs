use crate::{invalid, lighting::Color};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::time::Duration;

#[cfg(windows)]
#[path = "screen_windows.rs"]
mod windows;
#[cfg(windows)]
pub(crate) use windows::DpiContext;

pub const WIDTH: usize = 160;
pub const HEIGHT: usize = 100;
pub const PIXELS: usize = WIDTH * HEIGHT;
const COLS: usize = 28;
const ROWS: usize = 20;
const ZONES: usize = COLS * ROWS;

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "source", rename_all = "lowercase", deny_unknown_fields)]
pub enum Config {
    Image {
        path: PathBuf,
    },
    Desktop {
        #[serde(default)]
        monitor: usize,
        #[serde(default = "default_fps")]
        fps: u32,
    },
}

fn default_fps() -> u32 {
    20
}

pub struct ScreenInput {
    frame: Frame,
    pending: bool,
    #[cfg(windows)]
    desktop: Option<(windows::Capture, Duration, Option<Duration>)>,
}

pub struct Frame {
    pub rgba: Vec<u8>,
    pub hue: [i16; ZONES],
    pub saturation: [i8; ZONES],
    pub lightness: [i8; ZONES],
}

impl Frame {
    fn new() -> Self {
        Self {
            rgba: vec![0; PIXELS * 4],
            hue: [0; ZONES],
            saturation: [0; ZONES],
            lightness: [0; ZONES],
        }
    }

    fn update_zones(&mut self) {
        for row in 0..ROWS {
            for column in 0..COLS {
                let mut total = [0u32; 3];
                let x = column * WIDTH / COLS..(column + 1) * WIDTH / COLS;
                let y = row * HEIGHT / ROWS..(row + 1) * HEIGHT / ROWS;
                let area = (x.len() * y.len()) as u32;
                for py in y {
                    for px in x.clone() {
                        let pixel = (py * WIDTH + px) * 4;
                        for (sum, value) in total.iter_mut().zip(&self.rgba[pixel..pixel + 3]) {
                            *sum += u32::from(*value);
                        }
                    }
                }
                let [h, s, l] = hsl(total.map(|sum| ((sum + area / 2) / area) as u8));
                let index = row * COLS + column;
                self.hue[index] = h as i16;
                self.saturation[index] = s as i8;
                self.lightness[index] = l as i8;
            }
        }
    }
}

impl ScreenInput {
    pub fn open(config: &Config) -> io::Result<Self> {
        let mut frame = Frame::new();
        match config {
            Config::Image { path } => {
                read_png(path, &mut frame)?;
                frame.update_zones();
                Ok(Self {
                    frame,
                    pending: true,
                    #[cfg(windows)]
                    desktop: None,
                })
            }
            Config::Desktop { monitor, fps } => {
                if !(1..=60).contains(fps) {
                    return Err(invalid("screen.fps must be between 1 and 60"));
                }
                Self::desktop(frame, *monitor, *fps)
            }
        }
    }

    #[cfg(windows)]
    fn desktop(frame: Frame, monitor: usize, fps: u32) -> io::Result<Self> {
        let capture = windows::Capture::open(monitor)?;
        Ok(Self {
            frame,
            pending: false,
            desktop: Some((capture, Duration::from_secs(1) / fps, None)),
        })
    }

    #[cfg(not(windows))]
    fn desktop(_: Frame, _: usize, _: u32) -> io::Result<Self> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "live desktop capture is available on Windows. Use screen.source = 'image' here.",
        ))
    }

    pub fn poll(&mut self, time: Duration) -> io::Result<Option<&Frame>> {
        #[cfg(not(windows))]
        let _ = time;
        #[cfg(windows)]
        if let Some((desktop, interval, last)) = &mut self.desktop
            && last.is_none_or(|last| {
                time.as_nanos() / interval.as_nanos() > last.as_nanos() / interval.as_nanos()
            })
        {
            desktop.grab(&mut self.frame.rgba)?;
            self.frame.update_zones();
            self.pending = true;
            *last = Some(time);
        }
        Ok(std::mem::take(&mut self.pending).then_some(&self.frame))
    }
}

fn hsl([r, g, b]: Color) -> [u16; 3] {
    let [r, g, b] = [r, g, b].map(|value| f64::from(value) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let l = (max + min) / 2.0;
    if delta == 0.0 {
        return [0, 0, (100.0 * l).round() as u16];
    }
    let s = delta / (1.0 - (2.0 * l - 1.0).abs());
    let hue = if max == r {
        (g - b) / delta
    } else if max == g {
        (b - r) / delta + 2.0
    } else {
        (r - g) / delta + 4.0
    };
    [
        ((60.0 * hue).rem_euclid(360.0).round() as u16) % 360,
        (100.0 * s).round() as u16,
        (100.0 * l).round() as u16,
    ]
}

fn read_png(path: &Path, frame: &mut Frame) -> io::Result<()> {
    let mut decoder = png::Decoder::new(BufReader::new(File::open(path)?));
    decoder.set_transformations(
        png::Transformations::EXPAND | png::Transformations::STRIP_16 | png::Transformations::ALPHA,
    );
    let mut reader = decoder.read_info().map_err(io::Error::other)?;
    let size = reader
        .output_buffer_size()
        .filter(|size| *size <= 64 * 1024 * 1024)
        .ok_or_else(|| invalid("screen PNG exceeds 64 MiB decoded"))?;
    let mut bytes = vec![0; size];
    let info = reader.next_frame(&mut bytes).map_err(io::Error::other)?;
    let channels = info.color_type.samples();
    for y in 0..HEIGHT {
        let source_y = y * info.height as usize / HEIGHT;
        for x in 0..WIDTH {
            let source_x = x * info.width as usize / WIDTH;
            let offset = source_y * info.line_size + source_x * channels;
            let rgb = match &bytes[offset..offset + channels] {
                [gray] => [*gray; 3],
                [gray, alpha] => [over_black(*gray, *alpha); 3],
                [r, g, b] => [*r, *g, *b],
                [r, g, b, alpha] => [*r, *g, *b].map(|c| over_black(c, *alpha)),
                _ => return Err(invalid("unsupported PNG color format")),
            };
            let target = 4 * (y * WIDTH + x);
            frame.rgba[target..target + 3].copy_from_slice(&rgb);
            frame.rgba[target + 3] = 255;
        }
    }
    Ok(())
}

pub fn over_black(color: u8, alpha: u8) -> u8 {
    ((u16::from(color) * u16::from(alpha) + 127) / 255) as u8
}

#[derive(Serialize)]
pub struct Display {
    pub index: usize,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
    pub primary: bool,
    pub id: Option<String>,
    pub name: String,
}

pub fn displays() -> io::Result<Vec<Display>> {
    #[cfg(windows)]
    return windows::displays();
    #[cfg(not(windows))]
    Err(io::Error::new(
        io::ErrorKind::Unsupported,
        "monitor enumeration is available on Windows",
    ))
}

pub fn list_monitors() -> io::Result<()> {
    for display in displays()? {
        println!(
            "{}\t{}×{} at {},{}{}",
            display.index,
            display.width,
            display.height,
            display.x,
            display.y,
            if display.primary { " (primary)" } else { "" },
        );
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn produces_row_major_hsl_zones_from_screen_pixels() {
        let mut frame = Frame::new();
        for (i, pixel) in frame.rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            pixel.copy_from_slice(if i % WIDTH < WIDTH / 2 {
                &[255, 0, 0, 255]
            } else {
                &[0, 255, 0, 255]
            });
        }
        frame.update_zones();
        assert_eq!(frame.hue[0], 0);
        assert_eq!(frame.hue[14], 120);
        assert_eq!(frame.hue[28], 0);
        assert_eq!(frame.saturation[28], 100);
        assert_eq!(frame.lightness[28], 50);
    }
}
