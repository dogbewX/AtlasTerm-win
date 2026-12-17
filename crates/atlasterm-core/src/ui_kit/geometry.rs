//! Device-independent layout geometry (DIPs, `f32` to match Direct2D).

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

impl Point {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }

    pub fn distance_to(self, other: Point) -> f32 {
        ((self.x - other.x).powi(2) + (self.y - other.y).powi(2)).sqrt()
    }
}

/// Per-edge padding.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Insets {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Insets {
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn uniform(v: f32) -> Self {
        Self::new(v, v, v, v)
    }

    pub const fn symmetric(horizontal: f32, vertical: f32) -> Self {
        Self::new(horizontal, vertical, horizontal, vertical)
    }
}

/// Axis-aligned rectangle; helpers never produce negative width/height.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn from_ltrb(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self::new(left, top, (right - left).max(0.0), (bottom - top).max(0.0))
    }

    pub fn left(&self) -> f32 {
        self.x
    }

    pub fn top(&self) -> f32 {
        self.y
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.width / 2.0, self.y + self.height / 2.0)
    }

    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    /// Half-open containment: left/top edges inclusive, right/bottom exclusive.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.y >= self.y && p.x < self.right() && p.y < self.bottom()
    }

    /// Shrink by `dx` on left/right and `dy` on top/bottom.
    pub fn inset(&self, dx: f32, dy: f32) -> Rect {
        self.pad(Insets::symmetric(dx, dy))
    }

    pub fn pad(&self, insets: Insets) -> Rect {
        Rect::new(
            self.x + insets.left,
            self.y + insets.top,
            (self.width - insets.left - insets.right).max(0.0),
            (self.height - insets.top - insets.bottom).max(0.0),
        )
    }

    pub fn translate(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.width, self.height)
    }

    pub fn intersect(&self, other: &Rect) -> Rect {
        Rect::from_ltrb(
            self.x.max(other.x),
            self.y.max(other.y),
            self.right().min(other.right()),
            self.bottom().min(other.bottom()),
        )
    }

    /// Split off a column of `width` from the left: `(left, rest)`.
    pub fn split_left(&self, width: f32) -> (Rect, Rect) {
        let w = width.clamp(0.0, self.width);
        (
            Rect::new(self.x, self.y, w, self.height),
            Rect::new(self.x + w, self.y, self.width - w, self.height),
        )
    }

    /// Split off a column of `width` from the right: `(rest, right)`.
    pub fn split_right(&self, width: f32) -> (Rect, Rect) {
        let w = width.clamp(0.0, self.width);
        (
            Rect::new(self.x, self.y, self.width - w, self.height),
            Rect::new(self.right() - w, self.y, w, self.height),
        )
    }

    /// Split off a row of `height` from the top: `(top, rest)`.
    pub fn split_top(&self, height: f32) -> (Rect, Rect) {
        let h = height.clamp(0.0, self.height);
        (
            Rect::new(self.x, self.y, self.width, h),
            Rect::new(self.x, self.y + h, self.width, self.height - h),
        )
    }

    /// Split off a row of `height` from the bottom: `(rest, bottom)`.
    pub fn split_bottom(&self, height: f32) -> (Rect, Rect) {
        let h = height.clamp(0.0, self.height);
        (
            Rect::new(self.x, self.y, self.width, self.height - h),
            Rect::new(self.x, self.bottom() - h, self.width, h),
        )
    }

    /// Divide into `n` equal columns separated by `gap`.
    pub fn columns(&self, n: usize, gap: f32) -> Vec<Rect> {
        if n == 0 {
            return Vec::new();
        }
        let w = ((self.width - gap * (n - 1) as f32) / n as f32).max(0.0);
        (0..n)
            .map(|i| Rect::new(self.x + i as f32 * (w + gap), self.y, w, self.height))
            .collect()
    }

    /// Divide into `n` equal rows separated by `gap`.
    pub fn rows(&self, n: usize, gap: f32) -> Vec<Rect> {
        if n == 0 {
            return Vec::new();
        }
        let h = ((self.height - gap * (n - 1) as f32) / n as f32).max(0.0);
        (0..n)
            .map(|i| Rect::new(self.x, self.y + i as f32 * (h + gap), self.width, h))
            .collect()
    }
}
