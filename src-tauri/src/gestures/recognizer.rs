//! 等弧长重采样、等比归一化与双向贪心点云匹配；保留字符朝向和宽高比。
//! 匹配分数是几何相似度，不是识别正确率。仅在距离与候选差距均达标时给出字符。
use super::{GesturePoint, GestureTemplate};
use serde::Serialize;

const SAMPLE_COUNT: usize = 64;
const MAX_MATCH_DISTANCE: f64 = 0.08;
const MIN_MARGIN: f64 = 0.02;

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureCandidate {
    pub label: String,
    pub score: u32,
    pub source: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GestureRecognition {
    pub status: String, // matched | ambiguous | unmatched
    pub label: Option<String>,
    pub candidates: Vec<GestureCandidate>,
}

#[derive(Clone, Copy, Debug)]
struct Point {
    x: f64,
    y: f64,
}
impl Point {
    fn distance(self, other: Self) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }
}

struct Prepared {
    label: String,
    points: Vec<Point>,
    source: &'static str,
}
pub(super) struct Recognizer {
    templates: Vec<Prepared>,
}

impl Recognizer {
    pub(super) fn new(standard: &[GestureTemplate], custom: &[GestureTemplate]) -> Self {
        let mut templates = Vec::new();
        // 个人录制替换同字符的标准模板；不能让旧标准写法抵消校准效果。
        for (entries, source) in [(standard, "builtin"), (custom, "custom")] {
            for entry in entries {
                if source == "builtin" && custom.iter().any(|item| item.label == entry.label) {
                    continue;
                }
                if let Some(points) = prepare(&entry.points) {
                    templates.push(Prepared {
                        label: entry.label.clone(),
                        points,
                        source,
                    });
                }
            }
        }
        Self { templates }
    }

    pub(super) fn recognize(&self, raw: &[GesturePoint]) -> GestureRecognition {
        let empty = || GestureRecognition {
            status: "unmatched".into(),
            label: None,
            candidates: Vec::new(),
        };
        let Some(points) = prepare(raw) else {
            return empty();
        };
        let mut distances: Vec<_> = self
            .templates
            .iter()
            .map(|template| (template, cloud_distance(&points, &template.points)))
            .collect();
        distances.sort_by(|(left, a), (right, b)| {
            a.total_cmp(b).then_with(|| left.label.cmp(&right.label))
        });
        // 可支持同字符多个标准写法：先按字符合并，只比较不同字符之间的差距。
        let mut unique = Vec::new();
        for item in distances {
            if !unique
                .iter()
                .any(|(template, _): &(&Prepared, f64)| template.label == item.0.label)
            {
                unique.push(item);
            }
        }
        let Some((best, distance)) = unique.first() else {
            return empty();
        };
        let close = *distance <= MAX_MATCH_DISTANCE;
        let ambiguous = unique
            .get(1)
            .is_some_and(|(_, second)| second - distance < MIN_MARGIN);
        let status = if !close {
            "unmatched"
        } else if ambiguous {
            "ambiguous"
        } else {
            "matched"
        };
        let candidates = unique
            .iter()
            .take(3)
            .map(|(template, distance)| GestureCandidate {
                label: template.label.clone(),
                score: ((1.0 - distance / 0.5).clamp(0.0, 1.0) * 100.0).round() as u32,
                source: template.source.into(),
            })
            .collect();
        GestureRecognition {
            status: status.into(),
            label: (status == "matched").then(|| best.label.clone()),
            candidates,
        }
    }
}

fn prepare(raw: &[GesturePoint]) -> Option<Vec<Point>> {
    if raw.len() < 2
        || raw.len() > 4096
        || raw.iter().any(|p| {
            !p.x.is_finite()
                || !p.y.is_finite()
                || p.x.abs() > 1_000_000.0
                || p.y.abs() > 1_000_000.0
        })
    {
        return None;
    }
    let mut points: Vec<Point> = Vec::with_capacity(raw.len());
    for p in raw {
        let next = Point { x: p.x, y: p.y };
        if points
            .last()
            .is_none_or(|previous| previous.distance(next) > 1e-9)
        {
            points.push(next);
        }
    }
    if points.len() < 2 {
        return None;
    }
    let mut lengths = Vec::with_capacity(points.len());
    lengths.push(0.0);
    for pair in points.windows(2) {
        lengths.push(lengths.last().copied().unwrap() + pair[0].distance(pair[1]));
    }
    let length = *lengths.last()?;
    if !length.is_finite() || length < 1e-6 {
        return None;
    }
    let mut sampled = Vec::with_capacity(SAMPLE_COUNT);
    let mut segment = 1;
    for index in 0..SAMPLE_COUNT {
        let at = length * index as f64 / (SAMPLE_COUNT - 1) as f64;
        while segment < points.len() - 1 && lengths[segment] < at {
            segment += 1;
        }
        let start = points[segment - 1];
        let end = points[segment];
        let fraction = ((at - lengths[segment - 1]) / (lengths[segment] - lengths[segment - 1]))
            .clamp(0.0, 1.0);
        sampled.push(Point {
            x: start.x + (end.x - start.x) * fraction,
            y: start.y + (end.y - start.y) * fraction,
        });
    }
    let min_x = sampled.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
    let min_y = sampled.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
    let max_x = sampled
        .iter()
        .map(|p| p.x)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_y = sampled
        .iter()
        .map(|p| p.y)
        .fold(f64::NEG_INFINITY, f64::max);
    let size = (max_x - min_x).max(max_y - min_y);
    if size < 1e-6 {
        return None;
    }
    for point in &mut sampled {
        point.x = (point.x - min_x) / size;
        point.y = (point.y - min_y) / size;
    }
    Some(sampled)
}

fn cloud_distance(a: &[Point], b: &[Point]) -> f64 {
    // 多个起点避免点序和绘制方向决定贪心分配；每个点只配对一次。
    (0..SAMPLE_COUNT)
        .step_by(8)
        .map(|start| assignment_distance(a, b, start).min(assignment_distance(b, a, start)))
        .fold(f64::INFINITY, f64::min)
}

fn assignment_distance(a: &[Point], b: &[Point], start: usize) -> f64 {
    let mut used = [false; SAMPLE_COUNT];
    let mut sum = 0.0;
    let mut weights = 0.0;
    for offset in 0..SAMPLE_COUNT {
        let point = a[(start + offset) % SAMPLE_COUNT];
        let mut nearest = 0;
        let mut distance = f64::INFINITY;
        for (index, other) in b.iter().enumerate() {
            if !used[index] {
                let next = point.distance(*other);
                if next < distance {
                    distance = next;
                    nearest = index;
                }
            }
        }
        used[nearest] = true;
        let weight = 1.0 - offset as f64 / SAMPLE_COUNT as f64;
        sum += weight * distance;
        weights += weight;
    }
    sum / weights
}

#[cfg(test)]
#[path = "recognizer_tests.rs"]
mod tests;
