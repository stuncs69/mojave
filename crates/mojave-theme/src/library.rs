use std::borrow::Cow;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, BufReader, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use image::imageops::{self, FilterType};
use image::metadata::Orientation;
use image::{DynamicImage, ImageBuffer, ImageDecoder, ImageFormat, ImageReader, Limits, Rgba};
use mojave_core::wallpaper::{Scaling, valid_imported_id};

pub const MAX_FILE_BYTES: u64 = 64 * 1024 * 1024;
pub const MAX_SIDE: u32 = 16_384;
pub const MAX_PIXELS: u64 = 80_000_000;
pub const LETTERBOX: [u8; 3] = [0x10, 0x11, 0x13];

const MAX_ALLOC: u64 = 1 << 30;
const INDEX_FILE: &str = "index.tsv";
const MAX_NAME_CHARS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Png,
    Jpeg,
    WebP,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Format::Png => "png",
            Format::Jpeg => "jpg",
            Format::WebP => "webp",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Format::Png => "PNG",
            Format::Jpeg => "JPEG",
            Format::WebP => "WebP",
        }
    }

    fn from_extension(ext: &str) -> Option<Format> {
        [Format::Png, Format::Jpeg, Format::WebP].into_iter().find(|f| f.extension() == ext)
    }

    fn image_format(self) -> ImageFormat {
        match self {
            Format::Png => ImageFormat::Png,
            Format::Jpeg => ImageFormat::Jpeg,
            Format::WebP => ImageFormat::WebP,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Imported {
    pub id: String,
    pub name: String,
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub path: PathBuf,
}

#[derive(Debug)]
pub enum ImageError {
    Io(io::Error),
    TooLarge(String),
    Unsupported,
    Corrupt(String),
}

impl fmt::Display for ImageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ImageError::Io(e) => write!(f, "{e}"),
            ImageError::TooLarge(what) => write!(f, "too large: {what}"),
            ImageError::Unsupported => f.write_str("not a PNG, JPEG or WebP image"),
            ImageError::Corrupt(e) => write!(f, "damaged image: {e}"),
        }
    }
}

impl std::error::Error for ImageError {}

impl From<io::Error> for ImageError {
    fn from(e: io::Error) -> Self {
        ImageError::Io(e)
    }
}

fn convert(e: image::ImageError) -> ImageError {
    match e {
        image::ImageError::Limits(_) => ImageError::TooLarge("the image needs more memory than allowed".into()),
        image::ImageError::Unsupported(_) => ImageError::Unsupported,
        image::ImageError::IoError(e) => ImageError::Corrupt(e.to_string()),
        other => ImageError::Corrupt(other.to_string()),
    }
}

pub struct Library {
    dir: PathBuf,
}

impl Library {
    pub fn open_default() -> Library {
        Library::at(mojave_core::paths::wallpaper_dir())
    }

