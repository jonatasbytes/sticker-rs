//! Saída em MP4 (H.264) para apps que só importam vídeo como figurinha animada.
//! Usa o `ffmpeg` instalado no sistema; só depende da biblioteca padrão.

use std::io::{self, Write};
use std::path::Path;
use std::process::{Command, Stdio};

fn other(message: String) -> io::Error {
    io::Error::new(io::ErrorKind::Other, message)
}

/// Diz se o `ffmpeg` está acessível no PATH.
pub fn ffmpeg_available() -> bool {
    Command::new("ffmpeg")
        .arg("-version")
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|s| s.success())
        .unwrap_or(false)
}

/// Grava um MP4 `side`x`side` a partir de quadros RGBA crus (side*side*4 bytes cada),
/// na taxa `fps`. O MP4 não tem transparência: o chamador deve compor o fundo antes.
pub fn encode_mp4<B: AsRef<[u8]>>(
    path: &Path,
    frames: impl Iterator<Item = B>,
    side: u32,
    fps: u32,
) -> io::Result<()> {
    let mut child = Command::new("ffmpeg")
        .args([
            "-loglevel",
            "error",
            "-y",
            "-f",
            "rawvideo",
            "-pix_fmt",
            "rgba",
        ])
        .args([
            "-s",
            &format!("{side}x{side}"),
            "-r",
            &fps.to_string(),
            "-i",
            "-",
        ])
        .args(["-an", "-c:v", "libx264", "-pix_fmt", "yuv420p"])
        .args([
            "-preset",
            "veryfast",
            "-crf",
            "23",
            "-movflags",
            "+faststart",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == io::ErrorKind::NotFound {
                other("ffmpeg não encontrado: instale o ffmpeg e deixe-o no PATH".into())
            } else {
                e
            }
        })?;

    let expected = (side as usize) * (side as usize) * 4;
    let mut stdin = child.stdin.take().expect("stdin pedido como piped");
    let mut write_error = None;
    for frame in frames {
        let frame = frame.as_ref();
        if frame.len() != expected {
            write_error = Some(other("quadro com tamanho inesperado".into()));
            break;
        }
        if let Err(e) = stdin.write_all(frame) {
            // O ffmpeg pode ter encerrado por erro; o motivo vem do stderr.
            write_error = Some(e);
            break;
        }
    }
    drop(stdin);

    let output = child.wait_with_output()?;
    if !output.status.success() {
        let log = String::from_utf8_lossy(&output.stderr);
        return Err(other(format!("falha no ffmpeg: {}", log.trim())));
    }
    match write_error {
        Some(e) => Err(e),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_playable_mp4() {
        if !ffmpeg_available() {
            return;
        }
        let side = 64u32;
        let colors = [[255u8, 0, 0, 255], [0, 255, 0, 255], [0, 0, 255, 255]];
        let frames: Vec<Vec<u8>> = (0..30)
            .map(|i| colors[i % 3].repeat((side * side) as usize))
            .collect();
        let path = std::env::temp_dir().join(format!("figurinhas-mp4-{}.mp4", std::process::id()));
        encode_mp4(&path, frames.iter().map(|f| f.as_slice()), side, 15).unwrap();
        let data = std::fs::read(&path).unwrap();
        assert_eq!(&data[4..8], b"ftyp");
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn rejects_wrong_frame_size() {
        if !ffmpeg_available() {
            return;
        }
        let path = std::env::temp_dir().join(format!("figurinhas-bad-{}.mp4", std::process::id()));
        let bad = [0u8; 10];
        assert!(encode_mp4(&path, std::iter::once(&bad[..]), 64, 15).is_err());
        let _ = std::fs::remove_file(&path);
    }
}
