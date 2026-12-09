use crate::Color;

/// Linear interpolation between `a` and `b` for normalized progress `t`.
pub fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Cubic ease-out curve for quick, natural UI transitions.
pub fn ease_out_cubic(t: f32) -> f32 {
    let u = 1.0 - t.clamp(0.0, 1.0);
    1.0 - u * u * u
}

/// Smoothly interpolates between two sRGB colors.
pub fn mix_color(a: Color, b: Color, t: f32) -> Color {
    a.mix(b, (t.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Time-based eased scalar animation that stops requesting ticks once settled.
#[derive(Clone, Copy, Debug)]
pub struct AnimatedValue {
    value: f32,
    from: f32,
    target: f32,
    elapsed: f32,
    duration: f32,
}

impl AnimatedValue {
    pub const fn new(initial: f32) -> Self {
        Self {
            value: initial,
            from: initial,
            target: initial,
            elapsed: 0.0,
            duration: 0.0,
        }
    }

    pub const fn value(&self) -> f32 {
        self.value
    }

    pub const fn target(&self) -> f32 {
        self.target
    }

    pub fn is_active(&self) -> bool {
        self.duration > 0.0 && self.elapsed < self.duration
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.from = value;
        self.target = value;
        self.elapsed = 0.0;
        self.duration = 0.0;
    }

    pub fn set_target(&mut self, target: f32, duration_ms: f32, reduced_motion: bool) {
        if (self.target - target).abs() < 1e-4 && !self.is_active() {
            return;
        }
        if reduced_motion || duration_ms <= 0.0 {
            self.snap(target);
            return;
        }
        if (self.target - target).abs() < 1e-4 {
            return;
        }
        self.from = self.value;
        self.target = target;
        self.elapsed = 0.0;
        self.duration = duration_ms / 1000.0;
    }

    pub fn advance(&mut self, dt: f32) -> bool {
        if !self.is_active() {
            return false;
        }
        self.elapsed += dt.clamp(0.0, 0.05);
        if self.elapsed >= self.duration {
            self.snap(self.target);
            return false;
        }
        let p = ease_out_cubic(self.elapsed / self.duration);
        self.value = lerp(self.from, self.target, p);
        true
    }
}

/// Underdamped spring animation integrated in fixed substeps for stable frame pacing.
#[derive(Clone, Copy, Debug)]
pub struct SpringValue {
    value: f32,
    velocity: f32,
    target: f32,
    stiffness: f32,
    damping: f32,
}

impl SpringValue {
    pub const fn snappy(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: 420.0,
            damping: 30.0,
        }
    }

    pub const fn gentle(initial: f32) -> Self {
        Self {
            value: initial,
            velocity: 0.0,
            target: initial,
            stiffness: 300.0,
            damping: 28.0,
        }
    }

    pub const fn value(&self) -> f32 {
        self.value
    }

    pub const fn target(&self) -> f32 {
        self.target
    }

    pub fn is_active(&self) -> bool {
        (self.value - self.target).abs() > 0.001 || self.velocity.abs() > 0.001
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn set_target(&mut self, target: f32, reduced_motion: bool) {
        if reduced_motion {
            self.snap(target);
        } else {
            self.target = target;
        }
    }

    pub fn advance(&mut self, dt: f32) -> bool {
        if !self.is_active() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        let mut rem = dt.clamp(0.001, 0.05);
        while rem > 0.0 {
            let h = rem.min(0.008);
            let force = (self.target - self.value) * self.stiffness;
            let damp = -self.velocity * self.damping;
            self.velocity += (force + damp) * h;
            self.value += self.velocity * h;
            rem -= h;
        }
        if !self.is_active() {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_value_converges_and_idles() {
        let mut anim = AnimatedValue::new(0.0);
        anim.set_target(1.0, 120.0, false);
        assert!(anim.is_active());
        assert!(anim.advance(0.04));
        assert!(anim.value() > 0.0 && anim.value() < 1.0);
        for _ in 0..10 {
            anim.advance(0.02);
        }
        assert_eq!(anim.value(), 1.0);
        assert!(!anim.advance(0.016));
    }

    #[test]
    fn spring_value_converges_and_idles() {
        let mut spring = SpringValue::snappy(0.0);
        spring.set_target(1.0, false);
        assert!(spring.is_active());
        let mut frames = 0;
        while spring.advance(1.0 / 60.0) {
            frames += 1;
            assert!(frames < 60, "spring should settle within 1 second");
        }
        assert_eq!(spring.value(), 1.0);
        assert!(!spring.advance(1.0 / 60.0));
    }

    #[test]
    fn reduced_motion_snaps_immediately() {
        let mut anim = AnimatedValue::new(0.0);
        anim.set_target(1.0, 160.0, true);
        assert_eq!(anim.value(), 1.0);
        assert!(!anim.is_active());

        let mut spring = SpringValue::gentle(0.0);
        spring.set_target(1.0, true);
        assert_eq!(spring.value(), 1.0);
        assert!(!spring.is_active());
    }
}
