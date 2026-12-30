use super::{BLOCK, ServiceError, validate_gain};

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
pub enum BusId {
    Master,
    Music,
    /// Compatibility spelling of `Effects`, sharing gain, mute and budget.
    Sfx,
    Voice,
    Effects,
    Ui,
}

impl BusId {
    pub(super) fn index(self) -> usize {
        match self {
            Self::Master => 0,
            Self::Music => 1,
            Self::Effects | Self::Sfx => 2,
            Self::Voice => 3,
            Self::Ui => 4,
        }
    }
}

#[derive(Clone, Copy)]
struct Ramp {
    start: f64,
    target: f64,
    elapsed: usize,
    length: usize,
}

impl Ramp {
    const UNITY: Self = Self {
        start: 1.,
        target: 1.,
        elapsed: 0,
        length: 0,
    };

    fn at(&self, offset: usize) -> f64 {
        let frame = self.elapsed.saturating_add(offset);
        if frame >= self.length {
            return self.target;
        }
        let t = frame as f64 / self.length as f64;
        self.start * (1. - t) + self.target * t
    }

    fn retarget(&mut self, gain: f32, length: usize) -> Result<(), ServiceError> {
        *self = Self {
            start: self.at(0),
            target: validate_gain(gain)?.into(),
            elapsed: 0,
            length,
        };
        Ok(())
    }

    fn audible_frames(&self) -> usize {
        if self.target > 0. {
            BLOCK
        } else if self.start > 0. {
            (self.length - self.elapsed).min(BLOCK)
        } else {
            0
        }
    }

    fn advance(&mut self, count: usize) {
        self.elapsed += count.min(self.length - self.elapsed);
    }
}

#[derive(Clone, Copy)]
pub(super) struct Bus {
    gain: Ramp,
    duck: Ramp,
    pub muted: bool,
    pub limit: usize,
}

impl Default for Bus {
    fn default() -> Self {
        Self {
            gain: Ramp::UNITY,
            duck: Ramp::UNITY,
            muted: false,
            limit: usize::MAX,
        }
    }
}

impl Bus {
    pub fn fade(&mut self, gain: f32, frames: usize) -> Result<(), ServiceError> {
        self.gain.retarget(gain, frames)
    }

    pub fn duck(&mut self, gain: f32, frames: usize) -> Result<(), ServiceError> {
        if gain > 1. {
            return Err(ServiceError::InvalidGain);
        }
        self.duck.retarget(gain, frames)
    }

    fn scale(&self, offset: usize) -> f64 {
        self.gain.at(offset) * self.duck.at(offset)
    }

    fn audible_frames(&self) -> usize {
        if self.muted {
            0
        } else {
            self.gain.audible_frames().min(self.duck.audible_frames())
        }
    }
}

#[derive(Default)]
pub(super) struct Buses(pub [Bus; 5]);

impl Buses {
    pub fn steady_scale(&self, id: BusId) -> Option<f64> {
        let steady =
            |bus: &Bus| bus.gain.elapsed >= bus.gain.length && bus.duck.elapsed >= bus.duck.length;
        (steady(&self.0[0]) && steady(&self.0[id.index()])).then(|| self.scale(id, 0))
    }
    pub fn scale(&self, id: BusId, offset: usize) -> f64 {
        let master = self.0[0].scale(offset);
        if id == BusId::Master {
            master
        } else {
            master * self.0[id.index()].scale(offset)
        }
    }

    pub fn audible_frames(&self, id: BusId) -> usize {
        self.0[0]
            .audible_frames()
            .min(self.0[id.index()].audible_frames())
    }

    pub fn advance(&mut self, count: usize) {
        for bus in &mut self.0 {
            bus.gain.advance(count);
            bus.duck.advance(count);
        }
    }
}
