use crate::lighting::Color;
use crate::screen::{HEIGHT, PIXELS, WIDTH, over_black};

pub struct ScreenCanvas {
    size: [u32; 2],
    frame: Vec<Color>,
    filtered: Vec<Color>,
    scratch: Vec<Color>,
    samples: Vec<usize>,
    filter: Filter,
}

#[derive(Default)]
struct Filter {
    color: Option<ColorFilter>,
    blur: usize,
}

#[derive(Clone, Copy)]
struct ColorFilter {
    hue: [[f64; 3]; 3],
    brightness: f64,
    saturation: f64,
    contrast: f64,
}

impl ScreenCanvas {
    pub fn new(size: [u32; 2], points: &[[f64; 2]]) -> Self {
        let samples = points
            .iter()
            .map(|&[x, y]| {
                let column = (x * WIDTH as f64 / f64::from(size[0])) as usize;
                let row = (y * HEIGHT as f64 / f64::from(size[1])) as usize;
                row.min(HEIGHT - 1) * WIDTH + column.min(WIDTH - 1)
            })
            .collect();
        Self {
            size,
            frame: vec![[0; 3]; PIXELS],
            filtered: vec![[0; 3]; PIXELS],
            scratch: vec![[0; 3]; PIXELS],
            samples,
            filter: Filter::default(),
        }
    }

    pub fn fill(
        &mut self,
        [x0, y0, x1, y1]: [f64; 4],
        [a, b, c, d, tx, ty]: [f64; 6],
        color: Color,
        opacity: u16,
    ) {
        let step_x = f64::from(self.size[0]) / WIDTH as f64;
        let step_y = f64::from(self.size[1]) / HEIGHT as f64;
        if b == 0.0 && c == 0.0 {
            let columns = span(a * x0 + tx, a * x1 + tx, step_x, WIDTH);
            for row in span(d * y0 + ty, d * y1 + ty, step_y, HEIGHT) {
                let pixels =
                    &mut self.frame[row * WIDTH + columns.start..row * WIDTH + columns.end];
                if opacity == 255 {
                    pixels.fill(color);
                } else {
                    for pixel in pixels {
                        blend(pixel, color, opacity);
                    }
                }
            }
            return;
        }
        let inverse = 1.0 / (a * d - b * c);
        for (index, pixel) in self.frame.iter_mut().enumerate() {
            let x = (index % WIDTH) as f64 * step_x + step_x * 0.5 - tx;
            let y = (index / WIDTH) as f64 * step_y + step_y * 0.5 - ty;
            if (x0..x1).contains(&((d * x - c * y) * inverse))
                && (y0..y1).contains(&((a * y - b * x) * inverse))
            {
                blend(pixel, color, opacity);
            }
        }
    }

    pub fn blit(&mut self, rgba: &[u8], width: u32, height: u32, x: i32, y: i32, zoom: u32) {
        let (width, height) = (width as usize, height as usize);
        if width
            .checked_mul(height)
            .and_then(|count| count.checked_mul(4))
            != Some(rgba.len())
            || !matches!(zoom, 1 | 2)
        {
            return;
        }
        let step_x = f64::from(self.size[0]) / (WIDTH as f64 * f64::from(zoom));
        let step_y = f64::from(self.size[1]) / (HEIGHT as f64 * f64::from(zoom));
        for (index, pixel) in self.frame.iter_mut().enumerate() {
            let sx = ((index % WIDTH) as f64 * step_x + step_x * 0.5).floor() as i64 - i64::from(x);
            let sy = ((index / WIDTH) as f64 * step_y + step_y * 0.5).floor() as i64 - i64::from(y);
            if (0..width as i64).contains(&sx) && (0..height as i64).contains(&sy) {
                let offset = (sy as usize * width + sx as usize) * 4;
                let alpha = rgba[offset + 3];
                *pixel = [rgba[offset], rgba[offset + 1], rgba[offset + 2]]
                    .map(|value| over_black(value, alpha));
            }
        }
    }

    pub fn set_filter(&mut self, css: &str) {
        if let Some(filter) = Filter::parse(css, self.size[0]) {
            self.filter = filter;
        }
    }

    pub fn sample(&mut self, output: &mut [Color], brightness: u16) {
        let data = if let Some(filter) = self.filter.color {
            for (destination, &source) in self.filtered.iter_mut().zip(&self.frame) {
                *destination = filter.apply(source);
            }
            if self.filter.blur > 0 {
                blur(
                    &self.filtered,
                    &mut self.scratch,
                    WIDTH,
                    1,
                    self.filter.blur,
                );
                blur(
                    &self.scratch,
                    &mut self.filtered,
                    HEIGHT,
                    WIDTH,
                    self.filter.blur,
                );
            }
            &self.filtered
        } else if self.filter.blur > 0 {
            blur(&self.frame, &mut self.scratch, WIDTH, 1, self.filter.blur);
            blur(
                &self.scratch,
                &mut self.filtered,
                HEIGHT,
                WIDTH,
                self.filter.blur,
            );
            &self.filtered
        } else {
            &self.frame
        };
        for (pixel, &index) in output.iter_mut().zip(&self.samples) {
            *pixel = data[index].map(|value| (u16::from(value) * brightness / 100) as u8);
        }
    }
}

