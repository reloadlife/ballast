//! A chart of something over time: the lines behind it, what they're called,
//! and where the pointer is.

use bhoo::{Color, ControlOptions, Frame, Rect, Role};

use crate::ui::{self, GAP, LINE, Look, SMALL, Space};

pub struct Chart {
    plot: Rect,
    /// Where the amounts are named, and the times.
    right: Rect,
    under: Rect,
}

impl Chart {
    /// The height it takes for a plot this high.
    pub const fn height(plot: f32) -> f32 {
        plot + LINE
    }

    /// With room for the names of the amounts at the right.
    pub fn new<'a>(frame: &Frame<'_>, place: Rect, names: impl IntoIterator<Item = &'a String>) -> Self {
        let side = names.into_iter().map(|name| frame.text_width(name, SMALL)).fold(0., f32::max).ceil() + 1.;
        let mut place = Space(place);
        let under = place.bottom(LINE, 0.);
        let right = place.right(side, GAP);
        Self { plot: place.0, right, under }
    }

    pub fn width(&self) -> f32 {
        self.plot.width
    }

    /// A place in the plot, each from 0 to 1.
    pub fn at(&self, across: f64, up: f64) -> [f32; 2] {
        let Rect { x, y, width, height } = self.plot;
        [x + across as f32 * width, y + height - up.clamp(0., 1.) as f32 * height]
    }

    pub fn area(&self, frame: &mut Frame<'_>, look: &Look, line: &[[f32; 2]]) {
        area(frame, look, line, self.plot.y + self.plot.height);
    }

    /// The lines behind it, and their names.
    pub fn amounts<'a>(&self, frame: &mut Frame<'_>, look: &Look, list: impl Iterator<Item = (f64, &'a String)>) {
        for (up, name) in list {
            let y = self.at(0., up)[1].round();
            frame.paint_rect(Rect { y, height: 1., ..self.plot }, 0., look.palette.contour);
            let place = Rect { y: y - LINE / 2., height: LINE, ..self.right };
            ui::text(frame, place, name, SMALL, look.palette.quiet);
        }
    }

    /// As many as there's room to name.
    pub fn count(&self) -> usize {
        (self.plot.width / 90.).clamp(2., 6.) as usize
    }

    pub fn times(&self, frame: &mut Frame<'_>, look: &Look, list: impl Iterator<Item = (f64, String)>) {
        let plot = self.plot;
        for (across, name) in list {
            let width = frame.text_width(&name, SMALL).ceil() + 1.;
            let x = self.at(across, 0.)[0] - width / 2.;
            let x = x.clamp(plot.x, (plot.x + plot.width - width).max(plot.x));
            ui::text(frame, Rect { x, width, ..self.under }, &name, SMALL, look.palette.quiet);
        }
    }

    /// How far across the pointer is, while it's in the plot.
    pub fn pointed(&self, frame: &mut Frame<'_>, id: u64, label: &str) -> Option<f64> {
        // The keyboard has nothing to do here: the label says it.
        let options = ControlOptions { role: Role::Group, tab_stop: false, ..ControlOptions::default() };
        let response = frame.control(id, self.plot, label, options);
        let [x, _] = frame.pointer().filter(|_| response.hovered)?;
        Some(f64::from((x - self.plot.x) / self.plot.width))
    }

    pub fn marker(&self, frame: &mut Frame<'_>, look: &Look, across: f64) {
        let x = self.at(across, 0.)[0].round();
        frame.paint_rect(Rect { x, width: 1., ..self.plot }, 0., look.palette.depth[2]);
    }
}

/// What's under a line, down to `bottom`.
pub fn area(frame: &mut Frame<'_>, look: &Look, line: &[[f32; 2]], bottom: f32) {
    // One tone, so that where two parts meet doesn't show.
    let fill = mixed(look.palette.shoal, look.palette.depth[3], 0.14);
    for pair in line.windows(2) {
        let (from, to) = (pair[0], pair[1]);
        frame.paint_quad([from, to, [to[0], bottom], [from[0], bottom]], fill);
    }
}

pub fn line(frame: &mut Frame<'_>, line: &[[f32; 2]], color: Color) {
    for pair in line.windows(2) {
        frame.paint_line(pair[0], pair[1], 1.75, color);
    }
}

pub fn dot(frame: &mut Frame<'_>, [x, y]: [f32; 2], size: f32, color: Color) {
    let place = Rect { x: x - size / 2., y: y - size / 2., width: size, height: size };
    frame.paint_rect(place, size / 2., color);
}

/// The first colour with so much of the second in it.
fn mixed(under: Color, over: Color, share: f32) -> Color {
    let mix = |a: u8, b: u8| (f32::from(a) + (f32::from(b) - f32::from(a)) * share).round() as u8;
    Color(mix(under.0, over.0), mix(under.1, over.1), mix(under.2, over.2), 255)
}
