use crate::invalid;
use rustfft::{Fft, FftPlanner, num_complex::Complex32};
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{self, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

#[cfg(windows)]
#[path = "audio_windows.rs"]
mod windows;

const FFT_SIZE: usize = 2048;
const BANDS: usize = 200;
type Stereo = [f32; 2];

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "source", rename_all = "lowercase", deny_unknown_fields)]
pub enum Config {
    Wav { path: PathBuf },
    Loopback,
}

pub struct AudioInput {
    source: Source,
    analysis: Analysis,
    samples: Vec<Stereo>,
}

enum Source {
    Wav(Wav),
    #[cfg(windows)]
    Loopback(windows::Loopback),
}

impl AudioInput {
    pub fn open(config: &Config) -> io::Result<Self> {
        let (source, sample_rate) = match config {
            Config::Wav { path } => {
                let wave = Wav::open(path)?;
                let rate = wave.reader.spec().sample_rate;
                (Source::Wav(wave), rate)
            }
            Config::Loopback => Self::loopback()?,
        };
        if sample_rate < 1000 {
            return Err(invalid("audio sample rate must be at least 1000 Hz"));
        }
        Ok(Self {
            source,
            analysis: Analysis::new(sample_rate),
            samples: vec![[0.0; 2]; FFT_SIZE],
        })
    }

    #[cfg(windows)]
    fn loopback() -> io::Result<(Source, u32)> {
        let stream = windows::Loopback::open()?;
        let rate = stream.sample_rate;
        Ok((Source::Loopback(stream), rate))
    }

    #[cfg(not(windows))]
    fn loopback() -> io::Result<(Source, u32)> {
        Err(io::Error::new(
            io::ErrorKind::Unsupported,
            "live audio loopback is available on Windows. Use audio.source = 'wav' here.",
        ))
    }

    pub fn frame(&mut self, time: Duration) -> io::Result<Frame> {
        match &mut self.source {
            Source::Wav(wave) => wave.read(time, &mut self.samples)?,
            #[cfg(windows)]
            Source::Loopback(stream) => stream.read(&mut self.samples)?,
        }
        Ok(self.analysis.measure(&self.samples))
    }
}

struct Wav {
    reader: hound::WavReader<BufReader<File>>,
}

impl Wav {
    fn open(path: &Path) -> io::Result<Self> {
        let reader = hound::WavReader::open(path).map_err(io::Error::other)?;
        if reader.spec().channels == 0 {
            return Err(invalid("WAV must contain at least one audio channel"));
        }
        Ok(Self { reader })
    }

    fn read(&mut self, time: Duration, destination: &mut [Stereo]) -> io::Result<()> {
        destination.fill([0.0; 2]);
        let spec = self.reader.spec();
        let start = time.as_nanos() * u128::from(spec.sample_rate) / 1_000_000_000;
        if start >= u128::from(self.reader.duration()) {
            return Ok(());
        }
        self.reader.seek(start as u32).map_err(io::Error::other)?;
        let channels = usize::from(spec.channels);
        match spec.sample_format {
            hound::SampleFormat::Float => {
                interleaved(self.reader.samples::<f32>(), channels, destination)
            }
            hound::SampleFormat::Int => {
                let scale = 2.0f32.powi(i32::from(spec.bits_per_sample) - 1);
                interleaved(
                    self.reader
                        .samples::<i32>()
                        .map(|sample| sample.map(|x| x as f32 / scale)),
                    channels,
                    destination,
                )
            }
        }
    }
}

fn interleaved(
    mut samples: impl Iterator<Item = Result<f32, hound::Error>>,
    channels: usize,
    destination: &mut [Stereo],
) -> io::Result<()> {
    for frame in destination {
        let Some(left) = samples.next().transpose().map_err(io::Error::other)? else {
            break;
        };
        let right = if channels == 1 {
            left
        } else {
            samples
                .next()
                .transpose()
                .map_err(io::Error::other)?
                .ok_or_else(|| invalid("truncated multichannel WAV"))?
        };
        *frame = [left, right];
        for _ in 2..channels {
            samples
                .next()
                .transpose()
                .map_err(io::Error::other)?
                .ok_or_else(|| invalid("truncated multichannel WAV"))?;
        }
    }
    Ok(())
}

pub struct Frame {
    pub level: f32,
    pub width: f32,
    pub density: f32,
    pub freq: [f32; BANDS],
}

struct Analysis {
    fft: Arc<dyn Fft<f32>>,
    left: Vec<Complex32>,
    right: Vec<Complex32>,
    power: Vec<f32>,
    scratch: Vec<Complex32>,
    window: Vec<f32>,
    bands: [std::ops::Range<usize>; BANDS],
}

