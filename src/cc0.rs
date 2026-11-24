//! Free CC0 materials and HDRIs from Poly Haven and ambientCG, for people who have no library
//! of their own yet. Their public lists are read here, thumbnails and downloads are fetched
//! with curl on workers (the interface never waits), and everything is kept in the cache
//! folder, so what you've looked at or downloaded works offline afterwards.
//!
//! Both sites are CC0: free for anything, no credit needed. Every material that goes on the
//! shelf keeps who made it and where it came from anyway ([`Asset::credit`]), because that's
//! what both sites ask for as a courtesy.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Duration;

use anyhow::{bail, Context, Result};

/// Poly Haven asks API users for a name of their own; this one carries nothing about anybody.
const AGENT: &str = "Umber texture painter";

/// How many results one page of the browser holds.
pub const PAGE: usize = 48;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Site {
    PolyHaven,
    AmbientCg,
}

impl Site {
    pub const ALL: [Site; 2] = [Site::PolyHaven, Site::AmbientCg];

    pub fn name(self) -> &'static str {
        match self {
            Site::PolyHaven => "Poly Haven",
            Site::AmbientCg => "ambientCG",
        }
    }

    /// The site's address, for credits and "who made this".
    pub fn host(self) -> &'static str {
        match self {
            Site::PolyHaven => "polyhaven.com",
            Site::AmbientCg => "ambientcg.com",
        }
    }

    /// A folder name.
    fn slug(self) -> &'static str {
        match self {
            Site::PolyHaven => "polyhaven",
            Site::AmbientCg => "ambientcg",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum Kind {
    Material,
    Hdri,
}

/// One material or HDRI on one of the sites.
#[derive(Clone, PartialEq, Debug)]
pub struct Asset {
    pub site: Site,
    pub kind: Kind,
    pub id: String,
    pub name: String,
    pub author: String,
    /// Its first category in lower case ("wood", "metal"), or empty.
    pub category: String,
    pub tags: Vec<String>,
    /// Where its thumbnail is.
    pub thumb: String,
    pub downloads: u64,
}

impl Asset {
    /// Its page without the `https://`, which is how credits name it.
    pub fn page(&self) -> String {
        match self.site {
            Site::PolyHaven => format!("polyhaven.com/a/{}", self.id),
            Site::AmbientCg => format!("ambientcg.com/a/{}", self.id),
        }
    }

    /// Who made it, its licence and where it came from, kept with it on the shelf.
    pub fn credit(&self) -> String {
        format!("{}, CC0, {}", self.author, self.page())
    }

    /// Whether `credit` (as [`Asset::credit`] wrote it) is this one's.
    pub fn is_credited(&self, credit: &str) -> bool {
        credit.ends_with(&self.page())
    }

    /// The tags it goes on the shelf with: where it's from, its licence and its kind.
    pub fn shelf_tags(&self) -> Vec<String> {
        let mut tags = vec![self.site.name().to_lowercase(), "cc0".to_owned()];
        if !self.category.is_empty() {
            tags.push(self.category.clone());
        }
        tags
    }
}

/// One page of results, and how many there are in all.
#[derive(Debug, Default)]
pub struct Page {
    pub assets: Vec<Asset>,
    pub total: usize,
}

/// A size you can download, and how many bytes it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Size {
    /// "1K", "2K", "4K".
    pub label: String,
    pub bytes: u64,
}

/// The side in thousands of pixels a label stands for ("2K" is 2).
fn thousands(label: &str) -> u32 {
    label.trim_end_matches(['k', 'K']).parse().unwrap_or(0)
}

/// HDRIs are drawn at most 2048 across (see `load_environment`), so a bigger file only costs
/// download time.
const HDRI_MAX_K: u32 = 2;

/// The bytes as a person says them: "840 KB", "6.2 MB", "190 MB".
pub fn megabytes(bytes: u64) -> String {
    let mb = bytes as f64 / 1_000_000.0;
    if mb < 1.0 {
        format!("{} KB", (bytes / 1000).max(1))
    } else if mb < 10.0 {
        format!("{mb:.1} MB")
    } else {
        format!("{mb:.0} MB")
    }
}

// ---------------------------------------------------------------- where things are kept

/// The folder everything here is kept in.
pub fn cache_root() -> Option<PathBuf> {
    crate::material_maker::cache_dir().map(|d| d.join("cc0"))
}

fn material_root(a: &Asset) -> Option<PathBuf> {
    Some(cache_root()?.join("materials").join(a.site.slug()).join(&a.id))
}

fn material_dir(a: &Asset, size: &str) -> Option<PathBuf> {
    Some(material_root(a)?.join(size.to_lowercase()))
}

fn hdri_dir(a: &Asset) -> Option<PathBuf> {
    Some(cache_root()?.join("hdris").join(a.site.slug()).join(&a.id))
}

/// Who made the HDRI at `path`, if it's one downloaded here.
pub fn hdri_credit(path: &Path) -> Option<String> {
    let root = cache_root()?.join("hdris");
    if !path.starts_with(&root) {
        return None;
    }
    std::fs::read_to_string(path.parent()?.join("credit.txt")).ok().map(|s| s.trim().to_owned()).filter(|s| !s.is_empty())
}

