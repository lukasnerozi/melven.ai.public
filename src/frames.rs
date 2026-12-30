//! Custo sustentado do desenho em software. Mantém o tamanho lógico e a
//! resolução dos controles do GPUI, ajustando só a imagem em telas densas.
use std::time::Duration;

#[derive(Default)]
pub struct Quality {
    steps: u8,
    slow: u8,
    fast: u8,
}

impl Quality {
    pub fn scale(&self, native: f32) -> f32 {
        (native - self.steps as f32 * 0.25).max(1.).min(native)
    }

    pub fn sample(&mut self, native: f32, elapsed: Duration, target: Duration) {
        let ratio = elapsed.as_secs_f32() / target.as_secs_f32();
        self.slow = if ratio > 0.9 { self.slow + 1 } else { 0 };
        self.fast = if ratio < 0.42 { self.fast + 1 } else { 0 };
        if self.slow == 8 {
            if self.scale(native) > 1. {
                self.steps = self.steps.saturating_add(1);
            }
            self.slow = 0;
        } else if self.fast == 90 {
            self.steps = self.steps.saturating_sub(1);
            self.fast = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn isolated_spikes_do_not_reduce_detail() {
        let mut q = super::Quality::default();
        let t = std::time::Duration::from_millis(16);
        q.sample(2., t, t);
        assert_eq!(q.scale(2.), 2.);
        for _ in 0..60 {
            q.sample(2., t, t);
        }
        assert_eq!(q.scale(2.), 1.);
        for _ in 0..360 {
            q.sample(2., t / 4, t);
        }
        assert_eq!(q.scale(2.), 2.);
        assert_eq!(q.scale(1.), 1.);
    }
}
