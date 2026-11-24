//! Photoshop files: the format itself, with no idea what a texture set is. [`write`] puts down
//! layers (named, blended, masked, grouped) and a flattened picture; [`read`] opens a file and
//! gives each layer's pixels back on request. [`crate::psd_stack`] joins this to Umber's stack.
//!
//! Only what layers need: 8-bit RGB files are written; 8 and 16-bit RGB or greyscale files are
//! read, with raw, RLE and zip channels. Everything is big-endian.

use std::io::Write;
use std::ops::Range;

use anyhow::{Result, bail};

/// A box in the canvas, as the file keeps it: top and left first.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub struct Rect {
    pub top: i32,
    pub left: i32,
    pub bottom: i32,
    pub right: i32,
}

impl Rect {
    pub fn width(&self) -> usize {
        (self.right - self.left).max(0) as usize
    }

    pub fn height(&self) -> usize {
        (self.bottom - self.top).max(0) as usize
    }

    pub fn is_empty(&self) -> bool {
        self.width() == 0 || self.height() == 0
    }

    pub fn of_size(width: u32, height: u32) -> Self {
        Rect { top: 0, left: 0, bottom: height as i32, right: width as i32 }
    }
}

/// Where a layer sits in a group, from the file's section markers. Layers are listed bottom
/// first, so a group is its `End` marker, then its layers, then the heading (`Open` or
/// `Closed`) that carries its name, blend mode and mask.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Section {
    #[default]
    None,
    Open,
    Closed,
    End,
}

pub const NORMAL: [u8; 4] = *b"norm";
/// A group whose layers blend with what's under it one by one, as in Umber's folders.
pub const PASS_THROUGH: [u8; 4] = *b"pass";

// ---------------------------------------------------------------- packbits

/// PackBits, as PSD's RLE channels use: runs of three or more equal bytes shrink, the rest
/// goes through as it is.
fn pack_row(row: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i < row.len() {
        let mut run = 1;
        while i + run < row.len() && run < 128 && row[i + run] == row[i] {
            run += 1;
        }
        if run >= 3 {
            out.push((1 - run as i32) as u8);
            out.push(row[i]);
            i += run;
            continue;
        }
        // Literal bytes up to the next run worth packing.
        let start = i;
        i += run;
        while i < row.len() && i - start < 128 {
            if i + 2 < row.len() && row[i] == row[i + 1] && row[i] == row[i + 2] {
                break;
            }
            i += 1;
        }
        out.push((i - start - 1) as u8);
        out.extend_from_slice(&row[start..i]);
    }
}

fn unpack_row(src: &[u8], out: &mut [u8]) -> Result<()> {
    let (mut s, mut o) = (0, 0);
    while o < out.len() {
        let Some(&n) = src.get(s) else { bail!("The file's pixel data ends early") };
        s += 1;
        let n = n as i8;
        if n >= 0 {
            let len = n as usize + 1;
            let (Some(from), Some(to)) = (src.get(s..s + len), out.get_mut(o..o + len)) else { bail!("The file's pixel data runs past its row") };
            to.copy_from_slice(from);
            s += len;
            o += len;
        } else if n != -128 {
            let len = (1 - n as i16) as usize;
            let (Some(&b), Some(to)) = (src.get(s), out.get_mut(o..o + len)) else { bail!("The file's pixel data runs past its row") };
            to.fill(b);
            s += 1;
            o += len;
        }
    }
    Ok(())
}

/// A channel as the file stores it: RLE, the row lengths first.
fn rle_channel(width: usize, height: usize, row: impl Fn(usize, &mut Vec<u8>)) -> Vec<u8> {
    let mut counts = Vec::with_capacity(height * 2);
    let mut body = Vec::new();
    let mut scratch = Vec::with_capacity(width);
    for y in 0..height {
        scratch.clear();
        row(y, &mut scratch);
        let before = body.len();
        pack_row(&scratch, &mut body);
        counts.extend_from_slice(&((body.len() - before) as u16).to_be_bytes());
    }
    let mut out = Vec::with_capacity(2 + counts.len() + body.len());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&counts);
    out.extend_from_slice(&body);
    out
}

/// A channel with no pixels: just the compression marker.
fn empty_channel() -> Vec<u8> {
    0u16.to_be_bytes().to_vec()
}

// ---------------------------------------------------------------- writing

/// A mask, already packed.
struct OutMask {
    rect: Rect,
    default: u8,
    data: Vec<u8>,
}

/// One layer, its pixels already packed so a stack of 4K layers never sits in memory unpacked.
pub struct OutLayer {
    pub name: String,
    pub rect: Rect,
    pub blend: [u8; 4],
    pub opacity: u8,
    pub visible: bool,
    pub section: Section,
    /// Transparency (-1), then red, green and blue.
    channels: Vec<(i16, Vec<u8>)>,
    mask: Option<OutMask>,
}