/// The sizes of `a` already downloaded, so they can be used with no connection.
pub fn downloaded(a: &Asset) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    match a.kind {
        Kind::Material => {
            let Some(dir) = material_root(a) else { return found };
            let Ok(entries) = std::fs::read_dir(dir) else { return found };
            for e in entries.flatten() {
                if e.path().join(COMPLETE).exists() {
                    found.push(e.file_name().to_string_lossy().to_uppercase());
                }
            }
        }
        Kind::Hdri => {
            let Some(dir) = hdri_dir(a) else { return found };
            let Ok(entries) = std::fs::read_dir(dir) else { return found };
            for e in entries.flatten() {
                let name = e.file_name().to_string_lossy().to_lowercase();
                let stem = name.rsplit_once('.').map_or("", |(s, ext)| if matches!(ext, "hdr" | "exr") { s } else { "" });
                if let Some(size) = stem.rsplit_once('_').map(|(_, s)| s).filter(|s| thousands(s) > 0) {
                    found.push(size.to_uppercase());
                }
            }
        }
    }
    found.sort_by_key(|s| thousands(s));
    found
}

// ---------------------------------------------------------------- what's remembered

/// What you picked last time, kept in the settings folder.
#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct Prefs {
    pub material_size: String,
    pub hdri_size: String,
    pub material_site: Option<String>,
    pub hdri_site: Option<String>,
}

impl Default for Prefs {
    fn default() -> Self {
        Prefs { material_size: "2K".into(), hdri_size: "2K".into(), material_site: None, hdri_site: None }
    }
}

fn prefs_file() -> Option<PathBuf> {
    crate::help::config_dir().map(|d| d.join("free-assets.json"))
}

pub fn prefs() -> Prefs {
    prefs_file().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

pub fn save_prefs(prefs: &Prefs) {
    let Some(path) = prefs_file() else { return };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Ok(bytes) = serde_json::to_vec_pretty(prefs) {
        let _ = std::fs::write(path, bytes);
    }
}

// ---------------------------------------------------------------- fetching

/// How far a download has got, and the way to stop it.
#[derive(Default)]
pub struct Progress {
    pub done: AtomicU64,
    pub total: AtomicU64,
    pub stop: AtomicBool,
}

impl Progress {
    /// 0 to 1.
    pub fn fraction(&self) -> f32 {
        let total = self.total.load(Ordering::Relaxed);
        if total == 0 {
            return 0.0;
        }
        (self.done.load(Ordering::Relaxed) as f32 / total as f32).clamp(0.0, 1.0)
    }
}

/// The site a URL belongs to, for saying which couldn't be reached.
fn site_of(url: &str) -> &'static str {
    if url.contains("polyhaven") {
        "polyhaven.com"
    } else {
        "ambientcg.com"
    }
}

/// Fetch `url` to `to` with curl, which is on Linux, macOS and Windows 10 onwards. Written
/// under a temporary name and renamed, so half a file is never mistaken for a whole one; the
/// size so far goes to `progress`, and `progress.stop` ends it.
fn fetch(url: &str, to: &Path, seconds: u32, progress: Option<&Progress>) -> Result<()> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut tmp = to.as_os_str().to_owned();
    tmp.push(".part");
    let tmp = PathBuf::from(tmp);
    let mut child = Command::new("curl")
        .args(["-sfL", "--compressed", "--connect-timeout", "15", "--max-time", &seconds.to_string(), "-A", AGENT, "-o"])
        .arg(&tmp)
        .arg(url)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("couldn't run curl to fetch it")?;
    let before = progress.map_or(0, |p| p.done.load(Ordering::Relaxed));
    let ok = loop {
        if let Some(status) = child.try_wait()? {
            break status.success();
        }
        if let Some(p) = progress {
            if p.stop.load(Ordering::Relaxed) {
                let _ = child.kill();
                let _ = child.wait();
                let _ = std::fs::remove_file(&tmp);
                bail!("stopped");
            }
            p.done.store(before + std::fs::metadata(&tmp).map_or(0, |m| m.len()), Ordering::Relaxed);
        }
        std::thread::sleep(Duration::from_millis(60));
    };
    if !ok {
        let _ = std::fs::remove_file(&tmp);
        bail!("couldn't reach {}", site_of(url));
    }
    if let Some(p) = progress {
        p.done.store(before + std::fs::metadata(&tmp).map_or(0, |m| m.len()), Ordering::Relaxed);
    }
    std::fs::rename(&tmp, to)?;
    Ok(())
}

/// A page of JSON from a site, kept for a day; a stale copy still beats no connection.
fn json(url: &str, cache_name: &str) -> Result<Vec<u8>> {
    let cache = cache_root().context("no cache folder")?.join("api").join(cache_name);
    let fresh = std::fs::metadata(&cache).and_then(|m| m.modified()).is_ok_and(|t| t.elapsed().is_ok_and(|e| e < Duration::from_secs(24 * 3600)));
    if !fresh && let Err(e) = fetch(url, &cache, 40, None) && !cache.exists() {
        return Err(e);
    }
    Ok(std::fs::read(&cache)?)
}

