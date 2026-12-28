//! Turn speech, visual changes and the actual mix into a common, bounded cue
//! sheet. Only the cue sheet crosses the optional model boundary.
use super::*;
use filmcraft_project::transcript::Word;

fn ends(text: &str) -> bool {
    text.trim_end_matches(['"', '»', ')', '”', '’', ' ']).ends_with(['.', '!', '?', '…'])
}

pub fn transcript_cues(tr: &Transcript) -> Result<Vec<Cue>> {
    if tr.words.len() > 100_000 {
        return Err(err("Too many words. Select a shorter range."));
    }
    let mut cues: Vec<Cue> = Vec::new();
    let mut total = 0usize;
    for w in &tr.words {
        let start_ms = w.start.to_units_floor(1000);
        let end_ms = w.end.to_units_floor(1000);
        let text = w.text.trim();
        total = total.saturating_add(text.len());
        if total > 1_200_000 || text.len() > 1024 {
            return Err(err("Transcript too long. Select a shorter range."));
        }
        if start_ms < 0 || end_ms <= start_ms || text.is_empty() {
            continue;
        }
        if let Some(last) = cues.last_mut() {
            if start_ms < last.start_ms {
                return Err(err("Invalid word order"));
            }
            if start_ms < last.end_ms || (start_ms - last.end_ms < 650 && end_ms - last.start_ms <= 6400 && !ends(&last.text) && last.text.len() < 600) {
                if last.text.len() > 3900 {
                    return Err(err("Overlapping speech is too long"));
                }
                last.text.push(' ');
                last.text.push_str(text);
                last.end_ms = last.end_ms.max(end_ms);
                continue;
            }
        }
        if cues.len() >= 8000 {
            return Err(err("More than 8000 phrases. Select a shorter range."));
        }
        cues.push(Cue { start_ms, end_ms, text: text.into(), motion: 0, volume: 0 });
    }
    Ok(cues)
}

pub(super) fn clean(mut tr: Transcript, region: &Part) -> Result<Transcript> {
    if tr.words.len() > 100_000 {
        return Err(err("Too many words"));
    }
    let (a, b) = (Tick::from_units(region.start_ms, 1000), Tick::from_units(region.end_ms, 1000));
    tr.words.retain(|w| w.start >= a && w.end <= b && w.end > w.start && !w.text.trim().is_empty());
    tr.words.sort_by_key(|w| (w.start, std::cmp::Reverse(w.end)));
    // Two speakers or overlapping SRT cues share a single caption lane.
    // Keep the longer word on identical starts and trim only their overlap.
    let mut previous: Option<&mut Word> = None;
    tr.words.dedup_by_key(|w| w.start);
    for w in &mut tr.words {
        if let Some(p) = previous {
            p.end = p.end.min(w.start);
        }
        previous = Some(w);
    }
    Ok(tr)
}

/// SubRip has cue-level timing. Distribute by letter count, preserving the
/// two real endpoints. Never replace true word timestamps with estimates.
pub(super) fn phrase(tr: &mut Transcript, text: &str, start: Tick, end: Tick) -> Result<()> {
    if start < Tick::ZERO || end <= start {
        return Ok(());
    }
    if text.len() > 16_384 || tr.words.len() >= 100_000 {
        return Err(err("Caption file too large"));
    }
    let tokens = || text.split_whitespace();
    let total = tokens().map(|w| w.chars().count()).sum::<usize>() as i64;
    if total == 0 {
        return Ok(());
    }
    let mut n = 0;
    for w in tokens() {
        let a = start + (end - start).mul_ratio(n, total);
        n += w.chars().count() as i64;
        tr.words.push(Word::new(w, a, start + (end - start).mul_ratio(n, total)));
    }
    Ok(())
}

pub(super) fn sheet(tr: &Transcript, region: &Part, motion: &[(i64, u8)], volume: &[f32]) -> Result<Vec<Cue>> {
    let speech = transcript_cues(tr)?;
    let mut out = Vec::new();
    let mut last = region.start_ms;
    for line in speech.into_iter().map(Some).chain(std::iter::once(None)) {
        let next = line.as_ref().map_or(region.end_ms, |c| c.start_ms);
        if next - last >= 900 || (out.is_empty() && line.is_none()) {
            while last < next {
                let end = if next - last < 4100 { next } else { last + 3000 };
                out.push(Cue { start_ms: last, end_ms: end, text: String::new(), motion: 0, volume: 0 });
                last = end;
            }
        }
        if let Some(line) = line {
            last = line.end_ms;
            out.push(line);
        }
        if out.len() > 8000 {
            return Err(err("More than 8000 cues. Select a shorter range."));
        }
    }
    let peak = volume.iter().copied().fold(0.005f32, f32::max);
    for c in &mut out {
        let start = ((c.start_ms - region.start_ms).max(0) / 250) as usize;
        let end = ((c.end_ms - region.start_ms).max(0) as usize).div_ceil(250).min(volume.len());
        let rms = volume.get(start..end).unwrap_or_default().iter().copied().fold(0f32, f32::max);
        c.volume = (100. * (rms / peak).sqrt()).round().clamp(0., 100.) as u8;
        let i = motion.partition_point(|(ms, _)| *ms < c.start_ms);
        c.motion = motion.iter().skip(i).take_while(|(ms, _)| *ms < c.end_ms).map(|p| p.1).max().unwrap_or(0);
    }
    Ok(out)
}

