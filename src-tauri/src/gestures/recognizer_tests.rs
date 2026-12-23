use super::*;
use crate::gestures::builtins::standard_templates;

fn points(coordinates: &[(f64, f64)]) -> Vec<GesturePoint> {
    coordinates
        .iter()
        .enumerate()
        .map(|(i, (x, y))| GesturePoint {
            x: *x,
            y: *y,
            t: i as u64,
        })
        .collect()
}

#[test]
fn builtins_cover_all_36_labels_and_distinguish_their_shapes() {
    let standard = standard_templates();
    let labels: String = standard
        .iter()
        .map(|template| template.label.as_str())
        .collect();
    assert_eq!(labels, "0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZ");
    let recognizer = Recognizer::new(&standard, &[]);
    for template in &standard {
        let result = recognizer.recognize(&template.points);
        assert_eq!(
            result.label.as_deref(),
            Some(template.label.as_str()),
            "{}: {result:?}",
            template.label
        );
        assert_eq!(result.candidates[0].score, 100);
    }
}

#[test]
fn translation_scale_speed_and_sampling_density_do_not_change_character() {
    let standard = standard_templates();
    let recognizer = Recognizer::new(&standard, &[]);
    for name in ["C", "2", "M", "8", "H", "0", "I"] {
        let template = standard.iter().find(|entry| entry.label == name).unwrap();
        let mut distorted = Vec::new();
        for (i, pair) in template.points.windows(2).enumerate() {
            let count = (i % 5) + 2;
            for j in 0..count {
                let t = j as f64 / count as f64;
                let x = pair[0].x + (pair[1].x - pair[0].x) * t;
                let y = pair[0].y + (pair[1].y - pair[0].y) * t;
                distorted.push(GesturePoint {
                    x: x * 0.17 - 1800.,
                    y: y * 0.17 + 350.,
                    t: (i * 100 + j) as u64,
                });
            }
        }
        let last = template.points.last().unwrap();
        distorted.push(GesturePoint {
            x: last.x * 0.17 - 1800.,
            y: last.y * 0.17 + 350.,
            t: 9000,
        });
        let result = recognizer.recognize(&distorted);
        assert_eq!(result.label.as_deref(), Some(name), "{name}: {result:?}");
    }
}

#[test]
fn independently_drawn_letter_and_digit_match_standard_templates() {
    let recognizer = Recognizer::new(&standard_templates(), &[]);
    let cases = [
        ("V", vec![(20., 10.), (60., 110.), (105., 12.)]),
        ("L", vec![(10., 0.), (13., 100.), (100., 102.)]),
        ("7", vec![(0., 10.), (100., 8.), (27., 110.)]),
        (
            "C",
            vec![
                (92., 15.),
                (65., 2.),
                (25., 4.),
                (2., 28.),
                (0., 50.),
                (6., 78.),
                (30., 98.),
                (72., 102.),
                (94., 83.),
            ],
        ),
    ];
    for (name, shape) in cases {
        let result = recognizer.recognize(&points(&shape));
        assert_eq!(result.label.as_deref(), Some(name), "{name}: {result:?}");
    }
}

#[test]
fn similar_calibrations_are_reported_as_ambiguous_without_a_label() {
    let standard = standard_templates();
    let mut zero = standard
        .iter()
        .find(|entry| entry.label == "O")
        .unwrap()
        .clone();
    zero.label = "0".into();
    let recognizer = Recognizer::new(&standard, &[zero.clone()]);
    let result = recognizer.recognize(&zero.points);
    assert_eq!(result.status, "ambiguous");
    assert!(result.label.is_none());
    assert_eq!(result.candidates[0].score, result.candidates[1].score);
    assert!(result.candidates[..2]
        .iter()
        .any(|candidate| candidate.label == "0"));
    assert!(result.candidates[..2]
        .iter()
        .any(|candidate| candidate.label == "O"));
}

#[test]
fn calibration_replaces_only_its_character_and_keeps_all_other_builtins() {
    let standard = standard_templates();
    let custom = GestureTemplate {
        id: "custom-C".into(),
        label: "C".into(),
        points: points(&[(0., 0.), (100., 0.), (40., 100.), (0., 0.)]),
        duration_ms: 1000,
        created_at: 0,
    };
    let recognizer = Recognizer::new(&standard, &[custom.clone()]);
    let result = recognizer.recognize(&custom.points);
    assert_eq!(result.label.as_deref(), Some("C"));
    assert_eq!(result.candidates[0].source, "custom");
    let two = standard.iter().find(|entry| entry.label == "2").unwrap();
    assert_eq!(
        recognizer.recognize(&two.points).label.as_deref(),
        Some("2")
    );
}

#[test]
fn invalid_points_and_unrelated_scribbles_are_not_forced_into_a_character() {
    let recognizer = Recognizer::new(&standard_templates(), &[]);
    for shape in [
        vec![],
        points(&[(1., 1.), (1., 1.)]),
        points(&[(f64::NAN, 0.), (100., 0.)]),
        points(&[
            (0., 0.),
            (100., 100.),
            (0., 100.),
            (100., 0.),
            (0., 0.),
            (100., 50.),
            (0., 50.),
            (50., 100.),
            (50., 0.),
        ]),
    ] {
        let result = recognizer.recognize(&shape);
        assert_eq!(result.status, "unmatched", "{result:?}");
        assert!(result.label.is_none());
    }
}

#[test]
fn direction_and_closed_loop_start_are_tolerated_without_rotating_characters() {
    let standard = standard_templates();
    let recognizer = Recognizer::new(&standard, &[]);
    for name in ["C", "2", "L", "0"] {
        let mut shape = standard
            .iter()
            .find(|entry| entry.label == name)
            .unwrap()
            .points
            .clone();
        shape.reverse();
        assert_eq!(recognizer.recognize(&shape).label.as_deref(), Some(name));
    }
    let mut zero = standard
        .iter()
        .find(|entry| entry.label == "0")
        .unwrap()
        .points
        .clone();
    zero.pop();
    zero.rotate_left(6);
    zero.push(zero[0].clone());
    assert_eq!(recognizer.recognize(&zero).label.as_deref(), Some("0"));
}
