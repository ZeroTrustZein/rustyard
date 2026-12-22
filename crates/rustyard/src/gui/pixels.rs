//! The pixel look of rustyard.store, drawn from plain quads: a dissolve along
//! the top edge of a card, and small pixel icons. Every cell comes from a
//! small deterministic function, so the art is the same on every frame and
//! every computer, and fits any width.

use iced::advanced::widget::Tree;
use iced::advanced::{Layout, Widget, layout, mouse, renderer};
use iced::{Color, Element, Length, Rectangle, Size, Theme, color};

/// The pixel art palette of the website.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Orange,
    Rust,
    Char,
}

impl Ink {
    /// Base, shade and light.
    pub fn colors(self) -> [Color; 3] {
        match self {
            Ink::Orange => [color!(0xfd5501), color!(0xc23e02), color!(0xff7f3a)],
            Ink::Rust => [color!(0xb5400f), color!(0x87300b), color!(0xd65a1e)],
            Ink::Char => [color!(0x3b3733), color!(0x26231f), color!(0x5a544d)],
        }
    }

    /// The base colour as it shows on a theme's cards. Char takes its light
    /// shade in the dark, or a card would look disabled.
    pub fn base(self, theme: &Theme) -> Color {
        let [base, _, light] = self.colors();
        match self {
            Ink::Char if theme.extended_palette().is_dark => light,
            _ => base,
        }
    }