fn question(c: &Cue) -> bool {
    let text = c.text.to_lowercase();
    text.contains('?') || ["как ", "зачем ", "почему ", "что если ", "how ", "what if ", "why "].iter().any(|w| text.starts_with(w))
}
fn payoff(c: &Cue) -> bool {
    let s = c.text.to_lowercase();
    s.contains('!')
        || ["итоге", "оказал", "получил", "сработал", "результат", "наконец", "получилось", "победа", "finally", "turns out", "won", "worked"]
            .iter()
            .any(|t| s.contains(t))
}
fn headline(text: &str) -> String {
    let mut s = String::new();
    for word in text.split_whitespace().take(11) {
        if s.len().saturating_add(word.len()) > 190 {
            break;
        }
        if !s.is_empty() {
            s.push(' ');
        }
        s.push_str(word);
    }
    s
}
fn duration(p: &Proposal) -> i64 {
    p.parts.iter().map(|r| r.end_ms - r.start_ms).sum()
}
fn overlaps(p: &Proposal, q: &Proposal) -> bool {
    let mut shared = 0;
    for a in &p.parts {
        for b in &q.parts {
            shared += (a.end_ms.min(b.end_ms) - a.start_ms.max(b.start_ms)).max(0);
        }
    }
    shared * 100 >= duration(p).min(duration(q)) * 32
}
pub(super) fn rank(mut candidates: Vec<Proposal>, limit: u32) -> Vec<Proposal> {
    candidates.sort_by_key(|p| std::cmp::Reverse(p.score));
    let mut ranked = Vec::new();
    for p in candidates {
        if ranked.iter().any(|q: &Proposal| overlaps(&p, q) || (p.title == q.title && p.title.len() > 15)) {
            continue;
        }
        ranked.push(p);
        if ranked.len() >= limit as usize {
            break;
        }
    }
    ranked
}

