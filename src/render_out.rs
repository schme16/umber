//! Saving what the 3D view shows as a picture or a turntable video, at any size, without the
//! interface. The app draws each frame with [`crate::renderer::ViewportRenderer::render_offscreen`]
//! and hands the pixels to a worker here, which writes the PNG, pipes the frames to ffmpeg for
//! an MP4, or encodes a GIF, so the window keeps moving while a long one is made.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SyncSender, TrySendError};
use std::sync::Arc;

use egui::{Align, Color32, Layout};

use crate::theme::{self, pal};
use crate::widgets;

/// The longest side asked for, which is also the most the viewport's own picture draws at.
pub const MAX_SIDE: u32 = 8192;
/// Past this a video's frames and the GIF's quantising cost more than anyone waits for.
pub const MAX_VIDEO_SIDE: u32 = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Image,
    Video,
}

/// What's behind the model.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Back {
    /// Nothing, so the PNG's background is transparent.
    Clear,
    Colour,
    /// The panorama the model is lit with.
    Environment,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Format {
    Mp4,
    Gif,
}

/// What goes round in a turntable.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Turn {
    /// The camera swings round a model that stays still, lights and all.
    Camera,
    /// The model turns in front of a camera and lights that stay where they are.
    Model,
}

#[derive(Clone, Debug)]
pub struct Settings {
    pub image_size: [u32; 2],
    pub video_size: [u32; 2],
    pub image_back: Back,
    pub video_back: Back,
    pub colour: Color32,
    pub seconds: f32,
    pub format: Format,
    pub turn: Turn,
    pub mp4_fps: u32,
    pub gif_fps: u32,
}

impl Default for Settings {
    fn default() -> Self {
        let size = std::env::var("UMBER_RENDER_SIZE").ok().and_then(|s| {
            let (w, h) = s.split_once(['x', 'X'])?;
            Some([w.trim().parse::<u32>().ok()?.clamp(16, MAX_SIDE), h.trim().parse::<u32>().ok()?.clamp(16, MAX_SIDE)])
        });
        Self {
            image_size: size.unwrap_or([1920, 1080]),
            video_size: size.map_or([1280, 720], |s| [s[0].min(MAX_VIDEO_SIDE), s[1].min(MAX_VIDEO_SIDE)]),
            image_back: Back::Clear,
            video_back: Back::Colour,
            colour: Color32::from_rgb(0x2b, 0x2a, 0x29),
            seconds: 6.0,
            format: Format::Mp4,
            turn: Turn::Camera,
            mp4_fps: 30,
            gif_fps: 20,
        }
    }
}

impl Settings {
    pub fn size(&self, kind: Kind) -> [u32; 2] {
        match kind {
            Kind::Image => self.image_size,
            Kind::Video => self.video_size,
        }
    }

    pub fn back(&self, kind: Kind) -> Back {
        match kind {
            Kind::Image => self.image_back,
            Kind::Video => self.video_back,
        }
    }

    pub fn fps(&self) -> u32 {
        match self.format {
            Format::Mp4 => self.mp4_fps,
            Format::Gif => self.gif_fps,
        }
    }

    pub fn frames(&self) -> u32 {
        ((self.seconds * self.fps() as f32).round() as u32).max(2)
    }
}

/// What the panel needs to know about the app each frame.
pub struct Context {
    pub has_model: bool,
    pub has_environment: bool,
    /// The 3D view's size in pixels, for "Match view".
    pub view_px: [u32; 2],
    /// The most the graphics card draws on one side.
    pub device_max: u32,
}

/// What the person asked for, once they press save.
pub struct Request {
    pub kind: Kind,
    pub settings: Settings,
}

/// A render being made: the app draws a frame at a time and sends it on.
pub struct Job {
    pub kind: Kind,
    pub settings: Settings,
    /// The size drawn (even, for H.264) and how many frames there are.
    pub size: [u32; 2],
    pub frames: u32,
    pub frame: u32,
    pub path: PathBuf,
    tx: Option<SyncSender<Vec<u8>>>,
    pending: Option<Vec<u8>>,
    result: Receiver<Result<(), String>>,
    cancel: Arc<AtomicBool>,
}