impl OutLayer {
    fn bare(name: &str, rect: Rect, channels: Vec<(i16, Vec<u8>)>) -> Self {
        OutLayer { name: name.to_owned(), rect, blend: NORMAL, opacity: 255, visible: true, section: Section::None, channels, mask: None }
    }

    /// A layer of RGBA pixels (straight alpha) filling `rect`.
    pub fn raster(name: &str, rect: Rect, rgba: &[u8]) -> Self {
        let (w, h) = (rect.width(), rect.height());
        assert_eq!(rgba.len(), w * h * 4, "pixels fill the layer's box");
        if rect.is_empty() {
            return Self::empty(name);
        }
        let plane = |c: usize| {
            rle_channel(w, h, |y, out| {
                let row = &rgba[y * w * 4..(y + 1) * w * 4];
                out.extend(row.chunks_exact(4).map(|p| p[c]));
            })
        };
        Self::bare(name, rect, vec![(-1, plane(3)), (0, plane(0)), (1, plane(1)), (2, plane(2))])
    }

    /// A layer of one colour (RGBA) filling `rect`, packed without ever making its pixels.
    pub fn solid(name: &str, rect: Rect, rgba: [u8; 4]) -> Self {
        let (w, h) = (rect.width(), rect.height());
        if rect.is_empty() {
            return Self::empty(name);
        }
        // Every row is the same, so pack one and repeat it.
        let repeat = |c: usize| {
            let mut one = Vec::new();
            pack_row(&vec![rgba[c]; w], &mut one);
            let mut out = Vec::with_capacity(2 + h * 2 + h * one.len());
            out.extend_from_slice(&1u16.to_be_bytes());
            for _ in 0..h {
                out.extend_from_slice(&(one.len() as u16).to_be_bytes());
            }
            for _ in 0..h {
                out.extend_from_slice(&one);
            }
            out
        };
        Self::bare(name, rect, vec![(-1, repeat(3)), (0, repeat(0)), (1, repeat(1)), (2, repeat(2))])
    }

    /// A layer with nothing on it (an empty paint layer).
    pub fn empty(name: &str) -> Self {
        Self::bare(name, Rect::default(), vec![(-1, empty_channel()), (0, empty_channel()), (1, empty_channel()), (2, empty_channel())])
    }

    /// A group's end marker, to go before its layers.
    pub fn group_end() -> Self {
        let mut l = Self::empty("</Layer group>");
        l.section = Section::End;
        l
    }

    /// A group's heading, to go after its layers.
    pub fn group(name: &str, closed: bool) -> Self {
        let mut l = Self::empty(name);
        l.section = if closed { Section::Closed } else { Section::Open };
        l
    }

    /// A mask, one byte a texel over `rect`; white shows the layer. `default` is what's outside.
    pub fn with_mask(mut self, rect: Rect, default: u8, grey: &[u8]) -> Self {
        let w = rect.width();
        assert_eq!(grey.len(), w * rect.height(), "mask pixels fill the mask's box");
        let data = rle_channel(w, rect.height(), |y, out| out.extend_from_slice(&grey[y * w..(y + 1) * w]));
        self.mask = Some(OutMask { rect, default, data });
        self
    }
}

fn put_u16(out: &mut Vec<u8>, v: u16) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_u32(out: &mut Vec<u8>, v: u32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_be_bytes());
}

fn put_rect(out: &mut Vec<u8>, r: Rect) {
    for v in [r.top, r.left, r.bottom, r.right] {
        put_i32(out, v);
    }
}

/// One tagged block of a layer's extra data. Lengths are kept to a multiple of four, which
/// every reader copes with.
fn put_block(out: &mut Vec<u8>, key: &[u8; 4], mut data: Vec<u8>) {
    while data.len() % 4 != 0 {
        data.push(0);
    }
    out.extend_from_slice(b"8BIM");
    out.extend_from_slice(key);
    put_u32(out, data.len() as u32);
    out.extend_from_slice(&data);
}

/// The name as old Photoshop readers want it: a Pascal string of plain characters, the whole
/// padded to four bytes. The real name goes in a Unicode block beside it.
fn pascal_name(name: &str) -> Vec<u8> {
    let ascii: Vec<u8> = name.chars().map(|c| if c.is_ascii() && !c.is_ascii_control() { c as u8 } else { b'_' }).take(255).collect();
    let mut out = vec![ascii.len() as u8];
    out.extend_from_slice(&ascii);
    while out.len() % 4 != 0 {
        out.push(0);
    }
    out
}

