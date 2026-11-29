//! Conta do enquadramento, sem dependências externas.

/// Lado da figurinha, em pixels.
pub const SIDE: u32 = 512;
/// Borda transparente usada no modo "imagem inteira".
pub const MARGIN: u32 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    /// Imagem inteira visível, sobra transparente.
    Fit,
    /// Preenche o quadrado, cortando as sobras.
    Fill,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Framing {
    pub mode: Mode,
    pub zoom: f32,
    /// Deslocamento do centro, em fração do lado (0.0 = centralizado).
    pub offset_x: f32,
    pub offset_y: f32,
}

impl Default for Framing {
    fn default() -> Self {
        Self {
            mode: Mode::Fit,
            zoom: 1.0,
            offset_x: 0.0,
            offset_y: 0.0,
        }
    }
}

/// Recorte da origem (x, y, w, h) e onde colá-lo na tela de 512x512.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placement {
    pub src: (u32, u32, u32, u32),
    pub dst: (u32, u32, u32, u32),
}

/// Retorna `None` quando a imagem ficou totalmente fora do quadro.
pub fn place(width: u32, height: u32, f: Framing) -> Option<Placement> {
    if width == 0 || height == 0 {
        return None;
    }
    let (w, h, side) = (width as f32, height as f32, SIDE as f32);
    let base = match f.mode {
        Mode::Fit => (SIDE - 2 * MARGIN) as f32 / w.max(h),
        Mode::Fill => side / w.min(h),
    };
    let scale = base * f.zoom.max(0.05);
    let left = (side - w * scale) / 2.0 + f.offset_x * side;
    let top = (side - h * scale) / 2.0 + f.offset_y * side;

    // Parte da imagem que cai dentro do quadro.
    let x0 = left.max(0.0).round();
    let y0 = top.max(0.0).round();
    let x1 = (left + w * scale).min(side).round();
    let y1 = (top + h * scale).min(side).round();
    if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
        return None;
    }

    let sx = (((x0 - left) / scale).round().max(0.0) as u32).min(width - 1);
    let sy = (((y0 - top) / scale).round().max(0.0) as u32).min(height - 1);
    let sw = (((x1 - x0) / scale).round().max(1.0) as u32).min(width - sx);
    let sh = (((y1 - y0) / scale).round().max(1.0) as u32).min(height - sy);

    Some(Placement {
        src: (sx, sy, sw, sh),
        dst: (x0 as u32, y0 as u32, (x1 - x0) as u32, (y1 - y0) as u32),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_margin_and_whole_image() {
        let p = place(1000, 500, Framing::default()).unwrap();
        assert_eq!(p.src, (0, 0, 1000, 500));
        assert_eq!(p.dst, (16, 136, 480, 240));
    }

    #[test]
    fn fill_crops_the_longer_side() {
        let f = Framing {
            mode: Mode::Fill,
            ..Framing::default()
        };
        let p = place(1000, 500, f).unwrap();
        assert_eq!(p.src, (250, 0, 500, 500));
        assert_eq!(p.dst, (0, 0, 512, 512));
    }

    #[test]
    fn fully_outside_is_none() {
        let f = Framing {
            offset_x: 3.0,
            ..Framing::default()
        };
        assert!(place(100, 100, f).is_none());
    }

    #[test]
    fn never_leaves_bounds() {
        for (w, h) in [(1, 1), (1, 5000), (5000, 1), (333, 777), (4096, 4096)] {
            for mode in [Mode::Fit, Mode::Fill] {
                for zoom in [0.2, 1.0, 5.0] {
                    for off in [-1.0, -0.37, 0.0, 0.5, 1.0] {
                        let f = Framing {
                            mode,
                            zoom,
                            offset_x: off,
                            offset_y: -off,
                        };
                        if let Some(p) = place(w, h, f) {
                            let (sx, sy, sw, sh) = p.src;
                            let (dx, dy, dw, dh) = p.dst;
                            assert!(sw > 0 && sh > 0 && sx + sw <= w && sy + sh <= h);
                            assert!(dw > 0 && dh > 0 && dx + dw <= SIDE && dy + dh <= SIDE);
                        }
                    }
                }
            }
        }
    }
}
