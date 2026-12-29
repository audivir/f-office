//! The triangles of a 3-D column chart in its picture: the gridlines on its walls, then each
//! column, each over what comes before it, in an oblique projection: a box column's right
//! side, top and front, or the lit surface of a round or pointed column.

mod light;
mod perspective;
mod shapes;

use crate::params::{
    OBLIQUE_DEPTH_LEAST, OBLIQUE_DEPTH_SPAN, OBLIQUE_DEPTH_START, OBLIQUE_STROKE_BIAS, WHOLE_FRONT,
};
use crate::samples::{self, CornerLight, Inks, Projected, Triangle, TriangleFill};
use crate::{
    ChartFacet, ChartStroke, ColumnChart, ColumnShape, DEGREE, PicturePoint, PixelLength,
    SUBPIXELS, Share, WHOLE, trig,
};
use light::{FRONT, FlatLight, SIDE, TOP};

/// A right angle in sixty-thousandths of a degree (90 degrees), used to detect top-down 2-D
/// surface projections (`rotX = 90°`, `front_height = 0`).
const RIGHT_ANGLE: i64 = 90 * DEGREE;

/// A point or a direction in the chart before the projection: across to the right, up, and in
/// depth away from the viewer.
type Vector = [f64; 3];

/// The direction straight up.
const UP: Vector = [0.0, 1.0, 0.0];

/// The dot product of `a` and `b`.
pub(crate) fn dot(a: Vector, b: Vector) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// `vector` made of length one; a vector of no length stays as it is.
fn unit(vector: Vector) -> Vector {
    let length = dot(vector, vector).sqrt();
    if length == 0.0 {
        vector
    } else {
        vector.map(|part| part / length)
    }
}

/// The cross product `a x b`.
fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The unit geometric normal of triangle `pts`, flipped toward `viewer` so double-sided ribbons
/// and surfaces are lit on their visible face.
pub(super) fn facet_normal(pts: [Vector; 3], viewer: Vector) -> Vector {
    let e1 = [
        pts[1][0] - pts[0][0],
        pts[1][1] - pts[0][1],
        pts[1][2] - pts[0][2],
    ];
    let e2 = [
        pts[2][0] - pts[0][0],
        pts[2][1] - pts[0][1],
        pts[2][2] - pts[0][2],
    ];
    let n = unit(cross(e1, e2));
    if dot(n, n) == 0.0 {
        return unit(viewer);
    }
    if dot(n, viewer) < 0.0 {
        [-n[0], -n[1], -n[2]]
    } else {
        n
    }
}

/// The figure of a chart in a picture: the scales from the chart's pixels to the picture's
/// across and down, where the floor's front left corner lands, the steps of one unit of depth,
/// and whether vertical height `up` collapses to zero (top-down 2-D surface view).
struct Projection {
    scale: (f64, f64),
    origin: (f64, f64),
    depth_step: (f64, f64),
    top_down: bool,
}

impl Projection {
    /// The figure of `chart` in a picture of `size`, or `None` when the chart has no front.
    /// The figure fills the picture's pixels across and down, each with its own scale: the
    /// box has the figure's shape, and its picture has its sides' pixels rounded up, so that
    /// the figure keeps its shape on the page, where the picture covers the box.
    fn of((width, height): (u32, u32), chart: &ColumnChart) -> Option<Self> {
        let needs = Needs::of(chart)?;
        let scale = (
            f64::from(width) / needs.width,
            f64::from(height) / needs.height,
        );
        let margin = pixels(chart.margin);
        Some(Self {
            scale,
            origin: (scale.0 * margin, f64::from(height) - scale.1 * margin),
            depth_step: (needs.sin_turn, needs.sin_tilt),
            top_down: needs.top_down,
        })
    }

