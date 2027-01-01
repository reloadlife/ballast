//! Squarified treemap (Bruls, Huizing & van Wijk): tiles in rows whose
//! aspect ratios stay close to 1, so small folders can still be clicked.

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect {
    pub fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self { x, y, width, height }
    }
    pub fn right(&self) -> f64 {
        self.x + self.width
    }
    pub fn bottom(&self) -> f64 {
        self.y + self.height
    }
    pub fn inset(&self, by: f64) -> Self {
        let (dx, dy) = (by.min(self.width / 3.0), by.min(self.height / 3.0));
        Self::new(self.x + dx, self.y + dy, self.width - 2.0 * dx, self.height - 2.0 * dy)
    }
}

/// One rectangle for each value, in order, filling `area`. Values that
/// aren't positive get an empty one. Best with the biggest first.
pub fn layout(values: &[f64], area: Rect) -> Vec<Rect> {
    let mut result = vec![Rect::default(); values.len()];
    let shown: Vec<usize> = (0..values.len()).filter(|i| values[*i] > 0.0).collect();
    let sum: f64 = shown.iter().map(|i| values[*i]).sum();
    if sum <= 0.0 || area.width <= 0.0 || area.height <= 0.0 {
        return result;
    }
    let scale = area.width * area.height / sum;
    let mut rest = area;
    let mut start = 0;
    while start < shown.len() {
        let side = rest.width.min(rest.height);
        let (mut end, mut total, mut worst) = (start, 0.0, f64::INFINITY);
        while end < shown.len() {
            let next = total + values[shown[end]] * scale;
            let row = shown[start..=end].iter().map(|i| values[*i] * scale);
            let ratio = row
                .map(|a| {
                    let thickness = next / side;
                    let length = a / thickness;
                    (thickness / length).max(length / thickness)
                })
                .fold(0.0, f64::max);
            if ratio > worst {
                break;
            }
            (total, worst, end) = (next, ratio, end + 1);
        }
        let thickness = total / side;
        let mut along = 0.0;
        for i in &shown[start..end] {
            let length = values[*i] * scale / thickness;
            result[*i] = if rest.width >= rest.height {
                Rect::new(rest.x, rest.y + along, thickness, length)
            } else {
                Rect::new(rest.x + along, rest.y, length, thickness)
            };
            along += length;
        }
        rest = if rest.width >= rest.height {
            Rect::new(rest.x + thickness, rest.y, rest.width - thickness, rest.height)
        } else {
            Rect::new(rest.x, rest.y + thickness, rest.width, rest.height - thickness)
        };
        start = end;
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tiles_fill_the_area_in_proportion_without_overlapping() {
        let values = [60.0, 30.0, 0.0, 20.0, 10.0, 5.0, 1.0];
        let area = Rect::new(10.0, 20.0, 400.0, 250.0);
        let tiles = layout(&values, area);
        let sum: f64 = values.iter().sum();
        for (value, tile) in values.iter().zip(&tiles) {
            assert!((tile.width * tile.height - value / sum * 100_000.0).abs() < 0.01);
            assert!(tile.width == 0.0 || (tile.x >= 9.999 && tile.right() <= 410.001 && tile.bottom() <= 270.001));
        }
        for (i, a) in tiles.iter().enumerate() {
            for b in &tiles[i + 1..] {
                let overlap = (a.right().min(b.right()) - a.x.max(b.x)).max(0.0)
                    * (a.bottom().min(b.bottom()) - a.y.max(b.y)).max(0.0);
                assert!(overlap < 0.01);
            }
        }
        assert!(tiles[..2].iter().all(|t| t.width / t.height < 3.0 && t.height / t.width < 3.0));
    }

    #[test]
    fn nothing_to_show_is_no_tiles() {
        assert_eq!(layout(&[0.0, -1.0], Rect::new(0.0, 0.0, 9.0, 9.0)), [Rect::default(); 2]);
        assert_eq!(layout(&[1.0], Rect::default()), [Rect::default()]);
    }
}