/// A thumbnail's file, fetched once and kept.
pub fn thumbnail(url: &str) -> Result<PathBuf> {
    let path = thumb_path(url).context("no cache folder")?;
    if !path.exists() {
        fetch(url, &path, 30, None)?;
    }
    Ok(path)
}

/// Where a thumbnail is kept, whether or not it's been fetched yet.
pub fn thumb_path(url: &str) -> Option<PathBuf> {
    Some(cache_root()?.join("thumbs").join(crate::disk_cache::name(url)))
}

/// Text made safe to put in a URL.
fn escape(text: &str) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

// ---------------------------------------------------------------- the lists

/// One page of `site`'s `kind`, narrowed to what `query` says. Poly Haven's whole list is
/// kept and searched here; ambientCG is asked for each page.
pub fn list(site: Site, kind: Kind, query: &str, offset: usize) -> Result<Page> {
    let query = query.trim();
    match site {
        Site::PolyHaven => {
            let t = if kind == Kind::Material { "textures" } else { "hdris" };
            let bytes = json(&format!("https://api.polyhaven.com/assets?t={t}"), &format!("polyhaven-{t}.json"))?;
            let all = parse_polyhaven(&bytes, kind)?;
            let found: Vec<Asset> = all.into_iter().filter(|a| query.is_empty() || matches_query(a, query)).collect();
            let total = found.len();
            Ok(Page { assets: found.into_iter().skip(offset).take(PAGE).collect(), total })
        }
        Site::AmbientCg => {
            let t = if kind == Kind::Material { "Material" } else { "HDRI" };
            let url = format!("https://ambientcg.com/api/v2/full_json?type={t}&sort=popular&limit={PAGE}&offset={offset}&q={}", escape(query));
            let name = format!("ambientcg-{t}-{}-{offset}.json", crate::disk_cache::name(query));
            parse_ambientcg(&json(&url, &name)?, kind)
        }
    }
}

