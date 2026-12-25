// SPDX-License-Identifier: GPL-3.0-only

//! The order of the favourites: which place a dragged row belongs to, and what is saved then.

/// How far past the middle between two places a row has to go before it changes its place, relative to its height.
/// Without this a finger that rests exactly there would make the rows jump to and fro.
const HOLD: f32 = 0.08;

/// The place of a dragged row whose upper edge is at `top`. The first place begins at `first`, each is `row` high, and
/// the row has the place `current` until now.
pub fn slot(top: f32, first: f32, row: f32, count: usize, current: usize) -> usize {
    let at = (top - first) / row;
    if (at - current as f32).abs() <= 0.5 + HOLD {
        return current;
    }
    (at.round().max(0.0) as usize).min(count.saturating_sub(1))
}

/// Takes an entry out and puts it in at `to`. The entries in between move up or down by one.
pub fn shift<T>(list: &mut [T], from: usize, to: usize) {
    if from >= list.len() || to >= list.len() {
        return;
    }
    if from < to {
        list[from..=to].rotate_left(1);
    } else {
        list[to..=from].rotate_right(1);
    }
}

/// Every entry once, at its first place.
pub fn unique(ids: &[String]) -> Vec<String> {
    let mut seen: Vec<String> = Vec::with_capacity(ids.len());
    for id in ids {
        if !seen.contains(id) {
            seen.push(id.clone());
        }
    }
    seen
}

/// Puts those of `saved` that are on screen into the order of `shown`. The others, for example because they are not
/// installed at the moment, keep their places. Nothing is added and nothing gets lost.
pub fn merge(saved: &[String], shown: &[String]) -> Vec<String> {
    let mut merged = unique(saved);
    let mut order = unique(shown);
    order.retain(|id| merged.contains(id));
    let mut next = order.iter();
    for id in &mut merged {
        if order.contains(id)
            && let Some(other) = next.next()
        {
            id.clone_from(other);
        }
    }
    merged
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(names: &str) -> Vec<String> {
        names.split_whitespace().map(String::from).collect()
    }

    fn shifted(from: usize, to: usize) -> String {
        let mut list: Vec<char> = "abcd".chars().collect();
        shift(&mut list, from, to);
        list.into_iter().collect()
    }

    #[test]
    fn an_entry_moves_to_any_place() {
        assert_eq!(shifted(2, 0), "cabd");
        assert_eq!(shifted(1, 3), "acdb");
        assert_eq!(shifted(0, 3), "bcda");
        assert_eq!(shifted(3, 0), "dabc");
        assert_eq!(shifted(1, 1), "abcd");
        // The list became shorter in the meantime.
        assert_eq!(shifted(4, 0), "abcd");
        assert_eq!(shifted(0, 4), "abcd");
    }

    #[test]
    fn a_row_takes_the_place_it_covers_most() {
        let at = |top, current| slot(top, 100.0, 50.0, 4, current);
        assert_eq!(at(100.0, 0), 0);
        assert_eq!(at(120.0, 0), 0);
        assert_eq!(at(131.0, 0), 1);
        assert_eq!(at(210.0, 0), 2);
        // Beyond both ends.
        assert_eq!(at(-400.0, 2), 0);
        assert_eq!(at(900.0, 1), 3);
        assert_eq!(slot(900.0, 100.0, 50.0, 0, 5), 0);
    }

    #[test]
    fn a_resting_finger_between_two_places_changes_nothing() {
        for current in [0, 1] {
            for top in [123.0, 125.0, 127.0] {
                assert_eq!(slot(top, 100.0, 50.0, 4, current), current);
            }
        }
    }

    #[test]
    fn what_is_not_installed_keeps_its_place() {
        let saved = ids("a gone b c");
        assert_eq!(merge(&saved, &ids("c a b")), ids("c gone a b"));
        assert_eq!(merge(&saved, &ids("b c a")), ids("b gone c a"));
        assert_eq!(merge(&saved, &ids("a b c")), saved);
        assert_eq!(merge(&saved, &[]), saved);
    }

    #[test]
    fn duplicates_are_saved_once() {
        assert_eq!(merge(&ids("a b a c b"), &ids("c b a")), ids("c b a"));
        assert_eq!(merge(&ids("a b"), &ids("b b a")), ids("b a"));
        assert_eq!(unique(&ids("a b a c b")), ids("a b c"));
    }

    #[test]
    fn what_is_not_saved_is_not_added() {
        assert_eq!(merge(&ids("a b"), &ids("b x a")), ids("b a"));
    }
}