fn record(layer: &OutLayer) -> Vec<u8> {
    let mut out = Vec::new();
    put_rect(&mut out, layer.rect);
    let mask_channel = layer.mask.as_ref().map(|m| (-2i16, m.data.len()));
    let count = layer.channels.len() + mask_channel.is_some() as usize;
    put_u16(&mut out, count as u16);
    for (id, data) in &layer.channels {
        out.extend_from_slice(&id.to_be_bytes());
        put_u32(&mut out, data.len() as u32);
    }
    if let Some((id, len)) = mask_channel {
        out.extend_from_slice(&id.to_be_bytes());
        put_u32(&mut out, len as u32);
    }
    out.extend_from_slice(b"8BIM");
    out.extend_from_slice(&layer.blend);
    out.push(layer.opacity);
    out.push(0);
    // Bit 1: hidden. Bit 3 says bit 4 means something: the pixels don't matter to a group's look.
    let marker = layer.section != Section::None;
    out.push(8 | if layer.visible { 0 } else { 2 } | if marker { 16 } else { 0 });
    out.push(0);

    let mut extra = Vec::new();
    match &layer.mask {
        Some(m) => {
            put_u32(&mut extra, 20);
            put_rect(&mut extra, m.rect);
            extra.push(m.default);
            extra.push(0);
            put_u16(&mut extra, 0);
        }
        None => put_u32(&mut extra, 0),
    }
    // No blending ranges.
    put_u32(&mut extra, 0);
    extra.extend_from_slice(&pascal_name(&layer.name));
    let mut units = Vec::new();
    let utf16: Vec<u16> = layer.name.encode_utf16().collect();
    put_u32(&mut units, utf16.len() as u32);
    for u in utf16 {
        put_u16(&mut units, u);
    }
    put_block(&mut extra, b"luni", units);
    if layer.section != Section::None {
        let mut d = Vec::new();
        put_u32(&mut d, match layer.section {
            Section::Open => 1,
            Section::Closed => 2,
            _ => 3,
        });
        if layer.section != Section::End {
            d.extend_from_slice(b"8BIM");
            d.extend_from_slice(&layer.blend);
        }
        put_block(&mut extra, b"lsct", d);
    }
    put_u32(&mut out, extra.len() as u32);
    out.extend_from_slice(&extra);
    out
}

/// Write a file: `layers` bottom first, and `merged` (RGB, a byte each, `width * height * 3`)
/// as the flattened picture programs without layers show.
pub fn write(out: &mut impl Write, width: u32, height: u32, layers: &[OutLayer], merged: &[u8]) -> Result<()> {
    let (w, h) = (width as usize, height as usize);
    if merged.len() != w * h * 3 {
        bail!("The flattened picture isn't the canvas's size");
    }
    if width > 30000 || height > 30000 {
        bail!("Photoshop files stop at 30000 texels a side");
    }
    let mut info = Vec::new();
    info.extend_from_slice(&(layers.len() as i16).to_be_bytes());
    for l in layers {
        info.extend_from_slice(&record(l));
    }
    for l in layers {
        for (_, data) in &l.channels {
            info.extend_from_slice(data);
        }
        if let Some(m) = &l.mask {
            info.extend_from_slice(&m.data);
        }
    }
    if info.len() % 2 != 0 {
        info.push(0);
    }

    let mut head = Vec::new();
    head.extend_from_slice(b"8BPS");
    put_u16(&mut head, 1);
    head.extend_from_slice(&[0; 6]);
    put_u16(&mut head, 3);
    put_u32(&mut head, height);
    put_u32(&mut head, width);
    put_u16(&mut head, 8);
    // RGB.
    put_u16(&mut head, 3);
    // No colour mode data, no image resources.
    put_u32(&mut head, 0);
    put_u32(&mut head, 0);
    // Layer and mask information: the layers, then no global mask.
    put_u32(&mut head, 4 + info.len() as u32 + 4);
    put_u32(&mut head, info.len() as u32);
    out.write_all(&head)?;
    out.write_all(&info)?;
    out.write_all(&0u32.to_be_bytes())?;

    // The flattened picture: RLE, every channel's row lengths first.
    let planes: Vec<Vec<u8>> = (0..3)
        .map(|c| {
            let mut counts = Vec::with_capacity(h * 2);
            let mut body = Vec::new();
            let mut scratch = Vec::with_capacity(w);
            for y in 0..h {
                scratch.clear();
                scratch.extend(merged[y * w * 3..(y + 1) * w * 3].chunks_exact(3).map(|p| p[c]));
                let before = body.len();
                pack_row(&scratch, &mut body);
                counts.extend_from_slice(&((body.len() - before) as u16).to_be_bytes());
            }
            counts.extend_from_slice(&body);
            counts
        })
        .collect();
    out.write_all(&1u16.to_be_bytes())?;
    // The row lengths of all three come first, then the rows.
    let split = h * 2;
    for p in &planes {
        out.write_all(&p[..split])?;
    }
    for p in &planes {
        out.write_all(&p[split..])?;
    }
    Ok(())
}