    /// The colour of a category's cards, as in the website's catalog.
    pub fn for_category(category: Option<&str>) -> Ink {
        match category {
            Some("productivity" | "data") => Ink::Rust,
            Some("terminal" | "system") => Ink::Char,
            _ => Ink::Orange,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Paint {
    Base(Ink),
    /// The base colour a third (1) or two thirds (2) of the way to the page.
    Fade(Ink, u8),
}

impl Paint {
    fn color(self, page: Color, theme: &Theme) -> Color {
        match self {
            Paint::Base(i) => i.base(theme),
            Paint::Fade(i, step) => mix(i.base(theme), page, f32::from(step) / 3.0),
        }
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: 1.0,
    }
}

fn hash(x: u32, y: u32, seed: u32) -> u32 {
    let mut h = x.wrapping_mul(0x9e37_79b1) ^ y.wrapping_mul(0x85eb_ca77) ^ seed.wrapping_mul(0xc2b2_ae3d);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^ (h >> 15)
}

/// A number in 0..1 for a cell.
fn unit(x: u32, y: u32, seed: u32) -> f32 {
    (hash(x, y, seed) >> 8) as f32 / (1u32 << 24) as f32
}

/// How many cells of each row are filled, from the edge inwards.
const DISSOLVE: [f32; 4] = [1.0, 0.5, 0.26, 0.08];

/// A dissolve that is solid at its top row and thins out downwards.
fn dissolve_cell(ink: Ink, col: u32, row: u32, seed: u32) -> Option<Paint> {
    let density = *DISSOLVE.get(row as usize)?;
    if unit(col, row, seed) >= density {
        return None;
    }
    let lighter = unit(col, row, seed ^ 0x5bd1_e995) < if row < 2 { 0.2 } else { 0.8 };
    Some(match (row < 2, lighter) {
        (true, false) => Paint::Base(ink),
        (true, true) | (false, true) => Paint::Fade(ink, 1),
        (false, false) => Paint::Fade(ink, 2),
    })
}

/// A strip of pixel art as wide as its place and a fixed number of cells tall.
pub struct Pixels {
    ink: Ink,
    cell: f32,
    seed: u32,
    /// The radius of the card corners the strip sits in; cells outside them
    /// are left out.
    corner: f32,
    /// Drawn on a card rather than on the page, which the faded cells
    /// blend towards.
    paper: bool,
    /// How much of the ink shows, from 0 to 1; the rest is the ground.
    strength: f32,
}

/// The dissolve along the top edge of a card.
pub fn dissolve(ink: Ink, seed: u32) -> Pixels {
    Pixels {
        ink,
        cell: 4.0,
        seed,
        corner: 0.0,
        paper: false,
        strength: 1.0,
    }
}

impl Pixels {
    pub fn corner(self, radius: f32) -> Self {
        Pixels { corner: radius, ..self }
    }

    pub fn on_paper(self) -> Self {
        Pixels { paper: true, ..self }
    }

    /// Cells of `size` pixels; 4 unless set.
    pub fn cell(self, size: f32) -> Self {
        Pixels { cell: size, ..self }
    }

    /// Shows `strength` of the ink over the ground.
    pub fn strength(self, strength: f32) -> Self {
        Pixels {
            strength: strength.clamp(0.0, 1.0),
            ..self
        }
    }

    #[cfg(test)]
    pub fn look(&self) -> (Ink, f32) {
        (self.ink, self.strength)
    }

    fn rows(&self) -> u32 {
        DISSOLVE.len() as u32
    }

    /// Whether any of the cell from `x0` to `x1`, `y0` down, lies outside
    /// the rounded corners: its outer top corner is the part that sticks out.
    fn outside_corner(&self, x0: f32, x1: f32, y0: f32, width: f32) -> bool {
        let r = self.corner;
        if r <= 0.0 || y0 >= r {
            return false;
        }
        let out = |cx: f32, x: f32| (cx - x).powi(2) + (r - y0).powi(2) > r * r;
        (x0 < r && out(r, x0)) || (x1 > width - r && out(width - r, x1))
    }
}

impl<M, R: iced::advanced::Renderer> Widget<M, Theme, R> for Pixels {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.rows() as f32 * self.cell))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, self.rows() as f32 * self.cell)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        let page = if self.paper {
            super::style::forge(theme).card
        } else {
            theme.palette().background
        };
        let cell = self.cell;
        let cols = (bounds.width / cell).ceil() as u32;
        let paint = |col: u32, row: u32| -> Option<Color> {
            let x0 = col as f32 * cell;
            let x1 = (x0 + cell).min(bounds.width);
            if self.outside_corner(x0, x1, row as f32 * cell, bounds.width) {
                return None;
            }
            dissolve_cell(self.ink, col, row, self.seed).map(|p| mix(page, p.color(page, theme), self.strength))
        };
        for row in 0..self.rows() {
            let mut col = 0;
            while col < cols {
                let Some(c) = paint(col, row) else {
                    col += 1;
                    continue;
                };
                let start = col;
                col += 1;
                while col < cols && paint(col, row) == Some(c) {
                    col += 1;
                }
                let x = start as f32 * cell;
                let width = (col as f32 * cell).min(bounds.width) - x;
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: bounds.x + x,
                            y: bounds.y + row as f32 * cell,
                            width,
                            height: cell,
                        },
                        ..renderer::Quad::default()
                    },
                    c,
                );
            }
        }
    }
}

impl<'a, M: 'a, R: iced::advanced::Renderer + 'a> From<Pixels> for Element<'a, M, Theme, R> {
    fn from(p: Pixels) -> Self {
        Element::new(p)
    }
}

/// The row of shipping containers from the website's front page, read from
/// its own `site/art/band.svg`: rows of 6 px cells, one path per colour.
const BAND: &str = include_str!("../../assets/art/band.svg");
const BAND_CELL: u32 = 6;
/// The website's page colour and the speckles on the ground in the art;
/// the app paints them in the page and line colours of its theme.
const GROUND: Color = color!(0xfaf9f5);
const SPECKLE: Color = color!(0xe7dccb);

struct Run {
    x: u32,
    y: u32,
    width: u32,
    color: Color,
}

struct Art {
    cols: u32,
    rows: u32,
    runs: Vec<Run>,
}

