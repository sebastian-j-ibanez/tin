use crate::theme::palette;
use gpui::{Context, PathBuilder, Pixels, Point, Window, div, point, prelude::*, px, rgb};
use std::{
    collections::BTreeMap,
    time::{Duration, Instant},
};

#[derive(Default)]
pub(crate) struct Logo {
    started: Option<Instant>,
}

impl Logo {
    const DURATION: Duration = Duration::from_millis(700);

    fn start(&mut self, now: Instant) {
        self.started.get_or_insert(now);
    }

    fn progress(&mut self, now: Instant) -> Option<f32> {
        let elapsed = now.duration_since(self.started?);
        if elapsed >= Self::DURATION {
            self.started = None;
            return None;
        }
        let t = elapsed.as_secs_f32() / Self::DURATION.as_secs_f32();
        Some(t * t * (3. - 2. * t))
    }
}

impl Render for Logo {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let colors = palette(cx);
        if cx.reduce_motion() {
            self.started = None;
        }
        // Keep the same rasterization at rest and in motion.
        let turn = self.progress(Instant::now());
        if turn.is_some() {
            window.request_animation_frame();
        }
        let mark = gpui::canvas(
            |_, _, _| (),
            move |bounds, _, window, _| {
                paint_nugget(turn.unwrap_or(0.), bounds.origin, colors.text, window);
            },
        )
        .size_full();
        div()
            .id("tin-logo")
            .size(px(44.))
            .flex_shrink_0()
            .cursor_pointer()
            .on_click(cx.listener(|this, _, _, cx| {
                this.start(Instant::now());
                cx.notify();
            }))
            .child(mark)
    }
}

// Convex mesh in the SVG's 44 x 44 coordinates, with positive Z toward the viewer.
// The first seven points trace the rim, followed by two front and two rear ridges.
const VERTICES: [[f32; 3]; 11] = [
    [5., 14., 0.],
    [16., 5., 0.],
    [31., 8., 0.8],
    [39., 22., -0.9],
    [32., 35., 0.],
    [17., 39., 1.4],
    [6., 30., -1.],
    [18., 17., 14.2],
    [25., 28., 12.5],
    [26., 16., -12.],
    [17., 27., -14.],
];

const FACES: [[usize; 3]; 18] = [
    [0, 1, 7],
    [0, 7, 6],
    [1, 2, 7],
    [2, 3, 8],
    [2, 8, 7],
    [3, 4, 8],
    [4, 5, 8],
    [5, 6, 7],
    [5, 7, 8],
    [0, 9, 1],
    [0, 6, 10],
    [0, 10, 9],
    [1, 9, 2],
    [2, 9, 3],
    [3, 10, 4],
    [3, 9, 10],
    [4, 10, 5],
    [5, 10, 6],
];

fn project(turn: f32) -> [[f32; 2]; VERTICES.len()] {
    let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
    VERTICES.map(|[x, y, z]| [22. + (x - 22.) * cos - z * sin, y])
}

fn visible_edges(points: &[[f32; 2]; VERTICES.len()]) -> BTreeMap<(usize, usize), u8> {
    let mut edges = BTreeMap::new();
    for [a, b, c] in FACES {
        let [ax, ay] = points[a];
        let [bx, by] = points[b];
        let [cx, cy] = points[c];
        // Clockwise triangles face the viewer in screen coordinates.
        if (bx - ax) * (cy - ay) <= (by - ay) * (cx - ax) {
            continue;
        }
        for (i, j) in [(a, b), (b, c), (c, a)] {
            *edges.entry((i.min(j), i.max(j))).or_default() += 1;
        }
    }
    edges
}

fn paint_nugget(turn: f32, origin: Point<Pixels>, color: u32, window: &mut Window) {
    let projected = project(turn);
    // Scale the 34px mesh about its center within the existing 44px slot.
    let center = origin + point(px(22.), px(22.));
    let scale = 40. / 34.;
    let points = projected.map(|[x, y]| center + point(px(x - 22.), px(y - 22.)) * scale);
    let mut outline = PathBuilder::stroke(px(1.35));
    let mut facets = PathBuilder::stroke(px(1.));
    for ((a, b), count) in visible_edges(&projected) {
        // Edges shared by two visible faces are internal to the silhouette.
        let path = if count == 1 {
            &mut outline
        } else {
            &mut facets
        };
        path.move_to(points[a]);
        path.line_to(points[b]);
    }
    for builder in [facets, outline] {
        if let Ok(path) = builder.build() {
            window.paint_path(path, rgb(color));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spin_keeps_y_fixed_and_has_depth_when_edge_on() {
        let front = project(0.);
        let side = project(0.25);
        let back = project(0.5);
        let end = project(1.);
        for i in 0..VERTICES.len() {
            assert_eq!(front[i][1], side[i][1]);
            assert!((end[i][0] - front[i][0]).abs() < 0.001);
        }
        assert!(side[10][0] - side[7][0] > 28.);
        assert_eq!(visible_edges(&front).get(&(0, 1)), Some(&1));
        assert_eq!(visible_edges(&front).get(&(0, 7)), Some(&2));
        assert!(!visible_edges(&back).contains_key(&(0, 7)));
        assert_eq!(visible_edges(&back).get(&(0, 9)), Some(&2));
        assert_eq!(visible_edges(&front), visible_edges(&end));
    }

    #[test]
    fn logo_only_spins_once_and_ignores_clicks_mid_turn() {
        let mut logo = Logo::default();
        let start = Instant::now();
        assert_eq!(logo.progress(start), None);
        logo.start(start);
        assert_eq!(logo.progress(start), Some(0.));
        let halfway = start + Logo::DURATION / 2;
        logo.start(halfway);
        assert_eq!(logo.progress(halfway), Some(0.5));
        assert_eq!(logo.progress(start + Logo::DURATION), None);
        let later = start + Logo::DURATION * 2;
        assert_eq!(logo.progress(later), None);
        logo.start(later);
        assert_eq!(logo.progress(later), Some(0.));
    }
}
