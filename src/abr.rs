//! Photoshop brush files (.abr): the sampled tips in them, with the name, spacing and angle
//! Photoshop saved beside each. Version 6 and later (Photoshop CS2 on) keep a tip as a
//! greyscale picture in a `samp` block and its settings in a `desc` block of named values;
//! this reads both. Only the shape of the tip and how its dabs sit along the stroke map onto
//! Umber's brush (its pressure curves, dual brush and texture settings don't), so that is what
//! comes across. Older files (versions 1 and 2) and the brushes Photoshop draws itself, with no
//! picture, are left out.

use anyhow::{Result, bail};

/// A tip from a brush file.
#[derive(Clone, Debug, PartialEq)]
pub struct Tip {
    /// What Photoshop called the brush, if it said.
    pub name: Option<String>,
    pub width: u32,
    pub height: u32,
    /// One byte a texel, 255 where the tip paints.
    pub grey: Vec<u8>,
    /// Gap between dabs as a share of the size (1 is a diameter), if saved.
    pub spacing: Option<f32>,
    /// Degrees.
    pub angle: Option<f32>,
}

struct Reader<'a> {
    d: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self.at.checked_add(n).filter(|&e| e <= self.d.len());
        let Some(end) = end else { bail!("the file ends early") };
        let out = &self.d[self.at..end];
        self.at = end;
        Ok(out)
    }

    fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_be_bytes(self.take(2)?.try_into()?))
    }

    fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into()?))
    }

    fn i32(&mut self) -> Result<i32> {
        Ok(i32::from_be_bytes(self.take(4)?.try_into()?))
    }

    fn f64(&mut self) -> Result<f64> {
        Ok(f64::from_be_bytes(self.take(8)?.try_into()?))
    }

    /// Text as a length in characters, then UTF-16.
    fn unicode(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let raw = self.take(n.checked_mul(2).unwrap_or(usize::MAX))?;
        let units: Vec<u16> = raw.chunks_exact(2).map(|c| u16::from_be_bytes([c[0], c[1]])).collect();
        Ok(String::from_utf16_lossy(&units).trim_end_matches('\0').to_owned())
    }

    /// A name: four bytes, or a length and that many.
    fn key(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        let n = if n == 0 { 4 } else { n };
        Ok(String::from_utf8_lossy(self.take(n)?).into_owned())
    }
}

/// What a brush's descriptor said that Umber uses.
#[derive(Default, Debug, Clone)]
struct Settings {
    name: Option<String>,
    /// The picture's id, as it's keyed in the `samp` block.
    sample: Option<String>,
    spacing: Option<f32>,
    angle: Option<f32>,
}

/// A value in a descriptor, kept only as far as the brush needs it.
#[derive(Debug, Clone)]
enum Value {
    Text(String),
    Number(f64),
    Object(Vec<(String, Value)>),
    List(Vec<Value>),
    Other,
}

fn value(r: &mut Reader, kind: &str) -> Result<Value> {
    Ok(match kind {
        "Objc" | "GlbO" => Value::Object(descriptor(r)?),
        "VlLs" => {
            let n = r.u32()?;
            let mut items = Vec::new();
            for _ in 0..n.min(100_000) {
                let k = String::from_utf8_lossy(r.take(4)?).into_owned();
                items.push(value(r, &k)?);
            }
            Value::List(items)
        }
        "doub" => Value::Number(r.f64()?),
        "UntF" => {
            r.take(4)?;
            Value::Number(r.f64()?)
        }
        "TEXT" => Value::Text(r.unicode()?),
        "long" => Value::Number(r.i32()? as f64),
        "comp" => {
            r.take(8)?;
            Value::Other
        }
        "bool" => Value::Number(r.u8()? as f64),
        "enum" => {
            r.key()?;
            r.key()?;
            Value::Other
        }
        "type" | "GlbC" | "Clss" => {
            r.unicode()?;
            r.key()?;
            Value::Other
        }
        "tdta" => {
            let n = r.u32()? as usize;
            r.take(n)?;
            Value::Other
        }
        "alis" => {
            let n = r.u32()? as usize;
            r.take(n)?;
            Value::Other
        }
        other => bail!("a value of a kind ({other}) this doesn't know"),
    })
}

