//! The Browse tab of the Materials shelf and the free-HDRI picker: free CC0 materials and
//! environments from Poly Haven and ambientCG, as thumbnails to search, pick and download at
//! a size you choose. All the waiting (lists, thumbnails, downloads) happens on workers that
//! report back over a channel, so the interface never stops for the network. The files and
//! what's kept with them are in [`crate::cc0`].

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::{mpsc, Arc, Mutex};

use egui::{Align, Align2, CornerRadius, Layout, Margin, Order, Rect, Sense, Stroke, Vec2};

use crate::cc0::{self, Asset, Kind, Page, Progress, Site, Size};
use crate::library::Saved;
use crate::theme::{self, pal};
use crate::widgets;

/// How long after the last key a search waits before asking the site, so typing a word asks once.
const TYPING_PAUSE: f64 = 0.35;

/// What a search box offers as one tap, for each kind: words that both sites find things for.
const MATERIAL_WORDS: [&str; 10] = ["Wood", "Metal", "Stone", "Brick", "Fabric", "Ground", "Concrete", "Leather", "Rust", "Plaster"];
const HDRI_WORDS: [&str; 8] = ["Outdoor", "Indoor", "Studio", "Sunset", "Night", "Overcast", "Clear sky", "Forest"];

/// What the browser asks the app to do.
pub enum Action {
    /// Back to the shelf.
    Shelf,
    /// Close the HDRI picker.
    Close,
    /// Close the free materials, back to painting.
    Leave,
    /// Paint with the shelf material of this name.
    Paint(String),
}

/// What finished, for the app to put away.
pub enum Event {
    /// A material's maps are downloaded: add them to your materials.
    Material { asset: Asset, colour: std::path::PathBuf, maps: Vec<std::path::PathBuf> },
    /// An HDRI is downloaded: light the model with it.
    Hdri { asset: Asset, path: std::path::PathBuf },
    /// Something went wrong, in words for a toast.
    Failed(String),
}

enum Msg {
    Page { kind: Kind, generation: u64, append: bool, result: Result<Page, String> },
    Sizes { site: Site, id: String, result: Result<Vec<Size>, String> },
    Thumb { url: String, image: Option<egui::ColorImage> },
    Done { asset: Asset, result: Result<cc0::Got, String> },
}

enum Sizes {
    Loading,
    Ready(Vec<Size>),
    Failed(String),
}

/// One of the two lists (materials, HDRIs) with its search, and the asset picked in it.
struct Pane {
    site: Site,
    search: String,
    /// What the list on show was asked for.
    asked: Option<(Site, String)>,
    typed: f64,
    assets: Vec<Asset>,
    total: usize,
    loading: bool,
    error: Option<String>,
    generation: u64,
    picked: Option<Asset>,
    sizes: Sizes,
}

impl Pane {
    fn new(site: Site) -> Self {
        Pane { site, search: String::new(), asked: None, typed: 0.0, assets: Vec::new(), total: 0, loading: false, error: None, generation: 0, picked: None, sizes: Sizes::Loading }
    }
}

pub struct Browser {
    /// The Browse tab is showing on the Materials shelf.
    pub materials_open: bool,
    /// The HDRI picker is open.
    pub hdri_open: bool,
    ctx: egui::Context,
    prefs: cc0::Prefs,
    /// Materials, then HDRIs.
    panes: [Pane; 2],
    tx: mpsc::Sender<Msg>,
    rx: mpsc::Receiver<Msg>,
    thumbs: HashMap<String, Option<egui::TextureHandle>>,
    asked: HashSet<String>,
    thumb_tx: Option<mpsc::Sender<String>>,
    /// The download going now, and how far it's got.
    job: Option<(Asset, String, Arc<Progress>)>,
    /// Ones with something downloaded already, as "polyhaven:id", for the tick on their tile.
    have: HashSet<String>,
}

fn index(kind: Kind) -> usize {
    match kind {
        Kind::Material => 0,
        Kind::Hdri => 1,
    }
}

fn site_named(name: Option<&str>) -> Site {
    Site::ALL.into_iter().find(|s| Some(s.name()) == name).unwrap_or(Site::PolyHaven)
}

fn key(a: &Asset) -> String {
    format!("{}:{}", a.site.name(), a.id)
}

/// A sentence's first letter in capitals, for an error that began as a clause.
fn sentence(text: &str) -> String {
    let mut c = text.chars();
    c.next().map_or_else(String::new, |f| f.to_uppercase().chain(c).collect())
}

