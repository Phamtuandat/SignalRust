mod audio;
mod canvas;
mod devices;
mod hid_reports;
mod keyboard;
mod lcd;
mod light_resources;
mod lighting;
mod lightscript;
mod msi;
mod node_pro;
mod resource_commands;
mod resource_config;
mod screen;
mod screen_canvas;
mod signalrgb;
pub mod studio;

use canvas::{Canvas, MappedCanvas};
use devices::Family;
use lighting::{Color, Effect, HUE_CYCLE};
use node_pro::{Controller, Layout, MAX_LEDS};
use std::convert::Infallible;
use std::error::Error;
use std::hint::black_box;
use std::io;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const HELP: &str = "SignalRust — MSI Mystic Light and Corsair Lighting Node Pro

  signalrust list [--all]
  signalrust keyboards
  signalrust keyboard-layout <layout.json> [--device INDEX]
  signalrust probe [--device INDEX]
  signalrust signalrgb-catalog [output.json]
  signalrust resources [--config FILE]
  signalrust monitors
  signalrust play [--config FILE] [--frames N] [--dry-run]
  signalrust resource-preview <output.png> [--config FILE] [--frame N]
  signalrust studio [--config FILE]
  signalrust canvas <layout.json> <RRGGBB|rainbow>
                    [--device INDEX] [--fps 1..60] [--frames N] [--dry-run]
                    [--keyboard INDEX (combined layout)]
                    [--zones (MSI) | --arduino (Corsair)]
  signalrust preview <layout.json> <RRGGBB|rainbow> <output.html>
  signalrust run <RRGGBB|rainbow> <channel-1 LEDs> <channel-2 LEDs>
                 [--device INDEX] [--fps 1..60] [--arduino]
  signalrust bench [frames]";

static STOP: AtomicBool = AtomicBool::new(false);

fn invalid(message: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, message.into())
}

fn number<T: std::str::FromStr>(value: Option<String>, name: &str) -> io::Result<T> {
    value
        .and_then(|text| text.parse().ok())
        .ok_or_else(|| invalid(format!("provide a valid {name}")))
}

fn run(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let effect = Effect::parse(
        &args
            .next()
            .ok_or_else(|| invalid("specify a color or effect"))?,
    )?;
    let layout = Layout::new(
        number(args.next(), "channel 1 LED count")?,
        number(args.next(), "channel 2 LED count")?,
    )?;
    let mut selected: Option<usize> = None;
    let mut fps: u32 = 30;
    let mut arduino = false;
    while let Some(option) = args.next() {
        match option.as_str() {
            "--device" => selected = Some(number(args.next(), "HID endpoint index")?),
            "--fps" => fps = number(args.next(), "frame rate")?,
            "--arduino" => arduino = true,
            _ => return Err(invalid(format!("unknown option {option}")).into()),
        }
    }
    if !(1..=60).contains(&fps) {
        return Err(invalid("frame rate must be between 1 and 60").into());
    }

    let mut controller = Controller::new(Family::Corsair.open(selected)?, arduino);
    ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed))?;

    let mut pixels = [[0; 3]; MAX_LEDS];
    let pixels = &mut pixels[..layout.len()];
    let result = play(fps, None, |frame, _| {
        effect.draw_linear(pixels, (frame % 256) as usize * 3);
        controller.render(layout, pixels)
    });
    Ok(with_restore(result, controller.restore(layout))?)
}

fn play(
    fps: u32,
    limit: Option<u64>,
    mut send: impl FnMut(u64, Duration) -> io::Result<()>,
) -> io::Result<()> {
    let start = Instant::now();
    let interval = Duration::from_secs(1) / fps;
    for frame in 0..limit.unwrap_or(u64::MAX) {
        if STOP.load(Ordering::Relaxed) {
            break;
        }
        let started = Instant::now();
        send(frame, started.duration_since(start))?;
        let remaining = interval.saturating_sub(started.elapsed());
        if !remaining.is_zero() {
            thread::sleep(remaining);
        }
    }
    Ok(())
}

fn with_restore(result: io::Result<()>, restore: io::Result<()>) -> io::Result<()> {
    if result.is_err()
        && let Err(error) = &restore
    {
        eprintln!("could not restore hardware lighting mode: {error}");
    }
    result.and(restore)
}