fn descriptor(r: &mut Reader) -> Result<Vec<(String, Value)>> {
    r.unicode()?;
    r.key()?;
    let n = r.u32()?;
    let mut items = Vec::new();
    for _ in 0..n.min(100_000) {
        let key = r.key()?;
        let kind = String::from_utf8_lossy(r.take(4)?).into_owned();
        items.push((key, value(r, &kind)?));
    }
    Ok(items)
}

fn number(items: &[(String, Value)], key: &str) -> Option<f64> {
    items.iter().find(|(k, _)| k == key).and_then(|(_, v)| if let Value::Number(n) = v { Some(*n) } else { None })
}

fn text(items: &[(String, Value)], key: &str) -> Option<String> {
    items.iter().find(|(k, _)| k == key).and_then(|(_, v)| if let Value::Text(t) = v { Some(t.clone()) } else { None })
}

/// Every brush in the descriptor's tree: an object with `sampledData` in it.
fn gather(items: &[(String, Value)], name: Option<&str>, out: &mut Vec<Settings>) {
    let own = text(items, "Nm  ").or_else(|| name.map(str::to_owned));
    if let Some(sample) = text(items, "sampledData") {
        out.push(Settings {
            name: own.clone().filter(|n| !n.is_empty()),
            sample: Some(sample),
            spacing: number(items, "Spcn").map(|s| (s / 100.0) as f32),
            angle: number(items, "Angl").map(|a| a as f32),
        });
        return;
    }
    for (_, v) in items {
        match v {
            Value::Object(o) => gather(o, own.as_deref(), out),
            Value::List(l) => {
                for v in l {
                    if let Value::Object(o) = v {
                        gather(o, own.as_deref(), out);
                    }
                }
            }
            _ => {}
        }
    }
}

fn unpack_bits(src: &[u8], want: usize) -> Result<Vec<u8>> {
    let mut out = Vec::with_capacity(want);
    let mut i = 0;
    while out.len() < want {
        let Some(&n) = src.get(i) else { bail!("a row of the picture ends early") };
        i += 1;
        let n = n as i8;
        if n >= 0 {
            let run = n as usize + 1;
            let Some(bytes) = src.get(i..i + run) else { bail!("a row of the picture ends early") };
            out.extend_from_slice(bytes);
            i += run;
        } else if n != -128 {
            let Some(&b) = src.get(i) else { bail!("a row of the picture ends early") };
            i += 1;
            out.extend(std::iter::repeat_n(b, (1 - n as isize) as usize));
        }
    }
    out.truncate(want);
    Ok(out)
}

/// One `samp` item: its id and the picture.
fn sample(item: &[u8], sub: u16) -> Result<(String, u32, u32, Vec<u8>)> {
    let mut r = Reader { d: item, at: 0 };
    let n = r.u8()? as usize;
    let key = String::from_utf8_lossy(r.take(n)?).into_owned();
    r.take(if sub == 1 { 10 } else { 264 })?;
    let (top, left, bottom, right) = (r.i32()?, r.i32()?, r.i32()?, r.i32()?);
    let depth = r.u16()?;
    let compression = r.u8()?;
    let (w, h) = (right.saturating_sub(left), bottom.saturating_sub(top));
    if w <= 0 || h <= 0 || w > 16_384 || h > 16_384 {
        bail!("a tip with a size of {w} by {h}");
    }
    let (w, h) = (w as usize, h as usize);
    let bytes = match depth {
        8 => 1,
        16 => 2,
        d => bail!("a tip with {d} bits to a texel"),
    };
    let row = w * bytes;
    let mut data = Vec::with_capacity(row * h);
    match compression {
        0 => data.extend_from_slice(r.take(row * h)?),
        1 => {
            let lengths: Vec<usize> = (0..h).map(|_| r.u16().map(|l| l as usize)).collect::<Result<_>>()?;
            for l in lengths {
                data.extend(unpack_bits(r.take(l)?, row)?);
            }
        }
        c => bail!("a tip packed in a way ({c}) this doesn't know"),
    }
    // Sixteen bits keep their high byte.
    let grey = if bytes == 2 { data.chunks_exact(2).map(|p| p[0]).collect() } else { data };
    Ok((key, w as u32, h as u32, grey))
}

