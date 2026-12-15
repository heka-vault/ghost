use serde::{Deserialize, Serialize};

/// Half-open rectangle in logical stage coordinates.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Rect(pub [i32; 4]);

impl Rect {
    fn edges(self) -> Option<[i32; 4]> {
        let [x, y, w, h] = self.0;
        (w > 0 && h > 0).then_some([x, y, x.checked_add(w)?, y.checked_add(h)?])
    }

    pub fn intersection(self, other: Self) -> Option<Self> {
        let [x, y, r, b] = self.edges()?;
        let [a, c, s, d] = other.edges()?;
        let (left, top) = (x.max(a), y.max(c));
        let (right, bottom) = (r.min(s), b.min(d));
        (left < right && top < bottom)
            .then_some(())
            .map(|()| Self([left, top, right - left, bottom - top]))
    }

    pub fn contains(self, [x, y]: [f64; 2]) -> bool {
        self.edges().is_some_and(|[l, t, r, b]| {
            x >= f64::from(l) && x < f64::from(r) && y >= f64::from(t) && y < f64::from(b)
        })
    }

    fn center(self) -> [f64; 2] {
        let [x, y, w, h] = self.0;
        [
            f64::from(x) + f64::from(w / 2),
            f64::from(y) + f64::from(h / 2),
        ]
    }
}

/// Construct only after joining Source.mapping_id to exactly one resumed
/// absolute EIS region and checking its logical stage rectangle against Shell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Region {
    pub node: u32,
    pub stage: Rect,
    pub device: u64,
    pub eis_origin: [u32; 2],
}

/// Rebuild revision on focus, target content, stacking, transform, device,
/// scale, window or workspace change. This identity excludes Ghost's overlay.
pub struct Scene {
    pub revision: u64,
    pub canvas: Rect,
    pub regions: Vec<Region>,
    /// Observed compositor pointer, in logical stage space.
    pub pointer: Option<[f64; 2]>,
}

#[derive(Clone, Copy, PartialEq)]
pub struct Target {
    pub revision: u64,
    pub region: Region,
    pub stage: [f64; 2],
}

impl Target {
    pub fn eis(self) -> [f64; 2] {
        let [x, y, _, _] = self.region.stage.0;
        [
            self.stage[0] - f64::from(x) + f64::from(self.region.eis_origin[0]),
            self.stage[1] - f64::from(y) + f64::from(self.region.eis_origin[1]),
        ]
    }
}

impl Scene {
    pub fn target(&self, stage: [f64; 2]) -> Option<Target> {
        if self.regions.len() > 2 || !self.canvas.contains(stage) {
            return None;
        }
        let mut matches = self.regions.iter().filter(|r| r.stage.contains(stage));
        let region = *matches.next()?;
        (region.node != 0 && matches.next().is_none()).then_some(Target {
            revision: self.revision,
            region,
            stage,
        })
    }

    pub fn target_on(&self, node: u32, stage: [f64; 2]) -> Option<Target> {
        self.target(stage)
            .filter(|target| target.region.node == node)
    }

    pub fn current(&self, target: Target) -> bool {
        self.target(target.stage) == Some(target)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Mark {
    pub number: u8,
    pub rect: Rect,
}

#[derive(Clone)]
pub struct Grid {
    revision: u64,
    region: Region,
    path: Vec<Rect>,
}

impl Grid {
    pub fn new(scene: &Scene, target: Target) -> Option<Self> {
        scene.current(target).then_some(())?;
        Some(Self {
            revision: scene.revision,
            region: target.region,
            path: vec![scene.canvas.intersection(target.region.stage)?],
        })
    }

    pub fn current(&self, scene: &Scene) -> bool {
        self.revision == scene.revision && scene.regions.contains(&self.region)
    }

    pub fn marks(&self) -> Vec<Mark> {
        let [x, y, w, h] = self.path.last().expect("grid root").0;
        if w < 3 || h < 3 || self.path.len() >= 9 {
            return Vec::new();
        }
        let split = |n, start, length| start + (i64::from(n) * i64::from(length) / 3) as i32;
        (0..9)
            .map(|i| {
                let (row, col) = (i / 3, i % 3);
                let left = split(col, x, w);
                let top = split(row, y, h);
                Mark {
                    number: (i + 1) as u8,
                    rect: Rect([
                        left,
                        top,
                        split(col + 1, x, w) - left,
                        split(row + 1, y, h) - top,
                    ]),
                }
            })
            .collect()
    }

    pub fn refine(&mut self, scene: &Scene, number: u8) -> Option<Target> {
        self.current(scene).then_some(())?;
        let rect = self
            .marks()
            .into_iter()
            .find(|mark| mark.number == number)?
            .rect;
        let target = scene.target_on(self.region.node, rect.center())?;
        self.path.push(rect);
        Some(target)
    }

    pub fn zoom(&mut self, scene: &Scene, target: Target) -> Option<Target> {
        let mark = self
            .marks()
            .into_iter()
            .find(|mark| mark.rect.contains(target.stage))?;
        self.refine(scene, mark.number)
    }

    pub fn back(&mut self, scene: &Scene) -> Option<Target> {
        (self.current(scene) && self.path.len() > 1).then_some(())?;
        let parent = self.path[self.path.len() - 2];
        let target = scene.target_on(self.region.node, parent.center())?;
        self.path.pop();
        Some(target)
    }
}
