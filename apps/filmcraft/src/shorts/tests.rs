use super::*;
#[test]
#[ignore = "Requires the user's configured OpenAI key and makes one paid text request"]
fn live_structured_analysis() {
    let words = "Знаете почему звук часто важнее картинки? Зритель простит темный кадр но закроет видео если не разберет речь. Сначала проверьте микрофон и уберите длинные паузы. Затем выровняйте громкость и только после этого добавляйте музыку. Это простой способ сделать монтаж понятнее без дорогой камеры.";
    let tr = Transcript {
        language: "ru".into(),
        words: words
            .split_whitespace()
            .enumerate()
            .map(|(i, w)| {
                filmcraft_project::transcript::Word::new(
                    w,
                    filmcraft_time::Tick(i as i64 * filmcraft_time::TICKS_PER_SECOND / 2),
                    filmcraft_time::Tick((i as i64 + 1) * filmcraft_time::TICKS_PER_SECOND / 2),
                )
            })
            .collect(),
        ..Default::default()
    };
    let result = OpenAi.analyze(&tr, 30, &AtomicBool::new(false)).unwrap();
    filmcraft_engine::shorts::validate(&result, tr.words.last().unwrap().end.to_units_floor(1000), 30).unwrap();
    assert!(result.iter().all(|p| p.end_ms - p.start_ms >= 10_000));
    eprintln!("Validated {} complete suggestions from the live OpenAI API", result.len());
    for p in result {
        eprintln!("{}–{} ms, score {}: {}", p.start_ms, p.end_ms, p.score, p.title);
    }
}

fn sample() -> Vec<Cue> {
    [
        (0, 3400, "Что получится?", 5, 28),
        (3500, 7900, "Давайте проверим.", 9, 40),
        (8000, 12100, "Другая история.", 5, 40),
        (12100, 17500, "И её продолжение.", 6, 40),
        (1090000, 1092200, "", 97, 3),
        (1092200, 1095300, "Ого, работает!", 48, 98),
        (1095300, 1097100, "", 79, 10),
    ]
    .into_iter()
    .map(|(start_ms, end_ms, text, motion, volume)| Cue { start_ms, end_ms, text: text.into(), motion, volume })
    .collect()
}

fn fragment(parts: Value, score: u8) -> Value {
    json!({"title":format!("Проверка {score}"),"score":score,"reason":"Вопрос, результат и реакция.","parts":parts})
}

#[test]
fn distant_event_and_reaction_use_only_runtime_not_bounding_span() {
    let source = sample();
    let input = Selection::new(&source, 30, 3, 600_000).unwrap();
    let valid = json!([{"first":0, "last":1},{"first":4,"last":5}]);
    let other = json!([{"first":2,"last":3}]);
    let result = input.read(&json!({"fragments":[fragment(valid.clone(), 69),fragment(other, 72),fragment(valid, 81)]})).unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(result[0].score, 81);
    assert_eq!((result[0].start_ms, result[0].end_ms), (0, 1097100));
    assert_eq!(result[0].parts.len(), 2);
    assert_eq!(result[0].parts[0].end_ms, 7900);
    assert_eq!(result[0].parts[1].start_ms, 1090000);
    let reordered = input.read(&json!({"fragments":[fragment(json!([{"first":4,"last":4},{"first":0,"last":1},{"first":5,"last":5}]),77)]})).unwrap();
    assert_eq!(reordered[0].parts[0].start_ms, 1090000);
    assert_eq!(reordered[0].start_ms, 0);
    assert_eq!(reordered[0].end_ms, 1097100);
}

#[test]
fn hostile_cues_and_invalid_limits_fail_before_network() {
    let source = sample();
    let stop = AtomicBool::new(true);
    assert!(OpenAi.plan("openai", "", &source, 30, 1, &stop).is_err());
    for (duration, count) in [(0, 1), (u32::MAX, 1), (30, 0), (90, 13)] {
        assert!(Selection::new(&source, duration, count, 600_000).is_err());
    }
    assert!(Selection::new(&[], 30, 1, 600_000).is_err());
    assert!(Selection::new(&vec![source[0].clone(); 8001], 30, 1, 600_000).is_err());
    for i in 0..6 {
        let mut bad = sample();
        match i {
            0 => bad[1].start_ms = i64::MIN,
            1 => bad[1].end_ms = i64::MAX,
            2 => bad[1].start_ms = 3399,
            3 => bad[1].motion = 101,
            4 => bad[1].volume = 255,
            _ => bad[1].text = "a".repeat(4097),
        }
        assert!(Selection::new(&bad, 30, 1, 600_000).is_err());
    }
}