pub enum Outcome {
    Running,
    Done(PathBuf, [u32; 2]),
    Failed(String),
    Cancelled,
}

impl Job {
    pub fn start(kind: Kind, settings: Settings, path: PathBuf, max_side: u32) -> Job {
        let mut size = settings.size(kind);
        size = [size[0].clamp(2, max_side), size[1].clamp(2, max_side)];
        // H.264 in yuv420p needs even sides; a GIF doesn't mind, but the same frames are fine.
        if kind == Kind::Video {
            size = [size[0] & !1, size[1] & !1];
        }
        let frames = if kind == Kind::Image { 1 } else { settings.frames() };
        let (tx, rx) = mpsc::sync_channel::<Vec<u8>>(3);
        let (done, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let work = Work {
            kind,
            format: settings.format,
            fps: settings.fps(),
            size,
            frames,
            clear: kind == Kind::Image && settings.image_back == Back::Clear,
            path: path.clone(),
            cancel: cancel.clone(),
        };
        let spawned = std::thread::Builder::new().name("render output".into()).spawn(move || {
            let outcome = work.run(rx);
            let _ = done.send(outcome);
        });
        let tx = match spawned {
            Ok(_) => Some(tx),
            Err(_) => None,
        };
        Job { kind, settings, size, frames, frame: 0, path, tx, pending: None, result, cancel }
    }

    /// Hand a drawn frame to the worker; if its queue is full it waits here until
    /// [`Self::flush`] finds room.
    pub fn send(&mut self, pixels: Vec<u8>) {
        self.frame += 1;
        self.pending = Some(pixels);
        self.flush();
    }

    /// Pass on a frame that was waiting for room. Once the last has gone the channel closes,
    /// which tells the worker to finish up.
    pub fn flush(&mut self) {
        if let (Some(tx), Some(pixels)) = (&self.tx, self.pending.take()) {
            match tx.try_send(pixels) {
                Ok(()) => {}
                Err(TrySendError::Full(p)) => self.pending = Some(p),
                // The worker gave up (its error comes through `poll`): no point drawing more.
                Err(TrySendError::Disconnected(_)) => self.frame = self.frames,
            }
        }
        if self.frame >= self.frames && self.pending.is_none() {
            self.tx = None;
        }
    }

    /// Whether to draw the next frame now: there is one to draw, and the worker has room.
    pub fn wants_frame(&self) -> bool {
        self.tx.is_some() && self.pending.is_none() && self.frame < self.frames
    }

    pub fn cancel(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
        self.tx = None;
        self.pending = None;
        self.frame = self.frames;
    }

    pub fn poll(&self) -> Outcome {
        match self.result.try_recv() {
            Ok(Ok(())) if self.cancel.load(Ordering::Relaxed) => Outcome::Cancelled,
            Ok(Ok(())) => Outcome::Done(self.path.clone(), self.size),
            Ok(Err(e)) if self.cancel.load(Ordering::Relaxed) => {
                log::info!("render cancelled: {e}");
                Outcome::Cancelled
            }
            Ok(Err(e)) => Outcome::Failed(e),
            Err(mpsc::TryRecvError::Empty) => Outcome::Running,
            Err(mpsc::TryRecvError::Disconnected) => Outcome::Failed("The render stopped unexpectedly".into()),
        }
    }
}

/// The angle of frame `frame` of `frames` round one whole turn: the last frame stops short of
/// the first, so the loop doesn't hold still for a beat where it joins.
pub fn angle(frame: u32, frames: u32) -> f32 {
    std::f32::consts::TAU * frame as f32 / frames.max(1) as f32
}

/// The worker's side: what it's making and where it goes.
struct Work {
    kind: Kind,
    format: Format,
    fps: u32,
    size: [u32; 2],
    frames: u32,
    /// The first frame's pixels are premultiplied, with transparency to undo.
    clear: bool,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
}

impl Work {
    fn run(self, rx: Receiver<Vec<u8>>) -> Result<(), String> {
        let outcome = match (self.kind, self.format) {
            (Kind::Image, _) => self.png(rx),
            (Kind::Video, Format::Mp4) => self.mp4(rx),
            (Kind::Video, Format::Gif) => self.gif(rx),
        };
        if outcome.is_err() || self.cancel.load(Ordering::Relaxed) {
            let _ = std::fs::remove_file(&self.path);
        }
        outcome
    }

