use crate::audio::AudioInput;
use crate::canvas::Canvas;
use crate::light_resources::{Library, Script};
use crate::lighting::Color;
use crate::lightscript::{Inputs, Lightscript};
use crate::resource_config::Config;
use crate::screen::ScreenInput;
use crate::{CanvasOptions, drive_canvas, frame_time, invalid, number, play as timed_frames};
use std::error::Error;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

fn config_path(value: Option<String>) -> io::Result<String> {
    value.ok_or_else(|| invalid("provide the path after --config"))
}

pub fn list(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let path = match args.next().as_deref() {
        None => "config.toml".to_owned(),
        Some("--config") => config_path(args.next())?,
        _ => return Err(invalid("use resources [--config FILE]").into()),
    };
    if args.next().is_some() {
        return Err(invalid("use resources [--config FILE]").into());
    }
    let config = Config::read(Path::new(&path))?;
    let mut library = Library::open(&config.signalrgb.sources)?;
    for id in library.ids()? {
        match library.load(&id) {
            Ok((html, source)) => match Script::parse(&html, &id) {
                Ok(script) => {
                    let status = resource_status(&script).unwrap_or_else(unavailable);
                    println!("{id}\t{}\t{status}\t{}", script.title, source.display());
                }
                Err(error) => println!("{id}\t\t{}\t{}", unavailable(error), source.display()),
            },
            Err(error) => println!("{id}\t\t{}", unavailable(error)),
        }
    }
    Ok(())
}

fn unavailable(error: io::Error) -> String {
    format!(
        "unavailable: {}",
        error.to_string().replace(['\r', '\n', '\t'], " ")
    )
}

fn resource_status(script: &Script) -> io::Result<String> {
    let status = match (
        script.requires_host,
        script.needs_screen,
        script.needs_audio,
    ) {
        (true, _, _) => "unsupported SignalRGB host interface or external script",
        (false, true, true) => "requires screen and audio inputs (unchecked)",
        (false, true, false) => "requires screen capture (unchecked)",
        (false, false, true) => "requires audio analysis (unchecked)",
        (false, false, false) => {
            let mut effect = Lightscript::new(script, [[0.5, 0.5]], Inputs::default())?;
            effect.draw(Duration::ZERO, 100, &mut [[0; 3]])?;
            "local Canvas 2D (first frame passed)"
        }
    };
    Ok(status.to_owned())
}

pub fn play(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let mut path = "config.toml".to_owned();
    let mut frames = None;
    let mut dry_run = false;
    let mut stop_on_stdin_close = false;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--config" => path = config_path(args.next())?,
            "--frames" => frames = Some(number(args.next(), "frame count")?),
            "--dry-run" => dry_run = true,
            "--stop-on-stdin-close" => stop_on_stdin_close = true,
            _ => return Err(invalid("use play [--config FILE] [--frames N] [--dry-run]").into()),
        }
    }
    let config = Config::read(Path::new(&path))?;
    let playback = config.playback()?;
    let layout = Canvas::read(&playback.layout)?.map()?;
    let (script, source) = configured_script(&config)?;
    let mut effect = Lightscript::new(
        &script,
        layout.coordinates().chain(
            layout
                .panels
                .iter()
                .flat_map(|panel| panel.points(layout.size)),
        ),
        configured_inputs(&config, &script)?,
    )?;
    println!("{} · {}", script.title, source.display());
    let options = CanvasOptions {
        selected: playback.device.filter(|_| layout.device.is_some()),
        keyboard: playback.keyboard.filter(|_| layout.device.is_some()),
        fps: playback.fps,
        frames,
        dry_run,
        live_inputs: uses_live_inputs(&config, &script),
        capture_display: match &config.screen {
            Some(crate::screen::Config::Desktop { monitor, .. }) if script.needs_screen => {
                Some(*monitor)
            }
            _ => None,
        },
        stop_on_stdin_close,
        zones: playback.zones && layout.device.is_some(),
        arduino: playback.arduino && layout.device.is_some(),
    };
    drive_canvas(&layout, options, |elapsed, pixels| {
        effect.draw(elapsed, layout.brightness(), pixels)
    })
}

