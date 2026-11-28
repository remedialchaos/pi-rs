//! The `canvas` plugin: shared drawing boards (`canvas.board`, 1200x900), committed shapes,
//! and lossy pointer motion events.

use std::sync::{Arc, Mutex};

use indexmap::IndexMap;
use serde::{Deserialize, Serialize};

pub const BOARD_WIDTH: f64 = 1200.0;
pub const BOARD_HEIGHT: f64 = 900.0;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Shape {
    Rect {
        x: f64,
        y: f64,
        w: f64,
        h: f64,
        color: String,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        color: String,
    },
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlacedShape {
    pub id: String,
    pub author: String,
    pub shape: Shape,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pointer {
    pub x: f64,
    pub y: f64,
    pub draft: Option<Shape>,
}

/// Validates that `(x, y)` is within board bounds `[-BOARD_WIDTH, 2 * BOARD_WIDTH]` x
/// `[-BOARD_HEIGHT, 2 * BOARD_HEIGHT]`.
pub fn valid_coordinate(x: f64, y: f64) -> bool {
    x.is_finite()
        && y.is_finite()
        && (-BOARD_WIDTH..=2.0 * BOARD_WIDTH).contains(&x)
        && (-BOARD_HEIGHT..=2.0 * BOARD_HEIGHT).contains(&y)
}

#[derive(Default)]
pub struct CanvasStore {
    shapes: Mutex<IndexMap<String, Vec<PlacedShape>>>,
}

impl CanvasStore {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn add_shape(&self, board: &str, shape: PlacedShape) {
        self.shapes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(board.to_string())
            .or_default()
            .push(shape);
    }

    pub fn remove_shape(&self, board: &str, id: &str, caller: &str, moderate: bool) -> bool {
        let mut guard = self
            .shapes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(list) = guard.get_mut(board) else {
            return false;
        };
        if let Some(pos) = list
            .iter()
            .position(|s| s.id == id && (moderate || s.author == caller))
        {
            list.remove(pos);
            true
        } else {
            false
        }
    }

    pub fn shapes(&self, board: &str) -> Vec<PlacedShape> {
        self.shapes
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(board)
            .cloned()
            .unwrap_or_default()
    }
}
