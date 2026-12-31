//! The disk as one solid object: a deck the size of the disk with a block
//! on it for everything it holds. Every block is equally tall, so its
//! footprint is its true share, and the bare deck is the free space.

use ballast_core::status::{Kind, Segment};

use super::treemap::{Rect, layout};

/// What a block or a row of the list beside it stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Kind(Kind),
    Trash,
    Free,
}

impl Part {
    pub fn title(self) -> &'static str {
        match self {
            Self::Kind(Kind::System) => "System and other",
            Self::Kind(kind) => kind.title(),
            Self::Trash if cfg!(windows) => "In Recycle Bin",
            Self::Trash => "In Trash",
            Self::Free => "Free",
        }
    }
    /// Ballast can clean it: drawn in the accent, a little off the deck.
    pub fn is_cleanable(self) -> bool {
        matches!(self, Self::Kind(Kind::Caches | Kind::BuildFiles))
    }
}

/// The status' segments with the Trash taken out of the person's files,
/// where it's counted. The sum stays the same.
pub fn parts(segments: &[Segment], trash: i64) -> Vec<(Part, i64)> {
    let mut carved = 0;
    let mut parts: Vec<(Part, i64)> = segments
        .iter()
        .map(|s| {
            if s.kind != Kind::YourFiles {
                return (Part::Kind(s.kind), s.bytes);
            }
            carved = trash.clamp(0, s.bytes);
            (Part::Kind(s.kind), s.bytes - carved)
        })
        .collect();
    parts.push((Part::Trash, carved));
    parts.retain(|(_, bytes)| *bytes > 0);
    parts
}

const DECK: Rect = Rect { x: 0.0, y: 0.0, width: 1.3, height: 1.0 };
const HEIGHT: f64 = 0.3;
/// How far above the deck the camera looks from.
const PITCH: f64 = 0.62;
const YAW: f64 = -0.62;
const GAP: f64 = 0.011;

pub type Point = (f64, f64);

/// A flat polygon and how much light it gets, from 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub struct Face {
    pub points: [Point; 4],
    pub light: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Block {
    pub part: Part,
    pub sides: Vec<Face>,
    pub top: Face,
    /// Its shade on the deck.
    pub shade: [Point; 4],
}

#[derive(Debug, Clone, PartialEq)]
pub struct Scene {
    pub deck: Face,
    pub deck_sides: Vec<Face>,
    /// Farthest first.
    pub blocks: Vec<Block>,
}

struct Camera {
    width: f64,
    height: f64,
}

impl Camera {
    fn project(&self, x: f64, y: f64, z: f64) -> Point {
        let (dx, dy) = (x - DECK.width / 2.0, y - DECK.height / 2.0);
        let (s, c) = YAW.sin_cos();
        let (side, depth) = (dx * c - dy * s, dx * s + dy * c);
        let near = 1.0 / (1.0 - 0.13 * depth);
        let scale = (self.width / 1.78).min(self.height / 1.42);
        let down = depth * PITCH.sin() - z * PITCH.cos();
        (self.width / 2.0 + side * near * scale, self.height * 0.56 + down * near * scale)
    }

    fn flat(&self, r: Rect, z: f64) -> [Point; 4] {
        [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())].map(|(x, y)| self.project(x, y, z))
    }

    /// The sides that face the camera. The light stands to its left.
    fn sides(&self, r: Rect, base: f64, top: f64) -> Vec<Face> {
        let corners = [(r.x, r.y), (r.right(), r.y), (r.right(), r.bottom()), (r.x, r.bottom())];
        let normals = [(0.0, -1.0), (1.0, 0.0), (0.0, 1.0), (-1.0, 0.0)];
        let (s, c) = YAW.sin_cos();
        (0..4)
            .filter(|i| normals[*i].0 * s + normals[*i].1 * c > 0.02)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                let points = [(a, top), (b, top), (b, base), (a, base)].map(|((x, y), z)| self.project(x, y, z));
                Face { points, light: 0.5 - 0.5 * (normals[i].0 * c - normals[i].1 * s) }
            })
            .collect()
    }
}

/// Whether `a` can hide part of `b`. They never overlap on the deck, so a
/// line runs between them, and the one on the camera's side is in front.
fn can_cover(a: Rect, b: Rect) -> bool {
    const E: f64 = 1e-6;
    let (s, c) = YAW.sin_cos();
    let beside = [
        (a.x >= b.right() - E, s),
        (a.right() <= b.x + E, -s),
        (a.y >= b.bottom() - E, c),
        (a.bottom() <= b.y + E, -c),
    ];
    let nearer = beside.iter().any(|(apart, toward)| *apart && *toward > 0.0);
    let farther = beside.iter().any(|(apart, toward)| *apart && *toward < 0.0);
    nearer && !farther
}