pub fn blend(pixel: &mut Color, color: Color, opacity: u16) {
    for (channel, value) in pixel.iter_mut().zip(color) {
        *channel = ((u16::from(*channel) * (255 - opacity) + u16::from(value) * opacity + 127)
            / 255) as u8;
    }
}

fn span(a: f64, b: f64, step: f64, length: usize) -> std::ops::Range<usize> {
    let edge = |value: f64| ((value / step - 0.5).ceil().max(0.0) as usize).min(length);
    edge(a.min(b))..edge(a.max(b))
}

impl Filter {
    fn parse(css: &str, canvas_width: u32) -> Option<Self> {
        if css == "none" || css.is_empty() {
            return Some(Self::default());
        }
        let (mut theta, mut brightness, mut saturation, mut contrast, mut blur) =
            (0.0, 1.0, 1.0, 1.0, 0.0);
        for part in css.split_whitespace() {
            let (name, value) = part.strip_suffix(')')?.split_once('(')?;
            let read = |unit: &str| {
                value
                    .strip_suffix(unit)?
                    .parse::<f64>()
                    .ok()
                    .filter(|n| n.is_finite())
            };
            match name {
                "hue-rotate" => theta = read("deg")?.to_radians(),
                "brightness" => brightness = read("%")?.max(0.0) / 100.0,
                "saturate" => saturation = read("%")?.max(0.0) / 100.0,
                "contrast" => contrast = read("%")?.max(0.0) / 100.0,
                "blur" => blur = read("px")?.max(0.0),
                _ => return None,
            }
        }
        let blur = (blur * WIDTH as f64 / f64::from(canvas_width))
            .round()
            .clamp(0.0, 30.0) as usize;
        let color = if (theta, brightness, saturation, contrast) == (0.0, 1.0, 1.0, 1.0) {
            None
        } else {
            let (s, c) = theta.sin_cos();
            let hue = [
                [
                    0.213 + 0.787 * c - 0.213 * s,
                    0.715 - 0.715 * c - 0.715 * s,
                    0.072 - 0.072 * c + 0.928 * s,
                ],
                [
                    0.213 - 0.213 * c + 0.143 * s,
                    0.715 + 0.285 * c + 0.140 * s,
                    0.072 - 0.072 * c - 0.283 * s,
                ],
                [
                    0.213 - 0.213 * c - 0.787 * s,
                    0.715 - 0.715 * c + 0.715 * s,
                    0.072 + 0.928 * c + 0.072 * s,
                ],
            ];
            Some(ColorFilter {
                hue,
                brightness,
                saturation,
                contrast,
            })
        };
        Some(Self { blur, color })
    }
}

impl ColorFilter {
    fn apply(self, color: Color) -> Color {
        let [r, g, b] = color.map(|value| f64::from(value) / 255.0);
        let bright = self.hue.map(|[a, c, d]| {
            ((a * r + c * g + d * b).clamp(0.0, 1.0) * self.brightness).clamp(0.0, 1.0)
        });
        let luma = 0.213 * bright[0] + 0.715 * bright[1] + 0.072 * bright[2];
        bright.map(|value| {
            let saturated = (luma + (value - luma) * self.saturation).clamp(0.0, 1.0);
            ((0.5 + (saturated - 0.5) * self.contrast).clamp(0.0, 1.0) * 255.0).round() as u8
        })
    }
}

fn blur(input: &[Color], output: &mut [Color], length: usize, stride: usize, radius: usize) {
    let lines = PIXELS / length;
    let count = (2 * radius + 1) as u32;
    for line in 0..lines {
        let base = if stride == 1 { line * length } else { line };
        let mut totals = input[base].map(|value| u32::from(value) * (radius as u32 + 1));
        for step in 1..=radius {
            for (sum, value) in totals
                .iter_mut()
                .zip(input[base + step.min(length - 1) * stride])
            {
                *sum += u32::from(value);
            }
        }
        for position in 0..length {
            output[base + position * stride] = totals.map(|sum| ((sum + count / 2) / count) as u8);
            let old = input[base + position.saturating_sub(radius) * stride];
            let new = input[base + (position + radius + 1).min(length - 1) * stride];
            for i in 0..3 {
                totals[i] = totals[i] + u32::from(new[i]) - u32::from(old[i]);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn samples_left_and_right_independently_and_blurs_across_the_boundary() {
        let mut canvas = ScreenCanvas::new([320, 200], &[[159.0, 100.0], [161.0, 100.0]]);
        let identity = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
        canvas.fill([0.0, 0.0, 160.0, 200.0], identity, [255, 0, 0], 255);
        canvas.fill([160.0, 0.0, 320.0, 200.0], identity, [0, 0, 255], 255);
        let mut output = [[0; 3]; 2];
        canvas.sample(&mut output, 100);
        assert_eq!(output, [[255, 0, 0], [0, 0, 255]]);
        canvas.set_filter("brightness(50%) blur(4px)");
        canvas.sample(&mut output, 100);
        assert_eq!(output, [[77, 0, 51], [51, 0, 77]]);
    }
}