    pub fn at(dir: PathBuf) -> Library {
        Library { dir }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn import(&self, src: &Path) -> Result<Imported, ImageError> {
        let bytes = read_limited(src)?;
        let picture = decode_bytes(&bytes)?;
        let format = sniff(&bytes).ok_or(ImageError::Unsupported)?;
        let id = content_id(&bytes);
        self.create_dir()?;
        let path = self.file(&id, format);
        if fs::read(&path).ok().as_deref() != Some(&bytes) {
            write_atomic(&self.dir, &path, &bytes)?;
        }
        let name = src.file_stem().map(|s| display_name(&s.to_string_lossy())).filter(|n| !n.is_empty());
        let mut index = self.read_index();
        let entry = match index.iter_mut().find(|e| e.id == id) {
            Some(e) => e,
            None => {
                index.push(Entry { id: id.clone(), format, width: 0, height: 0, name: String::new() });
                index.last_mut().expect("just pushed")
            }
        };
        entry.format = format;
        entry.width = picture.width;
        entry.height = picture.height;
        if entry.name.is_empty() {
            entry.name = name.unwrap_or_else(|| id.clone());
        }
        let name = entry.name.clone();
        self.write_index(&index)?;
        Ok(Imported { id, name, format, width: picture.width, height: picture.height, path })
    }

    pub fn list(&self) -> Vec<Imported> {
        let index = self.read_index();
        let Ok(entries) = fs::read_dir(&self.dir) else { return Vec::new() };
        let mut out: Vec<Imported> = entries
            .flatten()
            .filter_map(|e| {
                let file = e.file_name().into_string().ok()?;
                let (id, ext) = file.split_once('.')?;
                let format = Format::from_extension(ext)?;
                self.describe(&index, id, format)
            })
            .collect();
        out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()).then_with(|| a.id.cmp(&b.id)));
        out
    }

    pub fn get(&self, id: &str) -> Option<Imported> {
        if !valid_imported_id(id) {
            return None;
        }
        let index = self.read_index();
        [Format::Png, Format::Jpeg, Format::WebP]
            .into_iter()
            .find(|f| self.file(id, *f).is_file())
            .and_then(|format| self.describe(&index, id, format))
    }

    pub fn remove(&self, id: &str) -> io::Result<()> {
        if !valid_imported_id(id) {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("`{id}` is not an imported wallpaper id")));
        }
        for format in [Format::Png, Format::Jpeg, Format::WebP] {
            match fs::remove_file(self.file(id, format)) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        let mut index = self.read_index();
        let before = index.len();
        index.retain(|e| e.id != id);
        if index.len() != before { self.write_index(&index) } else { Ok(()) }
    }

    fn file(&self, id: &str, format: Format) -> PathBuf {
        self.dir.join(format!("{id}.{}", format.extension()))
    }

    fn create_dir(&self) -> io::Result<()> {
        let mut builder = fs::DirBuilder::new();
        builder.recursive(true);
        #[cfg(unix)]
        std::os::unix::fs::DirBuilderExt::mode(&mut builder, 0o700);
        builder.create(&self.dir)
    }

    fn describe(&self, index: &[Entry], id: &str, format: Format) -> Option<Imported> {
        if !valid_imported_id(id) {
            return None;
        }
        let path = self.file(id, format);
        if !path.is_file() {
            return None;
        }
        let known = index.iter().find(|e| e.id == id && e.width > 0 && e.height > 0);
        let (width, height) = match known {
            Some(e) => (e.width, e.height),
            None => header_dimensions(&path, format)?,
        };
        let name =
            index.iter().find(|e| e.id == id && !e.name.is_empty()).map_or_else(|| id.to_owned(), |e| e.name.clone());
        Some(Imported { id: id.to_owned(), name, format, width, height, path })
    }

    fn read_index(&self) -> Vec<Entry> {
        let Ok(text) = fs::read_to_string(self.dir.join(INDEX_FILE)) else { return Vec::new() };
        text.lines().filter_map(Entry::parse).collect()
    }

    fn write_index(&self, index: &[Entry]) -> io::Result<()> {
        let mut text = String::new();
        for e in index {
            text.push_str(&e.line());
            text.push('\n');
        }
        write_atomic(&self.dir, &self.dir.join(INDEX_FILE), text.as_bytes())
    }
}

#[derive(Debug, Clone)]
struct Entry {
    id: String,
    format: Format,
    width: u32,
    height: u32,
    name: String,
}

impl Entry {
    fn parse(line: &str) -> Option<Entry> {
        let mut parts = line.splitn(5, '\t');
        let id = parts.next().filter(|id| valid_imported_id(id))?.to_owned();
        let format = Format::from_extension(parts.next()?)?;
        let width = parts.next()?.parse().ok()?;
        let height = parts.next()?.parse().ok()?;
        let name = display_name(parts.next()?);
        Some(Entry { id, format, width, height, name })
    }

    fn line(&self) -> String {
        format!("{}\t{}\t{}\t{}\t{}", self.id, self.format.extension(), self.width, self.height, self.name)
    }
}

fn display_name(stem: &str) -> String {
    let cleaned: String = stem.chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
    cleaned.trim().chars().take(MAX_NAME_CHARS).collect::<String>().trim_end().to_owned()
}

fn content_id(bytes: &[u8]) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash = (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash ^= bytes.len() as u64;
    hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    format!("{hash:016x}")
}

fn read_limited(path: &Path) -> Result<Vec<u8>, ImageError> {
    let file = File::open(path)?;
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(ImageError::Io(io::Error::new(io::ErrorKind::InvalidInput, "not a regular file")));
    }
    if meta.len() > MAX_FILE_BYTES {
        return Err(ImageError::TooLarge(format!("{} MiB file", meta.len() >> 20)));
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ImageError::TooLarge("file".into()));
    }
    Ok(bytes)
}

