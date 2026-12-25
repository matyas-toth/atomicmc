//! `IntProvider`, `FloatProvider`, `HeightProvider` and weighted lists.

use super::data::{f32_of, i32_of, strip};
use super::random::RandomSource;
use super::surface::anchor;
use serde_json::Value;

pub fn next_int_inclusive<R: RandomSource + ?Sized>(r: &mut R, a: i32, b: i32) -> i32 {
    if a >= b { a } else { r.next_int(b - a + 1) + a }
}

/// `WeightedList` (`[{data, weight}]`).
#[derive(Debug, Clone)]
pub struct Weighted<T> {
    pub items: Vec<(T, i32)>,
    total: i32,
}

impl<T> Weighted<T> {
    pub fn new(items: Vec<(T, i32)>) -> Self {
        let total = items.iter().map(|i| i.1).sum();
        Weighted { items, total }
    }

    pub fn parse(v: &'static Value, mut f: impl FnMut(&'static Value) -> T) -> Self {
        Self::new(
            v.as_array()
                .unwrap()
                .iter()
                .map(|e| (f(&e["data"]), e["weight"].as_i64().unwrap_or(1) as i32))
                .collect(),
        )
    }

    pub fn pick<R: RandomSource + ?Sized>(&self, r: &mut R) -> Option<&T> {
        if self.total <= 0 {
            return None;
        }
        let mut n = r.next_int(self.total);
        self.items.iter().find_map(|(t, w)| {
            n -= w;
            (n < 0).then_some(t)
        })
    }
}

#[derive(Debug, Clone)]
pub enum IntP {
    Const(i32),
    Uniform(i32, i32),
    Biased(i32, i32),
    Clamped(Box<IntP>, i32, i32),
    ClampedNormal {
        mean: f32,
        dev: f32,
        min: i32,
        max: i32,
    },
    Weighted(Weighted<IntP>),
}

impl IntP {
    pub fn parse(v: &'static Value) -> IntP {
        if v.is_number() {
            return IntP::Const(i32_of(v));
        }
        let (lo, hi) = (i32_of(&v["min_inclusive"]), i32_of(&v["max_inclusive"]));
        match strip(v["type"].as_str().unwrap_or("")) {
            "constant" => IntP::Const(i32_of(&v["value"])),
            "uniform" => IntP::Uniform(lo, hi),
            "biased_to_bottom" => IntP::Biased(lo, hi),
            "clamped" => IntP::Clamped(Box::new(IntP::parse(&v["source"])), lo, hi),
            "clamped_normal" => IntP::ClampedNormal {
                mean: f32_of(&v["mean"]),
                dev: f32_of(&v["deviation"]),
                min: lo,
                max: hi,
            },
            "weighted_list" => IntP::Weighted(Weighted::parse(&v["distribution"], IntP::parse)),
            t => panic!("unknown int provider {t}"),
        }
    }

    pub fn sample<R: RandomSource + ?Sized>(&self, r: &mut R) -> i32 {
        match self {
            IntP::Const(c) => *c,
            IntP::Uniform(a, b) => r.next_int(b - a + 1) + a,
            IntP::Biased(a, b) => {
                let n = r.next_int(b - a + 1);
                a + r.next_int(n + 1)
            }
            IntP::Clamped(s, a, b) => s.sample(r).clamp(*a, *b),
            IntP::ClampedNormal {
                mean,
                dev,
                min,
                max,
            } => (mean + r.next_gaussian() as f32 * dev).clamp(*min as f32, *max as f32) as i32,
            IntP::Weighted(w) => w.pick(r).map_or(0, |p| p.sample(r)),
        }
    }

