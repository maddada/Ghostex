//! A spring solved exactly for any time step, so it looks the same at 60 and 120 Hz and keeps its
//! speed when its target changes mid flight. Everything that moves together uses the same
//! `Params`: springs are linear, so the gap between two islands stays constant while both move.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Params {
    /// Seconds one undamped swing would take. Smaller is snappier.
    pub response: f32,
    /// 1 settles without overshoot, below 1 overshoots a little.
    pub damping: f32,
}

/// Islands and the strip under them: everything geometric.
pub const GEOM: Params = Params {
    response: 0.36,
    damping: 0.94,
};
/// How islands go to a new place.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Pace {
    pub(crate) params: Params,
    /// How fast they set off: at 0 from rest, at 1 at their full speed.
    pub(crate) push: f32,
}

pub(crate) const GLIDE: Pace = Pace {
    params: GEOM,
    push: 0.0,
};
/// CDXC:Islands 2026-12-28 DECISION:
/// The user, on holding a dragged pane at the top or the side of another one: "it's animating, but there's a delay before it animates". Nothing waited: from rest the spring had gone a tenth of the way after 33 ms, which looks like waiting. So islands set off with a push while something is dragged.
pub(crate) const MAKE_ROOM: Pace = Pace {
    params: Params {
        response: 0.3,
        damping: 1.0,
    },
    push: 0.5,
};
/// Lanes and the overview: longer travel, no overshoot.
pub const TRAVEL: Params = Params {
    response: 0.44,
    damping: 1.0,
};
/// Fades and highlights.
pub const FADE: Params = Params {
    response: 0.22,
    damping: 1.0,
};

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    pub params: Params,
    /// Distance at which it counts as arrived.
    pub epsilon: f32,
}

impl Spring {
    pub fn new(value: f32, params: Params) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            params,
            // Under half a pixel: nobody sees it arrive, and the last stretch costs no frames.
            epsilon: 0.2,
        }
    }

    pub fn unit(value: f32, params: Params) -> Self {
        Self {
            epsilon: 0.0008,
            ..Self::new(value, params)
        }
    }

    pub fn to(&mut self, target: f32) {
        self.target = target;
    }

    /// `to` with a push. It goes by how far the target moved, so what moves together stays together
    /// and a target that comes back takes its push back.
    pub(crate) fn set_off(&mut self, target: f32, push: f32) {
        let full = std::f32::consts::TAU / self.params.response;
        self.velocity += (target - self.target) * full * push;
        self.target = target;
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    /// Its place itself moved: whatever way it still had to go stays the same.
    pub fn follow(&mut self, target: f32) {
        if self.settled() {
            self.snap(target);
        } else {
            self.value += target - self.target;
            self.target = target;
        }
    }

    /// The way from `from` to `to` in step with what is left of this one's: both are as far along at
    /// any time and arrive together, also when this one is fast already.
    pub fn in_step(&self, from: f32, to: f32) -> Self {
        let left = self.target - self.value;
        // From this speed on it would go past its end, which a list has nothing to show for.
        let most = std::f32::consts::TAU / self.params.response;
        let speed = match left == 0.0 {
            true => 0.0,
            false => (self.velocity / left).clamp(0.0, most),
        };
        Self {
            velocity: speed * (to - from),
            target: to,
            ..Self::new(from, self.params)
        }
    }

    pub fn settled(&self) -> bool {
        self.value == self.target && self.velocity == 0.0
    }

    /// Returns whether it still moves.
    pub fn step(&mut self, dt: f32) -> bool {
        if self.settled() {
            return false;
        }
        let w0 = std::f32::consts::TAU / self.params.response;
        let z = self.params.damping;
        let x0 = self.value - self.target;
        let v0 = self.velocity;
        let (x, v) = if z < 0.9999 {
            let wd = w0 * (1.0 - z * z).sqrt();
            let decay = (-z * w0 * dt).exp();
            let (sin, cos) = (wd * dt).sin_cos();
            let b = (v0 + z * w0 * x0) / wd;
            (
                decay * (x0 * cos + b * sin),
                decay * (v0 * cos - (z * w0 * b + wd * x0) * sin),
            )
        } else {
            let decay = (-w0 * dt).exp();
            let b = v0 + w0 * x0;
            (decay * (x0 + b * dt), decay * (v0 - w0 * b * dt))
        };
        self.value = self.target + x;
        self.velocity = v;
        if x.abs() < self.epsilon && v.abs() < self.epsilon * 12.0 {
            self.value = self.target;
            self.velocity = 0.0;
            return false;
        }
        true
    }
}