    /// Where the point `across`, `up` and `depth` of the chart lands in the picture, in pixels.
    fn project(&self, (across, up, depth): (f64, f64, f64)) -> (f64, f64) {
        let vertical = if self.top_down {
            depth * self.depth_step.1
        } else {
            up + depth * self.depth_step.1
        };
        (
            self.origin.0 + self.scale.0 * (across + depth * self.depth_step.0),
            self.origin.1 - self.scale.1 * vertical,
        )
    }
}

/// The size of a chart's figure with its margins before the scale, with the sines of its view.
struct Needs {
    width: f64,
    height: f64,
    sin_turn: f64,
    sin_tilt: f64,
    top_down: bool,
}

impl Needs {
    /// The needs of `chart`, or `None` when its front has no width or height (except a top-down
    /// 2-D surface view where `tilt = 90°`, `front_height = 0`, and `floor_depth > 0`).
    fn of(chart: &ColumnChart) -> Option<Self> {
        let front = (pixels(chart.front_width), pixels(chart.front_height));
        let depth = pixels(chart.floor_depth);
        let top_down = chart.tilt.0 == RIGHT_ANGLE && front.1 == 0.0 && depth > 0.0;
        if front.0 <= 0.0 || (!top_down && front.1 <= 0.0) {
            return None;
        }
        let (sin_turn, _) = trig::sin_cos(chart.turn.0);
        let (sin_tilt, _) = trig::sin_cos(chart.tilt.0);
        let (margin, room) = (pixels(chart.margin), pixels(chart.room));
        let eff_room = if top_down { 0.0 } else { room };
        Some(Self {
            width: front.0 + (depth + eff_room) * sin_turn + 2.0 * margin,
            height: front.1 + (depth + eff_room) * sin_tilt + 2.0 * margin,
            sin_turn,
            sin_tilt,
            top_down,
        })
    }
}

/// The share of `bounds` that the box of `chart`'s figure takes.
pub(crate) fn box_shares_in(
    chart: &ColumnChart,
    (bound_width, bound_height): (PixelLength, PixelLength),
) -> Option<(Share, Share)> {
    let (bw, bh) = (pixels(bound_width), pixels(bound_height));
    if bw <= 0.0 || bh <= 0.0 {
        return None;
    }
    if chart.perspective.is_some() {
        let fw = pixels(chart.front_width);
        let fh = pixels(chart.front_height);
        let fd = pixels(chart.floor_depth);
        return (fw > 0.0 && (fh > 0.0 || fd > 0.0)).then_some((Share(WHOLE), Share(WHOLE)));
    }
    let needs = Needs::of(chart)?;
    let scale = (bw / needs.width).min(bh / needs.height);
    Some((
        share_of(scale * needs.width / bw)?,
        share_of(scale * needs.height / bh)?,
    ))
}

/// Where the 3-D point `(across, up, depth)` of `chart` lands in a picture of `size`.
pub(crate) fn column_point(
    size: (u32, u32),
    chart: &ColumnChart,
    (across, up, depth): (PixelLength, PixelLength, PixelLength),
) -> Option<PicturePoint> {
    if let Some(perspective) = chart.perspective {
        return perspective::column_point(size, chart, perspective, (across, up, depth));
    }
    let projection = Projection::of(size, chart)?;
    let (x, y) = projection.project((pixels(across), pixels(up), pixels(depth)));
    Some(PicturePoint {
        across: share_of(x / f64::from(size.0))?,
        down: share_of(y / f64::from(size.1))?,
    })
}

/// Draws `chart` into RGBA pixels of `size`, or `None` when the chart has no front.
pub(crate) fn draw(size: (u32, u32), chart: &ColumnChart) -> Option<Vec<u8>> {
    let gradients = chart.gradients.iter();
    let inks = Inks {
        gradients: gradients.map(|(_, gradient)| &*gradient.stops).collect(),
        tiles: Vec::new(),
    };
    Some(samples::draw_with_inks(
        size,
        &triangles(size, chart)?,
        &inks,
    ))
}