impl Browser {
    pub fn new(ctx: egui::Context) -> Self {
        let prefs = cc0::prefs();
        let (tx, rx) = mpsc::channel();
        let panes = [Pane::new(site_named(prefs.material_site.as_deref())), Pane::new(site_named(prefs.hdri_site.as_deref()))];
        Browser { materials_open: false, hdri_open: false, ctx, prefs, panes, tx, rx, thumbs: HashMap::new(), asked: HashSet::new(), thumb_tx: None, job: None, have: HashSet::new() }
    }

    /// Take in what the workers have finished; what the app should do about it comes back.
    pub fn poll(&mut self) -> Vec<Event> {
        let mut events = Vec::new();
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Page { kind, generation, append, result } => {
                    let pane = &mut self.panes[index(kind)];
                    if generation != pane.generation {
                        continue;
                    }
                    pane.loading = false;
                    match result {
                        Ok(page) => {
                            pane.error = None;
                            pane.total = page.total;
                            if append {
                                pane.assets.extend(page.assets);
                            } else {
                                pane.assets = page.assets;
                            }
                            for a in &pane.assets {
                                if !cc0::downloaded(a).is_empty() {
                                    self.have.insert(key(a));
                                }
                            }
                        }
                        Err(e) => pane.error = Some(e),
                    }
                }
                Msg::Sizes { site, id, result } => {
                    for pane in &mut self.panes {
                        if pane.picked.as_ref().is_some_and(|a| a.site == site && a.id == id) {
                            pane.sizes = match &result {
                                Ok(sizes) => Sizes::Ready(sizes.clone()),
                                Err(e) => Sizes::Failed(e.clone()),
                            };
                        }
                    }
                }
                Msg::Thumb { url, image } => {
                    let tex = image.map(|img| self.ctx.load_texture("free thumb", img, egui::TextureOptions::LINEAR));
                    self.thumbs.insert(url, tex);
                }
                Msg::Done { asset, result } => {
                    self.job = None;
                    events.push(match result {
                        Ok(cc0::Got::Maps { colour, maps }) => {
                            self.have.insert(key(&asset));
                            Event::Material { asset, colour, maps }
                        }
                        Ok(cc0::Got::Hdri(path)) => {
                            self.have.insert(key(&asset));
                            Event::Hdri { asset, path }
                        }
                        Err(e) if e == "stopped" => continue,
                        Err(e) => Event::Failed(format!("Couldn't get {}: {}.", asset.name, e)),
                    });
                }
            }
        }
        if self.job.is_some() {
            self.ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        events
    }

    fn request_page(&mut self, kind: Kind, append: bool) {
        let pane = &mut self.panes[index(kind)];
        pane.generation += 1;
        pane.loading = true;
        let (site, query) = (pane.site, pane.search.trim().to_owned());
        let offset = if append { pane.assets.len() } else { 0 };
        if !append {
            // Another site's results would only mislead while this one's come.
            if pane.asked.as_ref().is_some_and(|(s, _)| *s != site) {
                pane.assets.clear();
                pane.total = 0;
            }
            pane.asked = Some((site, query.clone()));
        }
        let (tx, ctx, generation) = (self.tx.clone(), self.ctx.clone(), pane.generation);
        std::thread::spawn(move || {
            let result = cc0::list(site, kind, &query, offset).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Page { kind, generation, append, result });
            ctx.request_repaint();
        });
    }

    fn pick(&mut self, kind: Kind, asset: Asset) {
        let pane = &mut self.panes[index(kind)];
        pane.sizes = Sizes::Loading;
        pane.picked = Some(asset.clone());
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let result = cc0::sizes(&asset).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Sizes { site: asset.site, id: asset.id, result });
            ctx.request_repaint();
        });
    }

    fn start_download(&mut self, asset: Asset, size: String) {
        if self.job.is_some() {
            return;
        }
        let progress = Arc::new(Progress::default());
        self.job = Some((asset.clone(), size.clone(), progress.clone()));
        let (tx, ctx) = (self.tx.clone(), self.ctx.clone());
        std::thread::spawn(move || {
            let result = cc0::download(&asset, &size, &progress).map_err(|e| format!("{e:#}"));
            let _ = tx.send(Msg::Done { asset, result });
            ctx.request_repaint();
        });
    }

    /// The thumbnail at `url`, once a worker has fetched and drawn it (asked for the first time here).
    fn thumb(&mut self, url: &str) -> Option<egui::TextureId> {
        if let Some(t) = self.thumbs.get(url) {
            return t.as_ref().map(|t| t.id());
        }
        if url.is_empty() || !self.asked.insert(url.to_owned()) {
            return None;
        }
        if self.thumb_tx.is_none() {
            let (send, recv) = mpsc::channel::<String>();
            let recv = Arc::new(Mutex::new(recv));
            // Four at a time: quick to fill a screen, gentle on the sites.
            for _ in 0..4 {
                let (recv, tx, ctx) = (recv.clone(), self.tx.clone(), self.ctx.clone());
                std::thread::spawn(move || {
                    loop {
                        let next = recv.lock().ok().and_then(|r| r.recv().ok());
                        let Some(url) = next else { break };
                        let image = cc0::thumbnail(&url).ok().and_then(|p| std::fs::read(p).ok()).and_then(|b| image::load_from_memory(&b).ok()).map(|img| {
                            let img = img.to_rgba8();
                            egui::ColorImage::from_rgba_unmultiplied([img.width() as usize, img.height() as usize], img.as_raw())
                        });
                        let _ = tx.send(Msg::Thumb { url, image });
                        ctx.request_repaint();
                    }
                });
            }
            self.thumb_tx = Some(send);
        }
        if let Some(send) = &self.thumb_tx {
            let _ = send.send(url.to_owned());
        }
        None
    }

    /// The Browse tab on the Materials workspace, in the place the shelf takes.
    pub fn show_materials(&mut self, ctx: &egui::Context, vp: Rect, mine: &[Saved]) -> Option<Action> {
        let width = (vp.width() - 92.0 - 352.0 - 32.0).clamp(320.0, 760.0);
        let mut action = None;
        egui::Area::new(egui::Id::unique("free materials")).order(Order::Foreground).fixed_pos(vp.min + egui::vec2(92.0, 16.0)).show(ctx, |ui| {
            theme::panel_frame().inner_margin(Margin::same(16)).show(ui, |ui| {
                ui.set_width(width);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("Materials").font(theme::semibold(15.0)));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        if widgets::icon_button(ui, crate::icons::X, false, 32.0, "Close, back to painting (Esc)").clicked() {
                            action = Some(Action::Leave);
                        }
                        // The same two tabs as on the shelf, this one lit.
                        let mut tab = 1;
                        if widgets::segmented(ui, &mut tab, &[(0, "Shelf"), (1, "Browse")], 28.0) && tab == 0 {
                            action = Some(Action::Shelf);
                        }
                    });
                });
                ui.label(egui::RichText::new("Free materials from Poly Haven and ambientCG. They're CC0, so use them for anything. Each one goes on your shelf with its credit.").color(pal().text_2));
                ui.add_space(8.0);
                if let Some(a) = self.panel(ui, ctx, Kind::Material, width, vp.height(), mine) {
                    action = Some(a);
                }
            });
        });
        action
    }

    /// The free-HDRI picker, a dialog over the viewport: Esc or a tap outside it closes it.
    pub fn show_hdris(&mut self, ctx: &egui::Context, vp: Rect) -> Option<Action> {
        let width = (vp.width() - 32.0).clamp(300.0, 640.0);
        let mut action = None;
        let id = egui::Id::unique("free hdris");
        // A card that comes up while it's open (a tip, once the palette closes) would land on
        // top of it, so it's kept above them.
        ctx.move_to_top(egui::LayerId::new(Order::Foreground, id));
        // Pinned to the top, so it doesn't jump about as the details under the list come and go.
        let area = egui::Modal::default_area(id).anchor(Align2::CENTER_TOP, egui::vec2(0.0, vp.min.y + 12.0));
        let modal = egui::Modal::new(id).area(area).frame(theme::panel_frame().inner_margin(Margin::same(16))).show(ctx, |ui| {
            ui.set_width(width);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("Free environments").font(theme::semibold(15.0)));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if widgets::icon_button(ui, crate::icons::X, false, 28.0, "Close").clicked() {
                        action = Some(Action::Close);
                    }
                });
            });
            ui.label(egui::RichText::new("HDR panoramas from Poly Haven and ambientCG, CC0 so free for anything. The one you pick lights the model.").color(pal().text_2));
            ui.add_space(8.0);
            if let Some(a) = self.panel(ui, ctx, Kind::Hdri, width, vp.height() - 24.0, &[]) {
                action = Some(a);
            }
        });
        if modal.should_close() && action.is_none() {
            action = Some(Action::Close);
        }
        action
    }

    /// Search, the list of thumbnails, and the one picked with the sizes it comes in.
    fn panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context, kind: Kind, width: f32, height: f32, mine: &[Saved]) -> Option<Action> {
        let i = index(kind);
        let now = ctx.input(|s| s.time);
        let (noun, words): (&str, &[&str]) = match kind {
            Kind::Material => ("materials", &MATERIAL_WORDS),
            Kind::Hdri => ("environments", &HDRI_WORDS),
        };
        let mut action = None;
        // The first look, and a changed site or search once typing has paused.
        let wanted = (self.panes[i].site, self.panes[i].search.trim().to_owned());
        if self.panes[i].asked.as_ref() != Some(&wanted) {
            // The first look and a new site don't wait; typing does, until it pauses.
            let first = self.panes[i].asked.as_ref().is_none_or(|(s, _)| *s != wanted.0);
            if first || now - self.panes[i].typed >= TYPING_PAUSE {
                self.request_page(kind, false);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let pane = &mut self.panes[i];
            let edit = ui.add(egui::TextEdit::singleline(&mut pane.search).hint_text(format!("Search {noun}")).desired_width(180.0).min_size(egui::vec2(0.0, 28.0)));
            if edit.changed() {
                pane.typed = now;
            }
            let mut site = pane.site;
            let options: Vec<(Site, &str)> = Site::ALL.iter().map(|s| (*s, s.name())).collect();
            if widgets::segmented(ui, &mut site, &options, 28.0) {
                pane.site = site;
                pane.picked = None;
                match kind {
                    Kind::Material => self.prefs.material_site = Some(site.name().to_owned()),
                    Kind::Hdri => self.prefs.hdri_site = Some(site.name().to_owned()),
                }
                cc0::save_prefs(&self.prefs);
            }
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for word in words {
                let pane = &mut self.panes[i];
                let mut on = pane.search.trim().eq_ignore_ascii_case(word);
                if widgets::chip(ui, word, &mut on).clicked() {
                    pane.search = if on { (*word).to_owned() } else { String::new() };
                    // A tap isn't typing: no pause to wait out.
                    pane.typed = 0.0;
                }
            }
        });
        ui.add_space(8.0);
        // The list.
        let cols = ((width + 10.0) / 98.0).floor().max(3.0) as usize;
        let side = ((width - 10.0 * (cols as f32 - 1.0)) / cols as f32).floor();
        let mut picked = None;
        let mut more = false;
        let (assets, total, loading, error) = {
            let p = &self.panes[i];
            (p.assets.clone(), p.total, p.loading, p.error.clone())
        };
        let mine_credits: Vec<&str> = mine.iter().filter_map(|m| m.credit.as_deref()).collect();
        egui::ScrollArea::vertical().id_salt(("free list", i)).max_height((height - 430.0).max(180.0)).auto_shrink([false, true]).show(ui, |ui| {
            let site = self.panes[i].site;
            if let Some(e) = &error {
                let note = format!("{}. Check your connection; what you've already downloaded still works.", sentence(e));
                ui.label(egui::RichText::new(note).color(pal().text_2));
                ui.add_space(6.0);
            }
            if assets.is_empty() {
                if loading {
                    ui.label(egui::RichText::new(format!("Fetching the list from {}…", site.host())).color(pal().text_3));
                } else if error.is_none() {
                    ui.label(egui::RichText::new(format!("Nothing at {} matches that.", site.name())).color(pal().text_3));
                }
                return;
            }
            let shown = if total > assets.len() { format!("{total} found, {} shown", assets.len()) } else { format!("{total} found") };
            ui.label(egui::RichText::new(shown).color(pal().text_3));
            ui.add_space(4.0);
            for row in assets.chunks(cols) {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 10.0;
                    for a in row {
                        ui.vertical(|ui| {
                            ui.set_width(side);
                            ui.spacing_mut().item_spacing.y = 3.0;
                            let (rect, resp) = ui.allocate_exact_size(Vec2::splat(side), Sense::click());
                            ui.painter().rect_filled(rect, CornerRadius::same(10), pal().raised);
                            if let Some(tex) = self.thumb(&a.thumb) {
                                egui::Image::new((tex, rect.size())).corner_radius(10).paint_at(ui, rect);
                            }
                            let on = self.panes[i].picked.as_ref().is_some_and(|p| p.site == a.site && p.id == a.id);
                            if on {
                                ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(2.0, pal().accent), egui::StrokeKind::Inside);
                            } else if resp.hovered() {
                                ui.painter().rect_stroke(rect, CornerRadius::same(10), Stroke::new(1.0, pal().text_3), egui::StrokeKind::Inside);
                            }
                            let kept = match kind {
                                Kind::Material => mine_credits.iter().any(|c| a.is_credited(c)),
                                Kind::Hdri => self.have.contains(&key(a)),
                            };
                            if kept {
                                let tip = rect.right_top() + egui::vec2(-8.0, 8.0);
                                ui.painter().text(tip, Align2::RIGHT_TOP, "✓", egui::FontId::proportional(15.0), pal().accent);
                            }
                            ui.add(egui::Label::new(egui::RichText::new(&a.name).color(if on { pal().text } else { pal().text_2 }).size(12.0)).truncate());
                            if widgets::tapped(&resp.on_hover_text(format!("{}\nby {}", a.name, a.author))) {
                                picked = Some(a.clone());
                            }
                        });
                    }
                });
                ui.add_space(6.0);
            }
            if total > assets.len() {
                ui.add_enabled_ui(!loading, |ui| {
                    if widgets::button(ui, if loading { "Fetching…" } else { "Show more" }, false, 30.0).clicked() {
                        more = true;
                    }
                });
            }
        });
        if let Some(a) = picked {
            self.pick(kind, a);
        }
        if more {
            self.request_page(kind, true);
        }
        ui.add_space(6.0);
        if let Some(a) = self.details(ui, kind, mine) {
            action = Some(a);
        }
        action
    }

    /// The one picked: who made it, the sizes it comes in, and the way to take it.
    fn details(&mut self, ui: &mut egui::Ui, kind: Kind, mine: &[Saved]) -> Option<Action> {
        let i = index(kind);
        let Some(asset) = self.panes[i].picked.clone() else {
            ui.label(egui::RichText::new("Tap one to see who made it and the sizes it comes in.").color(pal().text_3));
            return None;
        };
        let mut action = None;
        ui.label(egui::RichText::new(format!("{} by {}", asset.name, asset.author)).color(pal().text));
        let credit = match kind {
            Kind::Material => "Its credit goes with it on your shelf.",
            Kind::Hdri => "Its credit shows in the lighting panel.",
        };
        ui.label(egui::RichText::new(format!("CC0 from {}, so free for anything. {credit}", asset.site.host())).color(pal().text_3).size(12.0));
        ui.add_space(4.0);
        // The sizes: what the site has, or offline what's already downloaded.
        let downloaded = cc0::downloaded(&asset);
        let available: Vec<Size> = match &self.panes[i].sizes {
            Sizes::Ready(sizes) => sizes.clone(),
            Sizes::Loading => Vec::new(),
            Sizes::Failed(_) => downloaded.iter().map(|label| Size { label: label.clone(), bytes: 0 }).collect(),
        };
        let wanted = match kind {
            Kind::Material => self.prefs.material_size.clone(),
            Kind::Hdri => self.prefs.hdri_size.clone(),
        };
        let chosen = choose_size(&available, &wanted);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            match &self.panes[i].sizes {
                Sizes::Loading => {
                    ui.spinner();
                    ui.label(egui::RichText::new("Checking the sizes…").color(pal().text_3));
                }
                Sizes::Failed(e) => {
                    let rest = if downloaded.is_empty() { "and none of this one is downloaded yet" } else { "so only the sizes you've downloaded show" };
                    ui.label(egui::RichText::new(format!("{}, {rest}.", sentence(e))).color(pal().text_3));
                }
                Sizes::Ready(_) => {}
            }
            for s in &available {
                let mut on = chosen.as_deref() == Some(s.label.as_str());
                let have = downloaded.contains(&s.label);
                let text = match (s.bytes, have) {
                    (0, _) => s.label.clone(),
                    (b, true) => format!("{}  {}  ✓", s.label, cc0::megabytes(b)),
                    (b, false) => format!("{}  {}", s.label, cc0::megabytes(b)),
                };
                if widgets::chip(ui, &text, &mut on).on_hover_text(if have { "Downloaded already, so it works without a connection" } else { "Download at this size" }).clicked() {
                    match kind {
                        Kind::Material => self.prefs.material_size = s.label.clone(),
                        Kind::Hdri => self.prefs.hdri_size = s.label.clone(),
                    }
                    cc0::save_prefs(&self.prefs);
                }
            }
        });
        if matches!(self.panes[i].sizes, Sizes::Ready(_)) {
            let about = match kind {
                Kind::Material => "Bigger is sharper and slower to download; 2K suits most models.",
                Kind::Hdri => "1K is plenty to light a model; 2K is sharper when you show it behind.",
            };
            ui.label(egui::RichText::new(about).color(pal().text_3).size(12.0));
        }
        ui.add_space(6.0);
        let on_shelf = (kind == Kind::Material).then(|| mine.iter().find(|m| m.credit.as_deref().is_some_and(|c| asset.is_credited(c)))).flatten();
        let busy = self.job.as_ref().map(|(a, size, p)| (a.site == asset.site && a.id == asset.id, size.clone(), p.clone()));
        ui.horizontal(|ui| {
            match &busy {
                Some((this, size, progress)) => {
                    let (r, _) = ui.allocate_exact_size(egui::vec2(120.0, 6.0), Sense::hover());
                    ui.painter().rect_filled(r, CornerRadius::same(3), pal().track);
                    let mut fill = r;
                    fill.set_width(r.width() * progress.fraction());
                    ui.painter().rect_filled(fill, CornerRadius::same(3), pal().accent);
                    let what = if *this { format!("Downloading {size}…") } else { "Downloading another…".to_owned() };
                    ui.label(egui::RichText::new(what).color(pal().text_3));
                    if widgets::button(ui, "Stop", false, 30.0).clicked() {
                        progress.stop.store(true, Ordering::Relaxed);
                    }
                }
                None => {
                    if let Some(m) = on_shelf {
                        ui.label(egui::RichText::new("On your shelf").color(pal().text_2));
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            if widgets::button(ui, "Paint with it", true, 34.0).clicked() {
                                action = Some(Action::Paint(m.name.clone()));
                            }
                        });
                    } else {
                        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                            let (label, hover) = match kind {
                                Kind::Material => ("Add to my materials", "Download it and put it on your shelf, credited"),
                                Kind::Hdri => ("Light with it", "Download it and light the model with it"),
                            };
                            let ready = chosen.is_some();
                            let r = ui.add_enabled_ui(ready, |ui| widgets::button(ui, label, true, 34.0)).inner;
                            let r = if ready { r.on_hover_text(hover) } else { r.on_disabled_hover_text("Needs a connection to see the sizes it comes in; nothing of it is downloaded yet") };
                            if r.clicked()
                                && let Some(size) = &chosen
                            {
                                self.start_download(asset.clone(), size.clone());
                            }
                        });
                    }
                }
            }
        });
        action
    }
}