    pub fn max(&self) -> i32 {
        match self {
            IntP::Const(c) => *c,
            IntP::Uniform(_, b) | IntP::Biased(_, b) => *b,
            IntP::Clamped(s, _, b) => s.max().min(*b),
            IntP::ClampedNormal { max, .. } => *max,
            IntP::Weighted(w) => w.items.iter().map(|i| i.0.max()).max().unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone)]
pub enum FloatP {
    Const(f32),
    Uniform(f32, f32),
    Trapezoid {
        min: f32,
        max: f32,
        plateau: f32,
    },
    ClampedNormal {
        mean: f32,
        dev: f32,
        min: f32,
        max: f32,
    },
}

impl FloatP {
    pub fn parse(v: &Value) -> FloatP {
        if v.is_number() {
            return FloatP::Const(f32_of(v));
        }
        match strip(v["type"].as_str().unwrap_or("")) {
            "constant" => FloatP::Const(f32_of(&v["value"])),
            "uniform" => FloatP::Uniform(f32_of(&v["min_inclusive"]), f32_of(&v["max_exclusive"])),
            "trapezoid" => FloatP::Trapezoid {
                min: f32_of(&v["min"]),
                max: f32_of(&v["max"]),
                plateau: f32_of(&v["plateau"]),
            },
            "clamped_normal" => FloatP::ClampedNormal {
                mean: f32_of(&v["mean"]),
                dev: f32_of(&v["deviation"]),
                min: f32_of(&v["min"]),
                max: f32_of(&v["max"]),
            },
            t => panic!("unknown float provider {t}"),
        }
    }

    pub fn sample<R: RandomSource + ?Sized>(&self, r: &mut R) -> f32 {
        match self {
            FloatP::Const(c) => *c,
            FloatP::Uniform(a, b) => r.next_f32() * (b - a) + a,
            FloatP::Trapezoid { min, max, plateau } => {
                let f = max - min;
                let f1 = (f - plateau) / 2.0;
                let f2 = f - f1;
                let a = r.next_f32();
                min + a * f2 + r.next_f32() * f1
            }
            FloatP::ClampedNormal {
                mean,
                dev,
                min,
                max,
            } => (mean + r.next_gaussian() as f32 * dev).clamp(*min, *max),
        }
    }
}

/// Resolved against one generation range at parse time.
#[derive(Debug, Clone)]
pub enum HeightP {
    Const(i32),
    Uniform(i32, i32),
    Biased { min: i32, max: i32, inner: i32 },
    VeryBiased { min: i32, max: i32, inner: i32 },
    Trapezoid { min: i32, max: i32, plateau: i32 },
    Weighted(Weighted<HeightP>),
}

impl HeightP {
    pub fn parse(v: &'static Value, min_y: i32, height: i32) -> HeightP {
        let a = |v: &Value| anchor(v, min_y, height);
        let Some(ty) = v["type"].as_str() else {
            return HeightP::Const(a(v));
        };
        let min = v.get("min_inclusive").map_or(0, a);
        let max = v.get("max_inclusive").map_or(0, a);
        let inner = v.get("inner").map_or(1, i32_of);
        match strip(ty) {
            "constant" => HeightP::Const(a(&v["value"])),
            "uniform" => HeightP::Uniform(min, max),
            "biased_to_bottom" => HeightP::Biased { min, max, inner },
            "very_biased_to_bottom" => HeightP::VeryBiased { min, max, inner },
            "trapezoid" => HeightP::Trapezoid {
                min,
                max,
                plateau: v.get("plateau").map_or(0, i32_of),
            },
            "weighted_list" => HeightP::Weighted(Weighted::parse(&v["distribution"], |v| {
                HeightP::parse(v, min_y, height)
            })),
            t => panic!("unknown height provider {t}"),
        }
    }

    pub fn sample<R: RandomSource + ?Sized>(&self, r: &mut R) -> i32 {
        match *self {
            HeightP::Const(c) => c,
            HeightP::Uniform(a, b) => {
                if a > b {
                    a
                } else {
                    r.next_int(b - a + 1) + a
                }
            }
            HeightP::Biased { min, max, inner } => {
                if max - min - inner + 1 <= 0 {
                    return min;
                }
                let n = r.next_int(max - min - inner + 1);
                r.next_int(n + inner) + min
            }
            HeightP::VeryBiased { min, max, inner } => {
                if max - min - inner + 1 <= 0 {
                    return min;
                }
                let a = next_int_inclusive(r, min + inner, max);
                let b = next_int_inclusive(r, min, a - 1);
                next_int_inclusive(r, min, b - 1 + inner)
            }
            HeightP::Trapezoid { min, max, plateau } => {
                if min > max {
                    return min;
                }
                let n = max - min;
                if plateau >= n {
                    return r.next_int(n + 1) + min;
                }
                let i3 = (n - plateau) / 2;
                let i4 = n - i3;
                let a = r.next_int(i4 + 1);
                min + a + r.next_int(i3 + 1)
            }
            HeightP::Weighted(ref w) => w.pick(r).map_or(0, |p| p.sample(r)),
        }
    }
}