/// The triangles of `chart` in a picture of `size`, the later over the earlier, or `None`
/// when the chart has no front.
pub(crate) fn triangles(size: (u32, u32), chart: &ColumnChart) -> Option<Vec<Triangle>> {
    if let Some(perspective) = chart.perspective {
        return perspective::triangles(size, chart, perspective);
    }
    let projection = Projection::of(size, chart)?;
    let light = FlatLight::of(projection.depth_step);
    let mut faces = Faces::default();
    let (width, height, depth) = (
        pixels(chart.front_width),
        pixels(chart.front_height),
        pixels(chart.floor_depth),
    );
    push_surroundings(
        (&projection, &light),
        &mut faces,
        chart,
        (width, height, depth),
    );
    for (index, column) in chart.columns.iter().enumerate() {
        if let Some(gradient) = chart.gradient_of(index) {
            push_gradient_box((&projection, &light), &mut faces, column, gradient);
        } else {
            push_hidden_outline(&projection, &mut faces, column);
            push_column((&projection, &light), &mut faces, column);
        }
        push_outline(&projection, &mut faces, column);
    }
    if !chart.facets.is_empty() || !chart.strokes.is_empty() {
        push_oblique_mesh(
            (&projection, &light),
            &mut faces,
            chart,
            (width, height, depth),
        );
    }
    Some(faces.triangles)
}

/// Emits depth-buffered 3-D [`ChartFacet`] triangles and [`ChartStroke`] segments into an oblique
/// projection, mapping true orthographic distance along the view ray strictly in front of all
/// previously emitted walls, gridlines, and columns.
fn push_oblique_mesh(
    (projection, light): (&Projection, &FlatLight),
    out: &mut Faces,
    chart: &ColumnChart,
    bounds: (f64, f64, f64),
) {
    let viewer = if projection.top_down {
        UP
    } else {
        unit([projection.depth_step.0, projection.depth_step.1, -1.0])
    };
    let (min_d, span) = oblique_depth_range(chart, bounds, viewer);
    let slot = 1.0 / f64::from(out.count + 1);
    let map_depth = |p: Vector, bias: f64| {
        let t = ((-dot(p, viewer) - min_d) / span).clamp(0.0, 1.0);
        slot * (OBLIQUE_DEPTH_START + OBLIQUE_DEPTH_SPAN * t + bias).max(OBLIQUE_DEPTH_LEAST)
    };
    for facet in &chart.facets {
        push_oblique_facet((projection, light), viewer, facet, &map_depth, out);
    }
    for stroke in &chart.strokes {
        push_oblique_stroke(projection, stroke, &map_depth, out);
    }
}

/// Computes `(min_depth, span)` of all box corners, facets, and strokes along `-viewer`.
fn oblique_depth_range(
    chart: &ColumnChart,
    (w, h, d): (f64, f64, f64),
    viewer: Vector,
) -> (f64, f64) {
    let mut min_d = f64::INFINITY;
    let mut max_d = f64::NEG_INFINITY;
    let mut observe = |p: Vector| {
        let dist = -dot(p, viewer);
        min_d = min_d.min(dist);
        max_d = max_d.max(dist);
    };
    for p in [
        [0.0, 0.0, 0.0],
        [w, 0.0, 0.0],
        [0.0, h, 0.0],
        [w, h, 0.0],
        [0.0, 0.0, d],
        [w, 0.0, d],
        [0.0, h, d],
        [w, h, d],
    ] {
        observe(p);
    }
    for facet in &chart.facets {
        facet
            .vertices
            .into_iter()
            .for_each(|v| observe(v.map(pixels)));
    }
    for stroke in &chart.strokes {
        observe(stroke.from.map(pixels));
        observe(stroke.to.map(pixels));
    }
    (min_d, (max_d - min_d).max(1.0))
}