/// The size to download: the one you last picked if this comes in it, otherwise the nearest
/// below it, otherwise the smallest.
fn choose_size(available: &[Size], wanted: &str) -> Option<String> {
    let k = |label: &str| label.trim_end_matches(['k', 'K']).parse::<u32>().unwrap_or(0);
    let want = k(wanted);
    available.iter().filter(|s| k(&s.label) <= want).max_by_key(|s| k(&s.label)).or_else(|| available.iter().min_by_key(|s| k(&s.label))).map(|s| s.label.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(labels: &[&str]) -> Vec<Size> {
        labels.iter().map(|l| Size { label: (*l).to_owned(), bytes: 1 }).collect()
    }

    #[test]
    fn the_size_asked_for_or_the_nearest_below() {
        let all = sizes(&["1K", "2K", "4K", "8K"]);
        assert_eq!(choose_size(&all, "2K").as_deref(), Some("2K"));
        assert_eq!(choose_size(&all, "16K").as_deref(), Some("8K"));
        assert_eq!(choose_size(&sizes(&["1K", "2K"]), "4K").as_deref(), Some("2K"));
        assert_eq!(choose_size(&sizes(&["4K"]), "1K").as_deref(), Some("4K"));
        assert_eq!(choose_size(&[], "2K"), None);
    }

    #[test]
    fn errors_start_with_a_capital() {
        assert_eq!(sentence("couldn't reach polyhaven.com"), "Couldn't reach polyhaven.com");
        assert_eq!(sentence(""), "");
    }
}