    fn png(&self, rx: Receiver<Vec<u8>>) -> Result<(), String> {
        let mut pixels = rx.recv().map_err(|_| "The picture never arrived".to_owned())?;
        let [w, h] = self.size;
        if self.clear {
            unpremultiply(&mut pixels);
            image::save_buffer(&self.path, &pixels, w, h, image::ExtendedColorType::Rgba8)
        } else {
            let rgb: Vec<u8> = pixels.chunks_exact(4).flat_map(|p| [p[0], p[1], p[2]]).collect();
            image::save_buffer(&self.path, &rgb, w, h, image::ExtendedColorType::Rgb8)
        }
        .map_err(|e| format!("Couldn't write {}: {e}", file_name(&self.path)))
    }

    fn mp4(&self, rx: Receiver<Vec<u8>>) -> Result<(), String> {
        let [w, h] = self.size;
        let mut child = Command::new("ffmpeg")
            .args(["-hide_banner", "-loglevel", "error", "-y", "-f", "rawvideo", "-pix_fmt", "rgba", "-video_size"])
            .arg(format!("{w}x{h}"))
            .arg("-framerate")
            .arg(self.fps.to_string())
            .args(["-i", "-", "-an", "-c:v", "libx264", "-preset", "medium", "-crf", "17"])
            // Plain 709 video, which is what players take an untagged HD picture for.
            .args(["-vf", "scale=out_color_matrix=bt709:out_range=tv,format=yuv420p"])
            .args(["-colorspace", "bt709", "-color_primaries", "bt709", "-color_trc", "bt709", "-color_range", "tv"])
            .args(["-movflags", "+faststart"])
            .arg(&self.path)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("Couldn't start ffmpeg: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("ffmpeg has no input")?;
        let mut broken = false;
        let mut written = 0;
        while written < self.frames {
            if self.cancel.load(Ordering::Relaxed) {
                break;
            }
            let Ok(frame) = rx.recv() else { break };
            if stdin.write_all(&frame).is_err() {
                broken = true;
                break;
            }
            written += 1;
        }
        drop(stdin);
        if self.cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
        }
        let out = child.wait_with_output().map_err(|e| format!("ffmpeg stopped: {e}"))?;
        if self.cancel.load(Ordering::Relaxed) {
            return Ok(());
        }
        if broken || !out.status.success() {
            let said = String::from_utf8_lossy(&out.stderr);
            let said = said.lines().rev().find(|l| !l.trim().is_empty()).unwrap_or("it gave no reason");
            return Err(format!("ffmpeg couldn't write the video: {said}"));
        }
        if written < self.frames {
            return Err("The video stopped before its last frame".into());
        }
        Ok(())
    }