/// Emits one flat-lit [`ChartFacet`] triangle into `out` with true oblique depth.
fn push_oblique_facet(
    (projection, light): (&Projection, &FlatLight),
    viewer: Vector,
    facet: &ChartFacet,
    map_depth: &impl Fn(Vector, f64) -> f64,
    out: &mut Faces,
) {
    let pts = facet.vertices.map(|v| v.map(pixels));
    let normal = facet_normal(pts, viewer);
    let color = light.face(normal, facet.color);
    let corners = pts.map(|p| {
        let (x, y) = projection.project((p[0], p[1], p[2]));
        Projected {
            x,
            y,
            depth: map_depth(p, 0.0),
        }
    });
    out.triangles.push(Triangle::solid(corners, color));
}

/// Emits one 3-D [`ChartStroke`] segment into `faces` slightly nearer than coplanar facets.
fn push_oblique_stroke(
    projection: &Projection,
    stroke: &ChartStroke,
    map_depth: &impl Fn(Vector, f64) -> f64,
    faces: &mut Faces,
) {
    let from = stroke.from.map(pixels);
    let to = stroke.to.map(pixels);
    let half = f64::midpoint(projection.scale.0, projection.scale.1) * pixels(stroke.width) / 2.0;
    let (ax, ay) = projection.project((from[0], from[1], from[2]));
    let (bx, by) = projection.project((to[0], to[1], to[2]));
    let a = Projected {
        x: ax,
        y: ay,
        depth: map_depth(from, OBLIQUE_STROKE_BIAS),
    };
    let b = Projected {
        x: bx,
        y: by,
        depth: map_depth(to, OBLIQUE_STROKE_BIAS),
    };
    if let Some(tris) = line_quad_triangles((a, b), half, stroke.color) {
        faces.triangles.extend(tris);
    }
}

/// Paints the walls and the floor with their outlines and the gridlines. Lines are round rods, so
/// of an outline and a gridline on one line the wider covers the other, and the gridline an
/// outline as wide as it.
fn push_surroundings(
    (projection, light): (&Projection, &FlatLight),
    faces: &mut Faces,
    chart: &ColumnChart,
    (width, height, depth): (f64, f64, f64),
) {
    let walls = walls_of(projection, chart, (width, height, depth));
    let widest = (chart.gridlines.iter().chain(&chart.vertical_gridlines))
        .map(|line| line.width)
        .max();
    let (over, under): (Vec<&Wall>, Vec<&Wall>) =
        (walls.iter()).partition(|wall| wall.look.border.map(|(width, _)| width) > widest);
    push_walls((projection, light), faces, &walls);
    for wall in under {
        push_wall_edges(projection, faces, wall, &wall.outer);
    }
    push_gridlines(projection, faces, chart, (width, height, depth));
    for wall in over {
        push_wall_edges(projection, faces, wall, &wall.outer);
    }
}

/// Paints the gridlines on the side wall and the back wall, and those on the floor and the back
/// wall of lying bars.
fn push_gridlines(
    projection: &Projection,
    faces: &mut Faces,
    chart: &ColumnChart,
    (width, height, depth): (f64, f64, f64),
) {
    for line in &chart.gridlines {
        let up = pixels(line.height);
        let half = projection.scale.1 * pixels(line.width) / 2.0;
        let back_left = projection.project((0.0, up, depth));
        let back_right = projection.project((width, up, depth));
        let front_left = projection.project((0.0, up, 0.0));
        faces.line((front_left, back_left), half, line.color);
        faces.line((back_left, back_right), half, line.color);
    }
    for line in &chart.vertical_gridlines {
        let across = pixels(line.height);
        let half = projection.scale.0 * pixels(line.width) / 2.0;
        let front_bottom = projection.project((across, 0.0, 0.0));
        let back_bottom = projection.project((across, 0.0, depth));
        let back_top = projection.project((across, height, depth));
        faces.line((front_bottom, back_bottom), half, line.color);
        faces.line((back_bottom, back_top), half, line.color);
    }
}

/// An edge in the picture, from its start to its end.
type Edge = ((f64, f64), (f64, f64));