fn matches_query(a: &Asset, query: &str) -> bool {
    let mut text: Vec<&str> = vec![a.name.as_str(), a.category.as_str()];
    text.extend(a.tags.iter().map(String::as_str));
    crate::commands::loosely_matches(query, &text)
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct PolyHavenAsset {
    name: String,
    tags: Vec<String>,
    categories: Vec<String>,
    authors: std::collections::BTreeMap<String, serde_json::Value>,
    download_count: u64,
    thumbnail_url: String,
}

/// Whether an id is safe to use as a folder and file name (they're all letters, digits and
/// underscores today).
fn tidy_id(id: &str) -> bool {
    !id.is_empty() && !id.starts_with('.') && id.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
}

/// Poly Haven's list (`/assets?t=textures` or `hdris`), most downloaded first.
pub fn parse_polyhaven(bytes: &[u8], kind: Kind) -> Result<Vec<Asset>> {
    let all: std::collections::HashMap<String, PolyHavenAsset> = serde_json::from_slice(bytes).context("the list from polyhaven.com didn't make sense")?;
    let mut out: Vec<Asset> = all
        .into_iter()
        .filter(|(id, _)| tidy_id(id))
        .map(|(id, a)| {
            let author = if a.authors.is_empty() { "Poly Haven".to_owned() } else { a.authors.keys().cloned().collect::<Vec<_>>().join(", ") };
            Asset {
                site: Site::PolyHaven,
                kind,
                name: if a.name.is_empty() { id.clone() } else { a.name },
                author,
                category: a.categories.first().map(|c| c.to_lowercase()).filter(|c| !c.contains(' ') && c.len() < 20).unwrap_or_default(),
                tags: a.tags.iter().chain(a.categories.iter()).map(|t| t.to_lowercase()).collect(),
                thumb: a.thumbnail_url,
                downloads: a.download_count,
                id,
            }
        })
        .collect();
    out.sort_by(|a, b| b.downloads.cmp(&a.downloads).then_with(|| a.id.cmp(&b.id)));
    Ok(out)
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AmbientCgPage {
    number_of_results: usize,
    found_assets: Vec<AmbientCgAsset>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AmbientCgAsset {
    asset_id: String,
    display_name: String,
    display_category: Option<String>,
    tags: Vec<String>,
    download_count: u64,
    preview_image: Option<std::collections::HashMap<String, String>>,
    download_folders: Option<AmbientCgFolders>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AmbientCgFolders {
    default: AmbientCgFolder,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AmbientCgFolder {
    download_filetype_categories: AmbientCgCategories,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct AmbientCgCategories {
    zip: AmbientCgZips,
}

#[derive(serde::Deserialize, Default)]
#[serde(default)]
struct AmbientCgZips {
    downloads: Vec<AmbientCgZip>,
}

#[derive(serde::Deserialize, Default)]
#[serde(default, rename_all = "camelCase")]
struct AmbientCgZip {
    attribute: String,
    size: u64,
    download_link: String,
}

/// One page of ambientCG's `/api/v2/full_json`.
pub fn parse_ambientcg(bytes: &[u8], kind: Kind) -> Result<Page> {
    let page: AmbientCgPage = serde_json::from_slice(bytes).context("the list from ambientcg.com didn't make sense")?;
    let assets = page
        .found_assets
        .into_iter()
        .filter(|a| tidy_id(&a.asset_id))
        .map(|a| {
            let thumb = a.preview_image.as_ref().and_then(|p| p.get("256-PNG").or_else(|| p.get("128-PNG")).or_else(|| p.values().next())).cloned().unwrap_or_default();
            Asset {
                site: Site::AmbientCg,
                kind,
                name: if a.display_name.is_empty() { a.asset_id.clone() } else { a.display_name },
                author: "ambientCG".to_owned(),
                category: a.display_category.map(|c| c.to_lowercase()).filter(|c| !c.contains(' ') && c.len() < 20).unwrap_or_default(),
                tags: a.tags.iter().map(|t| t.to_lowercase()).collect(),
                thumb,
                downloads: a.download_count,
                id: a.asset_id,
            }
        })
        .collect();
    Ok(Page { assets, total: page.number_of_results })
}

// ---------------------------------------------------------------- what can be downloaded

/// What of a material's maps is fetched, as the site names it and as Umber's texture sets
/// name it: colour, normal (OpenGL), roughness, height and metal. Occlusion isn't painted.
const POLY_HAVEN_MAPS: [(&str, &str); 5] = [("Diffuse", "diff"), ("nor_gl", "nor_gl"), ("Rough", "rough"), ("Displacement", "disp"), ("Metal", "metal")];

/// The same for ambientCG's file names (`Wood099_2K-JPG_Color.jpg`), plus opacity for the
/// few that have it.
const AMBIENT_CG_MAPS: [(&str, &str); 6] = [("color", "diff"), ("normalgl", "nor_gl"), ("roughness", "rough"), ("displacement", "disp"), ("metalness", "metal"), ("opacity", "opacity")];

/// A file to fetch: where from, what to keep it as, and how big it is.
#[derive(Clone, PartialEq, Debug)]
pub struct Fetch {
    pub url: String,
    pub name: String,
    pub bytes: u64,
}

/// The `jpg` (or else `png`) of one map at one size from Poly Haven's `/files/<id>`.
fn polyhaven_file(files: &serde_json::Value, map: &str, res: &str) -> Option<(String, u64, String)> {
    let by_format = files.get(map)?.get(res)?;
    for ext in ["jpg", "png"] {
        if let Some(f) = by_format.get(ext)
            && let Some(url) = f.get("url").and_then(|u| u.as_str())
        {
            return Some((url.to_owned(), f.get("size").and_then(|s| s.as_u64()).unwrap_or(0), ext.to_owned()));
        }
    }
    None
}

/// The sizes a Poly Haven asset comes in, from its `/files/<id>`.
pub fn polyhaven_sizes(bytes: &[u8], kind: Kind) -> Result<Vec<Size>> {
    let files: serde_json::Value = serde_json::from_slice(bytes).context("the file list from polyhaven.com didn't make sense")?;
    let mut out: Vec<Size> = Vec::new();
    match kind {
        Kind::Material => {
            let sizes = files.get("Diffuse").and_then(|d| d.as_object()).context("it has no colour map")?;
            for res in sizes.keys() {
                let bytes: u64 = POLY_HAVEN_MAPS.iter().filter_map(|(map, _)| polyhaven_file(&files, map, res)).map(|f| f.1).sum();
                out.push(Size { label: res.to_uppercase(), bytes });
            }
        }
        Kind::Hdri => {
            let sizes = files.get("hdri").and_then(|d| d.as_object()).context("it has no HDRI files")?;
            for (res, by_format) in sizes {
                let bytes = ["hdr", "exr"].iter().find_map(|e| by_format.get(e)).and_then(|f| f.get("size")).and_then(|s| s.as_u64()).unwrap_or(0);
                out.push(Size { label: res.to_uppercase(), bytes });
            }
        }
    }
    Ok(tidy_sizes(out, kind))
}

fn tidy_sizes(mut sizes: Vec<Size>, kind: Kind) -> Vec<Size> {
    sizes.retain(|s| thousands(&s.label) > 0 && (kind == Kind::Material || thousands(&s.label) <= HDRI_MAX_K));
    sizes.sort_by_key(|s| thousands(&s.label));
    sizes.dedup_by(|a, b| a.label == b.label);
    sizes
}

/// What to fetch for a Poly Haven material at `size`, named the way Umber reads them as a set.
pub fn polyhaven_material_plan(bytes: &[u8], id: &str, size: &str) -> Result<Vec<Fetch>> {
    let files: serde_json::Value = serde_json::from_slice(bytes).context("the file list from polyhaven.com didn't make sense")?;
    let res = size.to_lowercase();
    let plan: Vec<Fetch> = POLY_HAVEN_MAPS
        .iter()
        .filter_map(|(map, suffix)| {
            let (url, bytes, ext) = polyhaven_file(&files, map, &res)?;
            Some(Fetch { url, name: format!("{}_{res}_{suffix}.{ext}", id.to_lowercase()), bytes })
        })
        .collect();
    anyhow::ensure!(plan.iter().any(|f| f.name.contains("_diff.")), "it has no colour map at {size}");
    Ok(plan)
}

/// The file to fetch for a Poly Haven HDRI at `size`.
pub fn polyhaven_hdri_plan(bytes: &[u8], id: &str, size: &str) -> Result<Fetch> {
    let files: serde_json::Value = serde_json::from_slice(bytes).context("the file list from polyhaven.com didn't make sense")?;
    let res = size.to_lowercase();
    let by_format = files.get("hdri").and_then(|h| h.get(&res)).with_context(|| format!("it doesn't come at {size}"))?;
    for ext in ["hdr", "exr"] {
        if let Some(f) = by_format.get(ext)
            && let Some(url) = f.get("url").and_then(|u| u.as_str())
        {
            return Ok(Fetch { url: url.to_owned(), name: format!("{}_{res}.{ext}", id.to_lowercase()), bytes: f.get("size").and_then(|s| s.as_u64()).unwrap_or(0) });
        }
    }
    bail!("it has no .hdr or .exr file at {size}")
}

/// ambientCG's zips of one asset, as `(size label, link, bytes)`: the JPG ones of a material,
/// all of an HDRI's.
fn ambientcg_zips(bytes: &[u8], kind: Kind) -> Result<Vec<(String, String, u64)>> {
    let page: AmbientCgPage = serde_json::from_slice(bytes).context("the file list from ambientcg.com didn't make sense")?;
    let asset = page.found_assets.into_iter().next().context("ambientcg.com doesn't know it")?;
    let zips = asset.download_folders.context("ambientcg.com listed no downloads for it")?.default.download_filetype_categories.zip.downloads;
    Ok(zips
        .into_iter()
        .filter_map(|z| {
            let (label, format) = z.attribute.split_once('-').map_or((z.attribute.as_str(), ""), |(l, f)| (l, f));
            let wanted = match kind {
                Kind::Material => format.eq_ignore_ascii_case("jpg"),
                Kind::Hdri => format.is_empty(),
            };
            wanted.then(|| (label.to_uppercase(), z.download_link.clone(), z.size))
        })
        .collect())
}

/// The sizes an ambientCG asset comes in, from its details.
pub fn ambientcg_sizes(bytes: &[u8], kind: Kind) -> Result<Vec<Size>> {
    let sizes = ambientcg_zips(bytes, kind)?.into_iter().map(|(label, _, bytes)| Size { label, bytes }).collect();
    Ok(tidy_sizes(sizes, kind))
}

/// The zip to fetch for an ambientCG asset at `size`.
pub fn ambientcg_zip(bytes: &[u8], kind: Kind, size: &str) -> Result<Fetch> {
    let (label, url, bytes) = ambientcg_zips(bytes, kind)?.into_iter().find(|(l, ..)| l.eq_ignore_ascii_case(size)).with_context(|| format!("it doesn't come at {size}"))?;
    Ok(Fetch { url, name: format!("{label}.zip"), bytes })
}

/// The sizes `a` comes in. Offline this is an error, and [`downloaded`] says what's still there.
pub fn sizes(a: &Asset) -> Result<Vec<Size>> {
    let bytes = details(a)?;
    match a.site {
        Site::PolyHaven => polyhaven_sizes(&bytes, a.kind),
        Site::AmbientCg => ambientcg_sizes(&bytes, a.kind),
    }
}

/// An asset's file list, from its site.
fn details(a: &Asset) -> Result<Vec<u8>> {
    match a.site {
        Site::PolyHaven => json(&format!("https://api.polyhaven.com/files/{}", a.id), &format!("polyhaven-files-{}.json", a.id)),
        Site::AmbientCg => json(&format!("https://ambientcg.com/api/v2/full_json?id={}&include=downloadData", escape(&a.id)), &format!("ambientcg-files-{}.json", a.id)),
    }
}

// ---------------------------------------------------------------- downloading

/// Written into a material's folder once every map is there.
const COMPLETE: &str = ".complete";

/// What a download made.
#[derive(Debug)]
pub enum Got {
    /// A material's maps, and the colour one among them.
    Maps { colour: PathBuf, maps: Vec<PathBuf> },
    /// An HDRI's file.
    Hdri(PathBuf),
}

/// Download `a` at `size` into the cache (or use what's there already, with no connection).
pub fn download(a: &Asset, size: &str, progress: &Progress) -> Result<Got> {
    match a.kind {
        Kind::Material => download_material(a, size, progress),
        Kind::Hdri => download_hdri(a, size, progress),
    }
}

/// The maps in a material's folder, with the colour one found.
fn maps_in(dir: &Path) -> Result<Got> {
    let mut maps: Vec<PathBuf> = std::fs::read_dir(dir)?.flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jpg" || e == "png")).collect();
    maps.sort();
    let colour = maps.iter().find(|p| p.file_name().is_some_and(|n| n.to_string_lossy().contains("_diff."))).cloned().context("its colour map is missing")?;
    Ok(Got::Maps { colour, maps })
}

fn download_material(a: &Asset, size: &str, progress: &Progress) -> Result<Got> {
    let dir = material_dir(a, size).context("no cache folder")?;
    if dir.join(COMPLETE).exists() {
        return maps_in(&dir);
    }
    let listing = details(a)?;
    std::fs::create_dir_all(&dir)?;
    match a.site {
        Site::PolyHaven => {
            let plan = polyhaven_material_plan(&listing, &a.id, size)?;
            progress.total.store(plan.iter().map(|f| f.bytes).sum(), Ordering::Relaxed);
            progress.done.store(0, Ordering::Relaxed);
            for f in &plan {
                let to = dir.join(&f.name);
                // Whole already: from an earlier try that was stopped part way.
                if f.bytes > 0 && std::fs::metadata(&to).is_ok_and(|m| m.len() == f.bytes) {
                    progress.done.fetch_add(f.bytes, Ordering::Relaxed);
                    continue;
                }
                fetch(&f.url, &to, 600, Some(progress))?;
            }
        }
        Site::AmbientCg => {
            let zip = ambientcg_zip(&listing, Kind::Material, size)?;
            progress.total.store(zip.bytes, Ordering::Relaxed);
            progress.done.store(0, Ordering::Relaxed);
            let zip_path = dir.join("download.zip");
            fetch(&zip.url, &zip_path, 900, Some(progress))?;
            let unpacked = unzip_maps(&zip_path, &dir, &a.id, size);
            let _ = std::fs::remove_file(&zip_path);
            unpacked?;
        }
    }
    let got = maps_in(&dir)?;
    std::fs::write(dir.join(COMPLETE), b"")?;
    Ok(got)
}

/// Take a material's maps out of ambientCG's zip, named as texture sets are (`wood099_2k_diff.jpg`).
/// The zip also holds a Blender file, USD, MaterialX and a preview picture that aren't needed.
fn unzip_maps(zip_path: &Path, dir: &Path, id: &str, size: &str) -> Result<()> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip_path)?).context("the download wasn't a zip")?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if !entry.is_file() {
            continue;
        }
        let Ok(name) = entry.name().map(|n| n.into_owned()) else { continue };
        let Some(file) = Path::new(&name).file_name().map(|n| n.to_string_lossy().to_lowercase()) else { continue };
        let Some((stem, ext)) = file.rsplit_once('.') else { continue };
        if ext != "jpg" && ext != "png" {
            continue;
        }
        // The map is what follows the last underscore: `wood099_1k-jpg_color`.
        let Some(map) = stem.rsplit_once('_').map(|(_, m)| m) else { continue };
        let Some((_, suffix)) = AMBIENT_CG_MAPS.iter().find(|(m, _)| *m == map) else { continue };
        let to = dir.join(format!("{}_{}_{suffix}.{ext}", id.to_lowercase(), size.to_lowercase()));
        let mut tmp = to.as_os_str().to_owned();
        tmp.push(".part");
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut entry.by_ref().take(1 << 31), &mut out)?;
        std::fs::rename(&tmp, &to)?;
    }
    Ok(())
}

fn download_hdri(a: &Asset, size: &str, progress: &Progress) -> Result<Got> {
    let dir = hdri_dir(a).context("no cache folder")?;
    let stem = format!("{}_{}", a.id.to_lowercase(), size.to_lowercase());
    for ext in ["hdr", "exr"] {
        let path = dir.join(format!("{stem}.{ext}"));
        if path.exists() {
            return Ok(Got::Hdri(path));
        }
    }
    let listing = details(a)?;
    std::fs::create_dir_all(&dir)?;
    let path = match a.site {
        Site::PolyHaven => {
            let f = polyhaven_hdri_plan(&listing, &a.id, size)?;
            progress.total.store(f.bytes, Ordering::Relaxed);
            progress.done.store(0, Ordering::Relaxed);
            let path = dir.join(&f.name);
            fetch(&f.url, &path, 900, Some(progress))?;
            path
        }
        Site::AmbientCg => {
            let zip = ambientcg_zip(&listing, Kind::Hdri, size)?;
            progress.total.store(zip.bytes, Ordering::Relaxed);
            progress.done.store(0, Ordering::Relaxed);
            let zip_path = dir.join("download.zip");
            fetch(&zip.url, &zip_path, 900, Some(progress))?;
            let unpacked = unzip_hdri(&zip_path, &dir.join(&stem));
            let _ = std::fs::remove_file(&zip_path);
            unpacked?
        }
    };
    // Who made it, for the lighting panel to say.
    let _ = std::fs::write(dir.join("credit.txt"), a.credit());
    Ok(Got::Hdri(path))
}

/// The HDR picture of an ambientCG HDRI's zip, written to `to` with its own extension.
fn unzip_hdri(zip_path: &Path, to: &Path) -> Result<PathBuf> {
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip_path)?).context("the download wasn't a zip")?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        let Ok(name) = entry.name().map(|n| n.to_lowercase()) else { continue };
        // `_HDR.exr` is the light; the `_TONEMAPPED.jpg` beside it is only a preview.
        let ext = if name.ends_with(".exr") { "exr" } else if name.ends_with(".hdr") { "hdr" } else { continue };
        let path = to.with_extension(ext);
        let mut tmp = path.as_os_str().to_owned();
        tmp.push(".part");
        let mut out = std::fs::File::create(&tmp)?;
        std::io::copy(&mut entry.by_ref().take(1 << 32), &mut out)?;
        std::fs::rename(&tmp, &path)?;
        return Ok(path);
    }
    bail!("there was no HDR picture in the download")
}