// ---------------------------------------------------------------- reading

struct Cursor<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let Some(s) = self.p.checked_add(n).and_then(|e| self.d.get(self.p..e)) else { bail!("The file ends early: it may be cut short") };
        self.p += n;
        Ok(s)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into().expect("two bytes")))
    }

    fn i16(&mut self) -> Result<i16> {
        Ok(self.u16()? as i16)
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().expect("four bytes")))
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }

    fn rect(&mut self) -> Result<Rect> {
        Ok(Rect { top: self.i32()?, left: self.i32()?, bottom: self.i32()?, right: self.i32()? })
    }
}

/// A layer mask as read: where it is and where its bytes are.
pub struct InMask {
    pub rect: Rect,
    /// What's outside `rect`.
    pub default: u8,
    /// The file has the mask switched off.
    pub disabled: bool,
    data: Range<usize>,
}

/// One layer of a file read.
pub struct InLayer {
    pub name: String,
    pub rect: Rect,
    pub blend: [u8; 4],
    pub opacity: u8,
    pub visible: bool,
    pub section: Section,
    /// An adjustment, fill or shape layer: it changes what's under it or draws live, and has
    /// no pixels of its own to bring in.
    pub live: bool,
    pub mask: Option<InMask>,
    channels: Vec<(i16, Range<usize>)>,
}

/// A layer's pixels, RGBA a byte each, straight alpha, over its `rect`.
pub struct Pixels {
    pub rect: Rect,
    pub rgba: Vec<u8>,
}

pub struct Psd {
    data: Vec<u8>,
    pub width: u32,
    pub height: u32,
    depth: u16,
    mode: u16,
    pub layers: Vec<InLayer>,
    /// Where the flattened picture starts, and how many channels it has.
    merged: Option<(usize, usize)>,
}

/// Keys of layers that are settings or shapes, not pixels.
const LIVE_KEYS: [&[u8; 4]; 22] = [
    b"levl", b"curv", b"brit", b"blnc", b"blwh", b"hue ", b"hue2", b"selc", b"mixr", b"grdm", b"phfl", b"expA", b"vibA", b"nvrt", b"post", b"thrs",
    b"SoCo", b"GdFl", b"PtFl", b"vmsk", b"vsms", b"TySh",
];

fn valid_signature(d: &[u8], p: usize) -> bool {
    matches!(d.get(p..p + 4), Some(b"8BIM") | Some(b"8B64"))
}

/// Tagged blocks in `d[range]`: key and data range. A block's length is rounded up to an
/// even number in the spec and to four by most writers; take whichever lands on another block.
fn blocks(d: &[u8], range: Range<usize>) -> Vec<([u8; 4], Range<usize>)> {
    let mut out = Vec::new();
    let mut p = range.start;
    while p + 12 <= range.end && valid_signature(d, p) {
        let key: [u8; 4] = d[p + 4..p + 8].try_into().expect("four bytes");
        let len = u32::from_be_bytes(d[p + 8..p + 12].try_into().expect("four bytes")) as usize;
        let start = p + 12;
        let Some(end) = start.checked_add(len).filter(|&e| e <= range.end) else { break };
        out.push((key, start..end));
        let even = end + end % 2;
        let four = end.next_multiple_of(4);
        p = if even >= range.end || valid_signature(d, even) { even } else { four };
    }
    out
}

fn blend_key(d: &[u8]) -> [u8; 4] {
    d.try_into().unwrap_or(NORMAL)
}