/// A wall or the floor in the picture: how it looks, the direction it faces, its corners, its
/// edges in the inner corner of the walls and its other edges.
struct Wall {
    look: crate::WallSurface,
    normal: Vector,
    corners: [(f64, f64); 4],
    inner: Vec<Edge>,
    outer: Vec<Edge>,
}

/// The back wall, the side wall and the floor of `chart`, in the order in which they are painted.
fn walls_of(
    projection: &Projection,
    chart: &ColumnChart,
    (width, height, depth): (f64, f64, f64),
) -> [Wall; 3] {
    let at = |across, up, z| projection.project((across, up, z));
    let [floor, side, back] = chart.walls;
    let back_corners = [
        at(0.0, 0.0, depth),
        at(width, 0.0, depth),
        at(width, height, depth),
        at(0.0, height, depth),
    ];
    let side_corners = [
        at(0.0, 0.0, depth),
        at(0.0, 0.0, 0.0),
        at(0.0, height, 0.0),
        at(0.0, height, depth),
    ];
    let floor_corners = [
        at(0.0, 0.0, 0.0),
        at(width, 0.0, 0.0),
        at(width, 0.0, depth),
        at(0.0, 0.0, depth),
    ];
    // The back wall and the side wall end and start at the inner corner, where they meet.
    let wall = |look, normal, corners: [(f64, f64); 4], meets: bool| {
        let next = corners.into_iter().cycle().skip(1);
        let mut outer: Vec<Edge> = corners.into_iter().zip(next).collect();
        let inner = if meets {
            outer.pop().into_iter().collect()
        } else {
            Vec::new()
        };
        Wall {
            look,
            normal,
            corners,
            inner,
            outer,
        }
    };
    [
        wall(back, FRONT, back_corners, true),
        wall(side, SIDE, side_corners, true),
        wall(floor, TOP, floor_corners, false),
    ]
}

/// Paints the fills of `walls`, each in the light of the face that the wall faces like: the back
/// wall a front's, the side wall a right side's and the floor a top's, and their outline in the
/// inner corner, which the gridlines cross.
fn push_walls(
    (projection, light): (&Projection, &FlatLight),
    faces: &mut Faces,
    walls: &[Wall; 3],
) {
    for wall in walls {
        if let Some(fill) = wall.look.fill {
            faces.quad(wall.corners, light.face(wall.normal, fill));
        }
        push_wall_edges(projection, faces, wall, &wall.inner);
    }
}

/// Paints the outline of `wall` along its edges `edges`.
fn push_wall_edges(projection: &Projection, faces: &mut Faces, wall: &Wall, edges: &[Edge]) {
    if let Some((width, color)) = wall.look.border {
        let half = projection.scale.1 * pixels(width) / 2.0;
        for ends in edges {
            faces.line(*ends, half, color);
        }
    }
}

/// Paints one 3-D column segment from `column.bottom` to `column.bottom + column.height`: a
/// box's right side, top and front each in the light of its direction.
fn push_column(
    (projection, light): (&Projection, &FlatLight),
    faces: &mut Faces,
    column: &crate::Column,
) {
    if column.shape != ColumnShape::Box {
        shapes::push(projection, faces, column);
        return;
    }
    let (left, right) = (pixels(column.left), pixels(column.right));
    let (front, back) = (pixels(column.front), pixels(column.back));
    let bottom = pixels(column.bottom);
    let height = pixels(column.height);
    let top = bottom + height;
    let [front_color, top_color, side_color] =
        [FRONT, TOP, SIDE].map(|normal| light.face(normal, column.fill));
    let at = |across, up, depth| projection.project((across, up, depth));
    if height > 0.0 {
        faces.clear_quad(
            [
                at(right, bottom, front),
                at(right, bottom, back),
                at(right, top, back),
                at(right, top, front),
            ],
            (side_color, column.opacity),
        );
    }
    faces.clear_quad(
        [
            at(left, top, front),
            at(right, top, front),
            at(right, top, back),
            at(left, top, back),
        ],
        (top_color, column.opacity),
    );
    if height > 0.0 {
        faces.clear_quad(
            [
                at(left, bottom, front),
                at(right, bottom, front),
                at(right, top, front),
                at(left, top, front),
            ],
            (front_color, column.opacity),
        );
    }
}

