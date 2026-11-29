//! Núcleo: carregar imagens, gerar figurinhas e exportar packs.

pub mod geometry;
pub mod timeline;
pub mod video;

use anyhow::{anyhow, bail, ensure, Context, Result};
use image::codecs::gif::GifDecoder;
use image::codecs::webp::WebPDecoder;
use image::imageops::{self, FilterType};
use image::{
    AnimationDecoder, DynamicImage, Frames, ImageDecoder, ImageFormat, ImageReader, RgbaImage,
};
use std::fs::{self, File};
use std::io::{BufReader, Cursor, Seek, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use zip::write::SimpleFileOptions;

pub use geometry::{Framing, Mode, SIDE};

pub const MIN_STICKERS: usize = 3;
pub const MAX_STICKERS: usize = 30;
pub const MAX_STICKER_BYTES: usize = 100 * 1024;
pub const MAX_ANIMATED_BYTES: usize = 500 * 1024;
pub const TRAY_SIDE: u32 = 96;
const MAX_SOURCE_SIDE: u32 = 2048;
/// Quadros animados ficam menores para não estourar a memória.
const MAX_ANIMATED_SOURCE_SIDE: u32 = 512;

/// Um pack é todo estático ou todo animado; o WhatsApp não aceita misturar.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Static,
    Animated,
}

/// Imagem de origem: um quadro (parada) ou vários (animada).
pub struct Clip {
    pub frames: Vec<RgbaImage>,
    /// Duração de cada quadro em ms.
    pub delays: Vec<u32>,
}

impl Clip {
    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1
    }
}

pub struct Sticker<'a> {
    pub clip: &'a Clip,
    pub framing: Framing,
}

fn shrink(image: DynamicImage, max: u32) -> RgbaImage {
    if image.width().max(image.height()) > max {
        image.resize(max, max, FilterType::Lanczos3).to_rgba8()
    } else {
        image.to_rgba8()
    }
}

/// Abre uma imagem. GIF e WebP animados trazem todos os quadros (até 10 s).
pub fn load(path: &Path) -> Result<Clip> {
    let context = || format!("não consegui ler {}", path.display());
    let reader = ImageReader::open(path)
        .with_context(context)?
        .with_guessed_format()?;
    match reader.format() {
        Some(ImageFormat::Gif) => {
            let file = BufReader::new(File::open(path)?);
            let decoder = GifDecoder::new(file).with_context(context)?;
            return collect(decoder.into_frames()).with_context(context);
        }
        Some(ImageFormat::WebP) => {
            let file = BufReader::new(File::open(path)?);
            let decoder = WebPDecoder::new(file).with_context(context)?;
            if decoder.has_animation() {
                return collect(decoder.into_frames()).with_context(context);
            }
        }
        _ => {}
    }

    // Imagem parada, já na orientação correta (fotos de celular usam EXIF).
    let mut decoder = reader.into_decoder().with_context(context)?;
    let orientation = decoder.orientation()?;
    let mut image = DynamicImage::from_decoder(decoder)?;
    image.apply_orientation(orientation);
    Ok(Clip {
        frames: vec![shrink(image, MAX_SOURCE_SIDE)],
        delays: vec![0],
    })
}

fn collect(source: Frames) -> Result<Clip> {
    let mut clip = Clip {
        frames: Vec::new(),
        delays: Vec::new(),
    };
    let mut total = 0;
    for frame in source {
        let frame = frame?;
        let (numer, denom) = frame.delay().numer_denom_ms();
        let mut delay = numer / denom.max(1);
        // Como os navegadores: atraso quase zero significa 100 ms.
        if delay <= 10 {
            delay = 100;
        }
        delay = delay.min(timeline::MAX_MS - total);
        let image = DynamicImage::ImageRgba8(frame.into_buffer());
        clip.frames.push(shrink(image, MAX_ANIMATED_SOURCE_SIDE));
        clip.delays.push(delay);
        total += delay;
        if total >= timeline::MAX_MS {
            break;
        }
    }
    ensure!(!clip.frames.is_empty(), "arquivo sem quadros");
    Ok(clip)
}

/// Desenha a figurinha 512x512. `filter` permite uma prévia mais rápida.
pub fn render(source: &RgbaImage, framing: Framing, filter: FilterType) -> RgbaImage {
    let mut canvas = RgbaImage::new(SIDE, SIDE);
    if let Some(p) = geometry::place(source.width(), source.height(), framing) {
        let (sx, sy, sw, sh) = p.src;
        let (dx, dy, dw, dh) = p.dst;
        let crop = imageops::crop_imm(source, sx, sy, sw, sh).to_image();
        let resized = imageops::resize(&crop, dw, dh, filter);
        imageops::replace(&mut canvas, &resized, dx.into(), dy.into());
    }
    canvas
}