fn hex(s: &str) -> Option<Color> {
    let n = u32::from_str_radix(s.get(..6)?, 16).ok()?;
    Some(Color::from_rgb8((n >> 16) as u8, (n >> 8) as u8, n as u8))
}

fn rects(d: &str) -> Vec<(u32, u32, u32)> {
    let numbers = |s: &str| -> Vec<u32> {
        s.split(|c: char| !c.is_ascii_digit())
            .filter_map(|n| n.parse().ok())
            .collect()
    };
    d.split('M')
        .filter_map(|rect| match numbers(rect)[..] {
            [x, y, w, ..] => Some((x / BAND_CELL, y / BAND_CELL, w / BAND_CELL)),
            _ => None,
        })
        .collect()
}

fn parse(svg: &str) -> Art {
    let mut runs = Vec::new();
    for path in svg.split("<path fill=\"#").skip(1) {
        let Some(color) = hex(path) else { continue };
        let Some(d) = path.split("d=\"").nth(1).and_then(|d| d.split('"').next()) else {
            continue;
        };
        runs.extend(rects(d).into_iter().map(|(x, y, width)| Run { x, y, width, color }));
    }
    let top = runs.iter().map(|r| r.y).min().unwrap_or(0);
    for r in &mut runs {
        r.y -= top;
    }
    Art {
        cols: runs.iter().map(|r| r.x + r.width).max().unwrap_or(0),
        rows: runs.iter().map(|r| r.y + 1).max().unwrap_or(0),
        runs,
    }
}

static YARD_ART: std::sync::LazyLock<Art> = std::sync::LazyLock::new(|| parse(BAND));

pub struct Yard {
    cell: f32,
    sunk: f32,
    /// The radius of the bottom corners of the card the band stands in.
    corner: f32,
}

pub fn yard(cell: f32) -> Yard {
    Yard {
        cell,
        sunk: 0.0,
        corner: 0.0,
    }
}

impl Yard {
    /// Drawn `by` pixels lower, cut off at the bottom, as the band rises
    /// into view.
    pub fn sunk(self, by: f32) -> Self {
        Yard {
            sunk: by.max(0.0),
            ..self
        }
    }

    /// Follows the bottom corners, of this radius, of the card it stands in.
    pub fn corner(self, radius: f32) -> Self {
        Yard { corner: radius, ..self }
    }

    fn height(&self) -> f32 {
        YARD_ART.rows as f32 * self.cell
    }
}

/// The parts of `rect` inside an area of `size` whose bottom corners have the
/// radius `corner`: the whole of it, or strips a pixel high along a curve.
fn above_corners(rect: Rectangle, size: Size, corner: f32) -> Vec<Rectangle> {
    let curve = size.height - corner;
    let bottom = rect.y + rect.height;
    let beside = rect.x < corner || rect.x + rect.width > size.width - corner;
    if !beside || bottom <= curve {
        return vec![rect];
    }
    let mut strips = Vec::new();
    let mut y = rect.y;
    while y < bottom {
        let height = (bottom - y).min(1.0);
        let below = (y + height - curve).clamp(0.0, corner);
        let inset = corner - (corner * corner - below * below).sqrt();
        let left = rect.x.max(inset);
        let right = (rect.x + rect.width).min(size.width - inset);
        if right > left {
            strips.push(Rectangle {
                x: left,
                y,
                width: right - left,
                height,
            });
        }
        y += height;
    }
    strips
}