/// Paints the edges of the outline of the translucent box `column` that show through its faces:
/// those of its back and its foot, before the faces.
fn push_hidden_outline(projection: &Projection, faces: &mut Faces, column: &crate::Column) {
    let clear = column.opacity < u8::MAX && column.shape == ColumnShape::Box;
    let Some((width, color)) = column.outline.filter(|_| clear) else {
        return;
    };
    let half = f64::midpoint(projection.scale.0, projection.scale.1) * pixels(width) / 2.0;
    let bottom = pixels(column.bottom);
    let top = bottom + pixels(column.height);
    let (front, back) = (pixels(column.front), pixels(column.back));
    let [left, right] = [column.left, column.right].map(pixels);
    let foot = projection.project((left, bottom, back));
    let ends = [
        (foot, projection.project((left, bottom, front))),
        (foot, projection.project((right, bottom, back))),
        (foot, projection.project((left, top, back))),
        (
            projection.project((left, top, back)),
            projection.project((right, top, back)),
        ),
        (
            projection.project((right, bottom, back)),
            projection.project((right, top, back)),
        ),
    ];
    for edge in ends {
        faces.line(edge, half, color);
    }
}

/// Paints the outline of the box `column` along the edges of its front, top and right side, or of
/// its top alone when it has no height, over its faces and what stands behind it.
///
/// The line is a round rod along the edge. Beside the back edges of the top and of the right side
/// the face hides the rod but for the part that stands out of it, as wide as the rod's radius
/// times the sine of the view's tilt or turn.
fn push_outline(projection: &Projection, faces: &mut Faces, column: &crate::Column) {
    let Some((width, color)) = column.outline.filter(|_| column.shape == ColumnShape::Box) else {
        return;
    };
    let half = f64::midpoint(projection.scale.0, projection.scale.1) * pixels(width) / 2.0;
    let (left, right) = (pixels(column.left), pixels(column.right));
    let (front, back) = (pixels(column.front), pixels(column.back));
    let bottom = pixels(column.bottom);
    let top = bottom + pixels(column.height);
    let [near_left, near_right] =
        [left, right].map(|across| projection.project((across, top, front)));
    let [far_left, far_right] = [left, right].map(|across| projection.project((across, top, back)));
    let (sin_turn, sin_tilt) = projection.depth_step;
    let mut edges = vec![
        (near_left, near_right),
        (near_left, far_left),
        (near_right, far_right),
    ];
    // The far edges as rectangles: across from the first to the second of a pair, then down.
    let mut far = vec![(
        (far_left.0 - half, far_right.0 + half),
        (far_left.1 - half, far_left.1 + half * sin_tilt),
    )];
    if top > bottom {
        let [foot_left, foot_right] =
            [left, right].map(|across| projection.project((across, bottom, front)));
        let foot_far = projection.project((right, bottom, back));
        edges.extend([
            (near_left, foot_left),
            (near_right, foot_right),
            (foot_left, foot_right),
            (foot_right, foot_far),
        ]);
        far.push((
            (far_right.0 - half * sin_turn, far_right.0 + half),
            (far_right.1 - half, foot_far.1 + half),
        ));
    }
    for (across, down) in far {
        let corners = [
            (across.0, down.0),
            (across.1, down.0),
            (across.1, down.1),
            (across.0, down.1),
        ];
        faces.quad(corners, color);
    }
    for ends in edges {
        faces.line(ends, half, color);
    }
}