/// The sampled tips in a brush file's bytes, in the order they're saved.
pub fn read(bytes: &[u8]) -> Result<Vec<Tip>> {
    let mut r = Reader { d: bytes, at: 0 };
    let version = r.u16()?;
    let sub = r.u16()?;
    if version < 6 {
        bail!("this is an old (version {version}) brush file; Umber reads the ones Photoshop CS2 and later saved");
    }
    let mut samples = Vec::new();
    let mut settings = Vec::new();
    while r.at + 12 <= bytes.len() {
        if r.take(4)? != b"8BIM" {
            break;
        }
        let tag = r.take(4)?.to_vec();
        let len = r.u32()? as usize;
        let block = r.take(len)?;
        r.at = (r.at + 3) & !3;
        match &tag[..] {
            b"samp" => {
                let mut b = Reader { d: block, at: 0 };
                while b.at + 4 <= block.len() {
                    let n = b.u32()? as usize;
                    let item = b.take(n)?;
                    b.at = (b.at + 3) & !3;
                    // A tip that won't read is left out; the rest still come.
                    if let Ok(s) = sample(item, sub) {
                        samples.push(s);
                    }
                }
            }
            b"desc" => {
                let mut d = Reader { d: block, at: 4 };
                if let Ok(items) = descriptor(&mut d) {
                    gather(&items, None, &mut settings);
                }
            }
            _ => {}
        }
    }
    if samples.is_empty() {
        bail!("there are no sampled brush tips in this file");
    }
    Ok(samples
        .into_iter()
        .map(|(key, width, height, grey)| {
            let s = settings.iter().find(|s| s.sample.as_deref() == Some(key.as_str()));
            Tip { name: s.and_then(|s| s.name.clone()), width, height, grey, spacing: s.and_then(|s| s.spacing), angle: s.and_then(|s| s.angle) }
        })
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn be32(v: &mut Vec<u8>, n: u32) {
        v.extend(n.to_be_bytes());
    }

    fn unicode(v: &mut Vec<u8>, s: &str) {
        be32(v, s.encode_utf16().count() as u32 + 1);
        for u in s.encode_utf16().chain([0]) {
            v.extend(u.to_be_bytes());
        }
    }

    fn key(v: &mut Vec<u8>, k: &str) {
        if k.len() == 4 {
            be32(v, 0);
        } else {
            be32(v, k.len() as u32);
        }
        v.extend(k.as_bytes());
    }

    /// An item: the key, then a 4 x 3 picture of `rows`, packed or not.
    fn item(id: &str, rows: [[u8; 4]; 3], packed: bool) -> Vec<u8> {
        let mut v = vec![id.len() as u8];
        v.extend(id.as_bytes());
        v.extend([0; 264]);
        for n in [0i32, 0, 3, 4] {
            v.extend(n.to_be_bytes());
        }
        v.extend(8i16.to_be_bytes());
        v.push(packed as u8);
        if packed {
            // Each row as one literal run.
            for _ in 0..3 {
                v.extend(5u16.to_be_bytes());
            }
            for r in rows {
                v.push(3);
                v.extend(r);
            }
        } else {
            for r in rows {
                v.extend(r);
            }
        }
        v
    }

    fn file(items: &[Vec<u8>], desc: Option<Vec<u8>>) -> Vec<u8> {
        let mut f = Vec::new();
        f.extend(6u16.to_be_bytes());
        f.extend(2u16.to_be_bytes());
        let mut samp = Vec::new();
        for i in items {
            be32(&mut samp, i.len() as u32);
            samp.extend(i);
            while samp.len() % 4 != 0 {
                samp.push(0);
            }
        }
        f.extend(b"8BIMsamp");
        be32(&mut f, samp.len() as u32);
        f.extend(samp);
        if let Some(d) = desc {
            f.extend(b"8BIMdesc");
            be32(&mut f, d.len() as u32);
            f.extend(d);
        }
        f
    }

    /// A brush file with two small tips and no settings.
    pub(crate) fn sample_file() -> Vec<u8> {
        let a = [[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]];
        file(&[item("aaaa-1", a, false), item("bbbb-2", a, true)], None)
    }

    #[test]
    fn reads_raw_and_packed_tips() {
        let a = [[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]];
        let f = file(&[item("aaaa-1", a, false), item("bbbb-2", a, true)], None);
        let tips = read(&f).unwrap();
        assert_eq!(tips.len(), 2);
        for t in &tips {
            assert_eq!((t.width, t.height), (4, 3));
            assert_eq!(t.grey, (0..12).collect::<Vec<u8>>());
            assert_eq!(t.name, None);
        }
    }

    #[test]
    fn packed_runs_repeat() {
        assert_eq!(unpack_bits(&[(-3i8) as u8, 7, 1, 1, 2], 6).unwrap(), vec![7, 7, 7, 7, 1, 2]);
        assert!(unpack_bits(&[5, 1], 6).is_err(), "a row that stops short is an error");
    }

    #[test]
    fn names_and_spacing_come_from_the_descriptor() {
        // { Brsh: [ { Nm: "Rough chalk", Brsh: { sampledData: "bbbb-2", Spcn: 35 %, Angl: 20 } } ] }
        let mut d = Vec::new();
        be32(&mut d, 16);
        unicode(&mut d, "");
        key(&mut d, "null");
        be32(&mut d, 1);
        key(&mut d, "Brsh");
        d.extend(b"VlLs");
        be32(&mut d, 1);
        d.extend(b"Objc");
        unicode(&mut d, "");
        key(&mut d, "Brsh");
        be32(&mut d, 2);
        key(&mut d, "Nm  ");
        d.extend(b"TEXT");
        unicode(&mut d, "Rough chalk");
        key(&mut d, "Brsh");
        d.extend(b"Objc");
        unicode(&mut d, "");
        key(&mut d, "sampledBrush");
        be32(&mut d, 3);
        key(&mut d, "sampledData");
        d.extend(b"TEXT");
        unicode(&mut d, "bbbb-2");
        key(&mut d, "Spcn");
        d.extend(b"UntF");
        d.extend(b"#Prc");
        d.extend(35.0f64.to_be_bytes());
        key(&mut d, "Angl");
        d.extend(b"UntF");
        d.extend(b"#Ang");
        d.extend(20.0f64.to_be_bytes());
        let a = [[0, 1, 2, 3], [4, 5, 6, 7], [8, 9, 10, 11]];
        let f = file(&[item("aaaa-1", a, false), item("bbbb-2", a, true)], Some(d));
        let tips = read(&f).unwrap();
        assert_eq!(tips[0].name, None);
        assert_eq!(tips[1].name.as_deref(), Some("Rough chalk"));
        assert_eq!(tips[1].spacing, Some(0.35));
        assert_eq!(tips[1].angle, Some(20.0));
    }

    #[test]
    fn what_is_not_a_brush_file_says_so() {
        assert!(read(b"nope").is_err());
        assert!(read(&[0, 2, 0, 1, 0, 0]).unwrap_err().to_string().contains("old"));
        let truncated = file(&[item("aaaa-1", [[0; 4]; 3], false)], None);
        assert!(read(&truncated[..truncated.len() - 20]).is_err());
    }

    /// Reads the file in `UMBER_ABR_TEST` and writes each tip as a PNG into `UMBER_ABR_OUT`.
    #[test]
    #[ignore]
    fn dump_a_real_file() {
        let (Some(f), Some(out)) = (std::env::var_os("UMBER_ABR_TEST"), std::env::var_os("UMBER_ABR_OUT")) else { return };
        let tips = read(&std::fs::read(f).unwrap()).unwrap();
        for (i, t) in tips.iter().enumerate().take(24) {
            println!("{i}: {:?} {}x{} spacing {:?} angle {:?}", t.name, t.width, t.height, t.spacing, t.angle);
            image::GrayImage::from_raw(t.width, t.height, t.grey.clone()).unwrap().save(std::path::Path::new(&out).join(format!("{i}.png"))).unwrap();
        }
    }
}