impl<M, R: iced::advanced::Renderer> Widget<M, Theme, R> for Yard {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fixed(self.height()))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, self.height())
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut R,
        theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        let bounds = layout.bounds();
        if bounds.intersection(viewport).is_none() {
            return;
        }
        let f = super::style::forge(theme);
        let art = &*YARD_ART;
        let tile = art.cols as f32 * self.cell;
        if tile <= 0.0 {
            return;
        }
        let mut left = (bounds.center_x() - tile / 2.0).round();
        while left > bounds.x {
            left -= tile;
        }
        while left < bounds.x + bounds.width {
            for r in &art.runs {
                let y = self.sunk + r.y as f32 * self.cell;
                if y >= bounds.height {
                    continue;
                }
                let x0 = (left + r.x as f32 * self.cell).max(bounds.x);
                let x1 = (left + (r.x + r.width) as f32 * self.cell).min(bounds.x + bounds.width);
                if x1 <= x0 {
                    continue;
                }
                let color = match r.color {
                    GROUND => f.page,
                    SPECKLE => f.line,
                    c => c,
                };
                let cells = Rectangle {
                    x: x0 - bounds.x,
                    y,
                    width: x1 - x0,
                    height: self.cell.min(bounds.height - y),
                };
                for part in above_corners(cells, bounds.size(), self.corner) {
                    renderer.fill_quad(
                        renderer::Quad {
                            bounds: part + iced::Vector::new(bounds.x, bounds.y),
                            ..renderer::Quad::default()
                        },
                        color,
                    );
                }
            }
            left += tile;
        }
    }
}

impl<'a, M: 'a, R: iced::advanced::Renderer + 'a> From<Yard> for Element<'a, M, Theme, R> {
    fn from(y: Yard) -> Self {
        Element::new(y)
    }
}

/// A small pixel icon in the text colour, from rows of `#` and `.`.
pub struct Glyph {
    rows: &'static [&'static str],
    cell: f32,
}

/// A sun, for the header's switch to the light theme.
pub const SUN: &[&str] = &[
    "....#....",
    ".#.....#.",
    "...###...",
    "..#####..",
    "#.#####.#",
    "..#####..",
    "...###...",
    ".#.....#.",
    "....#....",
];

/// A crescent moon, for the switch to the dark theme.
pub const MOON: &[&str] = &[
    "...###...",
    "..##.....",
    ".##......",
    ".##......",
    ".##......",
    ".###....#",
    "..######.",
    "...####..",
    ".........",
];

pub const SEARCH: &[&str] = &[
    "..####...",
    ".#....#..",
    "#......#.",
    "#......#.",
    "#......#.",
    "#......#.",
    ".#....#..",
    "..####.#.",
    ".......##",
];

pub const DISCOVER: &[&str] = &[
    "....#....",
    "...###...",
    "...###...",
    "#########",
    ".#######.",
    "..#####..",
    "..##.##..",
    ".##...##.",
    ".#.....#.",
];

pub const GRID: &[&str] = &[
    "####.####",
    "####.####",
    "####.####",
    "####.####",
    ".........",
    "####.####",
    "####.####",
    "####.####",
    "####.####",
];

pub const FLAME: &[&str] = &[
    "....#....",
    "...##....",
    "..###.#..",
    "..#####..",
    ".###.###.",
    ".##...##.",
    ".##...##.",
    "..##.##..",
    "...###...",
];

pub const BOX: &[&str] = &[
    "..#####..",
    ".#.....#.",
    "#########",
    "#.......#",
    "#..###..#",
    "#.......#",
    "#.......#",
    "#.......#",
    "#########",
];

pub const COG: &[&str] = &[
    "...###...",
    ".#.###.#.",
    "..#####..",
    "###...###",
    "###...###",
    "###...###",
    "..#####..",
    ".#.###.#.",
    "...###...",
];

pub const DISCORD: &[&str] = &[
    "...##....##...",
    ".############.",
    ".############.",
    "##############",
    "###..####..###",
    "###..####..###",
    "##############",
    "##############",
    ".###......###.",
    "..##......##..",
];

pub const CHEVRON: &[&str] = &[
    "#....", "##...", ".##..", "..##.", "...##", "..##.", ".##..", "##...", "#....",
];

pub const CHEVRON_DOWN: &[&str] = &["##.....##", ".##...##.", "..##.##..", "...###...", "....#...."];