/// Paints the box `column` with `gradient` on its front, whose stops are the ink of the index
/// `ink`. The front's pixels go straight back, so a point of the side or the top has the color of
/// the middle of the front's last pixel before it, each face in the light of its direction.
fn push_gradient_box(
    (projection, light): (&Projection, &FlatLight),
    faces: &mut Faces,
    column: &crate::Column,
    (ink, gradient): (usize, &crate::SliceGradient),
) {
    let (left, right) = (pixels(column.left), pixels(column.right));
    let (front, back) = (pixels(column.front), pixels(column.back));
    let bottom = pixels(column.bottom);
    let top = bottom + pixels(column.height);
    // The middles of the front's outer pixels lie half a pixel inside its edges.
    let half = |side: f64, scale: f64| (0.5 / (side * scale).max(1.0)).min(0.5);
    let edge = (
        half(right - left, projection.scale.0),
        half(top - bottom, projection.scale.1),
    );
    // Each corner of a face: its place, and its place on the front in shares from the top left,
    // moved inside by `inner`.
    let corner = |(across, down): (f64, f64), depth: f64, inner: (f64, f64)| {
        let place = (
            left + (right - left) * across,
            top - (top - bottom) * down,
            depth,
        );
        (
            projection.project(place),
            gradient_place(gradient, (across - inner.0, down + inner.1)),
        )
    };
    let (top_left, top_right) = ((0.0, 0.0), (1.0, 0.0));
    let (foot_left, foot_right) = ((0.0, 1.0), (1.0, 1.0));
    let side = [
        corner(foot_right, front, (edge.0, 0.0)),
        corner(foot_right, back, (edge.0, 0.0)),
        corner(top_right, back, (edge.0, 0.0)),
        corner(top_right, front, (edge.0, 0.0)),
    ];
    let upper = [
        corner(top_left, front, (0.0, edge.1)),
        corner(top_right, front, (0.0, edge.1)),
        corner(top_right, back, (0.0, edge.1)),
        corner(top_left, back, (0.0, edge.1)),
    ];
    let face = [
        corner(foot_left, front, (0.0, 0.0)),
        corner(foot_right, front, (0.0, 0.0)),
        corner(top_right, front, (0.0, 0.0)),
        corner(top_left, front, (0.0, 0.0)),
    ];
    for (corners, normal) in [(side, SIDE), (upper, TOP), (face, FRONT)] {
        if top > bottom || normal == TOP {
            faces.gradient_quad(corners, (ink, light.parts(normal)));
        }
    }
}

/// Where the point `place` of a column's front, in shares of its width and height from its top
/// left corner, lies along the axis of `gradient`: 0 at its start and 1 at its end. The colors lie
/// square to the axis on a unit square, which is stretched over the front.
fn gradient_place(gradient: &crate::SliceGradient, (across, down): (f64, f64)) -> f64 {
    let [x0, y0] = gradient.start.map(|value| f64::from(value) / WHOLE_FRONT);
    let [x1, y1] = gradient.end.map(|value| f64::from(value) / WHOLE_FRONT);
    let (dx, dy) = (x1 - x0, y1 - y0);
    let length = dx * dx + dy * dy;
    if length > 0.0 {
        ((across - x0) * dx + (down - y0) * dy) / length
    } else {
        0.0
    }
}

/// The triangles of the faces drawn so far, each face nearer than those before it.
#[derive(Default)]
struct Faces {
    triangles: Vec<Triangle>,
    count: u32,
}

impl Faces {
    /// Adds the four-cornered face `corners` in `color`, over the faces before it.
    fn quad(&mut self, corners: [(f64, f64); 4], color: [u8; 3]) {
        self.count += 1;
        let depth = 1.0 / f64::from(self.count);
        let [a, b, c, d] = corners.map(|(x, y)| Projected { x, y, depth });
        self.triangles.push(Triangle::solid([a, b, c], color));
        self.triangles.push(Triangle::solid([a, c, d], color));
    }

    /// Adds the four-cornered face `corners` in the color `color` of the opacity `opacity` over the faces before
    /// it.
    fn clear_quad(&mut self, corners: [(f64, f64); 4], (color, opacity): ([u8; 3], u8)) {
        let first = self.triangles.len();
        self.quad(corners, color);
        if opacity < u8::MAX {
            for triangle in self.triangles.iter_mut().skip(first) {
                triangle.fill = TriangleFill::Clear(color, opacity);
            }
        }
    }