fn parse_layer_info(d: &[u8], c: &mut Cursor, end: usize) -> Result<Vec<InLayer>> {
    let count = c.i16()?.unsigned_abs() as usize;
    let mut layers = Vec::with_capacity(count);
    // The records, then each layer's channel data in the same order.
    let mut sizes: Vec<Vec<(i16, usize)>> = Vec::with_capacity(count);
    for _ in 0..count {
        let rect = c.rect()?;
        let n = c.u16()? as usize;
        let mut chans = Vec::with_capacity(n);
        for _ in 0..n {
            chans.push((c.i16()?, c.u32()? as usize));
        }
        if c.take(4)? != b"8BIM" {
            bail!("A layer in the file isn't in a form Umber reads");
        }
        let blend = blend_key(c.take(4)?);
        let opacity = c.u8()?;
        let _clipping = c.u8()?;
        let flags = c.u8()?;
        let _ = c.u8()?;
        let extra_len = c.u32()? as usize;
        let extra_start = c.p;
        let extra_end = extra_start.checked_add(extra_len).filter(|&e| e <= end).ok_or_else(|| anyhow::anyhow!("The file ends early: it may be cut short"))?;
        // Layer mask.
        let mask_len = c.u32()? as usize;
        let mask_at = c.p;
        let mut mask = None;
        if mask_len >= 20 {
            let rect = c.rect()?;
            let default = c.u8()?;
            let mflags = c.u8()?;
            mask = Some((rect, default, mflags & 2 != 0));
        }
        c.p = mask_at + mask_len;
        let ranges_len = c.u32()? as usize;
        c.p += ranges_len;
        let name_len = c.u8()? as usize;
        let mut name: String = c.take(name_len)?.iter().map(|&b| b as char).collect();
        // The length byte and the name come to a multiple of four.
        c.p += (4 - (1 + name_len) % 4) % 4;
        let mut section = Section::None;
        let mut blend = blend;
        let mut live = false;
        if c.p <= extra_end {
            for (key, r) in blocks(d, c.p..extra_end) {
                let b = &d[r.clone()];
                match &key {
                    b"luni" if b.len() >= 4 => {
                        let n = u32::from_be_bytes(b[..4].try_into().expect("four bytes")) as usize;
                        let units: Vec<u16> = b[4..].chunks_exact(2).take(n).map(|p| u16::from_be_bytes([p[0], p[1]])).collect();
                        let s = String::from_utf16_lossy(&units);
                        name = s.trim_end_matches('\0').to_owned();
                    }
                    b"lsct" | b"lsdk" if b.len() >= 4 => {
                        section = match u32::from_be_bytes(b[..4].try_into().expect("four bytes")) {
                            1 => Section::Open,
                            2 => Section::Closed,
                            3 => Section::End,
                            _ => Section::None,
                        };
                        // The group's own blend mode, when the record's says pass through.
                        if b.len() >= 12 && &b[4..8] == b"8BIM" {
                            blend = blend_key(&b[8..12]);
                        }
                    }
                    k if LIVE_KEYS.contains(&k) => live = true,
                    _ => {}
                }
            }
        }
        c.p = extra_end;
        layers.push(InLayer {
            name,
            rect,
            blend,
            opacity,
            visible: flags & 2 == 0,
            section,
            live,
            mask: mask.map(|(rect, default, disabled)| InMask { rect, default, disabled, data: 0..0 }),
            channels: Vec::new(),
        });
        sizes.push(chans);
    }
    for (layer, chans) in layers.iter_mut().zip(sizes) {
        for (id, len) in chans {
            let start = c.p;
            c.take(len)?;
            if id == -2 {
                if let Some(m) = &mut layer.mask {
                    m.data = start..start + len;
                }
            } else {
                layer.channels.push((id, start..start + len));
            }
        }
    }
    Ok(layers)
}

/// Open a file's bytes: its canvas and layers (their pixels come later, a layer at a time).
pub fn read(data: Vec<u8>) -> Result<Psd> {
    let mut c = Cursor { d: &data, p: 0 };
    if c.take(4).ok() != Some(b"8BPS") {
        bail!("This isn't a Photoshop file");
    }
    match c.u16()? {
        1 => {}
        2 => bail!("This is a large-format Photoshop file (.psb), which Umber doesn't read; save it as a .psd"),
        _ => bail!("This isn't a Photoshop file Umber reads"),
    }
    c.take(6)?;
    let channels = c.u16()? as usize;
    let height = c.u32()?;
    let width = c.u32()?;
    let depth = c.u16()?;
    let mode = c.u16()?;
    if !matches!(depth, 8 | 16) {
        bail!("This file is {depth}-bit; Umber reads 8 and 16-bit ones (Image > Mode in Photoshop, or Krita's layer colour space)");
    }
    if !matches!(mode, 1 | 3) {
        let name = match mode {
            0 => "bitmap",
            2 => "indexed colour",
            4 => "CMYK",
            7 => "multichannel",
            8 => "duotone",
            9 => "Lab",
            _ => "an unknown colour mode",
        };
        bail!("This file is in {name} colour; switch it to RGB first (Image > Mode > RGB Color in Photoshop)");
    }
    if width == 0 || height == 0 || width > 30000 || height > 30000 {
        bail!("This file's canvas is {width} by {height}, which Umber can't use");
    }
    let n = c.u32()? as usize;
    c.take(n)?;
    let n = c.u32()? as usize;
    c.take(n)?;
    let section_len = c.u32()? as usize;
    let section_start = c.p;
    let section_end = section_start.checked_add(section_len).filter(|&e| e <= data.len()).ok_or_else(|| anyhow::anyhow!("The file ends early: it may be cut short"))?;
    let mut layers = Vec::new();
    if section_len > 0 {
        let info_len = c.u32()? as usize;
        let info_end = c.p + info_len;
        if info_len > 0 {
            layers = parse_layer_info(&data, &mut c, info_end.min(section_end))?;
        }
        // Newer files keep their layers in a block of their own (16-bit: Lr16).
        c.p = info_end.min(section_end);
        if layers.is_empty() && c.p + 4 <= section_end {
            let gm = c.u32()? as usize;
            let after = c.p + gm;
            for (key, r) in blocks(&data, after.min(section_end)..section_end) {
                if &key == b"Lr16" || &key == b"Lr32" {
                    let mut lc = Cursor { d: &data, p: r.start };
                    layers = parse_layer_info(&data, &mut lc, r.end)?;
                    break;
                }
            }
        }
    }
    let merged = (section_end + 2 <= data.len()).then_some((section_end, channels));
    Ok(Psd { data, width, height, depth, mode, layers, merged })
}

