use crate::audio::AudioInput;
use crate::invalid;
use crate::light_resources::Script;
use crate::lighting::Color;
use crate::screen::ScreenInput;
use crate::screen_canvas::{ScreenCanvas, blend};
use csscolorparser::Color as CssColor;
use rquickjs::{CatchResultExt, Context, Function, Runtime, TypedArray};
use std::cell::{Cell, RefCell};
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

const FRAME_BUDGET: Duration = Duration::from_millis(200);
const MAX_FRAME_WALL_TIME: Duration = Duration::from_secs(2);

#[derive(Clone, Copy)]
struct Deadline {
    started: Instant,
    thread_started: Option<Duration>,
}

impl Deadline {
    fn start() -> Self {
        Self {
            started: Instant::now(),
            thread_started: thread_time(),
        }
    }

    fn expired(self) -> bool {
        let wall = self.started.elapsed();
        if wall <= FRAME_BUDGET {
            return false;
        }
        let cpu = self
            .thread_started
            .and_then(|start| thread_time()?.checked_sub(start));
        over_budget(wall, cpu)
    }
}

fn over_budget(wall: Duration, cpu: Option<Duration>) -> bool {
    wall > FRAME_BUDGET
        && (wall >= MAX_FRAME_WALL_TIME || cpu.is_none_or(|time| time > FRAME_BUDGET))
}