fn write_atomic(dir: &Path, dest: &Path, bytes: &[u8]) -> io::Result<()> {
    static SEQ: AtomicU32 = AtomicU32::new(0);
    let name = dest.file_name().ok_or_else(|| io::Error::other("no file name"))?;
    let tmp = dir.join(format!(
        ".{}.{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> io::Result<()> {
        let mut file = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, dest)?;
        #[cfg(unix)]
        File::open(dir).and_then(|d| d.sync_all())?;
        Ok(())
    };
    let result = write();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result
}

fn header_dimensions(path: &Path, format: Format) -> Option<(u32, u32)> {
    let reader = ImageReader::with_format(BufReader::new(File::open(path).ok()?), format.image_format());
    reader.into_dimensions().ok()
}

pub fn sniff(bytes: &[u8]) -> Option<Format> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some(Format::Png)
    } else if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some(Format::Jpeg)
    } else if bytes.len() >= 12 && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some(Format::WebP)
    } else {
        None
    }
}

fn jpeg_complete(bytes: &[u8]) -> bool {
    let mut i = 2;
    while i + 1 < bytes.len() {
        if bytes[i] != 0xff {
            return false;
        }
        let marker = bytes[i + 1];
        match marker {
            0xff => i += 1,
            0xd9 => return true,
            0x01 | 0xd0..=0xd8 => i += 2,
            _ => {
                let Some(len) = bytes.get(i + 2..i + 4).map(|l| usize::from(l[0]) << 8 | usize::from(l[1])) else {
                    return false;
                };
                if len < 2 {
                    return false;
                }
                i += 2 + len;
                if marker == 0xda {
                    while i + 1 < bytes.len() && !(bytes[i] == 0xff && !matches!(bytes[i + 1], 0x00 | 0xd0..=0xd7)) {
                        i += 1;
                    }
                }
            }
        }
    }
    false
}

pub fn decode(path: &Path) -> Result<Picture, ImageError> {
    decode_bytes(&read_limited(path)?)
}

pub fn decode_bytes(bytes: &[u8]) -> Result<Picture, ImageError> {
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(ImageError::TooLarge("file".into()));
    }
    let format = sniff(bytes).ok_or(ImageError::Unsupported)?;
    if format == Format::Jpeg && !jpeg_complete(bytes) {
        return Err(ImageError::Corrupt("the file ends before the picture does".into()));
    }
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format.image_format());
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_SIDE);
    limits.max_image_height = Some(MAX_SIDE);
    limits.max_alloc = Some(MAX_ALLOC);
    reader.limits(limits);
    let mut decoder = reader.into_decoder().map_err(convert)?;
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(ImageError::Corrupt("the picture is empty".into()));
    }
    if width > MAX_SIDE || height > MAX_SIDE || u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Err(ImageError::TooLarge(format!("{width}×{height} pixels")));
    }
    let orientation = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = DynamicImage::from_decoder(decoder).map_err(convert)?;
    image.apply_orientation(orientation);
    let rgba = image.into_rgba8();
    Ok(Picture { width: rgba.width(), height: rgba.height(), rgba: rgba.into_raw() })
}

fn view(picture: &Picture) -> ImageBuffer<Rgba<u8>, &[u8]> {
    ImageBuffer::from_raw(picture.width, picture.height, picture.rgba.as_slice())
        .expect("picture buffer matches its size")
}

fn resized(picture: &Picture, width: u32, height: u32) -> Cow<'_, [u8]> {
    if (width, height) == (picture.width, picture.height) {
        return Cow::Borrowed(&picture.rgba);
    }
    let shrinking = u64::from(width) * u64::from(height) < u64::from(picture.width) * u64::from(picture.height);
    let filter = if shrinking { FilterType::Lanczos3 } else { FilterType::CatmullRom };
    Cow::Owned(imageops::resize(&view(picture), width, height, filter).into_raw())
}

