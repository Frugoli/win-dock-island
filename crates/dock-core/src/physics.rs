/// Critically/custom damped spring used for 60/120fps silky macOS animations.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Spring {
    pub value: f32,
    pub target: f32,
    pub velocity: f32,
    pub stiffness: f32,
    pub damping: f32,
}

impl Spring {
    /// Creates a critically damped spring (`damping = 2 * sqrt(stiffness)`).
    pub fn critically_damped(initial: f32, stiffness: f32) -> Self {
        let stiffness = stiffness.max(1.0);
        let damping = 2.0 * stiffness.sqrt();
        Self {
            value: initial,
            target: initial,
            velocity: 0.0,
            stiffness,
            damping,
        }
    }

    /// Standard snappy spring matching macOS Dock magnification feel.
    pub fn dock_magnification(initial: f32) -> Self {
        Self::critically_damped(initial, 360.0)
    }

    /// Standard smooth spring for Dock sliding / auto-hide / reordering.
    pub fn dock_slide(initial: f32) -> Self {
        Self::critically_damped(initial, 260.0)
    }

    pub fn set_target(&mut self, target: f32) {
        self.target = target;
    }

    pub fn snap_to(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Steps the spring forward by `dt` seconds using fixed substeps for stability.
    /// Returns `true` if the spring is still in motion.
    pub fn step(&mut self, dt: f32) -> bool {
        if !dt.is_finite() || dt <= 0.0 {
            return !self.is_settled(1e-3);
        }
        // Clamp huge frame hiccups and substep at <= 4ms for unconditional stability.
        let mut remaining = dt.min(0.1);
        const MAX_SUBSTEP: f32 = 1.0 / 240.0;

        while remaining > 0.0 {
            let h = remaining.min(MAX_SUBSTEP);
            let force = -self.stiffness * (self.value - self.target) - self.damping * self.velocity;
            self.velocity += force * h;
            self.value += self.velocity * h;
            remaining -= h;
        }

        if self.is_settled(1e-3) {
            self.value = self.target;
            self.velocity = 0.0;
            false
        } else {
            true
        }
    }

    pub fn is_settled(&self, epsilon: f32) -> bool {
        (self.value - self.target).abs() <= epsilon && self.velocity.abs() <= epsilon * 10.0
    }
}

/// Authentic macOS launching bounce animation (parabolic gravity arcs with gentle decay).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BounceAnimation {
    pub elapsed: f32,
    pub cycle_duration: f32,
    pub max_height: f32,
    pub completed_cycles: u32,
    pub max_cycles: Option<u32>,
    pub stopping: bool,
    /// `true` for the macOS "attention" bounce (window flashing for attention). It keeps
    /// bouncing while the app has windows and stops only when the app is activated.
    pub is_attention: bool,
}

impl BounceAnimation {
    /// Starts a launch bounce (typically 2–3 bounces or continuous until window appears).
    pub fn launching(icon_size: f32, max_cycles: Option<u32>) -> Self {
        Self {
            elapsed: 0.0,
            cycle_duration: 0.56,
            max_height: (icon_size * 0.55).clamp(18.0, 54.0),
            completed_cycles: 0,
            max_cycles,
            stopping: false,
            is_attention: false,
        }
    }

    /// Continuous, taller bounce used when an app requests attention (`FlashWindowEx`).
    pub fn attention(icon_size: f32) -> Self {
        Self {
            elapsed: 0.0,
            cycle_duration: 0.62,
            max_height: (icon_size * 0.75).clamp(24.0, 64.0),
            completed_cycles: 0,
            max_cycles: None,
            stopping: false,
            is_attention: true,
        }
    }

    /// Requests the bounce to finish smoothly at the end of the current hop.
    pub fn stop_gracefully(&mut self) {
        self.stopping = true;
    }

    /// Current upward displacement in logical pixels (`>= 0.0`).
    pub fn offset(&self) -> f32 {
        if self.is_done() {
            return 0.0;
        }
        let phase = (self.elapsed / self.cycle_duration).clamp(0.0, 1.0);
        // Parabolic flight under constant gravity: 4 * t * (1 - t) peaks at 1.0 when t = 0.5.
        let parabola = 4.0 * phase * (1.0 - phase);
        // Slight height decay on subsequent bounces when bounded.
        let decay = if self.max_cycles.is_some() {
            0.85_f32.powi(self.completed_cycles.min(3) as i32)
        } else {
            1.0
        };
        self.max_height * decay * parabola
    }