    fn gif(&self, rx: Receiver<Vec<u8>>) -> Result<(), String> {
        use image::codecs::gif::{GifEncoder, Repeat};
        let [w, h] = self.size;
        let file = std::fs::File::create(&self.path).map_err(|e| format!("Couldn't write {}: {e}", file_name(&self.path)))?;
        // Speed 1 to 30: the quantiser looks at fewer pixels the higher it goes. 12 keeps the
        // colours of a painted model and still gets through 150 frames in a few seconds.
        let mut encoder = GifEncoder::new_with_speed(std::io::BufWriter::new(file), 12);
        encoder.set_repeat(Repeat::Infinite).map_err(|e| e.to_string())?;
        let delay = image::Delay::from_numer_denom_ms(1000, self.fps.max(1));
        let mut written = 0;
        while written < self.frames {
            if self.cancel.load(Ordering::Relaxed) {
                return Ok(());
            }
            let Ok(frame) = rx.recv() else { break };
            let Some(img) = image::RgbaImage::from_raw(w, h, frame) else { return Err("A frame came out the wrong size".into()) };
            encoder.encode_frame(image::Frame::from_parts(img, 0, 0, delay)).map_err(|e| format!("Couldn't write the GIF: {e}"))?;
            written += 1;
        }
        if written < self.frames { Err("The GIF stopped before its last frame".into()) } else { Ok(()) }
    }
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Premultiplied sRGB bytes (colour scaled by coverage in linear light, as the viewport's
/// picture is blended) back to straight alpha, which is what a PNG holds.
pub fn unpremultiply(rgba: &mut [u8]) {
    let mut lin = [0f32; 256];
    for (i, l) in lin.iter_mut().enumerate() {
        *l = crate::texset::srgb8_to_linear(i as u8);
    }
    for px in rgba.chunks_exact_mut(4) {
        match px[3] {
            255 => {}
            0 => px[..3].fill(0),
            a => {
                let a = a as f32 / 255.0;
                for c in &mut px[..3] {
                    *c = crate::texset::linear_to_srgb8((lin[*c as usize] / a).min(1.0));
                }
            }
        }
    }
}

/// Whether ffmpeg is on the PATH and can write H.264.
fn ffmpeg_can_write_mp4() -> bool {
    let Ok(out) = Command::new("ffmpeg").args(["-hide_banner", "-encoders"]).stdin(Stdio::null()).stderr(Stdio::null()).output() else {
        return false;
    };
    out.status.success() && String::from_utf8_lossy(&out.stdout).contains("libx264")
}

/// The dialog's state.
pub struct Panel {
    /// Which of the two is showing, while the dialog is open.
    pub open: Option<Kind>,
    pub settings: Settings,
    /// Whether MP4 can be made, looked up the first time the dialog opens.
    mp4: Option<bool>,
    pub job: Option<Job>,
    /// Where the last one went, to start there next time.
    pub dir: Option<PathBuf>,
}

impl Default for Panel {
    fn default() -> Self {
        Self { open: None, settings: Settings::default(), mp4: None, job: None, dir: None }
    }
}

impl Panel {
    pub fn show(&mut self, kind: Kind) {
        if self.job.is_some() {
            return;
        }
        let mp4 = *self.mp4.get_or_insert_with(ffmpeg_can_write_mp4);
        // Without ffmpeg the GIF is the one that works, so it's what's picked.
        if !mp4 {
            self.settings.format = Format::Gif;
        }
        self.open = Some(kind);
    }

    pub fn mp4_available(&self) -> bool {
        self.mp4.unwrap_or(false)
    }

    /// The dialog, or the progress that replaces it while a render is made. Returns what to
    /// save once the button is pressed.
    pub fn ui(&mut self, ctx: &egui::Context, app: &Context) -> Option<Request> {
        let kind = self.open?;
        let mut request = None;
        let mut close = false;
        let mut stop = false;
        let mp4 = self.mp4_available();
        let working = self.job.as_ref().map(|j| (j.frame, j.frames, j.kind));
        // From the top, so the dialog doesn't jump about as the choices under it change length.
        let id = egui::Id::unique("render-out");
        let area = egui::Modal::default_area(id).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 48.0));
        let modal = egui::Modal::new(id).area(area).frame(theme::panel_frame().inner_margin(egui::Margin::same(24))).show(ctx, |ui| {
            ui.set_width(430.0);
            if let Some((frame, frames, kind)) = working {
                let what = if kind == Kind::Image { "the picture" } else { "the video" };
                ui.label(egui::RichText::new("Rendering…").font(theme::semibold(17.0)));
                ui.add_space(8.0);
                if frames > 1 {
                    ui.add(egui::ProgressBar::new(frame as f32 / frames as f32).text(format!("Frame {} of {frames}", frame.min(frames))));
                } else {
                    ui.add(egui::ProgressBar::new(0.0).animate(true));
                }
                ui.add_space(6.0);
                ui.label(egui::RichText::new(format!("Drawing {what} away from the window, so what's on screen doesn't change.")).color(pal().text_2));
                ui.add_space(16.0);
                ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::button(ui, "Stop", false, 36.0).clicked() {
                        stop = true;
                    }
                }));
                return;
            }