pub fn thumbnail(path: &Path, max_width: u32, max_height: u32) -> Result<Picture, ImageError> {
    let picture = decode(path)?;
    let (mw, mh) = (u64::from(max_width.max(1)), u64::from(max_height.max(1)));
    let (sw, sh) = (u64::from(picture.width), u64::from(picture.height));
    if sw <= mw && sh <= mh {
        return Ok(picture);
    }
    let (width, height) = if mw * sh <= mh * sw {
        (mw, (sh * mw).div_ceil(sw).max(1).min(mh))
    } else {
        ((sw * mh).div_ceil(sh).max(1).min(mw), mh)
    };
    let (width, height) = (width as u32, height as u32);
    let rgba = resized(&picture, width, height).into_owned();
    Ok(Picture { width, height, rgba })
}

fn blit(out: &mut [u8], (width, height): (u32, u32), src: &[u8], (sw, sh): (u32, u32), (ox, oy): (i64, i64)) {
    let (x0, x1) = (ox.max(0), (ox + i64::from(sw)).min(i64::from(width)));
    let (y0, y1) = (oy.max(0), (oy + i64::from(sh)).min(i64::from(height)));
    if x0 >= x1 || y0 >= y1 {
        return;
    }
    let len = (x1 - x0) as usize * 4;
    let skip = (x0 - ox) as usize * 4;
    for y in y0..y1 {
        let s = (y - oy) as usize * sw as usize * 4 + skip;
        let d = (y as usize * width as usize + x0 as usize) * 4;
        out[d..d + len].copy_from_slice(&src[s..s + len]);
    }
}

fn centred(outer: u32, inner: u32) -> i64 {
    (i64::from(outer) - i64::from(inner)).div_euclid(2)
}

pub fn compose(picture: &Picture, scaling: Scaling, width: u32, height: u32, out: &mut Vec<u8>) {
    let (width, height) = (width.max(1), height.max(1));
    let [r, g, b] = LETTERBOX;
    out.clear();
    out.resize(width as usize * height as usize * 4, 0);
    for px in out.as_chunks_mut::<4>().0 {
        px.copy_from_slice(&[r, g, b, 255]);
    }
    let (sw, sh) = (picture.width, picture.height);
    if sw == 0 || sh == 0 || picture.rgba.len() != sw as usize * sh as usize * 4 {
        return;
    }
    let (w, h, pw, ph) = (u64::from(width), u64::from(height), u64::from(sw), u64::from(sh));
    match scaling {
        Scaling::Stretch => {
            let scaled = resized(picture, width, height);
            blit(out, (width, height), &scaled, (width, height), (0, 0));
        }
        Scaling::Fill => {
            let (tw, th) =
                if w * ph >= h * pw { (w, (ph * w).div_ceil(pw).max(h)) } else { ((pw * h).div_ceil(ph).max(w), h) };
            let (tw, th) = (tw as u32, th as u32);
            let scaled = resized(picture, tw, th);
            blit(out, (width, height), &scaled, (tw, th), (centred(width, tw), centred(height, th)));
        }
        Scaling::Fit => {
            let (tw, th) = if w * ph <= h * pw {
                (w, ((ph * w + pw / 2) / pw).clamp(1, h))
            } else {
                (((pw * h + ph / 2) / ph).clamp(1, w), h)
            };
            let (tw, th) = (tw as u32, th as u32);
            let scaled = resized(picture, tw, th);
            blit(out, (width, height), &scaled, (tw, th), (centred(width, tw), centred(height, th)));
        }
        Scaling::Center => {
            blit(out, (width, height), &picture.rgba, (sw, sh), (centred(width, sw), centred(height, sh)));
        }
        Scaling::Tile => {
            let (row_bytes, stride) = (sw as usize * 4, width as usize * 4);
            for y in 0..height as usize {
                let src = &picture.rgba[(y % sh as usize) * row_bytes..][..row_bytes];
                let dst = &mut out[y * stride..(y + 1) * stride];
                for chunk in dst.chunks_mut(row_bytes) {
                    chunk.copy_from_slice(&src[..chunk.len()]);
                }
            }
        }
    }
    for px in out.as_chunks_mut::<4>().0 {
        let a = u32::from(px[3]);
        if a != 255 {
            for (c, back) in px[..3].iter_mut().zip(LETTERBOX) {
                *c = ((u32::from(*c) * a + u32::from(back) * (255 - a) + 127) / 255) as u8;
            }
            px[3] = 255;
        }
    }
}