#[test]
fn unknown_ids_overlap_and_unreviewed_gaps_are_rejected() {
    let source = sample();
    let input = Selection::new(&source, 30, 2, 600_000).unwrap();
    for bad in [
        json!([]),
        json!([{"first":-1,"last":1}]),
        json!([{"first":0,"last":u64::MAX}]),
        json!([{"first":1,"last":0}]),
        json!([{"first":0,"last":5}]),
        json!([{"first":0,"last":1},{"first":1,"last":2}]),
        json!([{"first":0.5,"last":1}]),
        json!([{"first":0,"last":1,"startMs":0}]),
        json!(vec![json!({"first":0,"last":1}); 7]),
    ] {
        assert!(input.read(&json!({"fragments":[fragment(bad,70)]})).is_err());
    }
    let valid = fragment(json!([{"first":0,"last":1}]), 80);
    for (key, value) in [("score", json!(101)), ("title", json!("")), ("reason", json!("a".repeat(2001))), ("reason", json!("bad\u{0}"))] {
        let mut invalid = valid.clone();
        invalid[key] = value;
        assert!(input.read(&json!({"fragments":[invalid.clone()]})).is_err());
        assert_eq!(input.read(&json!({"fragments":[invalid,valid.clone()]})).unwrap().len(), 1);
    }
    assert!(input.read(&json!({"fragments":vec![valid;3]})).is_err());
}

#[test]
fn oversized_input_keeps_real_ids_and_context_at_both_ends() {
    let source = (0..8000).map(|id| Cue { start_ms: id * 500, end_ms: id * 500 + 500, text: "пример фразы".into(), motion: 5, volume: 8 }).collect::<Vec<_>>();
    let input = Selection::new(&source, 90, 3, 20000).unwrap();
    let rows: Vec<Value> = serde_json::from_str(&input.rows).unwrap();
    assert!(input.rows.len() <= 20000);
    assert_eq!(rows.first().unwrap()[0], 0);
    assert_eq!(rows.last().unwrap()[0], 7999);
    assert!(rows.len() < source.len());
    let jump = rows.windows(2).find(|p| p[1][0].as_u64().unwrap() > p[0][0].as_u64().unwrap() + 1).unwrap();
    let gap = fragment(json!([{"first":jump[0][0],"last":jump[1][0]}]), 67);
    assert!(input.read(&json!({"fragments":[gap]})).is_err());
    let last = fragment(json!([{"first":7980,"last":7999}]), 70);
    assert_eq!(input.read(&json!({"fragments":[last]})).unwrap()[0].end_ms, 4000000);
}

#[test]
fn automatic_reaction_never_adds_speech_repeat_or_overtime() {
    let source = sample();
    let input = Selection::new(&source, 30, 2, 600_000).unwrap();
    let before_speech = fragment(json!([{"first":0, "last":1},{"first":4,"last":4}]), 75);
    let already_used = fragment(json!([{"first":6,"last":6},{"first":0,"last":1},{"first":4,"last":5}]), 81);
    assert_eq!(input.proposal(&before_speech).unwrap().end_ms, 1092200);
    assert_eq!(input.proposal(&already_used).unwrap().parts[2].end_ms, 1095300);

    let mut longer = sample();
    longer[1].end_ms = 24_500;
    longer[2].start_ms = 25_000;
    longer[2].end_ms = 26_000;
    longer[3].start_ms = 26_000;
    longer[3].end_ms = 27_000;
    let bounded = Selection::new(&longer, 30, 2, 600_000).unwrap();
    let plan = fragment(json!([{"first":0,"last":1},{"first":4,"last":5}]), 72);
    assert_eq!(bounded.proposal(&plan).unwrap().end_ms, 1095300);
    let too_long = fragment(json!([{"first":0,"last":1},{"first":4,"last":6}]), 72);
    assert!(bounded.proposal(&too_long).is_none());
}

#[test]
fn unseen_intermediate_rows_in_short_ranges_cannot_be_chosen() {
    let source = sample();
    let mut input = Selection::new(&source, 30, 1, 600_000).unwrap();
    let continuous = fragment(json!([{"first":0,"last":3}]), 76);
    assert!(input.proposal(&continuous).is_some());
    input.included[1] = false;
    assert!(input.proposal(&continuous).is_none());
    let disjoint = fragment(json!([{"first":0,"last":0},{"first":2,"last":3}]), 76);
    assert!(input.proposal(&disjoint).is_some());
}
