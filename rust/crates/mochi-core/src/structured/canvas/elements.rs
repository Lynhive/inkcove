//! 分区框（Frame）与有向连线（Connector）模型及几何求值。
use super::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum AnchorSide {
    Top,
    Right,
    Bottom,
    Left,
}

impl AnchorSide {
    pub const ALL: [Self; 4] = [Self::Top, Self::Right, Self::Bottom, Self::Left];

    pub fn anchor_on(self, bounds: Bounds) -> Point {
        match self {
            Self::Top => Point {
                x: (bounds.left + bounds.right) / 2.0,
                y: bounds.top,
            },
            Self::Right => Point {
                x: bounds.right,
                y: (bounds.top + bounds.bottom) / 2.0,
            },
            Self::Bottom => Point {
                x: (bounds.left + bounds.right) / 2.0,
                y: bounds.bottom,
            },
            Self::Left => Point {
                x: bounds.left,
                y: (bounds.top + bounds.bottom) / 2.0,
            },
        }
    }

    pub fn normal(self) -> (f64, f64) {
        match self {
            Self::Top => (0.0, -1.0),
            Self::Right => (1.0, 0.0),
            Self::Bottom => (0.0, 1.0),
            Self::Left => (-1.0, 0.0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum ConnectorEnd {
    Attached { id: String, side: AnchorSide },
    Free { x: f64, y: f64 },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Connector {
    pub id: String,
    pub from: ConnectorEnd,
    pub to: ConnectorEnd,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default = "default_connector_color")]
    pub color: u32,
    #[serde(default = "default_connector_width")]
    pub width: f64,
}

fn default_connector_color() -> u32 {
    0x334155
}

fn default_connector_width() -> f64 {
    2.0
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Frame {
    pub id: String,
    #[serde(default)]
    pub title: String,
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
    #[serde(default = "default_frame_color")]
    pub color: u32,
}

fn default_frame_color() -> u32 {
    0x2563eb
}

impl Frame {
    pub fn bounds(&self) -> Bounds {
        Bounds {
            left: self.x,
            top: self.y,
            right: self.x + self.width,
            bottom: self.y + self.height,
        }
    }
}

pub fn cubic_bezier_point(p: [Point; 4], t: f64) -> Point {
    let u = 1.0 - t;
    let u2 = u * u;
    let u3 = u2 * u;
    let t2 = t * t;
    let t3 = t2 * t;
    Point {
        x: u3 * p[0].x + 3.0 * u2 * t * p[1].x + 3.0 * u * t2 * p[2].x + t3 * p[3].x,
        y: u3 * p[0].y + 3.0 * u2 * t * p[1].y + 3.0 * u * t2 * p[2].y + t3 * p[3].y,
    }
}

pub fn build_connector_curve(
    start: Point,
    start_side: Option<AnchorSide>,
    end: Point,
    end_side: Option<AnchorSide>,
) -> [Point; 4] {
    let dx = end.x - start.x;
    let dy = end.y - start.y;
    let dist = dx.hypot(dy);
    let offset = (dist * 0.42).clamp(28.0, 220.0);
    let c1 = match start_side {
        Some(side) => {
            let (nx, ny) = side.normal();
            Point {
                x: start.x + nx * offset,
                y: start.y + ny * offset,
            }
        }
        None => Point {
            x: start.x + dx / 3.0,
            y: start.y + dy / 3.0,
        },
    };
    let c2 = match end_side {
        Some(side) => {
            let (nx, ny) = side.normal();
            Point {
                x: end.x + nx * offset,
                y: end.y + ny * offset,
            }
        }
        None => Point {
            x: end.x - dx / 3.0,
            y: end.y - dy / 3.0,
        },
    };
    [start, c1, c2, end]
}

impl CanvasDocument {
    pub fn object_bounds_by_id(&self, id: &str) -> Option<Bounds> {
        if let Some(card) = self.cards.iter().find(|c| c.id == id) {
            return Some(Bounds {
                left: card.x,
                top: card.y,
                right: card.x + card.width,
                bottom: card.y + card.height,
            });
        }
        if let Some(text) = self.texts.iter().find(|t| t.id == id) {
            return Some(text.bounds());
        }
        if let Some(frame) = self.frames.iter().find(|f| f.id == id) {
            return Some(frame.bounds());
        }
        None
    }

    pub fn resolve_endpoint(&self, end: &ConnectorEnd) -> Option<(Point, Option<AnchorSide>)> {
        match end {
            ConnectorEnd::Attached { id, side } => self
                .object_bounds_by_id(id)
                .map(|bounds| (side.anchor_on(bounds), Some(*side))),
            ConnectorEnd::Free { x, y } => Some((Point { x: *x, y: *y }, None)),
        }
    }

    pub fn connector_curve(&self, connector: &Connector) -> Option<[Point; 4]> {
        let (start, start_side) = self.resolve_endpoint(&connector.from)?;
        let (end, end_side) = self.resolve_endpoint(&connector.to)?;
        Some(build_connector_curve(start, start_side, end, end_side))
    }

    pub fn connector_samples(&self, connector: &Connector, steps: usize) -> Option<Vec<Point>> {
        let curve = self.connector_curve(connector)?;
        let steps = steps.max(4);
        Some(
            (0..=steps)
                .map(|i| cubic_bezier_point(curve, i as f64 / steps as f64))
                .collect(),
        )
    }

    pub fn connector_midpoint(&self, connector: &Connector) -> Option<Point> {
        self.connector_curve(connector)
            .map(|curve| cubic_bezier_point(curve, 0.5))
    }

    pub fn connector_bounds(&self, connector: &Connector) -> Option<Bounds> {
        let samples = self.connector_samples(connector, 20)?;
        let first = *samples.first()?;
        let mut bounds = Bounds {
            left: first.x,
            top: first.y,
            right: first.x,
            bottom: first.y,
        };
        for point in samples {
            bounds.left = bounds.left.min(point.x);
            bounds.top = bounds.top.min(point.y);
            bounds.right = bounds.right.max(point.x);
            bounds.bottom = bounds.bottom.max(point.y);
        }
        let pad = (connector.width / 2.0).max(6.0);
        Some(Bounds {
            left: bounds.left - pad,
            top: bounds.top - pad,
            right: bounds.right + pad,
            bottom: bounds.bottom + pad,
        })
    }

    pub fn connector_hit(&self, connector: &Connector, point: Point, tolerance: f64) -> bool {
        let Some(bounds) = self.connector_bounds(connector) else {
            return false;
        };
        if let Some(mid) = self.connector_midpoint(connector) {
            if !connector.label.is_empty() {
                let half_w =
                    (connector.label.chars().count() as f64 * 7.0 + 18.0).clamp(32.0, 140.0);
                let label_bounds = Bounds {
                    left: mid.x - half_w,
                    top: mid.y - 16.0,
                    right: mid.x + half_w,
                    bottom: mid.y + 16.0,
                };
                if label_bounds.contains(point, tolerance) {
                    return true;
                }
            }
        }
        if !bounds.contains(point, tolerance + 16.0) {
            return false;
        }
        let Some(samples) = self.connector_samples(connector, 24) else {
            return false;
        };
        let radius = tolerance + connector.width / 2.0;
        samples
            .windows(2)
            .any(|pair| super::freehand::segment_distance(point, pair[0], pair[1]) <= radius)
    }

    pub(super) fn validate_elements(&self) -> Result<()> {
        for frame in &self.frames {
            if !frame.x.is_finite()
                || !frame.y.is_finite()
                || !frame.width.is_finite()
                || !frame.height.is_finite()
                || !(80.0..=10_000.0).contains(&frame.width)
                || !(60.0..=10_000.0).contains(&frame.height)
                || frame.color > 0xffffff
                || frame.title.len() > 1024
            {
                bail!("画布分区框格式无效");
            }
        }
        for connector in &self.connectors {
            if !connector.width.is_finite()
                || !(0.5..=32.0).contains(&connector.width)
                || connector.color > 0xffffff
                || connector.label.len() > 4096
            {
                bail!("画布连线格式无效");
            }
            for end in [&connector.from, &connector.to] {
                match end {
                    ConnectorEnd::Attached { id, .. } => {
                        if !valid_id(id) || self.object_bounds_by_id(id).is_none() {
                            bail!("画布连线引用了不存在的目标对象");
                        }
                    }
                    ConnectorEnd::Free { x, y } => {
                        if !x.is_finite() || !y.is_finite() {
                            bail!("画布连线端点坐标无效");
                        }
                    }
                }
            }
        }
        Ok(())
    }

    pub fn prune_broken_connectors(&mut self) {
        let valid: std::collections::HashSet<&str> = self
            .cards
            .iter()
            .map(|c| c.id.as_str())
            .chain(self.texts.iter().map(|t| t.id.as_str()))
            .chain(self.frames.iter().map(|f| f.id.as_str()))
            .collect();
        self.connectors.retain(|conn| {
            let ok_from = match &conn.from {
                ConnectorEnd::Attached { id, .. } => valid.contains(id.as_str()),
                ConnectorEnd::Free { .. } => true,
            };
            let ok_to = match &conn.to {
                ConnectorEnd::Attached { id, .. } => valid.contains(id.as_str()),
                ConnectorEnd::Free { .. } => true,
            };
            ok_from && ok_to
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_and_connectors_round_trip_without_workflow_collision() {
        let mut doc = CanvasDocument::empty();
        doc.add_mochi_reference("inkcove://open?path=notes%2Fa.md&kind=file&label=A")
            .unwrap();
        doc.add_mochi_reference("inkcove://open?path=notes%2Fb.md&kind=file&label=B")
            .unwrap();
        doc.frames.push(Frame {
            id: doc.next_id("frame"),
            title: "核心概念区".into(),
            x: 20.0,
            y: 20.0,
            width: 680.0,
            height: 360.0,
            color: 0x2563eb,
        });
        let from_id = doc.cards[0].id.clone();
        let to_id = doc.cards[1].id.clone();
        doc.connectors.push(Connector {
            id: doc.next_id("conn"),
            from: ConnectorEnd::Attached {
                id: from_id,
                side: AnchorSide::Right,
            },
            to: ConnectorEnd::Attached {
                id: to_id,
                side: AnchorSide::Left,
            },
            label: "推导自".into(),
            color: 0x2563eb,
            width: 2.0,
        });
        let raw = serialize(&doc).unwrap();
        assert!(!raw.contains("\"edges\""));
        assert!(!raw.contains("\"nodes\""));
        assert_eq!(parse(&raw).unwrap(), doc);
        let mid = doc.connector_midpoint(&doc.connectors[0]).unwrap();
        assert!(doc.connector_hit(&doc.connectors[0], mid, 4.0));
    }
}