    /// Adds the four-cornered face `corners`, each with its place along the gradient of the ink
    /// `ink`, over the faces before it: the colors keep the share `brightness` and add `white`.
    fn gradient_quad(
        &mut self,
        corners: [((f64, f64), f64); 4],
        (ink, (brightness, white)): (usize, (f64, u8)),
    ) {
        self.count += 1;
        let depth = 1.0 / f64::from(self.count);
        let [a, b, c, d] = corners;
        for half in [[a, b, c], [a, c, d]] {
            self.triangles.push(Triangle {
                corners: half.map(|((x, y), _)| Projected { x, y, depth }),
                fill: TriangleFill::Gradient {
                    gradient: ink,
                    t: half.map(|(_, along)| along),
                    brightness,
                    white,
                },
            });
        }
    }

    /// Adds the face of the triangles `triangles`, each corner a place in the picture with its
    /// light, over the faces before it.
    fn lit(&mut self, triangles: &[[((f64, f64), CornerLight); 3]]) {
        self.count += 1;
        let depth = 1.0 / f64::from(self.count);
        for corners in triangles {
            self.triangles.push(Triangle {
                corners: corners.map(|((x, y), _)| Projected { x, y, depth }),
                fill: TriangleFill::Lit(corners.map(|(_, light)| light)),
            });
        }
    }

    /// Adds the line from `from` to `to`, `half` on each side and past each end, in `color`.
    fn line(&mut self, (from, to): ((f64, f64), (f64, f64)), half: f64, color: [u8; 3]) {
        let depth = 1.0 / f64::from(self.count + 1);
        let a = Projected {
            x: from.0,
            y: from.1,
            depth,
        };
        let b = Projected {
            x: to.0,
            y: to.1,
            depth,
        };
        if let Some(tris) = line_quad_triangles((a, b), half, color) {
            self.count += 1;
            self.triangles.extend(tris);
        }
    }
}

/// Builds the two triangles of a screen-space line quad from `a` to `b`, expanded by `half`
/// pixels on each side and past each end, or `None` when degenerate.
pub(super) fn line_quad_triangles(
    (a, b): (Projected, Projected),
    half: f64,
    color: [u8; 3],
) -> Option<[Triangle; 2]> {
    if half <= 0.0 {
        return None;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let length = crate::math::norm2(dx, dy);
    if length == 0.0 {
        return None;
    }
    let (ux, uy) = (dx / length * half, dy / length * half);
    let (nx, ny) = (-uy, ux);
    let a0 = Projected {
        x: a.x - ux - nx,
        y: a.y - uy - ny,
        depth: a.depth,
    };
    let b0 = Projected {
        x: b.x + ux - nx,
        y: b.y + uy - ny,
        depth: b.depth,
    };
    let b1 = Projected {
        x: b.x + ux + nx,
        y: b.y + uy + ny,
        depth: b.depth,
    };
    let a1 = Projected {
        x: a.x - ux + nx,
        y: a.y - uy + ny,
        depth: a.depth,
    };
    Some([
        Triangle::solid([a0, b0, b1], color),
        Triangle::solid([a0, b1, a1], color),
    ])
}

/// `length` in pixels.
#[expect(
    clippy::cast_precision_loss,
    reason = "a picture's lengths are far below 2^52 1,024ths of a pixel"
)]
fn pixels(length: PixelLength) -> f64 {
    length.0 as f64 / SUBPIXELS as f64
}

/// `value` as a share of a whole, rounded to the nearest, or `None` outside 0 to the whole.
#[expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    reason = "the share is checked to lie between 0 and the whole before the cast"
)]
fn share_of(value: f64) -> Option<Share> {
    let units = (value * f64::from(WHOLE)).round();
    (0.0..=f64::from(WHOLE))
        .contains(&units)
        .then_some(Share(units as u32))
}
