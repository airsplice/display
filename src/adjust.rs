//! How a display's picture is placed on it: fitted, zoomed, stretched and
//! moved, turned by quarter turns, mirrored, and its corners pulled about
//! (for a projector that is not square to its screen). All of it comes to
//! four points, where the picture's corners land on the display; the
//! picture is drawn onto them.
//!
//! Sizes and distances are fractions of the display, so an adjustment
//! means the same on a display of any size, and on the controls' preview
//! of it.

use serde::{Deserialize, Serialize};

/// How the picture is sized to the display before anything else.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Fit {
    /// All of the picture, its shape kept, black beside it.
    #[default]
    Fit,
    /// The display covered, the picture's shape kept, its edges cut off.
    Fill,
    /// The display covered, the picture's shape given up.
    Stretch,
}

impl Fit {
    pub const ALL: [Fit; 3] = [Fit::Fit, Fit::Fill, Fit::Stretch];

    pub fn label(self) -> &'static str {
        match self {
            Fit::Fit => "Fit",
            Fit::Fill => "Fill",
            Fit::Stretch => "Stretch",
        }
    }
}

/// Quarter turns clockwise, written as degrees.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "u16", into = "u16")]
pub struct Turn(u8);

impl Turn {
    pub const ALL: [Turn; 4] = [Turn(0), Turn(1), Turn(2), Turn(3)];

    pub fn degrees(self) -> u16 {
        self.0 as u16 * 90
    }

    /// Whether the picture lies on its side.
    fn sideways(self) -> bool {
        self.0 % 2 == 1
    }
}

impl TryFrom<u16> for Turn {
    type Error = String;

    fn try_from(degrees: u16) -> Result<Turn, String> {
        match degrees {
            0 | 90 | 180 | 270 => Ok(Turn((degrees / 90) as u8)),
            _ => Err(format!("rotate: {degrees} is not 0, 90, 180 or 270")),
        }
    }
}

impl From<Turn> for u16 {
    fn from(turn: Turn) -> u16 {
        turn.degrees()
    }
}

/// The least and most of zoom, width and height.
pub const SIZE: (f32, f32) = (0.1, 4.0);
/// The furthest the picture is moved, either way, in displays.
pub const MOVE: f32 = 1.0;
/// The furthest a corner is pulled, either way, in displays.
pub const PULL: f32 = 0.5;

/// A display's adjustment. The default is the picture fitted and
/// centred, as it comes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Adjust {
    #[serde(skip_serializing_if = "is_default")]
    pub fit: Fit,
    /// Turned clockwise, in degrees: 0, 90, 180 or 270.
    #[serde(skip_serializing_if = "is_default")]
    pub rotate: Turn,
    /// Left and right swapped.
    #[serde(skip_serializing_if = "is_default")]
    pub mirror: bool,
    /// Top and bottom swapped.
    #[serde(skip_serializing_if = "is_default")]
    pub flip: bool,
    /// Size, both ways: 1 is as fitted.
    #[serde(skip_serializing_if = "is_one")]
    pub zoom: f32,
    /// Width and height on the display, on top of the zoom.
    #[serde(skip_serializing_if = "is_one")]
    pub width: f32,
    #[serde(skip_serializing_if = "is_one")]
    pub height: f32,
    /// Moved right and down, in displays: 0.5 is half the display's width
    /// or height.
    #[serde(skip_serializing_if = "is_default")]
    pub x: f32,
    #[serde(skip_serializing_if = "is_default")]
    pub y: f32,
    /// Each corner as seen on the display (top left, top right, bottom
    /// right, bottom left) pulled right and down, in displays.
    #[serde(skip_serializing_if = "is_default")]
    pub corners: [[f32; 2]; 4],
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

fn is_one(value: &f32) -> bool {
    *value == 1.0
}

impl Default for Adjust {
    fn default() -> Self {
        Adjust { fit: Fit::Fit, rotate: Turn(0), mirror: false, flip: false, zoom: 1.0, width: 1.0, height: 1.0, x: 0.0, y: 0.0, corners: [[0.0; 2]; 4] }
    }
}

/// A point on a display, in pixels from its top left.
pub type Point = [f32; 2];

impl Adjust {
    pub fn is_default(&self) -> bool {
        *self == Adjust::default()
    }

    /// With every number inside what it may be, and none of them not a
    /// number: what a file or a slip of the hand gave, made safe to draw.
    pub fn bounded(mut self) -> Adjust {
        let within = |v: f32, (least, most): (f32, f32), or: f32| if v.is_finite() { v.clamp(least, most) } else { or };
        for size in [&mut self.zoom, &mut self.width, &mut self.height] {
            *size = within(*size, SIZE, 1.0);
        }
        for moved in [&mut self.x, &mut self.y] {
            *moved = within(*moved, (-MOVE, MOVE), 0.0);
        }
        for pulled in self.corners.iter_mut().flatten() {
            *pulled = within(*pulled, (-PULL, PULL), 0.0);
        }
        self
    }