pub struct CanvasOptions {
    pub selected: Option<usize>,
    pub keyboard: Option<usize>,
    pub fps: u32,
    pub frames: Option<u64>,
    pub dry_run: bool,
    pub live_inputs: bool,
    pub capture_display: Option<screen::Display>,
    pub stop_on_stdin_close: bool,
    pub zones: bool,
    pub arduino: bool,
}

fn canvas(mut args: impl Iterator<Item = String>) -> Result<(), Box<dyn Error>> {
    let path = args
        .next()
        .ok_or_else(|| invalid("specify a layout JSON file"))?;
    let name = args
        .next()
        .ok_or_else(|| invalid("specify a color or effect"))?;
    let effect = Effect::parse(&name)?;
    let mut layout = Canvas::read(Path::new(&path))?.map()?;
    let mut selected = None;
    let mut keyboard_index = None;
    let mut fps = 30u32;
    let mut frames: Option<u64> = None;
    let mut dry_run = false;
    let mut stop_on_stdin_close = false;
    let mut zones = false;
    let mut arduino = false;
    while let Some(option) = args.next() {
        match option.as_str() {
            "--device" => selected = Some(number(args.next(), "HID endpoint index")?),
            "--keyboard" if layout.keyboard && layout.device != Some(Family::Keyboard) => {
                keyboard_index = Some(number(args.next(), "keyboard endpoint index")?);
            }
            "--fps" => fps = number(args.next(), "frame rate")?,
            "--frames" => frames = Some(number(args.next(), "frame count")?),
            "--dry-run" => dry_run = true,
            "--stop-on-stdin-close" => stop_on_stdin_close = true,
            "--leds-only" if layout.device.is_some() => layout.panels.clear(),
            "--zones" if layout.device == Some(Family::Msi) => zones = true,
            "--arduino" if layout.device == Some(Family::Corsair) => arduino = true,
            _ => {
                return Err(invalid(format!(
                    "unsupported option {option} for the selected canvas"
                ))
                .into());
            }
        }
    }
    let options = CanvasOptions {
        selected,
        keyboard: keyboard_index,
        fps,
        frames,
        dry_run,
        live_inputs: false,
        capture_display: None,
        stop_on_stdin_close,
        zones,
        arduino,
    };
    let display_positions: Vec<_> = layout
        .panels
        .iter()
        .flat_map(|panel| panel.points(layout.size))
        .map(|[x, y]| (x * 560.0 + y * 208.0).floor() as usize)
        .collect();
    drive_canvas(&layout, options, |elapsed, pixels| {
        let phase = (elapsed.as_millis() * 90 / 1000 % HUE_CYCLE as u128) as usize;
        layout.draw(effect, phase, pixels);
        let led_count = layout.counts.iter().sum::<usize>() + usize::from(layout.keyboard);
        for (pixel, &position) in pixels[led_count..].iter_mut().zip(&display_positions) {
            *pixel = effect
                .shade(position, phase)
                .map(|channel| (u16::from(channel) * layout.brightness() / 100) as u8);
        }
        Ok(())
    })
}

pub fn frame_time(frame: u64, fps: u32) -> Duration {
    let fps = u64::from(fps);
    Duration::new(frame / fps, ((frame % fps) * 1_000_000_000 / fps) as u32)
}