/// Codifica em WebP, baixando a qualidade até caber em 100 KB.
pub fn encode_webp(image: &RgbaImage) -> Result<Vec<u8>> {
    let encoder = webp::Encoder::from_rgba(image.as_raw(), image.width(), image.height());
    for quality in [95.0, 90.0, 80.0, 70.0, 60.0, 50.0, 40.0, 30.0, 20.0, 10.0] {
        let data = encoder.encode(quality);
        if data.len() <= MAX_STICKER_BYTES {
            return Ok(data.to_vec());
        }
    }
    bail!("a figurinha passa de 100 KB mesmo na qualidade mínima")
}

/// Codifica WebP animado, reduzindo fluidez e qualidade até caber em 500 KB.
pub fn encode_animated(clip: &Clip, framing: Framing) -> Result<Vec<u8>> {
    ensure!(clip.is_animated(), "esta imagem não tem animação");
    let rendered: Vec<RgbaImage> = clip
        .frames
        .iter()
        .map(|frame| render(frame, framing, FilterType::Triangle))
        .collect();

    // (intervalo entre quadros em ms, qualidade)
    let attempts = [
        (66, 75.0),
        (66, 50.0),
        (83, 45.0),
        (100, 35.0),
        (125, 25.0),
        (166, 15.0),
        (200, 5.0),
    ];
    for (step, quality) in attempts {
        let mut config = webp::WebPConfig::new().map_err(|_| anyhow!("falha na libwebp"))?;
        config.lossless = 0;
        config.quality = quality;
        let mut encoder = webp::AnimEncoder::new(SIDE, SIDE, &config);
        encoder.set_loop_count(0);
        // Intervalos iguais: a biblioteca deduz a duração do último quadro pela média.
        let mut timestamp = 0;
        for index in timeline::sample(&clip.delays, step) {
            let image = &rendered[index];
            encoder.add_frame(webp::AnimFrame::from_rgba(
                image.as_raw(),
                SIDE,
                SIDE,
                timestamp,
            ));
            timestamp += step as i32;
        }
        let data = encoder
            .try_encode()
            .map_err(|_| anyhow!("falha ao montar a animação"))?;
        if data.len() <= MAX_ANIMATED_BYTES {
            // Quadros todos iguais viram imagem parada, que o pack animado recusa.
            ensure!(
                WebPDecoder::new(Cursor::new(&data[..]))?.has_animation(),
                "a animação ficou sem movimento neste enquadramento"
            );
            return Ok(data.to_vec());
        }
    }
    bail!("a animação passa de 500 KB mesmo na qualidade mínima; use um trecho mais curto")
}

/// Gera o `.webp` final de uma figurinha.
pub fn encode(sticker: &Sticker, kind: Kind) -> Result<Vec<u8>> {
    match kind {
        Kind::Static => {
            let first = &sticker.clip.frames[0];
            encode_webp(&render(first, sticker.framing, FilterType::Lanczos3))
        }
        Kind::Animated => encode_animated(sticker.clip, sticker.framing),
    }
}

fn tray_png(sticker: &RgbaImage) -> Result<Vec<u8>> {
    let small = imageops::resize(sticker, TRAY_SIDE, TRAY_SIDE, FilterType::Lanczos3);
    let mut out = Cursor::new(Vec::new());
    small.write_to(&mut out, ImageFormat::Png)?;
    Ok(out.into_inner())
}

/// Grava um `.wastickers` (ZIP sem pastas) com título, autor, capa e figurinhas.
pub fn write_wastickers<W: Write + Seek>(
    out: W,
    title: &str,
    author: &str,
    kind: Kind,
    stickers: &[Sticker],
) -> Result<()> {
    ensure!(!title.trim().is_empty(), "dê um nome ao pack");
    ensure!(!author.trim().is_empty(), "informe o autor");
    ensure!(
        (MIN_STICKERS..=MAX_STICKERS).contains(&stickers.len()),
        "um pack precisa de {MIN_STICKERS} a {MAX_STICKERS} figurinhas (há {})",
        stickers.len()
    );

    let stamp = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let options = SimpleFileOptions::default();
    let mut zip = zip::ZipWriter::new(out);

    zip.start_file("title.txt", options)?;
    zip.write_all(title.trim().as_bytes())?;
    zip.start_file("author.txt", options)?;
    zip.write_all(author.trim().as_bytes())?;
    zip.start_file(format!("{stamp}.png"), options)?;
    // A capa é sempre parada, mesmo em pack animado.
    let first = &stickers[0];
    let cover = render(&first.clip.frames[0], first.framing, FilterType::Lanczos3);
    zip.write_all(&tray_png(&cover)?)?;
    for (i, sticker) in stickers.iter().enumerate() {
        zip.start_file(format!("{}.webp", stamp + 1 + i as u64), options)?;
        zip.write_all(&encode(sticker, kind)?)?;
    }
    zip.finish()?;
    Ok(())
}

