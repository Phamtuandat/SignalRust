use super::{FFT_SIZE, Stereo};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{ErrorKind, FromSample, Sample, SampleFormat, SizedSample, Stream, StreamConfig};
use std::io;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Ring {
    frames: [Stereo; FFT_SIZE],
    next: usize,
    updated: Option<Instant>,
    failure: Option<cpal::Error>,
}

pub struct Loopback {
    _stream: Stream,
    ring: Arc<Mutex<Ring>>,
    pub sample_rate: u32,
}

impl Loopback {
    pub fn open() -> io::Result<Self> {
        let device = cpal::default_host()
            .default_output_device()
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::NotFound,
                    "no default Windows audio output for loopback",
                )
            })?;
        let supported = device.default_output_config().map_err(io::Error::other)?;
        let config = supported.config();
        let sample_rate = config.sample_rate;
        let ring = Arc::new(Mutex::new(Ring {
            frames: [[0.0; 2]; FFT_SIZE],
            next: 0,
            updated: None,
            failure: None,
        }));
        let stream = match supported.sample_format() {
            SampleFormat::F32 => build::<f32>(&device, config, &ring),
            SampleFormat::F64 => build::<f64>(&device, config, &ring),
            SampleFormat::I16 => build::<i16>(&device, config, &ring),
            SampleFormat::I24 => build::<cpal::I24>(&device, config, &ring),
            SampleFormat::I32 => build::<i32>(&device, config, &ring),
            SampleFormat::U16 => build::<u16>(&device, config, &ring),
            format => {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    format!("unsupported WASAPI loopback format {format}"),
                ));
            }
        }?;
        stream.play().map_err(io::Error::other)?;
        Ok(Self {
            _stream: stream,
            ring,
            sample_rate,
        })
    }

    pub fn read(&self, output: &mut [Stereo]) -> io::Result<()> {
        let ring = self
            .ring
            .lock()
            .map_err(|_| io::Error::other("audio capture buffer unavailable"))?;
        if let Some(error) = &ring.failure {
            return Err(io::Error::other(format!(
                "Windows audio loopback stopped: {error}"
            )));
        }
        if ring
            .updated
            .is_some_and(|updated| updated.elapsed() < Duration::from_millis(250))
        {
            let (tail, head) = output.split_at_mut(FFT_SIZE - ring.next);
            tail.copy_from_slice(&ring.frames[ring.next..]);
            head.copy_from_slice(&ring.frames[..ring.next]);
        } else {
            output.fill([0.0; 2]);
        }
        Ok(())
    }
}

fn build<T>(
    device: &cpal::Device,
    config: StreamConfig,
    ring: &Arc<Mutex<Ring>>,
) -> io::Result<Stream>
where
    T: SizedSample,
    f32: FromSample<T>,
{
    let data = Arc::clone(ring);
    let error_state = Arc::clone(ring);
    let channels = usize::from(config.channels);
    if channels == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Windows audio loopback has no channels",
        ));
    }
    // CPAL 0.18's WASAPI backend opens a render endpoint as loopback when used for input.
    device
        .build_input_stream::<T, _, _>(
            config,
            move |samples, _| {
                if let Ok(mut ring) = data.try_lock() {
                    for sample in samples.chunks_exact(channels) {
                        let [left, right] = [sample[0], sample[if channels > 1 { 1 } else { 0 }]]
                            .map(f32::from_sample);
                        let next = ring.next;
                        ring.frames[next] = [left, right];
                        ring.next = (next + 1) % FFT_SIZE;
                    }
                    if !samples.is_empty() {
                        ring.updated = Some(Instant::now());
                    }
                }
            },
            move |error| {
                // WASAPI keeps capturing after a packet discontinuity.
                if error.kind() != ErrorKind::Xrun
                    && let Ok(mut ring) = error_state.lock()
                {
                    ring.failure.get_or_insert(error);
                }
            },
            Some(Duration::from_secs(2)),
        )
        .map_err(io::Error::other)
}