    /// Where the corners of the box the picture fills land on a display
    /// of `display` pixels, for a picture of `picture` pixels: top left,
    /// top right, bottom right, bottom left as seen on the display,
    /// whichever way round the picture is in it.
    pub fn frame(&self, picture: (f32, f32), display: (f32, f32)) -> [Point; 4] {
        let (pw, ph) = if self.rotate.sideways() { (picture.1, picture.0) } else { picture };
        let (dw, dh) = display;
        let (across, down) = (dw / pw.max(1.0), dh / ph.max(1.0));
        let (w, h) = match self.fit {
            Fit::Fit => (pw * across.min(down), ph * across.min(down)),
            Fit::Fill => (pw * across.max(down), ph * across.max(down)),
            Fit::Stretch => (dw, dh),
        };
        let (w, h) = (w * self.zoom * self.width, h * self.zoom * self.height);
        let (cx, cy) = (dw * (0.5 + self.x), dh * (0.5 + self.y));
        let square = [[cx - w / 2.0, cy - h / 2.0], [cx + w / 2.0, cy - h / 2.0], [cx + w / 2.0, cy + h / 2.0], [cx - w / 2.0, cy + h / 2.0]];
        std::array::from_fn(|i| [square[i][0] + self.corners[i][0] * dw, square[i][1] + self.corners[i][1] * dh])
    }

    /// Where the picture's own corners (its top left, top right, bottom
    /// right, bottom left) land: the frame's, by way of the mirror, the
    /// flip and the turn.
    pub fn corners(&self, picture: (f32, f32), display: (f32, f32)) -> [Point; 4] {
        let frame = self.frame(picture, display);
        std::array::from_fn(|corner| {
            // Mirrored, its left corners are its right ones; flipped, its
            // top ones its bottom ones; then each quarter turn clockwise
            // moves every corner one place round.
            let corner = if self.mirror { [1, 0, 3, 2][corner] } else { corner };
            let corner = if self.flip { [3, 2, 1, 0][corner] } else { corner };
            frame[(corner + self.rotate.0 as usize) % 4]
        })
    }

    /// For a point on the display, where in the picture it falls: see
    /// [`Warp`]. `None` when the corners have been pulled into a shape no
    /// flat picture can take (folded over, or to nothing).
    pub fn warp(&self, picture: (f32, f32), display: (f32, f32)) -> Option<Warp> {
        Warp::onto(self.corners(picture, display))
    }
}

/// Maps a point (x, y) to where in a picture it falls: how far across is
/// `u·(x, y, 1) / w·(x, y, 1)` and how far down `v·(x, y, 1) / w·(x, y, 1)`,
/// each 0 to 1 inside the picture. `w·(x, y, 1)` is positive there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Warp {
    pub u: [f32; 3],
    pub v: [f32; 3],
    pub w: [f32; 3],
}

impl Warp {
    /// For a picture whose top left, top right, bottom right and bottom
    /// left corners land on `corners`. `None` unless they make a shape
    /// with four sides, none of them crossing and no corner pointing in.
    pub fn onto(corners: [Point; 4]) -> Option<Warp> {
        let [[x0, y0], [x1, y1], [x2, y2], [x3, y3]] = corners.map(|[x, y]| [x as f64, y as f64]);
        // The projective map from the unit square to the corners (Heckbert,
        // "Fundamentals of Texture Mapping and Image Warping", 1989).
        let (dx1, dx2, sx) = (x1 - x2, x3 - x2, x0 - x1 + x2 - x3);
        let (dy1, dy2, sy) = (y1 - y2, y3 - y2, y0 - y1 + y2 - y3);
        let across = dx1 * dy2 - dy1 * dx2;
        if across.abs() < 1e-9 {
            return None;
        }
        let (g, h) = ((sx * dy2 - sy * dx2) / across, (dx1 * sy - dy1 * sx) / across);
        // What every corner is divided by must be positive, or the
        // picture would pass through infinity on its way across.
        if [1.0, 1.0 + g, 1.0 + g + h, 1.0 + h].iter().any(|depth| *depth <= 1e-6) {
            return None;
        }
        let m = [[x1 - x0 + g * x1, x3 - x0 + h * x3, x0], [y1 - y0 + g * y1, y3 - y0 + h * y3, y0], [g, h, 1.0]];
        // Its inverse, up to a scale: the adjugate.
        let cofactor = |r: usize, c: usize| {
            let (r1, r2, c1, c2) = ((r + 1) % 3, (r + 2) % 3, (c + 1) % 3, (c + 2) % 3);
            m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
        };
        let determinant = m[0][0] * cofactor(0, 0) + m[0][1] * cofactor(0, 1) + m[0][2] * cofactor(0, 2);
        if determinant.abs() < 1e-9 {
            return None;
        }
        // Scaled so that the divisor is 1 at the picture's top left, and
        // so positive all over it.
        let inverse: [[f64; 3]; 3] = std::array::from_fn(|r| std::array::from_fn(|c| cofactor(c, r)));
        let scale = inverse[2][0] * x0 + inverse[2][1] * y0 + inverse[2][2];
        if scale.abs() < 1e-12 {
            return None;
        }
        let [u, v, w] = inverse.map(|row| row.map(|n| (n / scale) as f32));
        Some(Warp { u, v, w })
    }