pub fn export_wastickers(
    path: &Path,
    title: &str,
    author: &str,
    kind: Kind,
    stickers: &[Sticker],
) -> Result<()> {
    // Monta em memória para não deixar arquivo pela metade se algo falhar.
    let mut buffer = Cursor::new(Vec::new());
    write_wastickers(&mut buffer, title, author, kind, stickers)?;
    File::create(path)?.write_all(buffer.get_ref())?;
    Ok(())
}

/// Salva cada figurinha como `.webp`, sem sobrescrever arquivos existentes.
pub fn export_webp(dir: &Path, kind: Kind, stickers: &[Sticker]) -> Result<Vec<PathBuf>> {
    fs::create_dir_all(dir)?;
    let mut paths = Vec::new();
    let mut n = 1;
    for sticker in stickers {
        let data = encode(sticker, kind)?;
        let path = loop {
            let candidate = dir.join(format!("figurinha-{n:02}.webp"));
            n += 1;
            if !candidate.exists() {
                break candidate;
            }
        };
        fs::write(&path, data)?;
        paths.push(path);
    }
    Ok(paths)
}

/// Quadros por segundo do MP4.
const MP4_FPS: u32 = 20;

/// O MP4 não tem transparência: compõe a figurinha sobre fundo branco.
fn flatten(image: &RgbaImage) -> Vec<u8> {
    let mut out = Vec::with_capacity(image.as_raw().len());
    for pixel in image.pixels() {
        let alpha = u32::from(pixel[3]);
        for channel in 0..3 {
            let value = u32::from(pixel[channel]) * alpha + 255 * (255 - alpha);
            out.push(((value + 127) / 255) as u8);
        }
        out.push(255);
    }
    out
}

/// Grava a figurinha animada como MP4 512x512 de até 10 s (precisa do `ffmpeg`).
pub fn write_mp4(path: &Path, sticker: &Sticker) -> Result<()> {
    ensure!(sticker.clip.is_animated(), "esta imagem não tem animação");
    ensure!(
        video::ffmpeg_available(),
        "ffmpeg não encontrado: instale o ffmpeg e deixe-o no PATH"
    );
    let indices = timeline::sample(&sticker.clip.delays, 1000 / MP4_FPS);
    let frames = indices.into_iter().map(|index| {
        let image = render(
            &sticker.clip.frames[index],
            sticker.framing,
            FilterType::Triangle,
        );
        flatten(&image)
    });
    if let Err(e) = video::encode_mp4(path, frames, SIDE, MP4_FPS) {
        let _ = fs::remove_file(path);
        return Err(e.into());
    }
    Ok(())
}

/// Salva cada figurinha animada como `.mp4`, sem sobrescrever arquivos existentes.
pub fn export_mp4(dir: &Path, stickers: &[Sticker]) -> Result<Vec<PathBuf>> {
    ensure!(
        stickers.iter().all(|s| s.clip.is_animated()),
        "há imagens sem movimento; o MP4 só serve para figurinhas animadas"
    );
    fs::create_dir_all(dir)?;
    let mut paths = Vec::new();
    let mut n = 1;
    for sticker in stickers {
        let path = loop {
            let candidate = dir.join(format!("figurinha-{n:02}.mp4"));
            n += 1;
            if !candidate.exists() {
                break candidate;
            }
        };
        write_mp4(&path, sticker)?;
        paths.push(path);
    }
    Ok(paths)
}

/// Como converter um arquivo solto em figurinha.
#[derive(Clone, Copy, Debug)]
pub struct ConvertOptions {
    pub mode: Mode,
    /// Em GIF/WebP animado, usa só o primeiro quadro (figurinha estática).
    pub force_static: bool,
    /// Animadas saem em MP4 (para apps que só importam vídeo), não em WebP.
    pub mp4: bool,
}

impl Default for ConvertOptions {
    fn default() -> Self {
        Self {
            mode: Mode::Fit,
            force_static: false,
            mp4: false,
        }
    }
}

fn unique_path(dir: &Path, stem: &str, ext: &str) -> PathBuf {
    let mut n = 1;
    loop {
        let name = if n == 1 {
            format!("{stem}.{ext}")
        } else {
            format!("{stem}-{n}.{ext}")
        };
        let candidate = dir.join(name);
        if !candidate.exists() {
            return candidate;
        }
        n += 1;
    }
}