/// Unpack one channel's bytes (compression marker first) to 8-bit rows, `w` by `h`.
fn decode_channel(d: &[u8], w: usize, h: usize, depth: u16) -> Result<Vec<u8>> {
    if w == 0 || h == 0 {
        return Ok(Vec::new());
    }
    let bps = depth as usize / 8;
    let row = w * bps;
    if d.len() < 2 {
        bail!("The file's pixel data ends early");
    }
    let comp = u16::from_be_bytes([d[0], d[1]]);
    let body = &d[2..];
    let mut raw = vec![0u8; row * h];
    match comp {
        0 => {
            let Some(src) = body.get(..raw.len()) else { bail!("The file's pixel data ends early") };
            raw.copy_from_slice(src);
        }
        1 => {
            if body.len() < h * 2 {
                bail!("The file's pixel data ends early");
            }
            let mut at = h * 2;
            for y in 0..h {
                let n = u16::from_be_bytes([body[y * 2], body[y * 2 + 1]]) as usize;
                let Some(src) = body.get(at..at + n) else { bail!("The file's pixel data ends early") };
                unpack_row(src, &mut raw[y * row..(y + 1) * row])?;
                at += n;
            }
        }
        2 | 3 => {
            use std::io::Read;
            let mut z = flate2::read::ZlibDecoder::new(body);
            z.read_exact(&mut raw).map_err(|_| anyhow::anyhow!("The file's compressed pixel data is damaged"))?;
            if comp == 3 {
                for r in raw.chunks_exact_mut(row) {
                    if bps == 1 {
                        for x in 1..r.len() {
                            r[x] = r[x].wrapping_add(r[x - 1]);
                        }
                    } else {
                        for x in 1..w {
                            let prev = u16::from_be_bytes([r[(x - 1) * 2], r[(x - 1) * 2 + 1]]);
                            let cur = u16::from_be_bytes([r[x * 2], r[x * 2 + 1]]);
                            r[x * 2..x * 2 + 2].copy_from_slice(&cur.wrapping_add(prev).to_be_bytes());
                        }
                    }
                }
            }
        }
        _ => bail!("The file's pixel data is packed a way Umber doesn't read"),
    }
    // 16-bit: keep the high byte.
    Ok(if bps == 2 { raw.chunks_exact(2).map(|p| p[0]).collect() } else { raw })
}

impl Psd {
    fn plane(&self, r: &Range<usize>, rect: Rect) -> Result<Vec<u8>> {
        decode_channel(&self.data[r.clone()], rect.width(), rect.height(), self.depth)
    }

    /// Layer `i`'s pixels as RGBA. A layer with no transparency channel is solid.
    pub fn pixels(&self, i: usize) -> Result<Pixels> {
        let l = &self.layers[i];
        let n = l.rect.width() * l.rect.height();
        let find = |id: i16| l.channels.iter().find(|(c, _)| *c == id).map(|(_, r)| r);
        let alpha = match find(-1) {
            Some(r) => Some(self.plane(r, l.rect)?),
            None => None,
        };
        let grey = self.mode == 1;
        let red = match find(0) {
            Some(r) => self.plane(r, l.rect)?,
            None => vec![0; n],
        };
        let (green, blue) = if grey {
            (None, None)
        } else {
            (
                Some(match find(1) {
                    Some(r) => self.plane(r, l.rect)?,
                    None => vec![0; n],
                }),
                Some(match find(2) {
                    Some(r) => self.plane(r, l.rect)?,
                    None => vec![0; n],
                }),
            )
        };
        let mut rgba = Vec::with_capacity(n * 4);
        for k in 0..n {
            let (r, g, b) = match (&green, &blue) {
                (Some(g), Some(b)) => (red[k], g[k], b[k]),
                _ => (red[k], red[k], red[k]),
            };
            rgba.extend_from_slice(&[r, g, b, alpha.as_ref().map_or(255, |a| a[k])]);
        }
        Ok(Pixels { rect: l.rect, rgba })
    }

