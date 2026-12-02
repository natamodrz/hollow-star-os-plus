//! DWM animation primitives (TBA-2): time-based tweens paced by a 60 FPS frame clock.
//!
//! Animations advance by elapsed time, not by frame count, so a slow frame (blur, a busy CPU)
//! shortens the animation's frame rate instead of stretching its duration. Pixel work per frame
//! is the caller's job (usually a dirty rectangle presented with `flush_fb_rect`).

use crate::fx::{Q16_ONE, ease_in_out_quad, ease_out_cubic};

/// Target frame period (~60 FPS).
pub const FRAME_MS: u64 = 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Easing {
    Linear,
    OutCubic,
    InOutQuad,
}

impl Easing {
    /// Applies the curve to `t` in `0..=Q16_ONE`.
    pub fn apply(self, t_q16: u32) -> u32 {
        let t = t_q16.min(Q16_ONE);
        match self {
            Self::Linear => t,
            Self::OutCubic => ease_out_cubic(t),
            Self::InOutQuad => ease_in_out_quad(t),
        }
    }
}

/// One animation from `start_ms` lasting `duration_ms`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tween {
    start_ms: u64,
    duration_ms: u64,
    easing: Easing,
}

impl Tween {
    pub const fn new(start_ms: u64, duration_ms: u64, easing: Easing) -> Self {
        Self {
            start_ms,
            duration_ms,
            easing,
        }
    }

    /// Eased progress at `now_ms`, `0..=Q16_ONE` (clamped before the start and after the end).
    pub fn progress_q16(&self, now_ms: u64) -> u32 {
        if self.duration_ms == 0 {
            return Q16_ONE;
        }
        let elapsed = now_ms.saturating_sub(self.start_ms).min(self.duration_ms);
        let t = ((elapsed << 16) / self.duration_ms) as u32;
        self.easing.apply(t)
    }

    pub fn is_done(&self, now_ms: u64) -> bool {
        now_ms.saturating_sub(self.start_ms) >= self.duration_ms
    }

    /// Value between `from` and `to` at `now_ms`.
    pub fn lerp(&self, now_ms: u64, from: i32, to: i32) -> i32 {
        lerp_q16(from, to, self.progress_q16(now_ms))
    }
}

/// `from + (to - from) * p` for `p` in `0..=Q16_ONE`.
pub fn lerp_q16(from: i32, to: i32, p_q16: u32) -> i32 {
    let span = i64::from(to) - i64::from(from);
    (i64::from(from) + (span * i64::from(p_q16.min(Q16_ONE))) / i64::from(Q16_ONE)) as i32
}

/// Paces frames on a fixed [`FRAME_MS`] grid; when a frame overruns, the next deadline is
/// re-anchored to now (frames are dropped, never fast-forwarded).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameClock {
    next_ms: u64,
}

impl FrameClock {
    pub const fn new(now_ms: u64) -> Self {
        Self {
            next_ms: now_ms + FRAME_MS,
        }
    }

    /// Milliseconds to wait before the next frame (`0` when late), and moves the deadline on.
    pub fn advance(&mut self, now_ms: u64) -> u64 {
        if now_ms >= self.next_ms {
            self.next_ms = now_ms + FRAME_MS;
            0
        } else {
            let wait = self.next_ms - now_ms;
            self.next_ms += FRAME_MS;
            wait
        }
    }
}

/// Runs `frame(progress_q16)` at up to 60 FPS for `duration_ms`. The last call always gets
/// `Q16_ONE`, so the caller's final frame matches the settled state.
pub fn animate(duration_ms: u64, easing: Easing, mut frame: impl FnMut(u32)) {
    let start = libdelta::uptime_ms();
    let tween = Tween::new(start, duration_ms, easing);
    let mut clock = FrameClock::new(start);
    loop {
        let now = libdelta::uptime_ms();
        frame(tween.progress_q16(now));
        if tween.is_done(now) {
            break;
        }
        let wait = clock.advance(libdelta::uptime_ms());
        crate::sleep_ms(wait);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tween_progress_is_time_based_and_clamped() {
        let t = Tween::new(1_000, 200, Easing::Linear);
        assert_eq!(t.progress_q16(900), 0);
        assert_eq!(t.progress_q16(1_100), Q16_ONE / 2);
        assert_eq!(t.progress_q16(1_200), Q16_ONE);
        assert_eq!(t.progress_q16(5_000), Q16_ONE);
        assert!(!t.is_done(1_199) && t.is_done(1_200));
        assert_eq!(t.lerp(1_100, 10, 30), 20);
    }

    #[test]
    fn out_cubic_runs_ahead_of_linear() {
        let lin = Tween::new(0, 100, Easing::Linear);
        let out = Tween::new(0, 100, Easing::OutCubic);
        assert!(out.progress_q16(30) > lin.progress_q16(30));
        assert_eq!(out.progress_q16(100), Q16_ONE);
        assert_eq!(Tween::new(0, 0, Easing::OutCubic).progress_q16(0), Q16_ONE);
    }

    #[test]
    fn frame_clock_paces_and_drops_late_frames() {
        let mut c = FrameClock::new(0);
        assert_eq!(c.advance(4), 12); // on time: wait for the 16 ms boundary
        assert_eq!(c.advance(20), 12); // next boundary is 32
        assert_eq!(c.advance(100), 0); // overran: no catch-up burst
        assert_eq!(c.advance(101), 15); // re-anchored to 116
    }

    #[test]
    fn lerp_handles_shrinking_ranges() {
        assert_eq!(lerp_q16(100, 0, Q16_ONE / 4), 75);
        assert_eq!(lerp_q16(-8, 8, Q16_ONE), 8);
    }
}