    /// The same, for points measured from a window's corner when the
    /// display is a box in it with its top left at (x, y).
    pub fn placed_at(self, x: f32, y: f32) -> Warp {
        let moved = |[a, b, c]: [f32; 3]| [a, b, c - a * x - b * y];
        Warp { u: moved(self.u), v: moved(self.v), w: moved(self.w) }
    }

    /// Where in the picture the point (x, y) falls, across and down.
    pub fn at(&self, x: f32, y: f32) -> (f32, f32) {
        let dot = |[a, b, c]: [f32; 3]| a * x + b * y + c;
        (dot(self.u) / dot(self.w), dot(self.v) / dot(self.w))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HD: (f32, f32) = (1920.0, 1080.0);

    fn close(a: Point, b: Point) -> bool {
        (a[0] - b[0]).abs() < 0.01 && (a[1] - b[1]).abs() < 0.01
    }

    fn all_close(a: [Point; 4], b: [Point; 4]) -> bool {
        a.iter().zip(&b).all(|(a, b)| close(*a, *b))
    }

    #[test]
    fn as_it_comes_the_picture_is_fitted_and_centred() {
        let adjust = Adjust::default();
        assert!(adjust.is_default());
        assert!(all_close(adjust.corners(HD, HD), [[0.0, 0.0], [1920.0, 0.0], [1920.0, 1080.0], [0.0, 1080.0]]));
        // A 4:3 picture on a 16:9 display: black at the sides.
        assert!(all_close(adjust.corners((1024.0, 768.0), HD), [[240.0, 0.0], [1680.0, 0.0], [1680.0, 1080.0], [240.0, 1080.0]]));
    }

    #[test]
    fn fill_covers_the_display_and_stretch_gives_up_the_shape() {
        let fill = Adjust { fit: Fit::Fill, ..Adjust::default() };
        assert!(all_close(fill.corners((1024.0, 768.0), HD), [[0.0, -180.0], [1920.0, -180.0], [1920.0, 1260.0], [0.0, 1260.0]]));
        let stretch = Adjust { fit: Fit::Stretch, ..Adjust::default() };
        assert!(all_close(stretch.corners((1024.0, 768.0), HD), [[0.0, 0.0], [1920.0, 0.0], [1920.0, 1080.0], [0.0, 1080.0]]));
    }

    #[test]
    fn zoom_width_height_and_position_are_in_displays() {
        let adjust = Adjust { zoom: 0.5, width: 1.5, x: 0.25, y: -0.25, ..Adjust::default() };
        // 960 by 540 after the zoom, 1440 wide after the width, centred a
        // quarter of the display right and up.
        assert!(all_close(adjust.corners(HD, HD), [[720.0, 0.0], [2160.0, 0.0], [2160.0, 540.0], [720.0, 540.0]]));
    }

    #[test]
    fn a_quarter_turn_stands_the_picture_on_its_side() {
        let turned = Adjust { rotate: Turn::try_from(90).unwrap(), ..Adjust::default() };
        // 1080 by 1920 on its side, fitted: 607.5 wide, the display's height.
        let (left, right) = (960.0 - 303.75, 960.0 + 303.75);
        // Clockwise: the picture's top left is at the display's top right.
        assert!(all_close(turned.corners(HD, HD), [[right, 0.0], [right, 1080.0], [left, 1080.0], [left, 0.0]]));
        let warp = turned.warp(HD, HD).unwrap();
        let (u, v) = warp.at(right - 1.0, 540.0);
        assert!(u > 0.49 && u < 0.51 && v < 0.01, "the middle of the picture's top edge is at the right: {u}, {v}");
    }

    #[test]
    fn mirror_and_flip_swap_sides() {
        let square = [[0.0, 0.0], [1920.0, 0.0], [1920.0, 1080.0], [0.0, 1080.0]];
        let mirrored = Adjust { mirror: true, ..Adjust::default() };
        assert!(all_close(mirrored.corners(HD, HD), [square[1], square[0], square[3], square[2]]));
        let flipped = Adjust { flip: true, ..Adjust::default() };
        assert!(all_close(flipped.corners(HD, HD), [square[3], square[2], square[1], square[0]]));
        // Both are a half turn.
        let both = Adjust { mirror: true, flip: true, ..Adjust::default() };
        let half = Adjust { rotate: Turn::try_from(180).unwrap(), ..Adjust::default() };
        assert!(all_close(both.corners(HD, HD), half.corners(HD, HD)));
    }

    #[test]
    fn a_pulled_corner_moves_where_it_is_seen_however_the_picture_is_turned() {
        // The display's top right corner pulled in and down.
        let mut adjust = Adjust { rotate: Turn::try_from(180).unwrap(), fit: Fit::Stretch, ..Adjust::default() };
        adjust.corners[1] = [-0.1, 0.1];
        assert!(close(adjust.frame(HD, HD)[1], [1728.0, 108.0]));
        // Upside down, that is where the picture's bottom left is.
        assert!(close(adjust.corners(HD, HD)[3], [1728.0, 108.0]));
    }

    #[test]
    fn the_warp_finds_each_corner_and_the_middle() {
        let corners = [[100.0, 50.0], [1700.0, 120.0], [1800.0, 1000.0], [40.0, 900.0]];
        let warp = Warp::onto(corners).unwrap();
        for (corner, expected) in corners.iter().zip([(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]) {
            let (u, v) = warp.at(corner[0], corner[1]);
            assert!((u - expected.0).abs() < 1e-3 && (v - expected.1).abs() < 1e-3, "{corner:?}: {u}, {v}");
        }
        // The middle of the picture is where its diagonals cross.
        let (u, v) = warp.at(898.88, 496.43);
        assert!((u - 0.5).abs() < 1e-3 && (v - 0.5).abs() < 1e-3, "{u}, {v}");
        // Positive all over the picture, so nothing of it is behind.
        let dot = |x: f32, y: f32| warp.w[0] * x + warp.w[1] * y + warp.w[2];
        assert!(corners.iter().all(|c| dot(c[0], c[1]) > 0.0));
        // As a box in a window, its top left at (10, 20).
        let (u, v) = warp.placed_at(10.0, 20.0).at(110.0, 70.0);
        assert!(u.abs() < 1e-3 && v.abs() < 1e-3);
    }

    #[test]
    fn a_square_picture_needs_no_perspective() {
        let warp = Adjust::default().warp(HD, HD).unwrap();
        assert!(warp.w[0].abs() < 1e-9 && warp.w[1].abs() < 1e-9 && (warp.w[2] - 1.0).abs() < 1e-6);
        let (u, v) = warp.at(480.0, 270.0);
        assert!((u - 0.25).abs() < 1e-4 && (v - 0.25).abs() < 1e-4);
    }

    #[test]
    fn corners_no_picture_can_take_are_refused() {
        // Folded over: the top corners swapped.
        assert!(Warp::onto([[1000.0, 0.0], [0.0, 0.0], [1000.0, 1000.0], [0.0, 1000.0]]).is_none());
        // All on one line.
        assert!(Warp::onto([[0.0, 0.0], [10.0, 0.0], [20.0, 0.0], [30.0, 0.0]]).is_none());
        // A corner pointing in.
        assert!(Warp::onto([[0.0, 0.0], [1000.0, 0.0], [200.0, 200.0], [0.0, 1000.0]]).is_none());
    }

    #[test]
    fn it_is_written_short_and_read_back() {
        assert_eq!(serde_json::to_string(&Adjust::default()).unwrap(), "{}");
        let mut adjust = Adjust { fit: Fit::Fill, rotate: Turn::try_from(270).unwrap(), mirror: true, zoom: 1.25, ..Adjust::default() };
        adjust.corners[2] = [0.0, -0.05];
        let text = serde_json::to_string(&adjust).unwrap();
        assert_eq!(text, r#"{"fit":"fill","rotate":270,"mirror":true,"zoom":1.25,"corners":[[0.0,0.0],[0.0,0.0],[0.0,-0.05],[0.0,0.0]]}"#);
        assert_eq!(serde_json::from_str::<Adjust>(&text).unwrap(), adjust);
        assert!(serde_json::from_str::<Adjust>(r#"{"rotate":45}"#).is_err());
    }

    #[test]
    fn numbers_out_of_range_are_brought_in() {
        let wild = Adjust { zoom: 100.0, width: f32::NAN, x: -7.0, corners: [[9.0, 0.0], [0.0; 2], [0.0; 2], [0.0, f32::INFINITY]], ..Adjust::default() }.bounded();
        assert_eq!((wild.zoom, wild.width, wild.x, wild.corners[0][0], wild.corners[3][1]), (4.0, 1.0, -1.0, 0.5, 0.0));
    }
}