/// The scene in a view of this size. `lifted` stands out of the rest.
pub fn scene(parts: &[(Part, i64)], free: i64, lifted: Option<Part>, width: f64, height: f64) -> Scene {
    let camera = Camera { width, height };
    let total: i64 = parts.iter().map(|p| p.1.max(0)).sum::<i64>() + free.max(0);
    let is_last = |part: Part| part == Part::Trash;
    let mut shown: Vec<(Part, i64)> = parts.to_vec();
    shown.retain(|(part, bytes)| *part != Part::Free && *bytes as f64 > total as f64 * 0.0005);
    // Biggest first keeps footprints near square; the Trash sits by the free deck.
    shown.sort_by_key(|(part, bytes)| (is_last(*part), -*bytes));
    shown.push((Part::Free, free));
    let values: Vec<f64> = shown.iter().map(|p| p.1.max(0) as f64).collect();
    let mut rest: Vec<(Part, Rect)> = shown.iter().map(|p| p.0).zip(layout(&values, DECK)).collect();
    rest.retain(|(part, rect)| *part != Part::Free && rect.width > 0.0);

    let mut blocks = Vec::new();
    while !rest.is_empty() {
        let next = (0..rest.len()).find(|i| rest.iter().all(|other| !can_cover(rest[*i].1, other.1))).unwrap_or(0);
        let (part, rect) = rest.remove(next);
        let rect = rect.inset(GAP);
        let lift = if lifted == Some(part) { 0.11 } else { 0.0 } + if part.is_cleanable() { 0.035 } else { 0.0 };
        let reach = 0.05 + lift * 0.9;
        let (s, c) = YAW.sin_cos();
        let shade = Rect { x: rect.x + reach * (c + s), y: rect.y + reach * (c - s), ..rect };
        // Kept on the deck: past its edge there's nothing to fall on.
        let shade = Rect {
            width: shade.width.min(DECK.right() - shade.x).max(0.0),
            height: shade.height.min(DECK.bottom() - shade.y).max(0.0),
            ..shade
        };
        blocks.push(Block {
            part,
            sides: camera.sides(rect, lift, lift + HEIGHT),
            top: Face { points: camera.flat(rect, lift + HEIGHT), light: 1.0 },
            shade: camera.flat(shade, 0.0),
        });
    }
    let deck = Rect::new(-0.03, -0.03, DECK.width + 0.06, DECK.height + 0.06);
    Scene {
        deck: Face { points: camera.flat(deck, 0.0), light: 1.0 },
        deck_sides: camera.sides(deck, -0.045, 0.0),
        blocks,
    }
}

impl Scene {
    /// What's under a point, nearest first; the bare deck is free space.
    pub fn part_at(&self, point: Point) -> Option<Part> {
        let block = self
            .blocks
            .iter()
            .rev()
            .find(|b| contains(&b.top.points, point) || b.sides.iter().any(|s| contains(&s.points, point)));
        block.map(|b| b.part).or_else(|| contains(&self.deck.points, point).then_some(Part::Free))
    }
}

/// Inside a convex polygon: the point is on the same side of every edge.
fn contains(polygon: &[Point; 4], (x, y): Point) -> bool {
    let crosses = (0..4).map(|i| {
        let (a, b) = (polygon[i], polygon[(i + 1) % 4]);
        (b.0 - a.0) * (y - a.1) - (b.1 - a.1) * (x - a.0)
    });
    let (low, high) = crosses.fold((f64::INFINITY, f64::NEG_INFINITY), |(l, h), c| (l.min(c), h.max(c)));
    low >= 0.0 || high <= 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    fn center(points: &[Point; 4]) -> Point {
        (points.iter().map(|p| p.0).sum::<f64>() / 4.0, points.iter().map(|p| p.1).sum::<f64>() / 4.0)
    }

    #[test]
    fn the_trash_comes_out_of_your_files_and_the_sum_stays() {
        let segments = [Segment { kind: Kind::YourFiles, bytes: 50 }, Segment { kind: Kind::System, bytes: 30 }];
        let found = parts(&segments, 20);
        assert_eq!(found, [(Part::Kind(Kind::YourFiles), 30), (Part::Kind(Kind::System), 30), (Part::Trash, 20)]);
        assert_eq!(parts(&segments, 90)[1].1 + parts(&segments, 90)[0].1, 80);
        assert_eq!(parts(&segments, 0).len(), 2);
    }

    #[test]
    fn everything_fits_and_is_found_where_it_is_drawn() {
        let parts = [
            (Part::Kind(Kind::YourFiles), 190),
            (Part::Kind(Kind::System), 87),
            (Part::Kind(Kind::Applications), 62),
            (Part::Kind(Kind::BuildFiles), 39),
            (Part::Kind(Kind::Caches), 31),
            (Part::Trash, 12),
        ];
        let scene = scene(&parts, 73, Some(Part::Trash), 480.0, 330.0);
        assert_eq!(scene.blocks.len(), 6);
        for face in scene.blocks.iter().flat_map(|b| b.sides.iter().chain([&b.top])).chain([&scene.deck]) {
            assert!(face.points.iter().all(|(x, y)| (0.0..480.0).contains(x) && (0.0..330.0).contains(y)), "{face:?}");
            assert!((0.0..=1.0).contains(&face.light));
        }
        let front = scene.blocks.last().unwrap();
        assert_eq!(scene.part_at(center(&front.top.points)), Some(front.part));
        assert_eq!(scene.part_at((1.0, 1.0)), None);
        assert!(scene.blocks.iter().all(|b| b.sides.len() == 2));
    }

    #[test]
    fn an_empty_disk_is_a_bare_deck() {
        let scene = scene(&[], 10, None, 300.0, 200.0);
        assert!(scene.blocks.is_empty());
        assert_eq!(scene.part_at(center(&scene.deck.points)), Some(Part::Free));
    }
}
