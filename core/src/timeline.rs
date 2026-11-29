//! Conta dos tempos das animações, sem dependências externas.

/// Duração máxima de uma figurinha animada.
pub const MAX_MS: u32 = 10_000;

/// Quadro visível no instante `t`, repetindo a animação em ciclo.
pub fn frame_at(delays: &[u32], t: u64) -> usize {
    let total: u64 = delays.iter().map(|&d| u64::from(d)).sum();
    if total == 0 {
        return 0;
    }
    let mut left = t % total;
    for (i, &delay) in delays.iter().enumerate() {
        if left < u64::from(delay) {
            return i;
        }
        left -= u64::from(delay);
    }
    delays.len() - 1
}

/// Reamostra em intervalos iguais de `step` ms, cortando em 10 segundos.
/// Retorna o índice do quadro original usado em cada instante.
pub fn sample(delays: &[u32], step: u32) -> Vec<usize> {
    let total: u32 = delays.iter().sum::<u32>().min(MAX_MS);
    let step = step.max(1);
    let count = ((total + step / 2) / step).clamp(2, (MAX_MS / step).max(2));
    (0..count)
        .map(|i| frame_at(delays, u64::from((i * step).min(total.saturating_sub(1)))))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_frame_and_loops() {
        let d = [100, 200];
        assert_eq!(frame_at(&d, 0), 0);
        assert_eq!(frame_at(&d, 99), 0);
        assert_eq!(frame_at(&d, 100), 1);
        assert_eq!(frame_at(&d, 300), 0);
    }

    #[test]
    fn keeps_speed() {
        assert_eq!(sample(&[200, 200], 100), vec![0, 0, 1, 1]);
    }

    #[test]
    fn never_exceeds_ten_seconds() {
        for step in [66, 83, 100, 125, 200] {
            let s = sample(&[100; 500], step);
            assert!(s.len() as u32 * step <= MAX_MS);
        }
    }

    #[test]
    fn very_short_still_has_two_samples() {
        assert_eq!(sample(&[20, 20], 200).len(), 2);
    }
}