impl Analysis {
    fn new(rate: u32) -> Self {
        let fft = FftPlanner::new().plan_fft_forward(FFT_SIZE);
        let scratch = vec![Complex32::default(); fft.get_inplace_scratch_len()];
        let window = (0..FFT_SIZE)
            .map(|i| (1.0 - (std::f32::consts::TAU * i as f32 / (FFT_SIZE - 1) as f32).cos()) * 0.5)
            .collect();
        let cutoff = (rate as f32 / 2.0).min(20_000.0);
        let index = |band: usize| {
            (20.0 * (cutoff / 20.0).powf(band as f32 / BANDS as f32) * FFT_SIZE as f32
                / rate as f32)
                .floor() as usize
        };
        let bands = std::array::from_fn(|band| {
            let start = index(band).clamp(1, FFT_SIZE / 2 - 1);
            start..index(band + 1).clamp(start + 1, FFT_SIZE / 2)
        });
        Self {
            fft,
            left: vec![Complex32::default(); FFT_SIZE],
            right: vec![Complex32::default(); FFT_SIZE],
            power: vec![0.0; FFT_SIZE / 2],
            scratch,
            window,
            bands,
        }
    }

    fn measure(&mut self, input: &[Stereo]) -> Frame {
        let mut energy = 0.0;
        let mut side = 0.0;
        let mut identical_channels = true;
        for (i, sample) in input.iter().enumerate() {
            let [left, right] = sample.map(|value| {
                if value.is_finite() {
                    value.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            });
            energy += (left * left + right * right) * 0.5;
            side += ((left - right) * 0.5).powi(2);
            identical_channels &= left == right;
            let window = self.window[i];
            self.left[i] = Complex32::new(left * window, 0.0);
            self.right[i] = Complex32::new(right * window, 0.0);
        }
        let rms = (energy / FFT_SIZE as f32).sqrt().max(1e-6);
        if energy < 1e-8 {
            return Frame {
                level: -120.0,
                width: 0.0,
                density: 0.0,
                freq: [0.0; BANDS],
            };
        }
        self.fft
            .process_with_scratch(&mut self.left, &mut self.scratch);
        if identical_channels {
            for (power, left) in self.power.iter_mut().zip(&self.left) {
                *power = left.norm_sqr();
            }
        } else {
            self.fft
                .process_with_scratch(&mut self.right, &mut self.scratch);
            for ((power, left), right) in self.power.iter_mut().zip(&self.left).zip(&self.right) {
                *power = (left.norm_sqr() + right.norm_sqr()) * 0.5;
            }
        }
        let spectrum = &self.power[1..];
        let (sum, log_sum) = spectrum.iter().fold((0.0, 0.0), |(sum, log_sum), &value| {
            let power = value.max(1e-12);
            (sum + power, log_sum + power.ln())
        });
        let count = spectrum.len() as f32;
        let density = if sum <= 1e-8 {
            0.0
        } else {
            ((log_sum / count).exp() / (sum / count)).clamp(0.0, 1.0)
        };
        let freq = std::array::from_fn(|band| {
            let peak = self.power[self.bands[band].clone()]
                .iter()
                .copied()
                .fold(0.0, f32::max);
            (peak.sqrt() * 4.0 / FFT_SIZE as f32).clamp(0.0, 1.0)
        });
        Frame {
            level: 20.0 * rms.log10(),
            width: (side / energy).sqrt().clamp(0.0, 1.0),
            density,
            freq,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn silence_and_a_synthetic_mono_test_tone_have_distinct_meter_data() {
        let mut analysis = Analysis::new(48_000);
        let mut samples = [[0.0; 2]; FFT_SIZE];
        let silence = analysis.measure(&samples);
        assert_eq!(silence.level, -120.0);
        assert_eq!(silence.freq, [0.0; BANDS]);
        for (i, frame) in samples.iter_mut().enumerate() {
            *frame = [(std::f32::consts::TAU * 1000.0 * i as f32 / 48_000.0).sin() * 0.5; 2];
        }
        let tone = analysis.measure(&samples);
        assert!((-10.0..-8.0).contains(&tone.level));
        assert_eq!(tone.width, 0.0);
        assert!(tone.freq.into_iter().any(|band| band > 0.35));
        assert!(tone.density < 0.05);
        for [left, right] in &mut samples {
            *right = -*left;
        }
        let opposite_phase = analysis.measure(&samples);
        assert_eq!(opposite_phase.width, 1.0);
        assert_eq!(opposite_phase.freq, tone.freq);
    }
}
