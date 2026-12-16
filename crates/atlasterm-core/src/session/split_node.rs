//! Binary split tree and layout-first grid cells with geometric navigation.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::session::types::Pane;

pub const MIN_SPLIT_RATIO: f64 = 0.1;
pub const MAX_SPLIT_RATIO: f64 = 0.9;

/// Split axis (`Horizontal` = side-by-side left/right, `Vertical` = top/bottom).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Axis {
    Horizontal,
    Vertical,
}

/// Orientation for 2-slot layout grids (`Horizontal` = side-by-side, `Vertical` = stacked).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum GridOrientation {
    #[default]
    Horizontal,
    Vertical,
}

/// Directional focus navigation across panes in a split tree or grid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Direction {
    Left,
    Right,
    Up,
    Down,
}

/// A leaf cell in a shaped layout grid (either an active pane or an empty slot).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum GridCell {
    Pane(Pane),
    Empty { id: String },
}

/// Recursive binary split tree representing both draggable splits and fixed 2/3/4 grids.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "lowercase")]
pub enum SplitNode {
    Pane {
        pane: Pane,
    },
    Empty {
        id: String,
    },
    Split {
        id: String,
        axis: Axis,
        ratio: f64,
        first: Box<SplitNode>,
        second: Box<SplitNode>,
    },
}

impl SplitNode {
    pub fn pane(pane: Pane) -> Self {
        Self::Pane { pane }
    }

    pub fn empty(id: impl Into<String>) -> Self {
        Self::Empty { id: id.into() }
    }