#[cfg(test)]
mod tests {
    use super::*;

    const PH_TEXTURES: &[u8] = include_bytes!("cc0_samples/polyhaven-textures.json");
    const PH_HDRIS: &[u8] = include_bytes!("cc0_samples/polyhaven-hdris.json");
    const PH_FILES: &[u8] = include_bytes!("cc0_samples/polyhaven-files-material.json");
    const PH_HDRI_FILES: &[u8] = include_bytes!("cc0_samples/polyhaven-files-hdri.json");
    const ACG_PAGE: &[u8] = include_bytes!("cc0_samples/ambientcg-page.json");
    const ACG_MATERIAL: &[u8] = include_bytes!("cc0_samples/ambientcg-material.json");
    const ACG_HDRI: &[u8] = include_bytes!("cc0_samples/ambientcg-hdri.json");

    #[test]
    fn reads_poly_havens_list() {
        let all = parse_polyhaven(PH_TEXTURES, Kind::Material).unwrap();
        assert_eq!(all.len(), 3);
        // Most downloaded first.
        assert!(all.windows(2).all(|w| w[0].downloads >= w[1].downloads));
        let a = all.iter().find(|a| a.id == "aerial_asphalt_01").unwrap();
        assert_eq!((a.name.as_str(), a.author.as_str()), ("Aerial Asphalt 01", "Rob Tuytel"));
        assert!(a.thumb.starts_with("https://cdn.polyhaven.com/") && a.tags.contains(&"cracked".to_owned()));
        assert_eq!(a.credit(), "Rob Tuytel, CC0, polyhaven.com/a/aerial_asphalt_01");
        assert!(a.is_credited(&a.credit()) && !a.is_credited("Rob Tuytel, CC0, polyhaven.com/a/aerial_asphalt_011"));
        let hdris = parse_polyhaven(PH_HDRIS, Kind::Hdri).unwrap();
        assert_eq!(hdris.len(), 2);
        let dawn = hdris.iter().find(|a| a.id == "aarfontein_dawn").unwrap();
        assert_eq!(dawn.author, "Greg Zaal, Jarod Guest");
        assert!(parse_polyhaven(b"[1]", Kind::Material).is_err());
    }

