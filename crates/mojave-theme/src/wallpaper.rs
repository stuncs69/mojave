use mojave_core::rng::hash64;

use crate::{Appearance, Rgb, Sky};

const HORIZON: f32 = 0.64;
const SEED: u64 = 0x4D4F_4A41_5645;

struct Layer {
    base: f32,
    amp: f32,
    freq: f32,
    mesa: f32,
    haze: f32,
}

const LAYERS: [Layer; 4] = [
    Layer { base: HORIZON - 0.02, amp: 0.13, freq: 2.2, mesa: 0.85, haze: 0.55 },
    Layer { base: HORIZON + 0.05, amp: 0.09, freq: 3.1, mesa: 0.6, haze: 0.35 },
    Layer { base: HORIZON + 0.14, amp: 0.07, freq: 1.7, mesa: 0.0, haze: 0.2 },
    Layer { base: HORIZON + 0.24, amp: 0.06, freq: 1.2, mesa: 0.0, haze: 0.08 },
];

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lattice(i: i64, seed: u64) -> f32 {
    (hash64(seed ^ (i as u64).wrapping_mul(0x9E37_79B9)) >> 40) as f32 / (1u64 << 24) as f32
}

fn value_noise(x: f32, seed: u64) -> f32 {
    let i = x.floor();
    let f = x - i;
    let t = f * f * (3.0 - 2.0 * f);
    let a = lattice(i as i64, seed);
    let b = lattice(i as i64 + 1, seed);
    a + (b - a) * t
}

fn fbm(x: f32, seed: u64) -> f32 {
    let (mut sum, mut amp, mut freq, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for o in 0..4 {
        sum += amp * value_noise(x * freq, seed.wrapping_add(o));
        norm += amp;
        amp *= 0.5;
        freq *= 2.1;
    }
    sum / norm
}

fn ridge(layer: usize, u: f32) -> f32 {
    let l = &LAYERS[layer];
    let seed = SEED.wrapping_add(layer as u64 * 7919);
    let n = fbm(u * l.freq * 3.0, seed);

    let plateau = smoothstep(0.48, 0.58, n) * 0.8 + n * 0.2;
    let shape = n * (1.0 - l.mesa) + plateau * l.mesa;
    l.base - l.amp * shape
}

pub fn render(look: &Appearance, width: u32, height: u32, buf: &mut Vec<u8>) {
    let (w, h) = (width.max(1) as usize, height.max(1) as usize);
    buf.resize(w * h * 4, 0);
    let sky = &look.sky;
    let (wf, hf) = (w as f32, h as f32);
    let aspect = wf / hf;

    let e = look.sun.elevation;
    let sun_u = 0.12 + 0.76 * look.sun.progress.clamp(-0.15, 1.15);
    let sun_v = HORIZON - e * 0.5;
    let sun_r = 0.03;
    let sun_vis = smoothstep(-0.3, 0.05, e);
    let moon = smoothstep(-0.12, -0.35, e);
    let (moon_u, moon_v, moon_r) = (0.73, 0.2, 0.022);
    let night = 1.0 - smoothstep(-0.2, 0.1, e);
    let star_level = sky.stars * night;

    let ridges: Vec<[f32; 4]> = (0..w)
        .map(|x| {
            let u = (x as f32 + 0.5) / wf;
            std::array::from_fn(|i| ridge(i, u))
        })
        .collect();

    for y in 0..h {
        let v = (y as f32 + 0.5) / hf;
        let t = (v / HORIZON).clamp(0.0, 1.0);
        let row_sky = sky.zenith.lerp(sky.horizon, t.powf(1.7));
        let row = &mut buf[y * w * 4..(y + 1) * w * 4];
        for (x, px) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
            let u = (x as f32 + 0.5) / wf;
            let mut c = row_sky;

            let dx = (u - sun_u) * aspect;
            let dy = v - sun_v;
            let d = (dx * dx + dy * dy).sqrt();
            if sun_vis > 0.0 {
                let halo = sky.glow * sun_vis * (-d * 4.0).exp();
                c = c.lerp(sky.sun, (halo * 0.65).min(1.0));
                let disc = ((sun_r - d) * hf + 0.5).clamp(0.0, 1.0) * sun_vis;
                c = c.lerp(sky.sun, disc);
            }
            if moon > 0.0 {
                let mx = (u - moon_u) * aspect;
                let my = v - moon_v;
                let md = (mx * mx + my * my).sqrt();
                let disc = ((moon_r - md) * hf + 0.5).clamp(0.0, 1.0);

                let sx = mx + moon_r * 0.45;
                let sy = my + moon_r * 0.2;
                let shade = ((moon_r * 0.95 - (sx * sx + sy * sy).sqrt()) * hf + 0.5).clamp(0.0, 1.0);
                c = c.lerp(sky.sun, disc * (1.0 - shade * 0.85) * moon * 0.9);
            }
            if star_level > 0.01 && v < HORIZON - 0.04 {
                let hsh = hash64(SEED ^ ((y as u64) << 32 | x as u64));
                if (hsh & 0xffff) < (star_level * 22.0) as u64 {
                    let b = ((hsh >> 16) & 0xff) as f32 / 255.0;
                    let fade = smoothstep(HORIZON - 0.04, 0.15, v);
                    c = c.lerp(sky.sun, (0.25 + 0.6 * b) * fade * star_level);
                }
            }

            for (i, layer) in LAYERS.iter().enumerate() {
                let r = ridges[x][i];
                let cov = ((v - r) * hf + 0.5).clamp(0.0, 1.0);
                if cov > 0.0 {
                    c = c.lerp(land_colour(sky, i, layer, v - r), cov);
                }
            }

            let n = (hash64((y * w + x) as u64) & 0xff) as f32 / 255.0 - 0.5;
            let [r, g, b] = Rgb { r: c.r + n / 255.0, g: c.g + n / 255.0, b: c.b + n / 255.0 }.to_u8();
            px.copy_from_slice(&[r, g, b, 255]);
        }
    }
}