    pub fn split(id: impl Into<String>, axis: Axis, ratio: f64, first: Self, second: Self) -> Self {
        Self::Split {
            id: id.into(),
            axis,
            ratio: ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO),
            first: Box::new(first),
            second: Box::new(second),
        }
    }

    /// Builds an even grid layout for 1..=4 cells in reading order.
    pub fn grid(cells: Vec<GridCell>, orientation: GridOrientation) -> Self {
        let mut nodes: Vec<SplitNode> = cells
            .into_iter()
            .map(|cell| match cell {
                GridCell::Pane(p) => Self::pane(p),
                GridCell::Empty { id } => Self::empty(id),
            })
            .collect();

        match nodes.len() {
            0 => Self::empty(Uuid::new_v4().to_string()),
            1 => nodes.remove(0),
            2 => {
                let second = nodes.remove(1);
                let first = nodes.remove(0);
                let axis = match orientation {
                    GridOrientation::Horizontal => Axis::Horizontal,
                    GridOrientation::Vertical => Axis::Vertical,
                };
                Self::split(Uuid::new_v4().to_string(), axis, 0.5, first, second)
            }
            3 => {
                let c = nodes.remove(2);
                let b = nodes.remove(1);
                let a = nodes.remove(0);
                let right = Self::split(Uuid::new_v4().to_string(), Axis::Horizontal, 0.5, b, c);
                Self::split(
                    Uuid::new_v4().to_string(),
                    Axis::Horizontal,
                    1.0 / 3.0,
                    a,
                    right,
                )
            }
            _ => {
                let d = nodes.remove(3);
                let c = nodes.remove(2);
                let b = nodes.remove(1);
                let a = nodes.remove(0);
                let top = Self::split(Uuid::new_v4().to_string(), Axis::Horizontal, 0.5, a, b);
                let bottom = Self::split(Uuid::new_v4().to_string(), Axis::Horizontal, 0.5, c, d);
                Self::split(
                    Uuid::new_v4().to_string(),
                    Axis::Vertical,
                    0.5,
                    top,
                    bottom,
                )
            }
        }
    }

    /// Returns all active panes in left-to-right, top-to-bottom reading order (skipping empties).
    pub fn panes(&self) -> Vec<&Pane> {
        let mut out = Vec::new();
        self.collect_panes(&mut out);
        out
    }

    /// Visits every pane mutably in layout order.
    pub fn for_each_pane_mut(&mut self, f: &mut dyn FnMut(&mut Pane)) {
        match self {
            Self::Pane { pane } => f(pane),
            Self::Empty { .. } => {}
            Self::Split { first, second, .. } => {
                first.for_each_pane_mut(f);
                second.for_each_pane_mut(f);
            }
        }
    }

    fn collect_panes<'a>(&'a self, out: &mut Vec<&'a Pane>) {
        match self {
            Self::Pane { pane } => out.push(pane),
            Self::Empty { .. } => {}
            Self::Split { first, second, .. } => {
                first.collect_panes(out);
                second.collect_panes(out);
            }
        }
    }

    /// Returns all leaf cells (panes and empties) in reading order.
    pub fn cells(&self) -> Vec<GridCell> {
        let mut out = Vec::new();
        self.collect_cells(&mut out);
        out
    }

    fn collect_cells(&self, out: &mut Vec<GridCell>) {
        match self {
            Self::Pane { pane } => out.push(GridCell::Pane(pane.clone())),
            Self::Empty { id } => out.push(GridCell::Empty { id: id.clone() }),
            Self::Split { first, second, .. } => {
                first.collect_cells(out);
                second.collect_cells(out);
            }
        }
    }

    pub fn first_pane(&self) -> Option<&Pane> {
        match self {
            Self::Pane { pane } => Some(pane),
            Self::Empty { .. } => None,
            Self::Split { first, second, .. } => first.first_pane().or_else(|| second.first_pane()),
        }
    }

    pub fn contains(&self, pane_id: &str) -> bool {
        self.find_pane(pane_id).is_some()
    }

    pub fn find_pane(&self, pane_id: &str) -> Option<&Pane> {
        match self {
            Self::Pane { pane } if pane.id == pane_id => Some(pane),
            Self::Pane { .. } | Self::Empty { .. } => None,
            Self::Split { first, second, .. } => {
                first.find_pane(pane_id).or_else(|| second.find_pane(pane_id))
            }
        }
    }

    pub fn find_pane_mut(&mut self, pane_id: &str) -> Option<&mut Pane> {
        match self {
            Self::Pane { pane } if pane.id == pane_id => Some(pane),
            Self::Pane { .. } | Self::Empty { .. } => None,
            Self::Split { first, second, .. } => first
                .find_pane_mut(pane_id)
                .or_else(|| second.find_pane_mut(pane_id)),
        }
    }

    pub fn slot_of(&self, pane_id: &str) -> Option<usize> {
        self.cells().into_iter().position(|cell| match cell {
            GridCell::Pane(p) => p.id == pane_id,
            GridCell::Empty { .. } => false,
        })
    }

    pub fn empty_slots(&self) -> Vec<usize> {
        self.cells()
            .into_iter()
            .enumerate()
            .filter_map(|(idx, cell)| match cell {
                GridCell::Empty { .. } => Some(idx),
                GridCell::Pane(_) => None,
            })
            .collect()
    }

    pub fn replacing(&self, pane_id: &str, replacement: SplitNode) -> SplitNode {
        match self {
            Self::Pane { pane } if pane.id == pane_id => replacement,
            Self::Pane { pane } => Self::Pane { pane: pane.clone() },
            Self::Empty { id } => Self::Empty { id: id.clone() },
            Self::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => Self::Split {
                id: id.clone(),
                axis: *axis,
                ratio: *ratio,
                first: Box::new(first.replacing(pane_id, replacement.clone())),
                second: Box::new(second.replacing(pane_id, replacement)),
            },
        }
    }

    /// Removes `pane_id` from an ordinary split tree, collapsing its parent split.
    pub fn removing_collapsing(&self, pane_id: &str) -> Option<SplitNode> {
        match self {
            Self::Pane { pane } => {
                if pane.id == pane_id {
                    None
                } else {
                    Some(self.clone())
                }
            }
            Self::Empty { .. } => Some(self.clone()),
            Self::Split {
                id,
                axis,
                ratio,
                first,
                second,
            } => {
                let new_first = first.removing_collapsing(pane_id);
                let new_second = second.removing_collapsing(pane_id);
                match (new_first, new_second) {
                    (None, None) => None,
                    (Some(only), None) | (None, Some(only)) => Some(only),
                    (Some(f), Some(s)) => Some(Self::Split {
                        id: id.clone(),
                        axis: *axis,
                        ratio: *ratio,
                        first: Box::new(f),
                        second: Box::new(s),
                    }),
                }
            }
        }
    }

    /// Replaces `pane_id` in place with an empty cell (shaped grid close semantics).
    pub fn replacing_pane_with_empty(&self, pane_id: &str, empty_id: String) -> SplitNode {
        self.replacing(pane_id, Self::empty(empty_id))
    }

    /// Updates a split node's ratio (clamped to `[0.1, 0.9]`).
    pub fn set_ratio(&mut self, split_id: &str, ratio: f64) -> bool {
        match self {
            Self::Pane { .. } | Self::Empty { .. } => false,
            Self::Split {
                id,
                ratio: current,
                first,
                second,
                ..
            } => {
                if id == split_id {
                    *current = ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                    return true;
                }
                first.set_ratio(split_id, ratio) || second.set_ratio(split_id, ratio)
            }
        }
    }

    /// Finds the nearest neighboring pane in `direction` using unit-space layout geometry,
    /// skipping empty slots.
    pub fn neighbor(&self, pane_id: &str, direction: Direction) -> Option<String> {
        let mut rects = Vec::new();
        self.collect_rects(
            UnitRect {
                x: 0.0,
                y: 0.0,
                w: 1.0,
                h: 1.0,
            },
            &mut rects,
        );

        let (_, origin) = rects.iter().find(|(id, _)| id == pane_id)?;
        let origin_cx = origin.x + origin.w * 0.5;
        let origin_cy = origin.y + origin.h * 0.5;
        const EPS: f64 = 1e-6;

        let mut best: Option<(String, f64)> = None;
        for (id, rect) in &rects {
            if id == pane_id {
                continue;
            }
            let cx = rect.x + rect.w * 0.5;
            let cy = rect.y + rect.h * 0.5;

            let (primary_dist, secondary_overlap, secondary_dist) = match direction {
                Direction::Right => {
                    if rect.x + EPS < origin.x + origin.w {
                        continue;
                    }
                    let overlap = interval_overlap(
                        origin.y,
                        origin.y + origin.h,
                        rect.y,
                        rect.y + rect.h,
                    );
                    (rect.x - (origin.x + origin.w), overlap, (cy - origin_cy).abs())
                }
                Direction::Left => {
                    if rect.x + rect.w > origin.x + EPS {
                        continue;
                    }
                    let overlap = interval_overlap(
                        origin.y,
                        origin.y + origin.h,
                        rect.y,
                        rect.y + rect.h,
                    );
                    (origin.x - (rect.x + rect.w), overlap, (cy - origin_cy).abs())
                }
                Direction::Down => {
                    if rect.y + EPS < origin.y + origin.h {
                        continue;
                    }
                    let overlap = interval_overlap(
                        origin.x,
                        origin.x + origin.w,
                        rect.x,
                        rect.x + rect.w,
                    );
                    (rect.y - (origin.y + origin.h), overlap, (cx - origin_cx).abs())
                }
                Direction::Up => {
                    if rect.y + rect.h > origin.y + EPS {
                        continue;
                    }
                    let overlap = interval_overlap(
                        origin.x,
                        origin.x + origin.w,
                        rect.x,
                        rect.x + rect.w,
                    );
                    (origin.y - (rect.y + rect.h), overlap, (cx - origin_cx).abs())
                }
            };

            if secondary_overlap <= EPS {
                continue;
            }
            let score = primary_dist.max(0.0) * 10.0 + secondary_dist;
            match &best {
                Some((_, best_score)) if score >= *best_score => {}
                _ => best = Some((id.clone(), score)),
            }
        }

        best.map(|(id, _)| id)
    }

    fn collect_rects(&self, rect: UnitRect, out: &mut Vec<(String, UnitRect)>) {
        match self {
            Self::Pane { pane } => out.push((pane.id.clone(), rect)),
            Self::Empty { .. } => {}
            Self::Split {
                axis,
                ratio,
                first,
                second,
                ..
            } => {
                let r = ratio.clamp(MIN_SPLIT_RATIO, MAX_SPLIT_RATIO);
                let (r1, r2) = match axis {
                    Axis::Horizontal => (
                        UnitRect {
                            x: rect.x,
                            y: rect.y,
                            w: rect.w * r,
                            h: rect.h,
                        },
                        UnitRect {
                            x: rect.x + rect.w * r,
                            y: rect.y,
                            w: rect.w * (1.0 - r),
                            h: rect.h,
                        },
                    ),
                    Axis::Vertical => (
                        UnitRect {
                            x: rect.x,
                            y: rect.y,
                            w: rect.w,
                            h: rect.h * r,
                        },
                        UnitRect {
                            x: rect.x,
                            y: rect.y + rect.h * r,
                            w: rect.w,
                            h: rect.h * (1.0 - r),
                        },
                    ),
                };
                first.collect_rects(r1, out);
                second.collect_rects(r2, out);
            }
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct UnitRect {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

fn interval_overlap(a0: f64, a1: f64, b0: f64, b1: f64) -> f64 {
    (a1.min(b1) - a0.max(b0)).max(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::types::PaneShellSpec;

    fn make_pane(id: &str) -> Pane {
        Pane::new(id.to_string(), r"C:\Users\dev".to_string(), PaneShellSpec::default())
    }

    #[test]
    fn three_pane_tree_navigates_and_collapses_cleanly() {
        let tree = SplitNode::split(
            "s1",
            Axis::Horizontal,
            0.5,
            SplitNode::pane(make_pane("a")),
            SplitNode::split(
                "s2",
                Axis::Vertical,
                0.5,
                SplitNode::pane(make_pane("b")),
                SplitNode::pane(make_pane("c")),
            ),
        );

        assert_eq!(tree.neighbor("a", Direction::Right).as_deref(), Some("b"));
        assert_eq!(tree.neighbor("b", Direction::Down).as_deref(), Some("c"));
        assert_eq!(tree.neighbor("c", Direction::Up).as_deref(), Some("b"));
        assert_eq!(tree.neighbor("c", Direction::Left).as_deref(), Some("a"));
        assert_eq!(tree.neighbor("a", Direction::Left), None);

        let after_b = tree.removing_collapsing("b").expect("tree remains");
        let ids: Vec<&str> = after_b.panes().into_iter().map(|p| p.id.as_str()).collect();
        assert_eq!(ids, vec!["a", "c"]);

        let after_c = after_b.removing_collapsing("c").expect("single pane");
        assert!(matches!(after_c, SplitNode::Pane { ref pane } if pane.id == "a"));
        assert!(after_c.removing_collapsing("a").is_none());
    }

    #[test]
    fn grid_shapes_preserve_reading_order_and_skip_empty_slots() {
        let cells = vec![
            GridCell::Pane(make_pane("p1")),
            GridCell::Empty { id: "e2".to_string() },
            GridCell::Pane(make_pane("p3")),
            GridCell::Pane(make_pane("p4")),
        ];
        let grid = SplitNode::grid(cells, GridOrientation::Horizontal);

        let pane_ids: Vec<&str> = grid.panes().into_iter().map(|p| p.id.as_str()).collect();
        assert_eq!(pane_ids, vec!["p1", "p3", "p4"]);
        assert_eq!(grid.empty_slots(), vec![1]);
        assert_eq!(grid.slot_of("p3"), Some(2));
        // Right of p1 is empty slot e2 -> neighbor returns None (never lands on empty)
        assert_eq!(grid.neighbor("p1", Direction::Right), None);
        assert_eq!(grid.neighbor("p1", Direction::Down).as_deref(), Some("p3"));
        assert_eq!(grid.neighbor("p3", Direction::Right).as_deref(), Some("p4"));
    }

    #[test]
    fn two_stacked_grid_uses_vertical_axis() {
        let grid = SplitNode::grid(
            vec![
                GridCell::Pane(make_pane("top")),
                GridCell::Pane(make_pane("bottom")),
            ],
            GridOrientation::Vertical,
        );
        assert_eq!(grid.neighbor("top", Direction::Down).as_deref(), Some("bottom"));
        assert_eq!(grid.neighbor("bottom", Direction::Up).as_deref(), Some("top"));
    }
}