    /// Advances the bounce animation. Returns `true` while still active.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.is_done() {
            return false;
        }
        if dt <= 0.0 || !dt.is_finite() {
            return true;
        }
        self.elapsed += dt;
        while self.elapsed >= self.cycle_duration {
            self.elapsed -= self.cycle_duration;
            self.completed_cycles += 1;
            if self.stopping {
                self.elapsed = 0.0;
                self.max_cycles = Some(self.completed_cycles);
                return false;
            }
            if let Some(limit) = self.max_cycles
                && self.completed_cycles >= limit
            {
                self.elapsed = 0.0;
                return false;
            }
        }
        true
    }

    pub fn is_done(&self) -> bool {
        if let Some(limit) = self.max_cycles {
            self.completed_cycles >= limit
        } else {
            false
        }
    }
}

/// macOS "poof" smoke cloud animation when dragging an app off the Dock to remove it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PoofAnimation {
    pub x: f32,
    pub y: f32,
    pub progress: f32,
    pub duration: f32,
}

impl PoofAnimation {
    pub fn new(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            progress: 0.0,
            duration: 0.34,
        }
    }

    pub fn step(&mut self, dt: f32) -> bool {
        if dt > 0.0 && dt.is_finite() {
            self.progress = (self.progress + dt / self.duration).min(1.0);
        }
        !self.is_done()
    }

    pub fn is_done(&self) -> bool {
        self.progress >= 1.0
    }

    /// Returns puff radius scale and alpha for rendering the 5-lobe cloud.
    pub fn visual_params(&self) -> (f32, f32) {
        let t = self.progress.clamp(0.0, 1.0);
        let scale = 0.4 + 0.9 * (1.0 - (1.0 - t).powi(2));
        let alpha = (1.0 - t).powf(1.4);
        (scale, alpha)
    }
}

/// Manages macOS-style auto-hide reveal delay, keep-open locks (menus/stacks), and visibility spring.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct AutoHideController {
    pub visibility: Spring,
    pub edge_dwell_secs: f32,
    pub leave_grace_secs: f32,
    pub revealed: bool,
}

impl AutoHideController {
    pub fn new(auto_hide: bool) -> Self {
        let initial = if auto_hide { 0.0 } else { 1.0 };
        Self {
            visibility: Spring::dock_slide(initial),
            edge_dwell_secs: 0.0,
            leave_grace_secs: 0.0,
            revealed: !auto_hide,
        }
    }

    /// Updates auto-hide visibility state. Returns `true` if animation is still active.
    pub fn update(
        &mut self,
        dt: f32,
        auto_hide: bool,
        delay_ms: u32,
        cursor_at_edge: bool,
        cursor_over_dock: bool,
        keep_open: bool,
    ) -> bool {
        if !auto_hide {
            self.revealed = true;
            self.edge_dwell_secs = 0.0;
            self.leave_grace_secs = 0.0;
            self.visibility.set_target(1.0);
            return self.visibility.step(dt);
        }

        let delay_secs = (delay_ms as f32) / 1000.0;

        if keep_open || (self.revealed && (cursor_over_dock || cursor_at_edge)) {
            self.revealed = true;
            self.leave_grace_secs = 0.0;
        } else if !self.revealed && cursor_at_edge {
            self.edge_dwell_secs += dt.max(0.0);
            if self.edge_dwell_secs >= delay_secs {
                self.revealed = true;
                self.edge_dwell_secs = 0.0;
            }
        } else {
            self.edge_dwell_secs = 0.0;
            if self.revealed {
                self.leave_grace_secs += dt.max(0.0);
                // Short 180ms grace period before sliding back down so accidental micro-exits feel natural.
                if self.leave_grace_secs >= 0.18 {
                    self.revealed = false;
                    self.leave_grace_secs = 0.0;
                }
            }
        }

        self.visibility
            .set_target(if self.revealed { 1.0 } else { 0.0 });
        let spring_moving = self.visibility.step(dt);
        let timer_running = (!self.revealed && cursor_at_edge)
            || (self.revealed && !cursor_over_dock && !cursor_at_edge && !keep_open);
        spring_moving || timer_running
    }