pub fn glyph(rows: &'static [&'static str], cell: f32) -> Glyph {
    Glyph { rows, cell }
}

impl Glyph {
    fn size(&self) -> Size {
        let cols = self.rows.iter().map(|r| r.len()).max().unwrap_or(0);
        Size::new(cols as f32 * self.cell, self.rows.len() as f32 * self.cell)
    }
}

impl<M, R: iced::advanced::Renderer> Widget<M, Theme, R> for Glyph {
    fn size(&self) -> Size<Length> {
        let s = Glyph::size(self);
        Size::new(Length::Fixed(s.width), Length::Fixed(s.height))
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        let s = Glyph::size(self);
        layout::atomic(limits, s.width, s.height)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut R,
        _theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let b = layout.bounds();
        for (y, line) in self.rows.iter().enumerate() {
            for (x, c) in line.bytes().enumerate() {
                if c != b'#' {
                    continue;
                }
                renderer.fill_quad(
                    renderer::Quad {
                        bounds: Rectangle {
                            x: b.x + x as f32 * self.cell,
                            y: b.y + y as f32 * self.cell,
                            width: self.cell,
                            height: self.cell,
                        },
                        ..renderer::Quad::default()
                    },
                    style.text_color,
                );
            }
        }
    }
}

impl<'a, M: 'a, R: iced::advanced::Renderer + 'a> From<Glyph> for Element<'a, M, Theme, R> {
    fn from(g: Glyph) -> Self {
        Element::new(g)
    }
}

/// How sparks move: drifting down without end, or thrown up once and
/// falling, as confetti.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fall {
    Drift,
    Burst,
}

/// Small rust-coloured squares over a whole area, placed by `t` seconds.
pub struct Sparks {
    t: f32,
    fall: Fall,
    count: u32,
}

pub fn sparks(t: f32, fall: Fall) -> Sparks {
    Sparks {
        t,
        fall,
        count: if fall == Fall::Burst { 90 } else { 34 },
    }
}

/// The area drifting sparks fall through before they start over: the window as
/// it opens, and 20 px out of view above and below it. It stays the same when
/// the window is resized, or every spark would move with the edge.
const FIELD: Size = Size::new(1180.0, 780.0 + 2.0 * ABOVE);
const ABOVE: f32 = 20.0;

/// A number from 0 to 1 for spark `i`, a different one for each `property`.
fn spark(i: u32, property: u32) -> f32 {
    let h = (i.wrapping_mul(2_654_435_761) ^ property.wrapping_mul(40_503)).wrapping_mul(2_246_822_519);
    (h >> 8) as f32 / (1u32 << 24) as f32
}

impl Sparks {
    /// Where spark `i` is and how strongly it shows, in an area of `size`.
    fn place(&self, i: u32, size: Size) -> Option<(f32, f32, f32, f32)> {
        let cell = if spark(i, 2) > 0.6 { 8.0 } else { 5.0 };
        match self.fall {
            Fall::Drift => {
                let x = ((i / self.count) as f32 + spark(i, 1)) * FIELD.width;
                let speed = 18.0 + spark(i, 3) * 34.0;
                let y = (spark(i, 4) * FIELD.height + self.t * speed) % FIELD.height - ABOVE;
                Some((x, y, cell, 0.12 + spark(i, 5) * 0.3))
            }
            Fall::Burst => {
                let t = self.t - spark(i, 6) * 0.25;
                if t < 0.0 {
                    return None;
                }
                let x = spark(i, 1) * size.width;
                let up = 260.0 + spark(i, 3) * 340.0;
                let side = (spark(i, 7) - 0.5) * 220.0;
                let y = size.height * 0.42 - up * t + 520.0 * t * t;
                let fade = (1.0 - (t - 1.6).max(0.0) / 0.8).clamp(0.0, 1.0);
                (y < size.height && fade > 0.0).then_some((x + side * t, y, cell, fade))
            }
        }
    }