pub fn drive_canvas(
    layout: &MappedCanvas,
    options: CanvasOptions,
    mut draw: impl FnMut(Duration, &mut [Color]) -> io::Result<()>,
) -> Result<(), Box<dyn Error>> {
    let CanvasOptions {
        selected,
        keyboard: keyboard_index,
        fps,
        frames,
        dry_run,
        live_inputs,
        capture_display,
        stop_on_stdin_close,
        zones,
        arduino,
    } = options;
    if !(1..=60).contains(&fps) || frames == Some(0) {
        return Err(invalid("frame rate must be 1–60 and frame count must be positive").into());
    }
    if keyboard_index.is_some() && (!layout.keyboard || layout.device == Some(Family::Keyboard))
        || zones && layout.device != Some(Family::Msi)
        || arduino && layout.device != Some(Family::Corsair)
        || selected.is_some() && layout.device.is_none()
    {
        return Err(invalid("device options do not match the canvas layout").into());
    }
    let [first, second, rgb] = layout.counts;
    let strip_count = first + second + rgb;
    let led_count = strip_count + usize::from(layout.keyboard);
    let display_pixels = layout.panels.iter().map(lcd::Panel::pixels).sum::<usize>();
    let mut pixels = vec![[0; 3]; led_count + display_pixels];
    if dry_run {
        let frames = frames.unwrap_or(240);
        let start = Instant::now();
        let mut rendered = 0;
        let mut render = |elapsed| {
            draw(elapsed, &mut pixels)?;
            black_box(&*pixels);
            rendered += 1;
            Ok::<(), io::Error>(())
        };
        if live_inputs {
            ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed))?;
            play(fps, Some(frames), |_, elapsed| render(elapsed))?;
        } else {
            for frame in 0..frames {
                render(frame_time(frame, fps))?;
            }
        }
        let output = if let Some(device) = layout.device {
            format!("{led_count} canvas LEDs on {device:?}")
        } else {
            "LCD-only canvas".to_owned()
        };
        let displays = if layout.panels.is_empty() {
            String::new()
        } else {
            format!(
                " · {} LCDs, {display_pixels} sampled LCD pixels",
                layout.panels.len()
            )
        };
        println!(
            "{output}{displays} · {rendered} frames in {:.3} s (no USB I/O)",
            start.elapsed().as_secs_f64()
        );
        return Ok(());
    }

    if stop_on_stdin_close {
        // The tray closes the pipe to request normal controller restoration.
        thread::Builder::new()
            .name("playback-stop".into())
            .spawn(|| {
                let _ = io::copy(&mut io::stdin().lock(), &mut io::sink());
                STOP.store(true, Ordering::Relaxed);
            })?;
    } else {
        ctrlc::set_handler(|| STOP.store(true, Ordering::Relaxed))?;
    }

    // Prime the effect before any controller enters direct mode.
    draw(Duration::ZERO, &mut pixels)?;
    if STOP.load(Ordering::Relaxed) {
        return Ok(());
    }

    let mut displays = if layout.panels.is_empty() {
        None
    } else {
        Some(lcd::Outputs::open(
            &layout.panels,
            capture_display.as_ref(),
            led_count > 0,
        )?)
    };
    let mut keyboard = if layout.keyboard {
        let index = if layout.device == Some(Family::Keyboard) {
            selected
        } else {
            keyboard_index
        };
        Some(keyboard::Controller::new(Family::Keyboard.open(index)?)?)
    } else {
        None
    };
    let mut run = |send: &mut dyn FnMut(&[lighting::Color]) -> io::Result<()>| {
        let mut announced = false;
        if let Some(controller) = keyboard.as_mut() {
            controller.start()?;
        }
        play(fps, frames, |frame, elapsed| {
            if frame != 0 {
                draw(elapsed, &mut pixels)?;
            }
            send(&pixels[..strip_count])?;
            if let Some(controller) = keyboard.as_mut() {
                controller.render(pixels[strip_count])?;
            }
            let ready = match &mut displays {
                Some(displays) => displays.present(&pixels[led_count..])?,
                None => true,
            };
            if ready && !announced && stop_on_stdin_close {
                use std::io::Write;
                let mut stdout = io::stdout().lock();
                writeln!(stdout, "{}", studio::playback::READY_SIGNAL)?;
                stdout.flush()?;
                announced = true;
            }
            Ok(())
        })
    };

    let result = match layout.device {
        Some(Family::Msi) => {
            let device = Family::Msi.open(selected)?;
            let mut controller = msi::Controller::new(device, [first, second], rgb != 0, zones)?;
            let direct_requested = controller.per_led();
            let result = controller.start().and_then(|_| {
                if direct_requested && !controller.per_led() {
                    eprintln!("MSI ARGB Gen2 mode query timed out. Using one color per header.");
                }
                println!(
                    "MSI canvas · {}",
                    if controller.per_led() {
                        "per-LED ARGB"
                    } else {
                        "one color per header"
                    }
                );
                run(&mut |pixels| {
                    controller.render(
                        [&pixels[..first], &pixels[first..first + second]],
                        pixels.get(first + second).copied(),
                    )
                })
            });
            with_restore(result, controller.restore())
        }
        Some(Family::Corsair) => {
            let channels = Layout::new(first, second)?;
            let device = Family::Corsair.open(selected)?;
            let mut controller = Controller::new(device, arduino);
            let result = run(&mut |pixels| controller.render(channels, pixels));
            with_restore(result, controller.restore(channels))
        }
        Some(Family::Keyboard) | None => run(&mut |_| Ok(())),
    };
    let restore = keyboard
        .as_ref()
        .map_or(Ok(()), keyboard::Controller::restore);
    with_restore(result, restore)?;
    Ok(())
}