    /// Layer `i`'s mask over its own box, if it has one that's switched on.
    pub fn mask(&self, i: usize) -> Result<Option<(Rect, u8, Vec<u8>)>> {
        let Some(m) = self.layers[i].mask.as_ref().filter(|m| !m.disabled) else { return Ok(None) };
        let grey = if m.rect.is_empty() || m.data.is_empty() { Vec::new() } else { self.plane(&m.data, m.rect)? };
        Ok(Some((m.rect, m.default, grey)))
    }

    /// The flattened picture, for a file with no layers.
    pub fn flattened(&self) -> Result<Pixels> {
        let Some((at, channels)) = self.merged else { bail!("This file has no layers and no picture") };
        let (w, h) = (self.width as usize, self.height as usize);
        let bps = self.depth as usize / 8;
        let comp = u16::from_be_bytes([self.data[at], self.data[at + 1]]);
        let body = &self.data[at + 2..];
        let wanted = if self.mode == 1 { 1 } else { 3 };
        if channels < wanted {
            bail!("This file's picture is missing channels");
        }
        // Make each channel look like a layer channel: its own marker, then its bytes.
        let mut planes: Vec<Vec<u8>> = Vec::new();
        match comp {
            0 => {
                let each = w * h * bps;
                for c in 0..channels.min(4) {
                    let Some(src) = body.get(c * each..(c + 1) * each) else { bail!("The file's picture ends early") };
                    let mut d = 0u16.to_be_bytes().to_vec();
                    d.extend_from_slice(src);
                    planes.push(decode_channel(&d, w, h, self.depth)?);
                }
            }
            1 => {
                // All row lengths come first, then every channel's rows.
                let counts = channels * h * 2;
                if body.len() < counts {
                    bail!("The file's picture ends early");
                }
                let mut at = counts;
                for c in 0..channels.min(4) {
                    let mut d = 1u16.to_be_bytes().to_vec();
                    d.extend_from_slice(&body[c * h * 2..(c + 1) * h * 2]);
                    let mut total = 0usize;
                    for y in 0..h {
                        total += u16::from_be_bytes([body[(c * h + y) * 2], body[(c * h + y) * 2 + 1]]) as usize;
                    }
                    let Some(rows) = body.get(at..at + total) else { bail!("The file's picture ends early") };
                    d.extend_from_slice(rows);
                    at += total;
                    planes.push(decode_channel(&d, w, h, self.depth)?);
                }
            }
            _ => bail!("This file has no layers, and its picture is packed a way Umber doesn't read"),
        }
        let mut rgba = Vec::with_capacity(w * h * 4);
        for k in 0..w * h {
            let (r, g, b) = if self.mode == 1 { (planes[0][k], planes[0][k], planes[0][k]) } else { (planes[0][k], planes[1][k], planes[2][k]) };
            let a = if channels > wanted { planes[wanted][k] } else { 255 };
            rgba.extend_from_slice(&[r, g, b, a]);
        }
        Ok(Pixels { rect: Rect::of_size(self.width, self.height), rgba })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gradient(w: usize, h: usize) -> Vec<u8> {
        (0..w * h).flat_map(|i| [(i % w) as u8 * 7, (i / w) as u8 * 11, 200, if i % 5 == 0 { 0 } else { 255 }]).collect()
    }

    #[test]
    fn packbits_round_trips() {
        let rows: [Vec<u8>; 5] = [vec![], vec![7; 300], (0..=255).collect(), vec![1, 1, 2, 2, 2, 2, 3, 4, 4, 4, 5], (0..500).map(|i| (i / 3 % 7) as u8).collect()];
        for row in rows {
            let mut packed = Vec::new();
            pack_row(&row, &mut packed);
            let mut back = vec![0; row.len()];
            unpack_row(&packed, &mut back).expect("unpacks");
            assert_eq!(back, row);
        }
    }

    fn file(layers: &[OutLayer], w: u32, h: u32) -> Vec<u8> {
        let merged: Vec<u8> = (0..w * h * 3).map(|i| (i % 251) as u8).collect();
        let mut out = Vec::new();
        write(&mut out, w, h, layers, &merged).expect("writes");
        out
    }

    #[test]
    fn layers_round_trip() {
        let (w, h) = (40u32, 30u32);
        let px = gradient(12, 9);
        let rect = Rect { top: 5, left: 3, bottom: 14, right: 15 };
        let mask: Vec<u8> = (0..(w * h) as usize).map(|i| (i % 256) as u8).collect();
        let mut multiply = OutLayer::raster("Rust \u{2013} caf\u{e9}", rect, &px).with_mask(Rect::of_size(w, h), 255, &mask);
        multiply.blend = *b"mul ";
        multiply.opacity = 128;
        multiply.visible = false;
        let mut under = OutLayer::solid("Fill", Rect::of_size(w, h), [10, 20, 30, 255]);
        under.opacity = 255;
        let layers = [OutLayer::group_end(), under, multiply, OutLayer::empty("Nothing"), OutLayer::group("Folder", false)];
        let psd = read(file(&layers, w, h)).expect("reads");
        assert_eq!((psd.width, psd.height), (w, h));
        assert_eq!(psd.layers.len(), 5);
        let names: Vec<&str> = psd.layers.iter().map(|l| l.name.as_str()).collect();
        assert_eq!(names, ["</Layer group>", "Fill", "Rust \u{2013} caf\u{e9}", "Nothing", "Folder"]);
        assert_eq!(psd.layers[0].section, Section::End);
        assert_eq!(psd.layers[4].section, Section::Open);
        assert_eq!(psd.layers[2].blend, *b"mul ");
        assert_eq!(psd.layers[2].opacity, 128);
        assert!(!psd.layers[2].visible && psd.layers[1].visible);
        assert!(psd.layers[3].rect.is_empty());

        let fill = psd.pixels(1).expect("fill pixels");
        assert_eq!(fill.rect, Rect::of_size(w, h));
        assert!(fill.rgba.chunks_exact(4).all(|p| p == [10, 20, 30, 255]));
        let got = psd.pixels(2).expect("layer pixels");
        assert_eq!(got.rect, rect);
        assert_eq!(got.rgba, px);
        let (mrect, default, grey) = psd.mask(2).expect("mask reads").expect("has a mask");
        assert_eq!((mrect, default), (Rect::of_size(w, h), 255));
        assert_eq!(grey, mask);
        assert!(psd.mask(1).expect("reads").is_none());
        // Its flattened picture reads back too.
        let flat = psd.flattened().expect("flat");
        assert_eq!(flat.rgba[..4], [0, 1, 2, 255]);
    }

    #[test]
    fn groups_keep_their_blend_mode() {
        let mut g = OutLayer::group("Wear", true);
        g.blend = *b"scrn";
        let layers = [OutLayer::group_end(), g];
        let psd = read(file(&layers, 4, 4)).expect("reads");
        assert_eq!(psd.layers[1].section, Section::Closed);
        assert_eq!(psd.layers[1].blend, *b"scrn");
    }

    #[test]
    fn rejects_what_it_cannot_read() {
        assert!(read(b"not a photoshop file".to_vec()).is_err());
        let ok = file(&[OutLayer::empty("a")], 4, 4);
        assert!(read(ok[..40].to_vec()).is_err());
        let mut cmyk = ok.clone();
        cmyk[24..26].copy_from_slice(&4u16.to_be_bytes());
        let err = read(cmyk).err().expect("fails").to_string();
        assert!(err.contains("CMYK"), "{err}");
        let mut deep = ok;
        deep[22..24].copy_from_slice(&32u16.to_be_bytes());
        assert!(read(deep).is_err());
    }

    /// UMBER_PSD_READ=some.psd lists what a file from another program holds.
    #[test]
    fn reads_a_file_from_another_program() {
        let Some(path) = std::env::var_os("UMBER_PSD_READ") else { return };
        let psd = read(std::fs::read(path).expect("file")).expect("reads");
        eprintln!("{} by {}", psd.width, psd.height);
        for (i, l) in psd.layers.iter().enumerate() {
            let m = psd.mask(i).expect("mask reads").map(|(r, d, g)| format!("mask {r:?} default {d} bytes {}", g.len()));
            let px = psd.pixels(i).expect("pixels");
            let opaque = px.rgba.chunks_exact(4).filter(|p| p[3] > 0).count();
            eprintln!("{:>2} {:?} {:?} {} blend {} opacity {} visible {} live {} rect {:?} opaque {opaque} {m:?}", i, l.name, l.section, l.channels.len(), String::from_utf8_lossy(&l.blend), l.opacity, l.visible, l.live, l.rect);
        }
    }

    #[test]
    fn zip_and_16_bit_channels_decode() {
        use std::io::Write as _;
        // 3 by 2, 16-bit, zip with prediction: the first column then differences.
        let words: [u16; 6] = [100, 5, 5, 60000, 1, 1];
        let mut raw = Vec::new();
        for row in words.chunks(3) {
            raw.extend_from_slice(&row[0].to_be_bytes());
            for x in 1..3 {
                raw.extend_from_slice(&row[x].to_be_bytes());
            }
        }
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
        z.write_all(&raw).expect("compresses");
        let mut d = 3u16.to_be_bytes().to_vec();
        d.extend_from_slice(&z.finish().expect("done"));
        let got = decode_channel(&d, 3, 2, 16).expect("decodes");
        let sums = |row: &[u16]| {
            let a = row[0];
            let b = a.wrapping_add(row[1]);
            [a, b, b.wrapping_add(row[2])]
        };
        let want: Vec<u8> = words.chunks(3).flat_map(sums).map(|v| (v >> 8) as u8).collect();
        assert_eq!(got, want);
    }
}