pub fn preview(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let output = args
        .next()
        .ok_or_else(|| invalid("specify an output PNG"))?;
    let mut path = "config.toml".to_owned();
    let mut frame = 30u64;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--config" => path = config_path(args.next())?,
            "--frame" => frame = number(args.next(), "frame number")?,
            _ => {
                return Err(
                    invalid("use resource-preview output.png [--config FILE] [--frame N]").into(),
                );
            }
        }
    }
    let config = Config::read(Path::new(&path))?;
    let (script, _) = configured_script(&config)?;
    let data = render_png(&config, &script, frame)?;
    File::options()
        .write(true)
        .create_new(true)
        .open(&output)?
        .write_all(&data)?;
    println!("{} · frame {frame} · {output}", script.title);
    Ok(())
}

pub(crate) fn render_png(config: &Config, script: &Script, frame: u64) -> io::Result<Vec<u8>> {
    let [width, height] = preview_size(script.size);
    let points = (0..height).flat_map(|y| {
        (0..width).map(move |x| {
            [
                f64::from(x) / f64::from((width - 1).max(1)),
                f64::from(y) / f64::from((height - 1).max(1)),
            ]
        })
    });
    let mut effect = Lightscript::new(script, points, configured_inputs(config, script)?)?;
    let mut pixels: Vec<Color> = vec![[0; 3]; (width * height) as usize];
    let fps = config.playback()?.fps;
    if uses_live_inputs(config, script) {
        let count = frame
            .checked_add(1)
            .ok_or_else(|| invalid("frame number is too large"))?;
        timed_frames(fps, Some(count), |_, elapsed| {
            effect.draw(elapsed, 100, &mut pixels)
        })?;
    } else {
        for index in 0..=frame {
            effect.draw(frame_time(index, fps), 100, &mut pixels)?;
        }
    }
    let mut image = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut image, width, height);
        encoder.set_color(png::ColorType::Rgb);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        writer.write_image_data(pixels.as_flattened())?;
        writer.finish()?;
    }
    Ok(image)
}

fn uses_live_inputs(config: &Config, script: &Script) -> bool {
    (script.needs_screen && matches!(config.screen, Some(crate::screen::Config::Desktop { .. })))
        || (script.needs_audio && matches!(config.audio, Some(crate::audio::Config::Loopback)))
}

fn configured_inputs(config: &Config, script: &Script) -> io::Result<Inputs> {
    if script.requires_host {
        return Ok(Inputs::default());
    }
    let screen = if script.needs_screen {
        let source = config
            .screen
            .as_ref()
            .ok_or_else(|| invalid("this Lightscript needs a [screen] source in config.toml"))?;
        Some(ScreenInput::open(source)?)
    } else {
        None
    };
    let audio = if script.needs_audio {
        let source = config
            .audio
            .as_ref()
            .ok_or_else(|| invalid("this Lightscript needs an [audio] source in config.toml"))?;
        Some(AudioInput::open(source)?)
    } else {
        None
    };
    Ok(Inputs { screen, audio })
}

fn configured_script(config: &Config) -> io::Result<(Script, PathBuf)> {
    let playback = config.playback()?;
    let mut library = Library::open(&config.signalrgb.sources)?;
    let (html, source) = library.load(&playback.effect)?;
    let script = Script::parse(&html, &playback.effect)?.with_parameters(&playback.parameters)?;
    Ok((script, source.to_owned()))
}

fn preview_size([width, height]: [u32; 2]) -> [u32; 2] {
    let divisor = 320.max(width).max(height);
    [width, height].map(|dimension| (dimension * 320 / divisor).max(1))
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_status_reports_unsupported_canvas_calls_on_the_first_frame() {
        let script = Script::parse(
            r#"<canvas id="sample"></canvas><script>
            const ctx = document.getElementById('sample').getContext('2d');
            requestAnimationFrame(() => ctx.createLinearGradient(0, 0, 50, 0));
            </script>"#,
            "gradient.html",
        )
        .unwrap();
        assert!(!script.requires_host);
        assert!(resource_status(&script).is_err());
    }
}