fn bench(frames: u64) -> io::Result<()> {
    if frames == 0 {
        return Err(invalid("benchmark needs at least one frame"));
    }
    let layout = Layout::new(120, 84)?;
    let mut pixels = [[0; 3]; MAX_LEDS];
    let mut reports = 0u128;
    let started = Instant::now();
    for frame in 0..frames {
        Effect::Rainbow.draw_linear(&mut pixels, (frame % 256) as usize * 3);
        node_pro::write_frame(layout, &pixels, false, Duration::ZERO, |report| {
            black_box(report);
            reports += 1;
            Ok::<_, Infallible>(())
        })
        .unwrap();
    }
    println!(
        "{frames} frames, {reports} HID reports, {} LEDs, {:.3} s (no USB I/O)",
        layout.len(),
        started.elapsed().as_secs_f64()
    );
    Ok(())
}

fn execute() -> Result<(), Box<dyn Error>> {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("list") => match (args.next().as_deref(), args.len()) {
            (None, 0) => devices::list(false),
            (Some("--all"), 0) => devices::list(true),
            _ => Err(invalid("use list [--all]").into()),
        },
        Some("probe") => match (args.next().as_deref(), args.len()) {
            (None, 0) => devices::probe(None),
            (Some("--device"), 1) => {
                devices::probe(Some(number(args.next(), "HID endpoint index")?))
            }
            _ => Err(invalid("use probe [--device INDEX]").into()),
        },
        Some("keyboards") if args.len() == 0 => keyboard::scan(),
        Some("signalrgb-catalog") if args.len() <= 1 => {
            let output = args.next();
            Ok(signalrgb::export(output.as_deref().map(Path::new))?)
        }
        Some("resources") => resource_commands::list(args),
        Some("monitors") if args.len() == 0 => Ok(screen::list_monitors()?),
        Some("play") => resource_commands::play(args),
        Some("resource-preview") => resource_commands::preview(args),
        Some("studio") => studio::standalone(args),
        Some("keyboard-layout") if matches!(args.len(), 1 | 3) => {
            let output = args.next().unwrap();
            let index = match args.next().as_deref() {
                None => None,
                Some("--device") => Some(number(args.next(), "keyboard endpoint index")?),
                _ => {
                    return Err(
                        invalid("use keyboard-layout <layout.json> [--device INDEX]").into(),
                    );
                }
            };
            if !keyboard::inspect(Family::Keyboard.open(index)?)?.supported() {
                return Err(invalid("no verified CMK75 RGB controller at that endpoint").into());
            }
            Canvas::write_keyboard_layout(Path::new(&output))?;
            println!("CMK75 layout saved to {output}");
            Ok(())
        }
        Some("canvas") => canvas(args),
        Some("preview") if args.len() == 3 => {
            let layout = Canvas::read(Path::new(&args.next().unwrap()))?;
            let effect = args.next().unwrap();
            let output = args.next().unwrap();
            layout.write_preview(&effect, Path::new(&output))?;
            println!("Canvas preview saved to {output}");
            Ok(())
        }
        Some("run") => run(args),
        Some("bench") if args.len() <= 1 => {
            let frames = if args.len() == 0 {
                100_000
            } else {
                number(args.next(), "frame count")?
            };
            Ok(bench(frames)?)
        }
        None | Some("--help" | "-h") => {
            println!("{HELP}");
            Ok(())
        }
        _ => Err(invalid("unknown command or extra arguments; use --help").into()),
    }
}

pub fn run_cli() -> ExitCode {
    match execute() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("signalrust: {error}");
            ExitCode::FAILURE
        }
    }
}
