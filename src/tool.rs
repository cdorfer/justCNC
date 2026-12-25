use crate::lang::{say, tr};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Flat,
    Ball,
    /// Ball tip of `tip_radius`, then a cone with `half_angle` degrees per side.
    TaperedBall { tip_radius: f64, half_angle: f64 },
    /// V-bit; `angle` is the full included angle in degrees.
    V { angle: f64 },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Tool {
    pub name: String,
    pub number: u32,
    pub shape: Shape,
    pub diameter: f64,
    pub feed: f64,
    pub plunge: f64,
    pub rpm: f64,
    pub stepover: f64,
    pub stepdown: f64,
    /// Own values for single materials, by material name. Only used in the library;
    /// a toolpath holds the finished values from `on`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub own: BTreeMap<String, Cutting>,
}

/// The part of a tool that depends on the material.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cutting {
    pub feed: f64,
    pub plunge: f64,
    pub rpm: f64,
    pub stepover: f64,
    pub stepdown: f64,
}

impl Tool {
    pub fn cutting(&self) -> Cutting {
        Cutting { feed: self.feed, plunge: self.plunge, rpm: self.rpm, stepover: self.stepover, stepdown: self.stepdown }
    }
    /// This tool as a toolpath in the given material uses it.
    pub fn on(&self, material: &str) -> Tool {
        let c = self.own.get(material).copied().unwrap_or(self.cutting());
        Tool { feed: c.feed, plunge: c.plunge, rpm: c.rpm, stepover: c.stepover, stepdown: c.stepdown, own: BTreeMap::new(), ..self.clone() }
    }
    pub fn radius(&self) -> f64 {
        self.diameter / 2.0
    }
    /// Height of the cutting surface above the tip at distance `r` from the axis.
    pub fn profile(&self, r: f64) -> f64 {
        let rad = self.radius();
        match self.shape {
            Shape::Flat => 0.0,
            Shape::Ball => rad - (rad * rad - r * r).max(0.0).sqrt(),
            Shape::V { angle } => r / (angle.to_radians() / 2.0).tan(),
            Shape::TaperedBall { tip_radius: t, half_angle } => {
                let a = half_angle.to_radians();
                let rt = t * a.cos(); // where the cone is tangent to the ball
                if r <= rt {
                    t - (t * t - r * r).max(0.0).sqrt()
                } else {
                    t - t * a.sin() + (r - rt) / a.tan()
                }
            }
        }
    }
    /// Height of the ridges left between two finishing lines on a level surface.
    pub fn ridges(&self) -> Option<f64> {
        let r = match self.shape {
            Shape::Ball => self.radius(),
            Shape::TaperedBall { tip_radius, .. } => tip_radius,
            _ => return None,
        };
        let half = self.stepover / 2.0;
        Some(if half < r { r - (r * r - half * half).sqrt() } else { r })
    }
    /// Short description of the cutter's shape and size.
    pub fn summary(&self) -> String {
        let d = self.diameter;
        match self.shape {
            Shape::Flat => say!("Flat, {} mm", d),
            Shape::Ball => say!("Ball, {} mm", d),
            Shape::TaperedBall { tip_radius, half_angle } => say!("Tapered, R{} mm, {}°", tip_radius, half_angle),
            Shape::V { angle } => say!("V, {}°, {} mm", angle, d),
        }
    }
    pub fn validate(&self) -> Result<(), String> {
        let pos = |v: f64, what: String| {
            if v.is_finite() && v > 0.0 { Ok(()) } else { Err(what) }
        };
        pos(self.diameter, say!("{}: diameter must be above 0", self.name))?;
        pos(self.feed, say!("{}: feed must be above 0", self.name))?;
        pos(self.plunge, say!("{}: plunge feed must be above 0", self.name))?;
        pos(self.rpm, say!("{}: spindle speed must be above 0", self.name))?;
        pos(self.stepover, say!("{}: stepover must be above 0", self.name))?;
        pos(self.stepdown, say!("{}: depth per pass must be above 0", self.name))?;
        if self.stepover > self.diameter {
            return Err(say!("{}: stepover is larger than the tool", self.name));
        }
        match self.shape {
            Shape::V { angle } if !(1.0..179.0).contains(&angle) => Err(say!("{}: V angle must be 1 to 179 degrees", self.name)),
            Shape::TaperedBall { tip_radius, half_angle }
                if tip_radius <= 0.0 || tip_radius > self.radius() || !(0.1..80.0).contains(&half_angle) =>
            {
                Err(say!("{}: tip radius or taper angle is not possible", self.name))
            }
            _ => Ok(()),
        }
    }
}

/// Starter library, using the speeds found in the reference jobs.
pub fn default_tools() -> Vec<Tool> {
    let t = |name: &str, shape, diameter, feed, plunge, rpm, stepover, stepdown| Tool {
        name: name.into(), number: 1, shape, diameter, feed, plunge, rpm, stepover, stepdown, own: BTreeMap::new(),
    };
    vec![
        t(tr("End mill 6 mm"), Shape::Flat, 6.0, 4000.0, 2000.0, 26000.0, 3.0, 10.0),
        t(tr("End mill 3 mm"), Shape::Flat, 3.0, 2000.0, 800.0, 24000.0, 1.2, 3.0),
        t(tr("Ball nose 2 mm"), Shape::Ball, 2.0, 1740.0, 1740.0, 29000.0, 0.2, 4.0),
        t(tr("Tapered ball R0.5, 5 deg"), Shape::TaperedBall { tip_radius: 0.5, half_angle: 5.0 }, 6.0, 1800.0, 900.0, 26000.0, 0.12, 4.0),
        t(tr("V-bit 90 deg, 6 mm"), Shape::V { angle: 90.0 }, 6.0, 500.0, 500.0, 16000.0, 0.4, 3.0),
        t(tr("V-bit 60 deg, 6 mm"), Shape::V { angle: 60.0 }, 6.0, 500.0, 500.0, 16000.0, 0.4, 3.0),
    ]
}