    /// Every square to draw in an area of `size`.
    fn squares(&self, size: Size) -> Vec<(Rectangle, Color)> {
        let inks = [Ink::Orange, Ink::Rust, Ink::Orange];
        // A wider window adds sparks on the right, a taller one the same sparks
        // again below, so what leaves one field enters the next.
        let (columns, rows) = match self.fall {
            Fall::Drift => (
                (size.width / FIELD.width).ceil() as u32,
                ((size.height + ABOVE) / FIELD.height).ceil() as u32,
            ),
            Fall::Burst => (1, 1),
        };
        let mut squares = Vec::new();
        for i in 0..self.count * columns {
            let Some((x, y, cell, alpha)) = self.place(i, size) else {
                continue;
            };
            let ink = inks[(i % 3) as usize].colors()[(i / 3 % 3) as usize];
            for row in 0..rows {
                let y = y + row as f32 * FIELD.height;
                if x < size.width && y < size.height {
                    let square = Rectangle {
                        x,
                        y,
                        width: cell,
                        height: cell,
                    };
                    squares.push((square, Color { a: alpha, ..ink }));
                }
            }
        }
        squares
    }
}

impl<M, R: iced::advanced::Renderer> Widget<M, Theme, R> for Sparks {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn layout(&mut self, _tree: &mut Tree, _renderer: &R, limits: &layout::Limits) -> layout::Node {
        layout::atomic(limits, Length::Fill, Length::Fill)
    }

    fn draw(
        &self,
        _tree: &Tree,
        renderer: &mut R,
        _theme: &Theme,
        _style: &renderer::Style,
        layout: Layout<'_>,
        _cursor: mouse::Cursor,
        _viewport: &Rectangle,
    ) {
        let b = layout.bounds();
        for (square, color) in self.squares(b.size()) {
            renderer.fill_quad(
                renderer::Quad {
                    bounds: square + iced::Vector::new(b.x, b.y),
                    ..renderer::Quad::default()
                },
                color,
            );
        }
    }
}