pub fn encode_png(picture: &Picture) -> io::Result<Vec<u8>> {
    let pixels = picture.width as usize * picture.height as usize;
    if picture.width == 0 || picture.height == 0 || picture.rgba.len() != pixels * 4 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "picture buffer does not match its size"));
    }
    let opaque = picture.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let mut out = Vec::new();
    let mut encoder = png::Encoder::new(&mut out, picture.width, picture.height);
    encoder.set_depth(png::BitDepth::Eight);
    encoder.set_compression(png::Compression::Fast);
    let rgb: Vec<u8>;
    let data: &[u8] = if opaque {
        encoder.set_color(png::ColorType::Rgb);
        rgb = picture.rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        &rgb
    } else {
        encoder.set_color(png::ColorType::Rgba);
        &picture.rgba
    };
    let mut writer = encoder.write_header().map_err(io::Error::other)?;
    writer.write_image_data(data).map_err(io::Error::other)?;
    writer.finish().map_err(io::Error::other)?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    fn scratch(tag: &str) -> PathBuf {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "mojave-library-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn gradient(width: u32, height: u32) -> image::RgbaImage {
        image::RgbaImage::from_fn(width, height, |x, y| {
            Rgba([(x * 255 / width.max(1)) as u8, (y * 255 / height.max(1)) as u8, 90, 255])
        })
    }

    fn encoded(img: &image::RgbaImage, format: ImageFormat) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        match format {
            ImageFormat::Jpeg => DynamicImage::ImageRgba8(img.clone()).to_rgb8().write_to(&mut out, format).unwrap(),
            _ => img.write_to(&mut out, format).unwrap(),
        }
        out.into_inner()
    }

    fn crc32(data: &[u8]) -> u32 {
        let mut crc = !0u32;
        for &b in data {
            crc ^= u32::from(b);
            for _ in 0..8 {
                crc = if crc & 1 != 0 { (crc >> 1) ^ 0xedb8_8320 } else { crc >> 1 };
            }
        }
        !crc
    }

    fn huge_png_header() -> Vec<u8> {
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(b"IHDR");
        ihdr.extend_from_slice(&100_000u32.to_be_bytes());
        ihdr.extend_from_slice(&100_000u32.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut png = vec![0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a];
        png.extend_from_slice(&13u32.to_be_bytes());
        png.extend_from_slice(&ihdr);
        png.extend_from_slice(&crc32(&ihdr).to_be_bytes());
        png
    }

    fn pic(width: u32, height: u32, f: impl Fn(u32, u32) -> [u8; 4]) -> Picture {
        let mut rgba = Vec::new();
        for y in 0..height {
            for x in 0..width {
                rgba.extend_from_slice(&f(x, y));
            }
        }
        Picture { width, height, rgba }
    }

    fn px(out: &[u8], width: u32, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * width + x) * 4) as usize;
        out[i..i + 4].try_into().unwrap()
    }

    const RED: [u8; 4] = [255, 0, 0, 255];
    const BLUE: [u8; 4] = [0, 0, 255, 255];
    const BAR: [u8; 4] = [LETTERBOX[0], LETTERBOX[1], LETTERBOX[2], 255];

    #[test]
    fn imports_survive_the_original_and_are_idempotent() {
        let dir = scratch("import");
        let src = dir.join("My Sea.png");
        fs::write(&src, encoded(&gradient(8, 4), ImageFormat::Png)).unwrap();
        let lib = Library::at(dir.join("lib"));
        let first = lib.import(&src).unwrap();
        assert!(valid_imported_id(&first.id));
        assert_eq!((first.name.as_str(), first.format, first.width, first.height), ("My Sea", Format::Png, 8, 4));
        assert_eq!(first.path, lib.dir().join(format!("{}.png", first.id)));
        fs::remove_file(&src).unwrap();

        let again_src = dir.join("renamed.png");
        fs::write(&again_src, encoded(&gradient(8, 4), ImageFormat::Png)).unwrap();
        let second = lib.import(&again_src).unwrap();
        assert_eq!(second.id, first.id);
        assert_eq!(second.name, "My Sea", "the first display name is kept");
        assert_eq!(lib.list().len(), 1);

        let loaded = decode(&lib.get(&first.id).unwrap().path).unwrap();
        assert_eq!((loaded.width, loaded.height), (8, 4));
        assert!(lib.get("../etc/passwd").is_none() && lib.get("0123456789abcdef").is_none());

        lib.remove(&first.id).unwrap();
        assert!(lib.get(&first.id).is_none() && lib.list().is_empty());
        assert!(lib.remove("nope").is_err());
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn lists_are_sorted_and_cover_every_format() {
        let dir = scratch("list");
        let lib = Library::at(dir.join("lib"));
        let img = gradient(6, 6);
        let mut names = Vec::new();
        for (name, format) in [("zebra", ImageFormat::Png), ("Apple", ImageFormat::Jpeg), ("mango", ImageFormat::WebP)]
        {
            let src = dir.join(format!("{name}.bin"));
            fs::write(&src, encoded(&img, format)).unwrap();
            names.push(lib.import(&src).unwrap().name);
        }
        let listed: Vec<_> = lib.list().into_iter().map(|i| (i.name, i.format)).collect();
        assert_eq!(
            listed,
            [("Apple".into(), Format::Jpeg), ("mango".into(), Format::WebP), ("zebra".into(), Format::Png)]
        );
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn rejects_files_that_are_not_clean_pictures() {
        let dir = scratch("reject");
        let lib = Library::at(dir.join("lib"));
        let img = gradient(64, 48);
        let png = encoded(&img, ImageFormat::Png);
        let jpeg = encoded(&img, ImageFormat::Jpeg);
        let webp = encoded(&img, ImageFormat::WebP);
        for (name, bytes) in [("a.png", &png), ("a.jpg", &jpeg), ("a.webp", &webp)] {
            let src = dir.join(name);
            fs::write(&src, bytes).unwrap();
            assert!(lib.import(&src).is_ok(), "{name} is valid");
            let cut = dir.join(format!("cut-{name}"));
            fs::write(&cut, &bytes[..bytes.len() * 2 / 3]).unwrap();
            assert!(matches!(lib.import(&cut), Err(ImageError::Corrupt(_))), "truncated {name}");
        }
        let mut damaged = png.clone();
        let mid = damaged.len() / 2;
        damaged[mid..mid + 8].fill(0x55);
        assert!(decode_bytes(&damaged).is_err(), "bit-rotted PNG");

        assert!(matches!(decode_bytes(b"GIF89a\x01\x00\x01\x00\x00\x00\x00;"), Err(ImageError::Unsupported)));
        assert!(matches!(decode_bytes(b""), Err(ImageError::Unsupported)));
        assert!(matches!(decode_bytes(b"BM not really a bitmap"), Err(ImageError::Unsupported)));
        assert!(matches!(decode_bytes(&huge_png_header()), Err(ImageError::TooLarge(_))));
        assert!(matches!(decode(&dir.join("missing.png")), Err(ImageError::Io(_))));
        assert!(lib.list().iter().all(|i| i.width == 64), "rejected files left nothing behind");
        assert_eq!(lib.list().len(), 3);
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn thumbnails_keep_the_aspect_ratio() {
        let dir = scratch("thumb");
        let src = dir.join("wide.png");
        fs::write(&src, encoded(&gradient(400, 100), ImageFormat::Png)).unwrap();
        let t = thumbnail(&src, 100, 100).unwrap();
        assert_eq!((t.width, t.height), (100, 25));
        let small = thumbnail(&src, 1000, 1000).unwrap();
        assert_eq!((small.width, small.height), (400, 100));
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn one_to_one_placements_keep_every_pixel() {
        let p = pic(6, 4, |x, y| [(x * 40) as u8, (y * 60) as u8, 7, 255]);
        let mut out = Vec::new();
        for scaling in [Scaling::Fill, Scaling::Fit, Scaling::Stretch, Scaling::Center, Scaling::Tile] {
            compose(&p, scaling, 6, 4, &mut out);
            assert_eq!(out, p.rgba, "{scaling:?}");
        }
        compose(&p, Scaling::Center, 10, 8, &mut out);
        assert_eq!(px(&out, 10, 2, 2), px(&p.rgba, 6, 0, 0));
        assert_eq!(px(&out, 10, 7, 5), px(&p.rgba, 6, 5, 3));
        assert_eq!(px(&out, 10, 1, 2), BAR);
        assert_eq!(px(&out, 10, 8, 2), BAR);
        compose(&p, Scaling::Center, 4, 2, &mut out);
        assert_eq!(px(&out, 4, 0, 0), px(&p.rgba, 6, 1, 1), "a larger picture is cropped around its centre");
        assert_eq!(px(&out, 4, 3, 1), px(&p.rgba, 6, 4, 2));
    }

    #[test]
    fn tile_repeats_from_the_top_left() {
        let p = pic(3, 2, |x, y| [x as u8 * 50, y as u8 * 90, 1, 255]);
        let mut out = Vec::new();
        compose(&p, Scaling::Tile, 8, 5, &mut out);
        for y in 0..5 {
            for x in 0..8 {
                assert_eq!(px(&out, 8, x, y), px(&p.rgba, 3, x % 3, y % 2), "({x},{y})");
            }
        }
    }

    #[test]
    fn fit_letterboxes_and_fill_crops_without_distortion() {
        let wide = pic(40, 20, |x, _| if x < 20 { RED } else { BLUE });
        let mut out = Vec::new();
        compose(&wide, Scaling::Fit, 20, 20, &mut out);
        assert_eq!(px(&out, 20, 0, 0), BAR);
        assert_eq!(px(&out, 20, 10, 4), BAR);
        assert_eq!(px(&out, 20, 0, 5), RED);
        assert_eq!(px(&out, 20, 19, 14), BLUE);
        assert_eq!(px(&out, 20, 10, 15), BAR);

        compose(&wide, Scaling::Fill, 20, 20, &mut out);
        assert!(out.as_chunks::<4>().0.iter().all(|p| *p != BAR), "fill leaves no bars");
        assert_eq!(px(&out, 20, 0, 10), RED);
        assert_eq!(px(&out, 20, 19, 10), BLUE);
        assert_eq!(px(&out, 20, 9, 0), RED);
        assert_eq!(px(&out, 20, 10, 19), BLUE, "a square crop keeps the middle of the wide picture");

        let tall = pic(10, 40, |_, y| if y < 20 { RED } else { BLUE });
        compose(&tall, Scaling::Fit, 40, 20, &mut out);
        assert_eq!(px(&out, 40, 0, 10), BAR);
        assert_eq!(px(&out, 40, 19, 2), RED);
        assert_eq!(px(&out, 40, 19, 17), BLUE);
        assert_eq!(px(&out, 40, 25, 10), BAR);
    }

    #[test]
    fn stretch_ignores_the_aspect_ratio() {
        let p = pic(4, 4, |x, _| if x < 2 { RED } else { BLUE });
        let mut out = Vec::new();
        compose(&p, Scaling::Stretch, 16, 4, &mut out);
        assert_eq!(px(&out, 16, 0, 0), RED);
        assert_eq!(px(&out, 16, 15, 3), BLUE);
        assert!(out.as_chunks::<4>().0.iter().all(|p| *p != BAR));
    }

    #[test]
    fn colours_pass_through_untouched() {
        let p = pic(4, 4, |_, _| [200, 100, 50, 255]);
        let mut out = Vec::new();
        for scaling in [Scaling::Fill, Scaling::Fit, Scaling::Stretch, Scaling::Center, Scaling::Tile] {
            compose(&p, scaling, 9, 9, &mut out);
            assert!(out.as_chunks::<4>().0.iter().all(|px| *px == [200, 100, 50, 255] || *px == BAR), "{scaling:?}");
        }
        let see_through = pic(2, 2, |_, _| [200, 100, 50, 0]);
        compose(&see_through, Scaling::Stretch, 2, 2, &mut out);
        assert_eq!(&out[..4], &BAR);
    }

    #[test]
    fn png_round_trips() {
        let p = pic(5, 3, |x, y| [x as u8 * 30, y as u8 * 70, 9, 255]);
        assert_eq!(decode_bytes(&encode_png(&p).unwrap()).unwrap(), p);
        let translucent = pic(2, 2, |x, _| [1, 2, 3, if x == 0 { 10 } else { 255 }]);
        assert_eq!(decode_bytes(&encode_png(&translucent).unwrap()).unwrap(), translucent);
        assert!(encode_png(&Picture { width: 2, height: 2, rgba: vec![0; 4] }).is_err());
    }
}