/// Converte uma imagem ou GIF direto para uma figurinha `.webp` pronta para o
/// WhatsApp (512x512; estática até 100 KB, animada até 500 KB e 10 s).
/// GIFs e WebPs animados viram figurinha animada; o resto, estática.
/// Retorna o caminho gravado e o tipo gerado.
pub fn convert_file(
    input: &Path,
    out_dir: &Path,
    options: ConvertOptions,
) -> Result<(PathBuf, Kind)> {
    let clip = load(input)?;
    let kind = if clip.is_animated() && !options.force_static {
        Kind::Animated
    } else {
        Kind::Static
    };
    let framing = Framing {
        mode: options.mode,
        ..Framing::default()
    };
    let sticker = Sticker {
        clip: &clip,
        framing,
    };
    fs::create_dir_all(out_dir)?;
    let stem = input
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "figurinha".into());
    if kind == Kind::Animated && options.mp4 {
        let path = unique_path(out_dir, &stem, "mp4");
        write_mp4(&path, &sticker)
            .with_context(|| format!("falha ao converter {}", input.display()))?;
        return Ok((path, kind));
    }
    let data = encode(&sticker, kind)
        .with_context(|| format!("falha ao converter {}", input.display()))?;
    let path = unique_path(out_dir, &stem, "webp");
    fs::write(&path, data)?;
    Ok((path, kind))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise() -> RgbaImage {
        let mut seed = 1u32;
        RgbaImage::from_fn(SIDE, SIDE, |_, _| {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            let [r, g, b, _] = seed.to_le_bytes();
            image::Rgba([r, g, b, 255])
        })
    }

    #[test]
    fn encoded_sticker_respects_limit_or_fails() {
        if let Ok(data) = encode_webp(&noise()) {
            assert!(data.len() <= MAX_STICKER_BYTES);
            assert_eq!(&data[8..12], b"WEBP");
        }
    }

    fn blank() -> Clip {
        Clip {
            frames: vec![RgbaImage::new(SIDE, SIDE)],
            delays: vec![0],
        }
    }

    fn pack(clip: &Clip, count: usize) -> Result<Cursor<Vec<u8>>> {
        let stickers: Vec<Sticker> = (0..count)
            .map(|_| Sticker {
                clip,
                framing: Framing::default(),
            })
            .collect();
        let mut buffer = Cursor::new(Vec::new());
        write_wastickers(&mut buffer, "Pack", "Eu", Kind::Static, &stickers)?;
        Ok(buffer)
    }

    #[test]
    fn pack_has_expected_entries() {
        let mut zip = zip::ZipArchive::new(pack(&blank(), 3).unwrap()).unwrap();
        assert_eq!(zip.len(), 6);
        assert!(zip.by_name("title.txt").is_ok());
        assert!(zip.by_name("author.txt").is_ok());
    }

    #[test]
    fn pack_rejects_too_few() {
        assert!(pack(&blank(), 2).is_err());
    }

    fn two_colors() -> Clip {
        let solid = |c| RgbaImage::from_pixel(64, 64, image::Rgba(c));
        Clip {
            frames: vec![solid([255, 0, 0, 255]), solid([0, 0, 255, 255])],
            delays: vec![500, 500],
        }
    }

    #[test]
    fn animated_keeps_motion_size_and_duration() {
        let data = encode_animated(&two_colors(), Framing::default()).unwrap();
        assert!(data.len() <= MAX_ANIMATED_BYTES);
        let decoder = WebPDecoder::new(Cursor::new(&data[..])).unwrap();
        assert_eq!(decoder.dimensions(), (SIDE, SIDE));
        let total: u32 = decoder
            .into_frames()
            .map(|f| {
                let (n, d) = f.unwrap().delay().numer_denom_ms();
                n / d
            })
            .sum();
        assert!((900..=1100).contains(&total), "duração: {total} ms");
    }

    #[test]
    fn animated_rejects_still_image() {
        assert!(encode_animated(&blank(), Framing::default()).is_err());
    }

    #[test]
    fn convert_file_makes_512_sticker_from_png() {
        let dir = std::env::temp_dir().join(format!("figurinhas-test-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let input = dir.join("foto.png");
        RgbaImage::from_pixel(300, 100, image::Rgba([10, 200, 30, 255]))
            .save(&input)
            .unwrap();
        let out = dir.join("saida");
        let (path, kind) = convert_file(&input, &out, ConvertOptions::default()).unwrap();
        assert_eq!(kind, Kind::Static);
        let data = fs::read(&path).unwrap();
        assert!(data.len() <= MAX_STICKER_BYTES);
        let decoder = WebPDecoder::new(Cursor::new(&data[..])).unwrap();
        assert_eq!(decoder.dimensions(), (SIDE, SIDE));
        // Segunda conversão não sobrescreve.
        let (second, _) = convert_file(&input, &out, ConvertOptions::default()).unwrap();
        assert_ne!(path, second);
        let _ = fs::remove_dir_all(&dir);
    }
}