fn land_colour(sky: &Sky, i: usize, layer: &Layer, depth: f32) -> Rgb {
    let haze = (1.0 - depth / 0.11).clamp(0.0, 1.0) * layer.haze;
    sky.land[i].lerp(sky.horizon, haze)
}

#[cfg(feature = "png")]
pub fn write_png(look: &Appearance, width: u32, height: u32, path: &std::path::Path) -> std::io::Result<()> {
    let mut buf = Vec::new();
    render(look, width, height, &mut buf);
    save_png(&buf, width.max(1), height.max(1), path)
}

#[cfg(feature = "png")]
pub fn save_png(rgba: &[u8], width: u32, height: u32, path: &std::path::Path) -> std::io::Result<()> {
    use std::io::Write;
    use std::sync::atomic::{AtomicU32, Ordering};
    static SEQ: AtomicU32 = AtomicU32::new(0);

    let name = path.file_name().ok_or_else(|| std::io::Error::other("wallpaper path has no file name"))?;
    let tmp = path.with_file_name(format!(
        ".{}.{}-{}.tmp",
        name.to_string_lossy(),
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    let write = || -> std::io::Result<()> {
        let file = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        let mut out = std::io::BufWriter::new(file);
        let mut enc = png::Encoder::new(&mut out, width, height);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.set_compression(png::Compression::Fast);
        let mut writer = enc.write_header().map_err(std::io::Error::other)?;
        writer.write_image_data(rgba).map_err(std::io::Error::other)?;
        writer.finish().map_err(std::io::Error::other)?;
        out.flush()?;
        out.into_inner().map_err(std::io::IntoInnerError::into_error)?.sync_all()?;
        std::fs::rename(&tmp, path)
    };
    let result = write();
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use mojave_core::phase::{Phase, Sun};

    fn px(buf: &[u8], w: u32, x: u32, y: u32) -> [u8; 3] {
        let i = ((y * w + x) * 4) as usize;
        [buf[i], buf[i + 1], buf[i + 2]]
    }

    #[test]
    fn renders_opaque_buffer_of_requested_size() {
        let mut buf = Vec::new();
        let look = Appearance::fixed(Phase::Dusk, Sun { elevation: 0.1, progress: 0.95 });
        render(&look, 64, 40, &mut buf);
        assert_eq!(buf.len(), 64 * 40 * 4);
        assert!(buf.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
    }

    #[test]
    fn night_sky_is_darker_than_day() {
        let (mut day, mut night) = (Vec::new(), Vec::new());
        render(&Appearance::fixed(Phase::Daylight, Sun { elevation: 0.9, progress: 0.5 }), 80, 50, &mut day);
        render(&Appearance::fixed(Phase::Night, Sun { elevation: -0.9, progress: 1.5 }), 80, 50, &mut night);
        let lum = |p: [u8; 3]| u32::from(p[0]) + u32::from(p[1]) + u32::from(p[2]);
        assert!(lum(px(&day, 80, 5, 2)) > lum(px(&night, 80, 5, 2)) + 200);
    }

    #[cfg(feature = "png")]
    #[test]
    fn png_is_complete_and_replaces_the_old_file_atomically() {
        let dir = std::env::temp_dir().join(format!("mojave-wp-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("wallpaper.png");
        std::fs::write(&path, b"stale").unwrap();
        let look = Appearance::fixed(Phase::Dusk, Sun { elevation: 0.1, progress: 0.9 });
        write_png(&look, 37, 23, &path).unwrap();

        let decoder = png::Decoder::new(std::io::BufReader::new(std::fs::File::open(&path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let mut buf = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut buf).unwrap();
        assert_eq!((info.width, info.height, info.color_type), (37, 23, png::ColorType::Rgba));
        let mut want = Vec::new();
        render(&look, 37, 23, &mut want);
        assert_eq!(&buf[..info.buffer_size()], &want[..]);

        let names: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, ["wallpaper.png"], "no temporary file left behind");
        assert!(save_png(&want, 37, 24, &path).is_err(), "a short buffer is an error, not a truncated file");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