    pub fn factor(&self) -> f32 {
        self.visibility.value.clamp(0.0, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spring_converges_smoothly_without_overshoot() {
        let mut s = Spring::dock_magnification(1.0);
        s.set_target(1.6);

        let mut max_seen = 1.0_f32;
        for _ in 0..120 {
            s.step(1.0 / 60.0);
            max_seen = max_seen.max(s.value);
        }
        assert!(s.is_settled(1e-3));
        assert!((s.value - 1.6).abs() < 1e-3);
        // Critically damped spring must not meaningfully overshoot target.
        assert!(max_seen <= 1.605);
    }

    #[test]
    fn spring_handles_zero_negative_and_large_dt() {
        let mut s = Spring::dock_slide(0.0);
        s.set_target(10.0);
        assert!(s.step(0.0));
        assert!(s.step(-0.5));
        assert!(s.step(f32::NAN));
        assert_eq!(s.value, 0.0);

        // Huge frame spike must remain finite and well-behaved.
        s.step(5.0);
        assert!(s.value.is_finite());
        s.snap_to(3.5);
        assert_eq!(s.value, 3.5);
        assert_eq!(s.velocity, 0.0);
    }

    #[test]
    fn bounce_animation_peaks_mid_cycle_and_finishes() {
        let mut b = BounceAnimation::launching(52.0, Some(2));
        assert_eq!(b.offset(), 0.0);

        // Quarter & half cycle
        assert!(b.step(b.cycle_duration * 0.5));
        let peak = b.offset();
        assert!((peak - b.max_height).abs() < 0.01);

        // Complete first cycle
        assert!(b.step(b.cycle_duration * 0.5));
        assert_eq!(b.completed_cycles, 1);

        // Second cycle has slight decay
        assert!(b.step(b.cycle_duration * 0.5));
        let second_peak = b.offset();
        assert!(second_peak < peak);

        // Finish second cycle
        assert!(!b.step(b.cycle_duration * 0.5));
        assert!(b.is_done());
        assert_eq!(b.offset(), 0.0);
        assert!(!b.step(0.1));
    }

    #[test]
    fn continuous_bounce_stops_gracefully() {
        let mut b = BounceAnimation::launching(52.0, None);
        assert!(b.step(0.0));
        assert!(b.step(0.2));
        assert!(!b.is_done());
        b.stop_gracefully();
        // Still finishing current arc
        assert!(b.step(0.1));
        assert!(!b.is_done());
        // Lands cleanly
        assert!(!b.step(0.5));
        assert!(b.is_done());
    }

    #[test]
    fn poof_animation_progresses_and_fades() {
        let mut p = PoofAnimation::new(100.0, 200.0);
        let (s0, a0) = p.visual_params();
        assert!(a0 > 0.99);
        assert!(p.step(0.17));
        let (s1, a1) = p.visual_params();
        assert!(s1 > s0);
        assert!(a1 < a0);
        assert!(!p.step(0.25));
        assert!(p.is_done());
        let (_, a2) = p.visual_params();
        assert!(a2 < 0.01);
    }

    #[test]
    fn auto_hide_controller_dwell_and_grace_behavior() {
        let mut ah = AutoHideController::new(true);
        assert_eq!(ah.factor(), 0.0);
        assert!(!ah.revealed);

        // Hover edge for less than delay -> still hidden
        assert!(ah.update(0.05, true, 120, true, false, false));
        assert!(!ah.revealed);

        // Reach delay -> reveals
        assert!(ah.update(0.08, true, 120, true, false, false));
        assert!(ah.revealed);

        // Advance until settled open
        for _ in 0..90 {
            ah.update(1.0 / 60.0, true, 120, false, true, false);
        }
        assert!(ah.factor() > 0.99);

        // Keep open overrides cursor leaving
        ah.update(0.5, true, 120, false, false, true);
        assert!(ah.revealed);

        // Leave without keep_open: grace period then hide
        ah.update(0.1, true, 120, false, false, false);
        assert!(ah.revealed);
        ah.update(0.12, true, 120, false, false, false);
        assert!(!ah.revealed);

        // Turning auto_hide off reveals immediately
        ah.update(0.016, false, 120, false, false, false);
        assert!(ah.revealed);
    }
}