    #[test]
    fn finds_by_loose_words() {
        let all = parse_polyhaven(PH_TEXTURES, Kind::Material).unwrap();
        let find = |q: &str| all.iter().filter(|a| matches_query(a, q)).map(|a| a.id.as_str()).collect::<Vec<_>>();
        assert_eq!(find("metal"), ["blue_metal_plate"]);
        assert_eq!(find("asphalt cracked"), ["aerial_asphalt_01"]);
        assert!(find("zebra").is_empty());
    }

    #[test]
    fn poly_haven_material_sizes_and_files() {
        let sizes = polyhaven_sizes(PH_FILES, Kind::Material).unwrap();
        assert_eq!(sizes.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["1K", "2K", "4K"]);
        assert!(sizes[0].bytes > 0 && sizes[0].bytes < sizes[2].bytes);
        let plan = polyhaven_material_plan(PH_FILES, "Metal_Plate", "2K").unwrap();
        let names: Vec<&str> = plan.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["metal_plate_2k_diff.jpg", "metal_plate_2k_nor_gl.jpg", "metal_plate_2k_rough.jpg", "metal_plate_2k_disp.jpg", "metal_plate_2k_metal.jpg"]);
        assert!(plan.iter().all(|f| f.url.starts_with("https://dl.polyhaven.org/") && f.url.contains("/2k/")));
        assert_eq!(plan.iter().map(|f| f.bytes).sum::<u64>(), sizes[1].bytes);
        assert!(polyhaven_material_plan(PH_FILES, "metal_plate", "16K").is_err());
    }

    #[test]
    fn poly_haven_hdri_sizes_stop_at_what_the_viewport_draws() {
        let sizes = polyhaven_sizes(PH_HDRI_FILES, Kind::Hdri).unwrap();
        assert_eq!(sizes.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["1K", "2K"]);
        let f = polyhaven_hdri_plan(PH_HDRI_FILES, "kloofendal_43d_clear_puresky", "2K").unwrap();
        assert_eq!(f.name, "kloofendal_43d_clear_puresky_2k.hdr");
        assert!(f.url.ends_with("_2k.hdr") && f.bytes > 0);
    }

    #[test]
    fn reads_ambientcgs_page() {
        let page = parse_ambientcg(ACG_PAGE, Kind::Material).unwrap();
        assert_eq!(page.total, 215);
        assert_eq!(page.assets.len(), 2);
        let a = &page.assets[0];
        assert_eq!(a.id, "Metal064");
        assert_eq!((a.author.as_str(), a.category.as_str()), ("ambientCG", "metal"));
        assert!(a.thumb.contains("/256-PNG/Metal064.png"), "{}", a.thumb);
        assert_eq!(a.credit(), "ambientCG, CC0, ambientcg.com/a/Metal064");
        assert_eq!(a.shelf_tags(), ["ambientcg", "cc0", "metal"]);
        assert!(parse_ambientcg(b"nonsense", Kind::Material).is_err());
    }

    #[test]
    fn ambientcg_sizes_and_zips() {
        let sizes = ambientcg_sizes(ACG_MATERIAL, Kind::Material).unwrap();
        assert_eq!(sizes.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["1K", "2K", "4K"]);
        let zip = ambientcg_zip(ACG_MATERIAL, Kind::Material, "2k").unwrap();
        assert_eq!(zip.url, "https://ambientcg.com/get?file=Metal032_2K-JPG.zip");
        assert!(ambientcg_zip(ACG_MATERIAL, Kind::Material, "8K").is_err());
        let hdri = ambientcg_sizes(ACG_HDRI, Kind::Hdri).unwrap();
        assert_eq!(hdri.iter().map(|s| s.label.as_str()).collect::<Vec<_>>(), ["1K", "2K"]);
        assert_eq!(ambientcg_zip(ACG_HDRI, Kind::Hdri, "1K").unwrap().url, "https://ambientcg.com/get?file=NightEnvironmentHDRI011_1K.zip");
    }

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("umber-cc0-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write_zip(path: &Path, names: &[&str]) {
        use std::io::Write;
        let mut zip = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for n in names {
            zip.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(b"not really a picture").unwrap();
        }
        zip.finish().unwrap();
    }

    /// ambientCG's maps come out of its zip named so Umber reads them as one texture set,
    /// and the Blender file and the rest stay in the zip.
    #[test]
    fn ambientcg_maps_unpack_as_a_texture_set() {
        let dir = scratch("unzip");
        let zip = dir.join("m.zip");
        write_zip(
            &zip,
            &[
                "Metal032_1K-JPG.usdc",
                "Metal032_1K-JPG_Color.jpg",
                "Metal032_1K-JPG_Displacement.jpg",
                "Metal032_1K-JPG_Metalness.jpg",
                "Metal032_1K-JPG_NormalDX.jpg",
                "Metal032_1K-JPG_NormalGL.jpg",
                "Metal032_1K-JPG_Roughness.jpg",
                "Metal032_1K-JPG.blend",
                "Metal032.png",
            ],
        );
        unzip_maps(&zip, &dir, "Metal032", "1K").unwrap();
        let mut names: Vec<String> = std::fs::read_dir(&dir).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).filter(|n| n.starts_with("metal032")).collect();
        names.sort();
        assert_eq!(names, ["metal032_1k_diff.jpg", "metal032_1k_disp.jpg", "metal032_1k_metal.jpg", "metal032_1k_nor_gl.jpg", "metal032_1k_rough.jpg"]);
        let set = crate::texture_set::find_set(&dir.join("metal032_1k_diff.jpg")).unwrap();
        assert!(set.colour.is_some() && set.height.is_some() && set.rough.is_some() && set.metal.is_some());
        assert_eq!(set.normal, Some((dir.join("metal032_1k_nor_gl.jpg"), false)));
        match maps_in(&dir).unwrap() {
            Got::Maps { colour, maps } => assert!(colour.ends_with("metal032_1k_diff.jpg") && maps.len() == 5),
            other => panic!("{other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    /// Poly Haven's names, too, read as one set, even for an id that has "metal" in it.
    #[test]
    fn poly_haven_maps_read_as_a_texture_set() {
        let dir = scratch("ph-set");
        let plan = polyhaven_material_plan(PH_FILES, "blue_metal_plate", "1K").unwrap();
        for f in &plan {
            std::fs::write(dir.join(&f.name), b"x").unwrap();
        }
        let set = crate::texture_set::find_set(&dir.join("blue_metal_plate_1k_diff.jpg")).unwrap();
        assert!(set.colour.is_some() && set.height.is_some() && set.rough.is_some() && set.metal.is_some() && set.normal.is_some());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn ambientcg_hdri_unpacks_its_exr() {
        let dir = scratch("hdri");
        let zip = dir.join("h.zip");
        write_zip(&zip, &["N_1K.usdc", "N_1K_HDR.exr", "N_1K_TONEMAPPED.jpg", "N_1K.blend"]);
        let path = unzip_hdri(&zip, &dir.join("n_1k")).unwrap();
        assert_eq!(path, dir.join("n_1k.exr"));
        assert!(path.exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn small_helpers() {
        assert_eq!(escape("worn metal/rust"), "worn%20metal%2Frust");
        assert_eq!(megabytes(840_000), "840 KB");
        assert_eq!(megabytes(6_200_000), "6.2 MB");
        assert_eq!(megabytes(190_400_000), "190 MB");
        assert_eq!(thousands("8K"), 8);
        assert_eq!(thousands("x"), 0);
        assert!(tidy_id("Wood099") && tidy_id("aerial_asphalt_01") && !tidy_id("a/b") && !tidy_id(".hidden") && !tidy_id(""));
    }
}
