//! Bounded, order-sensitive take matching. Similarity is textual, not semantic.
use super::{Group, Result, Take, err};
use std::collections::HashMap;

pub(super) const DEFAULT_SIMILARITY: f64 = 80.;
const MAX_WORDS: usize = 100;
const WORK_BUDGET: usize = 25_000_000;

struct Text {
    words: Vec<String>,
    sorted: Vec<String>,
    protected: Vec<String>,
}
impl Text {
    fn new(text: &str) -> Result<Self> {
        if text.len() > 409_600 {
            return Err(err("Take text is too large"));
        }
        let words: Vec<_> =
            text.split(|c: char| !c.is_alphanumeric()).filter(|s| !s.is_empty()).take(MAX_WORDS + 1).map(|s| s.to_lowercase().replace('ё', "е")).collect();
        if words.len() > MAX_WORDS {
            return Err(err("Take contains too many words; select shorter clips"));
        }
        let mut sorted = words.clone();
        sorted.sort();
        // A single negation, amount or direction can reverse the meaning
        // of a long sentence even at a very high word similarity score.
        let protected = words
            .iter()
            .filter(|w| {
                w.chars().any(char::is_numeric)
                    || matches!(
                        w.as_str(),
                        "не" | "ни"
                            | "нет"
                            | "без"
                            | "нельзя"
                            | "никогда"
                            | "никто"
                            | "ничего"
                            | "плюс"
                            | "минус"
                            | "больше"
                            | "меньше"
                            | "до"
                            | "после"
                            | "no"
                            | "not"
                            | "t"
                            | "never"
                            | "none"
                            | "without"
                            | "cannot"
                            | "neither"
                            | "nor"
                            | "plus"
                            | "minus"
                            | "more"
                            | "less"
                            | "before"
                            | "after"
                    )
            })
            .cloned()
            .collect();
        Ok(Self { words, sorted, protected })
    }
    fn eligible(&self) -> bool {
        self.words.len() >= 3 && self.sorted.first() != self.sorted.last()
    }
    fn counts(&self) -> impl Iterator<Item = (&str, usize)> {
        self.sorted.chunk_by(|a, b| a == b).filter_map(|run| run.first().map(|word| (word.as_str(), run.len())))
    }
}
fn spend(budget: &mut usize, amount: usize) -> Result<()> {
    *budget = budget.checked_sub(amount).ok_or_else(|| err("Too many take comparisons; analyze a smaller selection"))?;
    Ok(())
}
fn similarity(a: &Text, b: &Text, minimum: f64, budget: &mut usize) -> Result<Option<f64>> {
    let n = a.words.len();
    let m = b.words.len();
    if !a.eligible() || !b.eligible() || a.protected != b.protected {
        return Ok(None);
    }
    let longest = n.max(m);
    spend(budget, longest)?;
    let percent = |distance: usize| 100. * (longest - distance) as f64 / longest as f64;
    if percent(n.abs_diff(m)) < minimum {
        return Ok(None);
    }
    if a.words == b.words {
        return Ok(Some(100.));
    }
    // A multiset overlap is an inexpensive upper bound before ordered edit distance.
    let (mut i, mut j, mut shared) = (0, 0, 0);
    while let (Some(x), Some(y)) = (a.sorted.get(i), b.sorted.get(j)) {
        match x.cmp(y) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                shared += 1;
                i += 1;
                j += 1;
            }
        }
    }
    if 100. * shared as f64 / (longest as f64) < minimum {
        return Ok(None);
    }
    spend(budget, n * m)?;
    // Text::new bounds both lengths to 100; all row indices below are 0..=100.
    let mut previous = [0usize; MAX_WORDS + 1];
    let mut current = previous;
    for (i, v) in previous.iter_mut().enumerate().take(m + 1) {
        *v = i;
    }
    for (i, x) in a.words.iter().enumerate() {
        current[0] = i + 1;
        for (j, y) in b.words.iter().enumerate() {
            current[j + 1] = (previous[j] + usize::from(x != y)).min(previous[j + 1] + 1).min(current[j] + 1);
        }
        std::mem::swap(&mut previous, &mut current);
    }
    let score = percent(previous[m]);
    Ok((score >= minimum).then_some(score))
}