            ui.label(egui::RichText::new("Save a render").font(theme::semibold(17.0)));
            ui.add_space(4.0);
            ui.label(egui::RichText::new("The 3D view as it's lit now, from where you're looking, without the panels.").color(pal().text_2));
            ui.add_space(12.0);
            let mut which = kind;
            widgets::segmented_fill(ui, &mut which, &[(Kind::Image, "Image"), (Kind::Video, "Turntable video")], 32.0);
            self.open = Some(which);
            let kind = which;
            ui.add_space(14.0);

            let s = &mut self.settings;
            egui::ScrollArea::vertical().max_height((ctx.content_rect().height() - 260.0).max(240.0)).auto_shrink([false, true]).show(ui, |ui| {
            let max_side = if kind == Kind::Video { MAX_VIDEO_SIDE } else { MAX_SIDE }.min(app.device_max);

            // Size.
            widgets::caps_label(ui, "Size");
            let size = if kind == Kind::Image { &mut s.image_size } else { &mut s.video_size };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.add(egui::DragValue::new(&mut size[0]).range(16..=max_side).speed(8.0).suffix(" px")).on_hover_text("Width");
                ui.label(egui::RichText::new("×").color(pal().text_3));
                ui.add(egui::DragValue::new(&mut size[1]).range(16..=max_side).speed(8.0).suffix(" px")).on_hover_text("Height");
            });
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let presets: &[(&str, [u32; 2])] = &[("720p", [1280, 720]), ("1080p", [1920, 1080]), ("4K", [3840, 2160]), ("Square", [1080, 1080]), ("Portrait", [1080, 1350])];
                for (name, wh) in presets {
                    if widgets::button(ui, name, false, 28.0).clicked() {
                        *size = [wh[0].min(max_side), wh[1].min(max_side)];
                    }
                }
                if widgets::button(ui, "Match the view", false, 28.0).on_hover_text("The size the 3D view is on screen right now").clicked() {
                    *size = [app.view_px[0].clamp(16, max_side), app.view_px[1].clamp(16, max_side)];
                }
            });
            let big = size[0] as u64 * size[1] as u64 > 16_000_000;
            if big {
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Pictures this big take a lot of video memory, and a moment to draw.").size(12.0).color(pal().text_3));
            }
            if kind == Kind::Video && (size[0] % 2 == 1 || size[1] % 2 == 1) {
                ui.add_space(4.0);
                ui.label(egui::RichText::new("Video sizes round down to even numbers.").size(12.0).color(pal().text_3));
            }
            ui.add_space(12.0);

            // Behind the model.
            widgets::caps_label(ui, "Behind the model");
            let back = if kind == Kind::Image { &mut s.image_back } else { &mut s.video_back };
            let options: &[(Back, &str)] = if kind == Kind::Image {
                &[(Back::Clear, "Transparent"), (Back::Colour, "Flat colour"), (Back::Environment, "Environment")]
            } else {
                &[(Back::Colour, "Flat colour"), (Back::Environment, "Environment")]
            };
            ui.horizontal(|ui| {
                widgets::segmented(ui, back, options, 32.0);
                if *back == Back::Colour {
                    widgets::colour_button(ui, &mut s.colour);
                }
            });
            if *back == Back::Environment && !app.has_environment {
                ui.add_space(4.0);
                ui.label(egui::RichText::new("No environment is lighting the model, so this is the view's own flat colour. Load one under Lighting.").size(12.0).color(pal().text_3));
            }
            if *back == Back::Clear {
                ui.add_space(4.0);
                ui.label(egui::RichText::new("The PNG keeps its transparency, and the floor shadow fades out as a soft dark pool.").size(12.0).color(pal().text_3));
            }

            if kind == Kind::Video {
                ui.add_space(12.0);
                widgets::caps_label(ui, "Video");
                ui.horizontal(|ui| {
                    let formats: &[(Format, &str)] = &[(Format::Mp4, "MP4"), (Format::Gif, "GIF")];
                    widgets::segmented(ui, &mut s.format, formats, 32.0);
                    widgets::segmented(ui, &mut s.turn, &[(Turn::Camera, "Camera goes round"), (Turn::Model, "Model turns")], 32.0);
                });
                ui.add_space(2.0);
                ui.label(
                    egui::RichText::new(match s.turn {
                        Turn::Camera => "The camera swings round the model, and the lights stay where they are in the scene.",
                        Turn::Model => "The model turns in front of the camera, and the lights stay where they are on screen.",
                    })
                    .size(12.0)
                    .color(pal().text_3),
                );
                if s.format == Format::Mp4 && !mp4 {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("MP4 needs ffmpeg, and it isn't installed here. Install it, then reopen this, or save a GIF.").size(12.0).color(pal().text_2));
                }
                ui.add_space(8.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Length").color(pal().text_2));
                    ui.add(egui::DragValue::new(&mut s.seconds).range(1.0..=30.0).speed(0.1).max_decimals(1).suffix(" s")).on_hover_text("How long one full turn takes");
                    ui.add_space(10.0);
                    ui.label(egui::RichText::new("Frames a second").color(pal().text_2));
                    match s.format {
                        Format::Mp4 => widgets::segmented(ui, &mut s.mp4_fps, &[(24, "24"), (30, "30"), (60, "60")], 28.0),
                        Format::Gif => widgets::segmented(ui, &mut s.gif_fps, &[(12, "12"), (20, "20"), (25, "25")], 28.0),
                    };
                });
                if s.format == Format::Gif {
                    ui.add_space(4.0);
                    ui.label(egui::RichText::new("A GIF holds 256 colours a frame, so shading bands a little; 640 px or less stays small.").size(12.0).color(pal().text_3));
                }
                ui.add_space(2.0);
                ui.label(egui::RichText::new(format!("{} frames, one full turn that joins up with itself when it loops.", s.frames())).size(12.0).color(pal().text_3));
            }

            });
            ui.add_space(18.0);
            let can = app.has_model && !(kind == Kind::Video && s.format == Format::Mp4 && !mp4);
            ui.horizontal(|ui| ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                let label = if kind == Kind::Image { "Save image…" } else { "Save video…" };
                if ui.add_enabled_ui(can, |ui| widgets::button(ui, label, true, 36.0)).inner.clicked() {
                    request = Some(Request { kind, settings: s.clone() });
                }
                if widgets::button(ui, "Cancel", false, 36.0).clicked() {
                    close = true;
                }
            }));
        });
        if modal.should_close() && working.is_none() {
            close = true;
        }
        if stop && let Some(job) = &mut self.job {
            job.cancel();
        }
        if close {
            self.open = None;
        }
        request
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turn_stops_short_of_the_start() {
        assert_eq!(angle(0, 100), 0.0);
        assert!(angle(99, 100) < std::f32::consts::TAU);
    }

    #[test]
    fn straight_alpha_comes_back_from_premultiplied() {
        // Half covered white, in linear light, is about 188 in sRGB.
        let half = crate::texset::linear_to_srgb8(0.5);
        let mut px = [half, half, half, 128, 10, 20, 30, 0, 1, 2, 3, 255];
        unpremultiply(&mut px);
        assert!(px[0] >= 250, "{}", px[0]);
        assert_eq!(&px[4..8], &[0, 0, 0, 0]);
        assert_eq!(&px[8..], &[1, 2, 3, 255]);
    }

    #[test]
    fn frames_are_length_times_rate() {
        let s = Settings { seconds: 6.0, mp4_fps: 30, ..Settings::default() };
        assert_eq!(s.frames(), 180);
    }
}