impl<'a, M: 'a, R: iced::advanced::Renderer + 'a> From<Sparks> for Element<'a, M, Theme, R> {
    fn from(s: Sparks) -> Self {
        Element::new(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn filled(row: u32) -> usize {
        (0..400)
            .filter(|c| dissolve_cell(Ink::Orange, *c, row, 3).is_some())
            .count()
    }

    #[test]
    fn a_dissolve_is_solid_at_the_edge_and_thins_out() {
        assert_eq!(filled(0), 400);
        let rows: Vec<usize> = (0..DISSOLVE.len() as u32).map(filled).collect();
        assert!(rows.windows(2).all(|w| w[0] > w[1]), "{rows:?}");
        assert!(rows[3] > 0);
        assert_eq!(filled(DISSOLVE.len() as u32), 0);
    }

    #[test]
    fn the_art_is_the_same_every_time() {
        let cells = |seed| {
            (0..200)
                .map(|c| dissolve_cell(Ink::Orange, c, 1, seed))
                .collect::<Vec<_>>()
        };
        assert_eq!(cells(9), cells(9));
        assert_ne!(cells(9), cells(10));
    }

    #[test]
    fn the_yard_is_the_websites_own_art() {
        let site = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../site/art/band.svg");
        if let Ok(svg) = std::fs::read_to_string(site) {
            assert_eq!(
                svg, BAND,
                "copy site/art/band.svg to crates/rustyard/assets/art/band.svg"
            );
        }
    }

    #[test]
    fn the_yard_is_read_cell_by_cell() {
        let art = parse(BAND);
        assert_eq!(art.cols, 266);
        assert_eq!(art.rows, 39);
        assert_eq!(art.runs.len(), 2720);
        assert!(art.runs.iter().any(|r| r.color == color!(0xfd5501)));
        assert!(art.runs.iter().any(|r| r.color == GROUND));
    }

    #[test]
    fn the_yard_stays_inside_the_rounded_corners_of_its_card() {
        let corner = 17.0;
        for width in [320.0, 641.5, 1134.0] {
            let size = Size::new(width, 117.0);
            let inside = |x: f32, y: f32| {
                let below = y - (size.height - corner);
                let beside = (corner - x).max(x - (size.width - corner));
                below <= 0.0 || beside <= 0.0 || below.hypot(beside) <= corner + 0.01
            };
            for row in 0..39 {
                let line = Rectangle {
                    x: 0.0,
                    y: row as f32 * 3.0,
                    width,
                    height: 3.0,
                };
                let parts = above_corners(line, size, corner);
                assert!(!parts.is_empty(), "row {row} is gone");
                for p in parts {
                    let foot = p.y + p.height;
                    assert!(inside(p.x, foot) && inside(p.x + p.width, foot), "{p:?} in {size:?}");
                }
            }
        }
    }

    #[test]
    fn the_yard_is_whole_away_from_the_corners() {
        let size = Size::new(600.0, 117.0);
        let at = |x, y| Rectangle {
            x,
            y,
            width: 12.0,
            height: 3.0,
        };
        for cells in [at(0.0, 60.0), at(300.0, 114.0)] {
            assert_eq!(above_corners(cells, size, 17.0), [cells]);
        }
        assert_eq!(above_corners(at(0.0, 114.0), size, 0.0), [at(0.0, 114.0)]);
    }

    #[test]
    fn char_is_lighter_in_the_dark_so_its_cards_do_not_look_disabled() {
        let [light, dark] = [false, true].map(super::super::style::theme);
        assert_eq!(Ink::Char.base(&light), color!(0x3b3733));
        assert_eq!(Ink::Char.base(&dark), color!(0x5a544d));
        for ink in [Ink::Orange, Ink::Rust] {
            assert_eq!(ink.base(&light), ink.base(&dark));
        }
    }

    #[test]
    fn a_rectangle_path_becomes_cells() {
        assert_eq!(
            rects("M0 18h108v6h-108zM1254 18h126v6h-126z"),
            [(0, 3, 18), (209, 3, 21)]
        );
    }

    #[test]
    fn confetti_is_gone_after_a_few_seconds() {
        let size = Size::new(800.0, 600.0);
        let burst = |t| sparks(t, Fall::Burst);
        assert!((0..90).any(|i| burst(0.4).place(i, size).is_some()));
        assert!((0..90).all(|i| burst(4.0).place(i, size).is_none()));
    }

    #[test]
    fn confetti_is_thrown_once_in_a_huge_window() {
        let thrown = sparks(0.4, Fall::Burst).squares(Size::new(4000.0, 3000.0)).len();
        assert!((1..=90).contains(&thrown), "{thrown}");
    }

    #[test]
    fn drifting_sparks_stay_in_the_area() {
        let size = Size::new(800.0, 600.0);
        for t in [0.0, 3.5, 120.0] {
            let squares = sparks(t, Fall::Drift).squares(size);
            assert!(!squares.is_empty());
            for (s, _) in squares {
                assert!((0.0..=size.width).contains(&s.x), "{s:?}");
                assert!((-20.0..=size.height + 20.0).contains(&s.y), "{s:?}");
            }
        }
    }

    /// Where the window opens; see `chrome::settings`.
    const OPENED: Size = Size::new(1180.0, 780.0);

    #[test]
    fn resizing_the_window_moves_no_drifting_spark() {
        for t in [2.0, 10.0, 120.0, 600.0] {
            // 39 px taller, the next field down has only begun to show.
            for step in [0.0, 1.0, 20.0, 39.0, 120.0, -1.0, -20.0, -120.0] {
                for size in [
                    Size::new(OPENED.width, OPENED.height + step),
                    Size::new(OPENED.width + step, OPENED.height),
                ] {
                    // The clock stands still, so if every window shows its part
                    // of one huge window, nothing moves from one to another.
                    let seen = |window| {
                        let mut squares = sparks(t, Fall::Drift).squares(window);
                        squares.retain(|(s, _)| s.intersects(&Rectangle::with_size(size)));
                        squares
                    };
                    let shown = seen(size);
                    assert!(shown.len() > 20);
                    assert_eq!(shown, seen(Size::new(4000.0, 3000.0)), "{step} px at {t} s");
                }
            }
        }
    }

    #[test]
    fn drifting_sparks_cover_any_window_as_densely() {
        // Per spark in a window as it opens, 40 px of fall are out of view.
        let each = OPENED.width * (OPENED.height + 40.0) / 34.0;
        for size in [
            Size::new(860.0, 560.0),
            OPENED,
            Size::new(1920.0, 1080.0),
            Size::new(3840.0, 2160.0),
        ] {
            for t in [0.0, 10.0, 600.0] {
                let squares = sparks(t, Fall::Drift).squares(size);
                let expected = size.width * size.height / each;
                let seen = squares
                    .iter()
                    .filter(|(s, _)| s.intersects(&Rectangle::with_size(size)))
                    .count() as f32;
                assert!(
                    (seen / expected - 1.0).abs() < 0.35,
                    "{seen} sparks, not about {expected}, in {size:?} at {t} s"
                );
                for (x, y) in [(0.0, 0.0), (0.5, 0.0), (0.0, 0.5), (0.5, 0.5)] {
                    let quarter = Rectangle {
                        x: x * size.width,
                        y: y * size.height,
                        width: size.width / 2.0,
                        height: size.height / 2.0,
                    };
                    let there = squares.iter().filter(|(s, _)| s.intersects(&quarter)).count();
                    assert!(there >= 2, "{there} sparks in {quarter:?} of {size:?} at {t} s");
                }
            }
        }
    }

    #[test]
    fn drifting_sparks_fall_at_a_steady_pace_in_any_window() {
        for size in [Size::new(860.0, 560.0), OPENED, Size::new(1920.0, 1400.0)] {
            for t in [2.0, 600.0] {
                let drift = |t| sparks(t, Fall::Drift).squares(size);
                let (from, to) = (drift(t), drift(t + 1.0));
                for i in 0..34 {
                    let speed = 18.0 + spark(i, 3) * 34.0;
                    // Each spark in view that does not leave it in this second.
                    for (a, _) in from.iter().filter(|(s, _)| s.x == spark(i, 1) * OPENED.width) {
                        let fallen = a.y + speed;
                        assert!(
                            fallen >= size.height || to.iter().any(|(b, _)| b.x == a.x && (b.y - fallen).abs() < 0.1),
                            "spark {i} from {a:?} at {speed} px/s in {size:?}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cells_outside_rounded_corners_are_left_out() {
        let p = dissolve(Ink::Orange, 1).corner(12.0);
        assert!(p.outside_corner(0.0, 4.0, 0.0, 300.0));
        assert!(p.outside_corner(296.0, 300.0, 0.0, 300.0));
        assert!(!p.outside_corner(100.0, 104.0, 0.0, 300.0));
        assert!(!p.outside_corner(0.0, 4.0, 12.0, 300.0));
    }

    #[test]
    fn a_cell_that_pokes_past_the_curve_is_left_out() {
        let p = dissolve(Ink::Orange, 1).corner(16.0);
        assert!(p.outside_corner(8.0, 12.0, 0.0, 300.0));
        assert!(p.outside_corner(288.0, 292.0, 0.0, 300.0));
        assert!(!p.outside_corner(16.0, 20.0, 0.0, 300.0));
        assert!(!p.outside_corner(280.0, 284.0, 0.0, 300.0));
    }
}