/// Offline editorial heuristic. Prefer a question and its response, a clear
/// beat and a complete ending. Excise long inactive gaps, but keep a visual
/// payoff and its reaction. No guesses about what a particular image depicts.
pub(super) fn local(cues: &[Cue], max: u32, limit: u32, ru: bool) -> Result<Vec<Proposal>> {
    let budget = i64::from(max) * 1000;
    let mut candidates = Vec::new();
    let speech = cues.iter().any(|c| !c.text.is_empty());
    let total = cues.last().map_or(0, |c| c.end_ms) - cues.first().map_or(0, |c| c.start_ms);
    let content = cues.iter().filter(|c| !speech || !c.text.is_empty() || c.motion >= 23 || c.volume >= 40).map(|c| c.end_ms - c.start_ms).sum::<i64>();
    let minimum = (budget / 4).min(total * 2 / 3).min(content * 2 / 3).max(1);
    let questions: Vec<_> = cues.iter().map(question).collect();
    let payoffs: Vec<_> = cues.iter().map(payoff).collect();
    for (i, first) in cues.iter().enumerate() {
        if first.text.is_empty() && speech && first.motion < 28 && first.volume < 65 {
            continue;
        }
        let mut parts: Vec<Part> = Vec::new();
        let mut used = 0;
        let mut best = None;
        let (mut movement, mut sound, mut words) = (0, 0, 0usize);
        let (mut resolved, mut hook) = (false, questions[i]);
        for (j, c) in cues.iter().enumerate().skip(i).take(100) {
            if c.start_ms - first.start_ms > budget * 3 {
                break;
            }
            if j > i && c.text.is_empty() && c.motion < 23 && c.volume < 40 && speech {
                continue;
            }
            if j > i && !c.text.is_empty() && (payoffs[j] || (!questions[j] && ends(&c.text))) {
                resolved = true;
            }
            if words == 0 && questions[j] {
                hook = true;
            }
            let last = parts.last_mut().filter(|r| c.start_ms - r.end_ms <= 1000);
            let extra = c.end_ms - last.as_ref().map_or(c.start_ms, |r| r.end_ms);
            if used + extra > budget {
                break;
            }
            if let Some(last) = last {
                last.end_ms = c.end_ms;
            } else if parts.len() < 6 {
                parts.push(Part { start_ms: c.start_ms, end_ms: c.end_ms, camera_rect: None });
            } else {
                break;
            }
            used += extra;
            movement = movement.max(c.motion);
            sound = sound.max(c.volume);
            words += c.text.split_whitespace().count();
            if used < minimum && (j + 1 < cues.len() || content >= minimum * 2) {
                continue;
            }
            let finished = ends(&c.text) && !questions[j];
            let mut score = 19
                + movement / 6
                + sound / 9
                + u8::from(hook) * 10
                + u8::from(resolved) * 9
                + u8::from(finished) * 8
                + u8::from(payoffs[j]) * 12
                + u8::from(c.text.is_empty() && c.motion >= 35) * 10
                + u8::from(words >= 10) * 4;
            if hook && !resolved {
                score = score.saturating_sub(18);
            }
            if !finished && !c.text.is_empty() {
                score = score.saturating_sub(7);
            }
            if i > 0 && !ends(&cues[i - 1].text) && first.start_ms - cues[i - 1].end_ms < 350 && !hook {
                score = score.saturating_sub(7);
            }
            let shape = (used * 10 / budget).min(10);
            score = score.saturating_add((7 - (shape - 6).abs()).max(0) as u8);
            if best.as_ref().is_none_or(|(s, _, _, _, _)| score > *s) {
                best = Some((score, parts.clone(), j, movement, sound));
            }
        }
        if let Some((score, parts, j, movement, sound)) = best {
            let last = &cues[j];
            let label = cues[i..=j].iter().find(|c| !c.text.is_empty()).map(|c| headline(&c.text)).unwrap_or_default();
            let title = if label.is_empty() {
                format!("{} · {} s", if ru { "Событие в кадре" } else { "Visual event" }, first.start_ms / 1000)
            } else {
                label
            };
            let kind = match (ru, hook, last.text.is_empty(), payoffs[j]) {
                (true, _, true, _) => "Действие в кадре без реплики",
                (false, _, true, _) => "Visual beat without speech",
                (true, true, _, _) => "Вопрос и продолжение",
                (false, true, _, _) => "Question and follow-up",
                (true, _, _, true) => "Акцент на финальной реплике",
                (false, _, _, true) => "Emphatic ending",
                (true, _, _, _) => "Фрагмент по речи и паузам",
                _ => "Speech and pause boundaries",
            };
            let reason = if ru {
                format!("{kind} · смена кадра {movement}/100 · звук {sound}/100")
            } else {
                format!("{kind} · frame change {movement}/100 · audio {sound}/100")
            };
            candidates.push(Proposal { start_ms: first.start_ms, end_ms: last.end_ms, title, score: score.min(96), reason, parts });
        }
    }
    if candidates.is_empty() {
        return Err(err("No complete segment fits. Increase the duration or check the source."));
    }
    Ok(rank(candidates, limit))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn local_plan_skips_empty_gaps_keeps_silent_reveal_and_deduplicates() {
        let cue = |start_ms, text: &str, motion| Cue { start_ms, end_ms: start_ms + 3000, text: text.into(), motion, volume: 0 };
        let sheet = [cue(0, "Что если попробовать?", 5), cue(3000, "", 0), cue(6000, "", 0), cue(9000, "", 88), cue(12000, "Сработало!", 0)];
        let proposals = local(&sheet, 30, 12, true).unwrap();
        assert_eq!(proposals.len(), 1);
        assert_eq!(proposals[0].parts.len(), 2);
        assert_eq!(proposals[0].parts[1].start_ms, 9000);
        assert_eq!(proposals[0].end_ms, 15000);
        assert_eq!(rank(vec![proposals[0].clone(), proposals[0].clone()], 2).len(), 1);
    }
    #[test]
    fn simultaneous_words_have_monotone_ranges() {
        let tr = Transcript {
            words: vec![Word::new("One", Tick(3), Tick(13)), Word::new("Two", Tick(4), Tick(9)), Word::new("Noise", Tick(4), Tick(8))],
            ..Default::default()
        };
        let tr = clean(tr, &Part { start_ms: 0, end_ms: 1000, camera_rect: None }).unwrap();
        assert_eq!(tr.words.len(), 2);
        assert_eq!(tr.words[0].end, tr.words[1].start);
    }
}
