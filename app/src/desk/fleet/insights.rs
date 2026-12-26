use super::{PAGE, Row};
use std::collections::{BTreeMap, BTreeSet};
use veyra_i18n::tr;

pub(super) const LINES: usize = 15;

pub(super) struct Insights {
    pub raw: String,
    pub active: bool,
    pub offset: usize,
    pub cards: Vec<Card>,
    pub total: usize,
    pub copied: Option<bool>,
}

pub(super) struct Card {
    pub lines: Vec<String>,
    pub heading: usize,
    pub target: Option<usize>,
    pub start: usize,
}

// Keep the approved provider text separate. Only the local view resolves S numbers.
fn references(text: &str, known: &BTreeMap<usize, usize>) -> Vec<usize> {
    let mut seen = BTreeSet::new();
    text.split(|c: char| c != '_' && !c.is_alphanumeric())
        .filter_map(|word| {
            let digits = word.strip_prefix('S')?;
            if digits.starts_with('0') || !digits.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            digits.parse::<usize>().ok()
        })
        .filter(|id| known.contains_key(id) && seen.insert(*id))
        .collect()
}

fn wrap(text: &str) -> Vec<String> {
    // Fits the smallest supported window. Preserve breaks while resizing or changing DPI.
    if let Ok(parts) = crate::native::wrap_text(text, 678.) {
        return parts.into_iter().map(str::to_owned).collect();
    }
    text.chars()
        .collect::<Vec<_>>()
        .chunks(40)
        .map(|s| s.iter().collect())
        .collect()
}

impl Insights {
    pub fn new<'a>(raw: String, report: &[Row], name: impl Fn(usize) -> &'a str) -> Self {
        let known: BTreeMap<_, _> = report.iter().enumerate().map(|(i, r)| (r.id, i)).collect();
        let mut cards = Vec::new();
        let mut total = 0;
        for paragraph in raw.lines().map(str::trim).filter(|s| !s.is_empty()) {
            let ids = references(paragraph, &known);
            let target = match ids.as_slice() {
                [id] => Some(known[id]),
                _ => None,
            };
            let title = if let Some(index) = target {
                let row = &report[index];
                format!("S{} · {}     {}", row.id, name(row.id), row.last_sample())
            } else if ids.is_empty() {
                tr!("Общий вывод").to_owned()
            } else {
                ids.iter()
                    .map(|&id| format!("S{id} · {}", name(id)))
                    .collect::<Vec<_>>()
                    .join("     ")
            };
            let mut lines = wrap(&title);
            let heading = lines.len();
            // The heading already identifies the host. Keep the provider's
            // original phrasing intact when copying the response.
            let body = target
                .and_then(|index| paragraph.strip_prefix(&format!("S{}", report[index].id)))
                .and_then(|tail| tail.strip_prefix(". ").or_else(|| tail.strip_prefix(": ")))
                .filter(|text| !text.trim().is_empty())
                .unwrap_or(paragraph);
            lines.extend(wrap(body));
            let start = total;
            total += lines.len() + 1;
            cards.push(Card {
                lines,
                heading,
                target,
                start,
            });
        }
        Self {
            raw,
            cards,
            total,
            active: true,
            offset: 0,
            copied: None,
        }
    }

    pub fn scroll(&mut self, step: i32) {
        let delta = if step.unsigned_abs() == PAGE as u32 {
            step.signum() * (LINES as i32 - 1)
        } else {
            step
        };
        self.offset = self
            .offset
            .saturating_add_signed(delta as isize)
            .min(self.total.saturating_sub(LINES));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::desk::fleet::Status;

    fn row(id: usize) -> Row {
        Row {
            id,
            status: Status::Stale,
            detail: String::new(),
            evidence: String::new(),
            facts: Default::default(),
        }
    }

    #[test]
    fn only_exact_selected_identifiers_are_resolved_locally() {
        let text = "1. Нет событий.\n2. S11, S11.\n3. S1 / S11.\nS2 AS1 S1_R S1тест S01 S110";
        let result = Insights::new(text.into(), &[row(11), row(1)], |id| {
            if id == 1 { "Web" } else { "База" }
        });
        assert_eq!(text, result.raw);
        assert_eq!(result.cards.len(), 4);
        assert_eq!(result.cards[1].target, Some(0));
        assert!(result.cards[1].lines[0].starts_with("S11 · База"));
        assert_eq!(result.cards[2].target, None);
        assert!(result.cards[2].lines[0].starts_with("S1 · Web"));
        assert_eq!(result.cards[3].lines[0], "Общий вывод");
    }

    #[test]
    fn host_prefix_only_appears_once_on_screen() {
        let text = "S1. Высокая нагрузка.\nS1: Проверьте диск.";
        let result = Insights::new(text.into(), &[row(1)], |_| "Web");
        assert_eq!(text, result.raw);
        assert_eq!(result.cards[0].lines.last().unwrap(), "Высокая нагрузка.");
        assert_eq!(result.cards[1].lines.last().unwrap(), "Проверьте диск.");
    }

    #[test]
    fn long_notes_wrap_without_losing_text_and_scroll_to_the_end() {
        let text = "ДлинноеСлово123".repeat(90);
        let mut result = Insights::new(text.clone(), &[], |_| unreachable!());
        let card = &result.cards[0];
        assert_eq!(card.lines[card.heading..].concat(), text);
        assert!(result.total > LINES);
        result.scroll(900);
        assert_eq!(result.offset + LINES, result.total);
        result.scroll(-900);
        assert_eq!(result.offset, 0);
        result.scroll(PAGE as i32);
        assert!(result.offset > 0 && result.offset < LINES);
    }
}