pub(super) fn group(takes: &[Take], speakers: &[Option<u32>], minimum: f64) -> Result<Vec<Group>> {
    if !minimum.is_finite() || !(50.0..=100.0).contains(&minimum) || takes.len() > 2000 || (!speakers.is_empty() && speakers.len() != takes.len()) {
        return Err(err("Invalid similarity threshold or too many takes"));
    }
    if takes.iter().try_fold(0usize, |sum, t| sum.checked_add(t.text.len())).is_none_or(|n| n > 5 * 1024 * 1024) {
        return Err(err("Too much transcript text; select shorter clips"));
    }
    let texts = takes.iter().map(|t| Text::new(&t.text)).collect::<Result<Vec<_>>>()?;
    let mut groups: Vec<(Vec<usize>, f64)> = Vec::new();
    let mut budget = WORK_BUDGET;
    // Index each group's first member once. A candidate needs at least
    // minimum% word overlap with it before trying ordered edit distances.
    let mut index_by_word: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
    let mut overlap = vec![0usize; takes.len()];
    for (index, take) in takes.iter().enumerate() {
        let text = texts.get(index).ok_or_else(|| err("Missing take text"))?;
        if !text.eligible() {
            continue;
        }
        overlap.fill(0);
        for (word, count) in text.counts() {
            if let Some(postings) = index_by_word.get(word) {
                spend(&mut budget, postings.len())?;
                for &(group, n) in postings {
                    // There is at most one group per candidate.
                    overlap[group] += n.min(count);
                }
            }
        }
        let mut found = false;
        for ((members, score), shared) in groups.iter_mut().zip(&overlap) {
            if 100. * (*shared as f64) < minimum * text.words.len() as f64 {
                continue;
            }
            let mut minimum_score = *score;
            let mut matches = true;
            // Every pair must pass, so lowering the threshold cannot create similarity chains.
            for &member in members.iter() {
                let other = takes.get(member).ok_or_else(|| err("Missing take"))?;
                if speakers.get(index) != speakers.get(member) || take.start < other.end && take.end > other.start {
                    matches = false;
                    break;
                }
                let Some(value) = similarity(text, texts.get(member).ok_or_else(|| err("Missing take text"))?, minimum, &mut budget)? else {
                    matches = false;
                    break;
                };
                minimum_score = minimum_score.min(value);
            }
            if matches {
                members.push(index);
                *score = minimum_score;
                found = true;
                break;
            }
        }
        if !found {
            for (word, count) in text.counts() {
                index_by_word.entry(word).or_default().push((groups.len(), count));
            }
            groups.push((vec![index], 100.));
        }
    }
    groups
        .into_iter()
        .filter(|(members, _)| members.len() > 1)
        .map(|(members, score)| {
            let takes = members.into_iter().map(|i| takes.get(i).cloned().ok_or_else(|| err("Missing take"))).collect::<Result<_>>()?;
            Ok(Group { takes, resolved: false, similarity_percent: score })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn score(a: &str, b: &str, threshold: f64) -> Option<f64> {
        let mut budget = WORK_BUDGET;
        similarity(&Text::new(a).unwrap(), &Text::new(b).unwrap(), threshold, &mut budget).unwrap()
    }
    #[test]
    fn punctuation_case_and_yo_are_not_differences() {
        assert_eq!(score("Ещё: один, ДУБЛЬ!", "еще один дубль", 100.), Some(100.));
        assert_eq!(score("Hello—my friend!", "hello, my friend?", 100.), Some(100.));
        assert_eq!(score("Don't change THIS!", "Don’t change this.", 100.), Some(100.));
    }
    #[test]
    fn insertions_deletions_and_substitutions_obey_percentage() {
        let a = "сегодня мы покажем новый редактор";
        assert_eq!(score(a, "сегодня мы покажем крутой редактор", 80.), Some(80.));
        assert!(score(a, "сегодня мы покажем крутой редактор", 81.).is_none());
        assert!(score(a, "сегодня мы вам покажем новый редактор", 83.).is_some());
        assert!(score(a, "сегодня мы покажем редактор", 80.).is_some());
        assert!(score(a, "другие слова никак не совпадают", 50.).is_none());
        assert!(score("один два три", "три два один", 50.).is_none());
        assert!(score("да да", "да да", 50.).is_none());
    }
    #[test]
    fn all_group_members_match_not_just_the_representative() {
        use filmcraft_time::Tick;
        let takes = ["one two three four five", "new two three four five", "one two three four different"]
            .into_iter()
            .enumerate()
            .map(|(i, text)| Take { text: text.into(), start: Tick(i as i64 * 10), end: Tick(i as i64 * 10 + 5) })
            .collect::<Vec<_>>();
        let groups = group(&takes, &[], 80.).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].takes.len(), 2);
        assert_eq!(groups[0].similarity_percent, 80.);
    }
    #[test]
    fn changed_negations_numbers_and_single_word_chants_are_not_takes() {
        for (a, b) in [
            ("мы сегодня не покупаем этот редактор", "мы сегодня покупаем этот редактор"),
            ("новая версия стоит 100 рублей", "новая версия стоит 200 рублей"),
            ("we will visit this city soon", "we will never visit this city soon"),
            ("да да да да", "да да да да"),
        ] {
            assert!(score(a, b, 50.).is_none());
        }
    }

    #[test]
    fn identical_words_from_different_speakers_are_separate() {
        use filmcraft_time::Tick;
        let takes = (0..3).map(|i| Take { text: "всем привет друзья".into(), start: Tick(i * 10), end: Tick(i * 10 + 5) }).collect::<Vec<_>>();
        let groups = group(&takes, &[Some(1), Some(2), Some(1)], 100.).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].takes.len(), 2);
        assert_eq!(groups[0].takes[1].start, Tick(20));
    }

    #[test]
    fn unrelated_long_takes_fit_the_comparison_budget() {
        use filmcraft_time::Tick;
        let mut takes = (0..1800)
            .map(|i| Take { text: (0..20).map(|j| format!("word{i}x{j}")).collect::<Vec<_>>().join(" "), start: Tick(i * 10), end: Tick(i * 10 + 5) })
            .collect::<Vec<_>>();
        takes[1799].text = takes[0].text.clone();
        let groups = group(&takes, &[], 80.).unwrap();
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[0].takes.len(), 2);
    }
    #[test]
    fn hostile_input_and_exhausted_budget_return_errors() {
        for n in [f64::NAN, f64::INFINITY, -1., 0., 49., 101.] {
            assert!(group(&[], &[], n).is_err());
        }
        assert!(Text::new(&"word ".repeat(101)).is_err());
        assert!(similarity(&Text::new("one two three").unwrap(), &Text::new("one two four").unwrap(), 50., &mut 0).is_err());
    }
}
