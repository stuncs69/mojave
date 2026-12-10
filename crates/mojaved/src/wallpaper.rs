use std::io::{BufRead, BufReader, Seek};
use std::path::Path;

use mojave_core::system::{Geometry, Screen};
use mojave_theme::{Appearance, Rgb, wallpaper};

pub struct Image {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl Image {
    fn filled(width: u32, height: u32, colour: Rgb) -> Image {
        let [r, g, b] = colour.to_u8();
        let rgba = [r, g, b, 255].repeat(width as usize * height as usize);
        Image { width, height, rgba }
    }

    fn blit(&mut self, src: &[u8], at: Geometry) {
        let (w, h) = (self.width as i64, self.height as i64);
        let (x0, y0) = (i64::from(at.x).clamp(0, w), i64::from(at.y).clamp(0, h));
        let (x1, y1) = (at.right().clamp(0, w), at.bottom().clamp(0, h));
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let src_stride = at.width as usize * 4;
        let skip_x = (x0 - i64::from(at.x)) as usize * 4;
        let len = (x1 - x0) as usize * 4;
        for y in y0..y1 {
            let s = (y - i64::from(at.y)) as usize * src_stride + skip_x;
            let d = (y as usize * self.width as usize + x0 as usize) * 4;
            self.rgba[d..d + len].copy_from_slice(&src[s..s + len]);
        }
    }
}

pub fn adaptive(look: &Appearance, screen: &Screen) -> Image {
    let mut out = Image::filled(screen.width, screen.height, look.palette.bg);
    let mut cache: Vec<((u32, u32), Vec<u8>)> = Vec::new();
    for m in &screen.monitors {
        let size = (m.geometry.width, m.geometry.height);
        let i = match cache.iter().position(|(s, _)| *s == size) {
            Some(i) => i,
            None => {
                let mut buf = Vec::new();
                wallpaper::render(look, size.0, size.1, &mut buf);
                cache.push((size, buf));
                cache.len() - 1
            }
        };
        out.blit(&cache[i].1, m.geometry);
    }
    out
}

pub fn zoomed(picture: &Image, screen: &Screen, fill: Rgb) -> Image {
    let mut out = Image::filled(screen.width, screen.height, fill);
    for m in &screen.monitors {
        out.blit(&cover(picture, m.geometry.width, m.geometry.height), m.geometry);
    }
    out
}

fn cover(src: &Image, width: u32, height: u32) -> Vec<u8> {
    let (sw, sh) = (src.width as f32, src.height as f32);
    let scale = (width as f32 / sw).max(height as f32 / sh);
    let (ox, oy) = ((sw - width as f32 / scale) / 2.0, (sh - height as f32 / scale) / 2.0);
    let at = |x: usize, y: usize, c: usize| f32::from(src.rgba[(y * src.width as usize + x) * 4 + c]);
    let (max_x, max_y) = (src.width as usize - 1, src.height as usize - 1);
    let mut out = Vec::with_capacity(width as usize * height as usize * 4);
    for y in 0..height {
        let fy = (oy + (y as f32 + 0.5) / scale - 0.5).clamp(0.0, max_y as f32);
        let (y0, ty) = (fy.floor() as usize, fy.fract());
        let y1 = (y0 + 1).min(max_y);
        for x in 0..width {
            let fx = (ox + (x as f32 + 0.5) / scale - 0.5).clamp(0.0, max_x as f32);
            let (x0, tx) = (fx.floor() as usize, fx.fract());
            let x1 = (x0 + 1).min(max_x);
            for c in 0..3 {
                let top = at(x0, y0, c) * (1.0 - tx) + at(x1, y0, c) * tx;
                let bottom = at(x0, y1, c) * (1.0 - tx) + at(x1, y1, c) * tx;
                out.push((top * (1.0 - ty) + bottom * ty).round() as u8);
            }
            out.push(255);
        }
    }
    out
}

const PNG_SIGNATURE: [u8; 8] = [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n'];

pub fn read_png(path: &Path) -> Result<Option<Image>, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut input = BufReader::new(file);
    if input.fill_buf().map_err(|e| e.to_string())?.get(..8) != Some(&PNG_SIGNATURE[..]) {
        return Ok(None);
    }
    input.rewind().map_err(|e| e.to_string())?;
    decode(input).map(Some)
}

fn decode(input: impl BufRead + Seek) -> Result<Image, String> {
    let mut decoder = png::Decoder::new(input);
    decoder.set_transformations(png::Transformations::normalize_to_color8());
    let mut reader = decoder.read_info().map_err(|e| e.to_string())?;
    let size = reader.output_buffer_size().ok_or("image too large")?;
    let mut buf = vec![0; size];
    let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
    let pixels = info.width as usize * info.height as usize;
    if pixels == 0 {
        return Err("empty image".into());
    }
    let channels = match info.color_type {
        png::ColorType::Grayscale => 1,
        png::ColorType::GrayscaleAlpha => 2,
        png::ColorType::Rgb => 3,
        png::ColorType::Rgba => 4,
        png::ColorType::Indexed => return Err("indexed PNG wasn't expanded".into()),
    };
    let mut rgba = Vec::with_capacity(pixels * 4);
    for row in buf[..info.buffer_size()].chunks_exact(info.line_size) {
        for p in row[..info.width as usize * channels].chunks_exact(channels) {
            let px = match channels {
                1 | 2 => [p[0], p[0], p[0]],
                _ => [p[0], p[1], p[2]],
            };
            rgba.extend_from_slice(&px);
            rgba.push(255);
        }
    }
    Ok(Image { width: info.width, height: info.height, rgba })
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::phase::{Phase, Sun};
    use mojave_core::system::Monitor;

    fn monitor(x: i32, y: i32, width: u32, height: u32) -> Monitor {
        Monitor { name: String::new(), primary: false, geometry: Geometry { x, y, width, height } }
    }

    fn px(img: &Image, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * img.width + x) * 4) as usize;
        img.rgba[i..i + 4].try_into().unwrap()
    }

    #[test]
    fn each_monitor_gets_its_own_rendering_at_its_origin() {
        let look = Appearance::fixed(Phase::Dusk, Sun { elevation: 0.1, progress: 0.9 });
        let screen =
            Screen { width: 160, height: 90, monitors: vec![monitor(0, 0, 100, 60), monitor(100, 30, 60, 60)] };
        let img = adaptive(&look, &screen);
        assert_eq!(img.rgba.len(), 160 * 90 * 4);

        let mut first = Vec::new();
        wallpaper::render(&look, 100, 60, &mut first);
        let mut second = Vec::new();
        wallpaper::render(&look, 60, 60, &mut second);
        let at = |buf: &[u8], w: u32, x: u32, y: u32| -> [u8; 4] {
            let i = ((y * w + x) * 4) as usize;
            buf[i..i + 4].try_into().unwrap()
        };
        assert_eq!(px(&img, 0, 0), at(&first, 100, 0, 0));
        assert_eq!(px(&img, 99, 59), at(&first, 100, 99, 59));
        assert_eq!(px(&img, 100, 30), at(&second, 60, 0, 0));
        assert_eq!(px(&img, 159, 89), at(&second, 60, 59, 59));
        let [r, g, b] = look.palette.bg.to_u8();
        assert_eq!(px(&img, 150, 5), [r, g, b, 255], "no monitor there: background colour");
    }

    #[test]
    fn monitors_outside_the_screen_are_clipped() {
        let look = Appearance::fixed(Phase::Night, Sun { elevation: -0.5, progress: 1.2 });
        let screen =
            Screen { width: 50, height: 40, monitors: vec![monitor(-10, -5, 40, 30), monitor(30, 20, 40, 40)] };
        let img = adaptive(&look, &screen);
        assert_eq!(img.rgba.len(), 50 * 40 * 4);
    }

    #[test]
    fn zoom_covers_and_crops_to_the_monitor_aspect() {
        let mut rgba = Vec::new();
        for _ in 0..2 {
            for x in 0..4 {
                rgba.extend_from_slice(if x < 2 { &[255, 0, 0, 255] } else { &[0, 0, 255, 255] });
            }
        }
        let picture = Image { width: 4, height: 2, rgba };
        let screen = Screen { width: 20, height: 20, monitors: vec![monitor(0, 0, 20, 20)] };
        let img = zoomed(&picture, &screen, Rgb::hex(0));
        assert_eq!(px(&img, 0, 10), [255, 0, 0, 255]);
        assert_eq!(px(&img, 19, 10), [0, 0, 255, 255]);
        assert_eq!(px(&img, 3, 0), [255, 0, 0, 255], "a square crop of a wide picture keeps its middle");
        assert_eq!(px(&img, 16, 0), [0, 0, 255, 255]);
    }

    #[test]
    fn reads_pngs_and_recognises_other_files() {
        let dir = std::env::temp_dir().join(format!("mojaved-wp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let png = dir.join("w.png");
        let rgba: Vec<u8> = [[10, 20, 30, 255], [40, 50, 60, 128]].concat();
        wallpaper::save_png(&rgba, 2, 1, &png).unwrap();
        let img = read_png(&png).unwrap().unwrap();
        assert_eq!((img.width, img.height), (2, 1));
        assert_eq!(img.rgba, [10, 20, 30, 255, 40, 50, 60, 255]);

        let jpeg = dir.join("w.jpg");
        std::fs::write(&jpeg, [0xff, 0xd8, 0xff, 0xe0, 0, 0x10, b'J', b'F', b'I', b'F']).unwrap();
        assert!(read_png(&jpeg).unwrap().is_none());
        std::fs::write(&png, PNG_SIGNATURE).unwrap();
        assert!(read_png(&png).is_err(), "a truncated PNG is an error");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