#[cfg(windows)]
fn thread_time() -> Option<Duration> {
    use windows_sys::Win32::Foundation::FILETIME;
    use windows_sys::Win32::System::Threading::{GetCurrentThread, GetThreadTimes};

    let [mut created, mut exited, mut kernel, mut user] = [FILETIME::default(); 4];
    // SAFETY: the pseudo-handle and all four output pointers are valid on this thread.
    let read = unsafe {
        GetThreadTimes(
            GetCurrentThread(),
            &mut created,
            &mut exited,
            &mut kernel,
            &mut user,
        )
    };
    let units =
        |time: FILETIME| (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
    (read != 0).then(|| Duration::from_nanos((units(kernel) + units(user)).saturating_mul(100)))
}

#[cfg(not(windows))]
fn thread_time() -> Option<Duration> {
    None
}

pub struct Lightscript {
    context: Context,
    deadline: Rc<Cell<Deadline>>,
    raster: Rc<RefCell<Raster>>,
    inputs: Inputs,
}

#[derive(Default)]
pub struct Inputs {
    pub screen: Option<ScreenInput>,
    pub audio: Option<AudioInput>,
}

struct Raster {
    coordinates: Vec<[f64; 2]>,
    colors: Vec<Color>,
    order: Vec<usize>,
    style: Option<(String, [u8; 4])>,
    screen: Option<ScreenCanvas>,
}

impl Lightscript {
    pub fn new(
        script: &Script,
        points: impl IntoIterator<Item = [f64; 2]>,
        inputs: Inputs,
    ) -> io::Result<Self> {
        if script.requires_host {
            return Err(invalid(format!(
                "{} uses a SignalRGB host interface or external script and cannot be played by the local Canvas 2D runtime",
                script.title
            )));
        }
        if script.needs_screen != inputs.screen.is_some() {
            return Err(invalid(format!(
                "{} needs a matching [screen] input in config.toml",
                script.title
            )));
        }
        if script.needs_audio != inputs.audio.is_some() {
            return Err(invalid(format!(
                "{} needs a matching [audio] input in config.toml",
                script.title
            )));
        }
        let runtime = Runtime::new().map_err(io::Error::other)?;
        runtime.set_memory_limit(32 * 1024 * 1024);
        runtime.set_max_stack_size(512 * 1024);
        let deadline = Rc::new(Cell::new(Deadline::start()));
        let interrupt = Rc::clone(&deadline);
        runtime.set_interrupt_handler(Some(Box::new(move || interrupt.get().expired())));
        let context = Context::full(&runtime).map_err(io::Error::other)?;
        let coordinates: Vec<_> = points
            .into_iter()
            .map(|point| {
                std::array::from_fn(|i| (point[i] * f64::from(script.size[i] - 1)).floor() + 0.5)
            })
            .collect();
        let screen_canvas = inputs
            .screen
            .as_ref()
            .map(|_| ScreenCanvas::new(script.size, &coordinates));
        let (coordinates, order) = if screen_canvas.is_some() {
            (Vec::new(), Vec::new())
        } else {
            index_samples(&coordinates)
        };
        let raster = Rc::new(RefCell::new(Raster {
            colors: vec![[0; 3]; coordinates.len()],
            coordinates,
            order,
            style: None,
            screen: screen_canvas,
        }));
        let target = Rc::clone(&raster);
        let settings = serde_json::to_string(&serde_json::json!({
            "id": script.canvas_id, "width": script.size[0], "height": script.size[1],
            "parameters": script.parameters, "screen": script.needs_screen, "audio": script.needs_audio,
        }))?;
        deadline.set(Deadline::start());
        context.with(|ctx| -> io::Result<()> {
            let draw = Function::new(
                ctx.clone(),
                move |rect: Vec<f64>,
                      transform: Vec<f64>,
                      style: String,
                      alpha: f64,
                      clear: bool| {
                    if let (Ok(rect), Ok(transform)) =
                        (rect.as_slice().try_into(), transform.as_slice().try_into())
                    {
                        target
                            .borrow_mut()
                            .draw_rect(rect, transform, style, alpha, clear);
                    }
                },
            )
            .map_err(io::Error::other)?;
            let globals = ctx.globals();
            globals
                .set("__signalDraw", draw)
                .map_err(io::Error::other)?;
            globals
                .set("__signalConfig", settings.as_str())
                .map_err(io::Error::other)?;
            if script.needs_screen {
                let target = Rc::clone(&raster);
                let blit = Function::new(
                    ctx.clone(),
                    move |data: TypedArray<'_, u8>,
                          width: u32,
                          height: u32,
                          x: i32,
                          y: i32,
                          zoom: u32| {
                        // No JS executes while the typed array is borrowed by the renderer.
                        if let Some(data) = unsafe { data.as_bytes() } {
                            target
                                .borrow_mut()
                                .screen
                                .as_mut()
                                .unwrap()
                                .blit(data, width, height, x, y, zoom);
                        }
                    },
                )
                .map_err(io::Error::other)?;
                globals
                    .set("__signalBlit", blit)
                    .map_err(io::Error::other)?;
                let target = Rc::clone(&raster);
                let filter = Function::new(ctx.clone(), move |css: String| {
                    target
                        .borrow_mut()
                        .screen
                        .as_mut()
                        .unwrap()
                        .set_filter(&css);
                })
                .map_err(io::Error::other)?;
                globals
                    .set("__signalFilter", filter)
                    .map_err(io::Error::other)?;
            }
            ctx.eval::<(), _>(include_str!("lightscript_canvas.js"))
                .catch(&ctx)
                .map_err(|error| io::Error::other(error.to_string()))?;
            for code in &script.code {
                ctx.eval::<(), _>(code.as_str())
                    .catch(&ctx)
                    .map_err(|error| io::Error::other(format!("{}: {error}", script.title)))?;
            }
            Ok(())
        })?;
        Ok(Self {
            context,
            deadline,
            raster,
            inputs,
        })
    }

    pub fn draw(
        &mut self,
        time: Duration,
        brightness: u16,
        pixels: &mut [Color],
    ) -> io::Result<()> {
        let frame = match &mut self.inputs.screen {
            Some(source) => source.poll(time)?,
            None => None,
        };
        let audio = self
            .inputs
            .audio
            .as_mut()
            .map(|source| source.frame(time))
            .transpose()?;
        self.deadline.set(Deadline::start());
        self.context.with(|ctx| -> io::Result<()> {
            if let Some(frame) = frame {
                let publish: Function = ctx
                    .globals()
                    .get("__signalScreen")
                    .map_err(io::Error::other)?;
                let rgba = TypedArray::<u8>::new_copy(ctx.clone(), &frame.rgba)
                    .map_err(io::Error::other)?;
                let hue = TypedArray::<i16>::new_copy(ctx.clone(), frame.hue)
                    .map_err(io::Error::other)?;
                let saturation = TypedArray::<i8>::new_copy(ctx.clone(), frame.saturation)
                    .map_err(io::Error::other)?;
                let lightness = TypedArray::<i8>::new_copy(ctx.clone(), frame.lightness)
                    .map_err(io::Error::other)?;
                publish
                    .call::<_, ()>((rgba, hue, saturation, lightness))
                    .catch(&ctx)
                    .map_err(|error| {
                        io::Error::other(format!("Lightscript screen input failed: {error}"))
                    })?;
            }
            if let Some(frame) = audio {
                let publish: Function = ctx
                    .globals()
                    .get("__signalAudio")
                    .map_err(io::Error::other)?;
                let freq = TypedArray::<f32>::new_copy(ctx.clone(), frame.freq)
                    .map_err(io::Error::other)?;
                publish
                    .call::<_, ()>((frame.level, frame.width, frame.density, freq))
                    .catch(&ctx)
                    .map_err(|error| {
                        io::Error::other(format!("Lightscript audio input failed: {error}"))
                    })?;
            }
            let step: Function = ctx
                .globals()
                .get("__signalFrame")
                .map_err(io::Error::other)?;
            step.call::<_, ()>((time.as_secs_f64() * 1000.0,))
                .catch(&ctx)
                .map_err(|error| io::Error::other(format!("Lightscript frame failed: {error}")))
        })?;
        let mut raster = self.raster.borrow_mut();
        if let Some(screen) = &mut raster.screen {
            screen.sample(pixels, brightness);
            return Ok(());
        }
        for (pixel, &index) in pixels.iter_mut().zip(&raster.order) {
            let source = raster.colors[index];
            *pixel = source.map(|channel| (u16::from(channel) * brightness / 100) as u8);
        }
        Ok(())
    }
}

fn index_samples(coordinates: &[[f64; 2]]) -> (Vec<[f64; 2]>, Vec<usize>) {
    let mut output: Vec<_> = coordinates
        .iter()
        .enumerate()
        .map(|(index, &[x, y])| ([y as u32, x as u32], index))
        .collect();
    output.sort_unstable_by_key(|&(point, _)| point);
    let mut order = vec![0; output.len()];
    let mut unique = Vec::new();
    let mut previous = None;
    for ([y, x], index) in output {
        if previous != Some([y, x]) {
            unique.push([f64::from(x) + 0.5, f64::from(y) + 0.5]);
            previous = Some([y, x]);
        }
        order[index] = unique.len() - 1;
    }
    (unique, order)
}

impl Raster {
    fn draw_rect(
        &mut self,
        rect: [f64; 4],
        matrix: [f64; 6],
        style: String,
        alpha: f64,
        clear: bool,
    ) {
        let [x, y, width, height] = rect;
        let [a, b, c, d, tx, ty] = matrix;
        let determinant = a * d - b * c;
        if !determinant.is_finite()
            || determinant == 0.0
            || !rect.into_iter().all(f64::is_finite)
            || !matrix.into_iter().all(f64::is_finite)
            || !(0.0..=1.0).contains(&alpha)
        {
            return;
        }
        let [r, g, blue, opacity] = if clear {
            [0, 0, 0, 255]
        } else {
            if self
                .style
                .as_ref()
                .is_none_or(|(previous, _)| *previous != style)
            {
                let Ok(parsed) = style.parse::<CssColor>() else {
                    return;
                };
                self.style = Some((style, parsed.to_rgba8()));
            }
            self.style.as_ref().unwrap().1
        };
        let opacity = (f64::from(opacity) * alpha).round() as u16;
        let start_x = x.min(x + width);
        let end_x = x.max(x + width);
        let start_y = y.min(y + height);
        let end_y = y.max(y + height);
        if let Some(screen) = &mut self.screen {
            screen.fill(
                [start_x, start_y, end_x, end_y],
                matrix,
                [r, g, blue],
                opacity,
            );
            return;
        }
        let [inv_a, inv_b, inv_c, inv_d] = [d, -c, -b, a].map(|value| value / determinant);
        // Coordinates are row-major. Only visit rows touched by the transformed rectangle.
        let corners = [
            [start_x, start_y],
            [end_x, start_y],
            [start_x, end_y],
            [end_x, end_y],
        ]
        .map(|[x, y]| [a * x + c * y + tx, b * x + d * y + ty]);
        let (start, end, min_x, max_x) = if corners.iter().flatten().all(|v| v.is_finite()) {
            let bounds = |axis| {
                let points = corners.iter().map(|point| point[axis]);
                (
                    points.clone().fold(f64::INFINITY, f64::min) - 0.5,
                    points.fold(f64::NEG_INFINITY, f64::max) + 0.5,
                )
            };
            let (min_y, max_y) = bounds(1);
            let (min_x, max_x) = bounds(0);
            let start = self.coordinates.partition_point(|point| point[1] < min_y);
            let end = self.coordinates.partition_point(|point| point[1] <= max_y);
            (start, end, min_x, max_x)
        } else {
            (0, self.coordinates.len(), f64::NEG_INFINITY, f64::INFINITY)
        };
        for (&[sx, sy], pixel) in self.coordinates[start..end]
            .iter()
            .zip(&mut self.colors[start..end])
        {
            if sx < min_x || sx > max_x {
                continue;
            }
            let offset_x = sx - tx;
            let offset_y = sy - ty;
            let local_x = inv_a * offset_x + inv_b * offset_y;
            let local_y = inv_c * offset_x + inv_d * offset_y;
            if (start_x..end_x).contains(&local_x) && (start_y..end_y).contains(&local_y) {
                if opacity == 255 {
                    *pixel = [r, g, blue];
                } else {
                    blend(pixel, [r, g, blue], opacity);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_pixels_keep_output_order_after_clipped_transformed_drawing() {
        let script = Script::parse(
            r#"<canvas id="sample" width="4" height="4"></canvas><script>
            const ctx = document.getElementById('sample').getContext('2d');
            ctx.fillStyle = '#0000ff';
            ctx.fillRect(0, 0, 4, 4);
            ctx.translate(4, 0);
            ctx.scale(-1, 1);
            ctx.fillStyle = '#ff0000';
            ctx.fillRect(0, 0, 2, 4);
            ctx.resetTransform();
            ctx.globalAlpha = .5;
            ctx.fillStyle = '#00ff00';
            ctx.fillRect(0, 0, 4, 1);
            </script>"#,
            "layers.html",
        )
        .unwrap();
        let points = [[1.0, 1.0], [0.0, 1.0], [0.0, 0.0], [1.0, 1.0], [1.0, 0.0]];
        let mut effect = Lightscript::new(&script, points, Inputs::default()).unwrap();
        let mut pixels = [[0; 3]; 5];
        effect.draw(Duration::ZERO, 100, &mut pixels).unwrap();
        assert_eq!(
            pixels,
            [
                [255, 0, 0],
                [0, 0, 255],
                [0, 128, 127],
                [255, 0, 0],
                [127, 128, 0]
            ]
        );
    }

    #[test]
    fn frame_budget_tolerates_descheduling_but_caps_cpu_and_wall_time() {
        let ms = Duration::from_millis;
        assert!(!over_budget(ms(650), Some(ms(12))));
        assert!(over_budget(ms(650), Some(ms(201))));
        assert!(over_budget(ms(2000), Some(ms(12))));
        assert!(over_budget(ms(201), None));
    }
    use std::collections::BTreeMap;

    #[test]
    fn runs_inline_canvas_code_and_maps_each_point_to_the_same_frame() {
        let script = Script::parse(r#"
            <title>Test effect</title>
            <meta property="alternate" type="boolean" default="0">
            <canvas id="test" width="20" height="10"></canvas>
            <script>
                if (typeof fetch !== 'undefined' || typeof Audio !== 'undefined') throw new Error('unexpected host API');
                const ctx = document.getElementById('test').getContext('2d');
                function draw(time) {
                    ctx.fillStyle = 'blue';
                    ctx.fillRect(0, 0, 20, 10);
                    ctx.save();
                    ctx.translate(10,0);
                    ctx.scale(-1,1);
                    ctx.fillStyle = alternate && time > 0 ? 'lime' : 'red';
                    ctx.fillRect(0,0,10,10);
                    ctx.restore();
                    window.requestAnimationFrame(draw);
                }
                window.requestAnimationFrame(draw);
            </script>"#, "test.html").unwrap()
            .with_parameters(&BTreeMap::from([("alternate".to_owned(), true.into())])).unwrap();
        let mut effect =
            Lightscript::new(&script, [[0.25, 0.5], [0.75, 0.5]], Inputs::default()).unwrap();
        let mut colors = [[0; 3]; 2];
        effect.draw(Duration::ZERO, 100, &mut colors).unwrap();
        assert_eq!(colors, [[255, 0, 0], [0, 0, 255]]);
        effect
            .draw(Duration::from_millis(33), 50, &mut colors)
            .unwrap();
        assert_eq!(colors, [[0, 127, 0], [0, 0, 127]]);
    }

    #[test]
    fn reports_resources_that_depend_on_host_input() {
        let html = r#"<meta zone="screen"><canvas id="test"></canvas><script></script>"#;
        let script = Script::parse(html, "screen.html").unwrap();
        let error = Lightscript::new(&script, [[0.5, 0.5]], Inputs::default())
            .err()
            .unwrap();
        assert!(error.to_string().contains("[screen]"));
    }

    #[test]
    fn initializes_local_parameter_callbacks_once_before_the_first_frame() {
        let script = Script::parse(
            r##"<meta property="shade" type="color" default="#884422">
            <canvas id="sample"></canvas><script>
            let calls = 0;
            const ctx = document.getElementById('sample').getContext('2d');
            function onshadeChanged() { calls++; ctx.fillStyle = shade; }
            function draw() {
                if (calls !== 1) throw new Error('expected one parameter initialization');
                ctx.fillRect(0, 0, 320, 200);
                requestAnimationFrame(draw);
            }
            requestAnimationFrame(draw);
            </script>"##,
            "parameter.html",
        )
        .unwrap()
        .with_parameters(&BTreeMap::from([("shade".to_owned(), "#225588".into())]))
        .unwrap();
        let mut effect = Lightscript::new(&script, [[0.5, 0.5]], Inputs::default()).unwrap();
        let mut colors = [[0; 3]];
        for time in [Duration::ZERO, Duration::from_millis(33)] {
            effect.draw(time, 100, &mut colors).unwrap();
            assert_eq!(colors, [[0x22, 0x55, 0x88]]);
        }
    }
}
