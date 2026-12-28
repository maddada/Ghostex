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
/// Measuring only (W1292): how islands make room while something is dragged, and how much of the way
/// they start with at once. TRY_RESP=0.28 TRY_DAMP=1 TRY_KICK=0.5
pub fn making_room() -> (Params, f32) {
    static HOW: std::sync::OnceLock<(Params, f32)> = std::sync::OnceLock::new();
    *HOW.get_or_init(|| {
        let of = |name: &str, or: f32| {
            std::env::var(name)
                .ok()
                .and_then(|v| v.parse().ok())
                .unwrap_or(or)
        };
        let params = Params {
            response: of("TRY_RESP", GEOM.response),
            damping: of("TRY_DAMP", GEOM.damping),
        };
        (params, of("TRY_KICK", 0.0))
    })
}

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

    /// `to`, starting at once: the way to go is added to its speed.
    pub fn off_to(&mut self, target: f32, kick: f32) {
        let w0 = std::f32::consts::TAU / self.params.response;
        self.velocity += (target - self.target) * kick * w0;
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
