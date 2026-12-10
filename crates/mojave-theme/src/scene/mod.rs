mod canvas;
mod cliff;
mod encode;
mod fuji;
pub(crate) mod halftone;
mod harbour;
pub(crate) mod math;
mod redwood;

use crate::wallpaper::{Environment, Frame, SceneId};
use math::Blend;
use mojave_core::phase::{Phase, Sun};

pub(crate) trait Artwork {
    fn render(&mut self, env: &Environment, t: f64, frame: &mut Frame);
}

pub(crate) fn create(id: SceneId) -> Box<dyn Artwork> {
    match id {
        SceneId::FujiDawnLake => Box::new(fuji::Fuji::new()),
        SceneId::HarbourNeonSkyline => Box::new(harbour::Harbour::new()),
        SceneId::RedwoodForestLight => Box::new(redwood::Redwood::new()),
        SceneId::CliffVillageSea => Box::new(cliff::Cliff::new()),
    }
}

const QUANTUM: f64 = 32.0;

fn quantise(v: f32) -> f32 {
    ((f64::from(v) * QUANTUM).round() / QUANTUM) as f32
}

pub(crate) fn resolve<L: Blend + Copy>(env: &Environment, for_phase: impl Fn(Phase, Sun) -> L) -> L {
    let state = env.state;
    let sun = Sun { elevation: quantise(env.sun.elevation), progress: quantise(env.sun.progress) };
    let from = for_phase(state.from, sun);
    let t = f64::from(quantise(state.t));
    if state.from == state.to || t <= 0.0 {
        from
    } else if t >= 1.0 {
        for_phase(state.to, sun)
    } else {
        from.blend(&for_phase(state.to, sun), t)
    }
}

macro_rules! lighting {
    ($(#[$meta:meta])* pub struct $name:ident { $($field:ident: $ty:ty),* $(,)? }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq)]
        pub struct $name { $(pub $field: $ty),* }

        impl $crate::scene::math::Blend for $name {
            fn blend(&self, to: &Self, t: f64) -> Self {
                $name { $($field: $crate::scene::math::Blend::blend(&self.$field, &to.$field, t)),* }
            }
        }
    };
}

pub(crate) use lighting;
