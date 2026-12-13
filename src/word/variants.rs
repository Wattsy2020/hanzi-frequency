//! Whole-word normalization after segmentation. Keep ambiguous characters in context.
use std::collections::HashMap;

use zhconv::tables::{ZH_HANS_TABLE, ZH_HANT_TABLE, expand_table};
use zhconv::{Variant, zhconv};

use super::rules::eligible;
use crate::count::Frequencies;

fn exceptions() -> impl Iterator<Item = (&'static str, &'static str)> {
    include_str!("exceptions.tsv").lines().skip(1).map(|line| {
        line.split_once('\t')
            .expect("each exception must specify a spelling and a canonical form")
    })
}

fn phrase_pairs() -> impl Iterator<Item = (String, String)> {
    // OpenCC has many more disambiguating phrases in the simplified-to-traditional
    // direction. Reverse those pairs, without reversing individual characters.
    let reverse = expand_table(ZH_HANT_TABLE).map(|(simple, trad)| (trad, simple));
    expand_table(ZH_HANS_TABLE)
        .chain(reverse)
        .filter(|(a, b)| a.chars().nth(1).is_some() && b.chars().nth(1).is_some())
        .flat_map(|(trad, simple)| {
            // Match the partially converted spelling that the prose pass can emit,
            // e.g. 屬於 becomes 属於. A dictionary key can itself be mixed.
            let canonical = zhconv(&simple, Variant::ZhCN);
            let mixed = zhconv(&trad, Variant::ZhCN);
            [(trad, canonical.clone()), (mixed, canonical)]
        })
}

fn unique_mappings(pairs: impl Iterator<Item = (String, String)>) -> HashMap<String, String> {
    let mut choices = HashMap::new();
    for (variant, canonical) in pairs {
        if !eligible(&variant) || !eligible(&canonical) {
            continue;
        }
        // None permanently protects canonical forms and conflicting spellings.
        // This also prevents chains, so merge order cannot affect the result.
        choices.insert(canonical.clone(), None);
        choices
            .entry(variant)
            .and_modify(|target| {
                if target.as_ref() != Some(&canonical) {
                    *target = None;
                }
            })
            .or_insert(Some(canonical));
    }
    choices
        .into_iter()
        .filter_map(|(source, target)| Some((source, target?)))
        .collect()
}

pub(super) fn merge(words: &mut Frequencies<String>) {
    let mut automatic = unique_mappings(phrase_pairs());
    for (variant, canonical) in exceptions() {
        automatic.remove(variant);
        automatic.remove(canonical);
    }
    for (variant, canonical) in automatic {
        if words.contains(&canonical) {
            words.merge(variant, canonical);
        }
    }
    for (variant, canonical) in exceptions() {
        if variant != canonical {
            words.merge(variant.to_owned(), canonical.to_owned());
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn conflicting_targets_and_chains_are_blocked_in_any_order() {
        let pairs = [
            ("覆蓋", "复盖"),
            ("覆蓋", "覆盖"),
            ("屬於", "属于"),
            ("屬於", "属于"),
            ("属于", "属於"),
        ]
        .map(|(a, b)| (a.to_owned(), b.to_owned()));
        let expected = HashMap::from([("屬於".to_owned(), "属于".to_owned())]);
        assert_eq!(unique_mappings(pairs.clone().into_iter()), expected);
        assert_eq!(unique_mappings(pairs.into_iter().rev()), expected);
    }

    #[test]
    fn exceptions_are_unique_and_do_not_chain_or_duplicate_opencc() {
        let automatic = unique_mappings(phrase_pairs());
        let mut sources = HashSet::new();
        for (variant, canonical) in exceptions() {
            assert!(eligible(variant) && eligible(canonical));
            assert!(sources.insert(variant), "duplicate exception {variant}");
            assert_ne!(automatic.get(variant).map(String::as_str), Some(canonical));
        }
        for (variant, canonical) in exceptions() {
            if variant != canonical {
                assert!(
                    !sources.contains(canonical),
                    "chained exception {canonical}"
                );
                assert!(!automatic.values().any(|target| target == variant));
            }
        }
    }

    #[test]
    fn automatic_merges_require_observed_targets_and_respect_protected_spellings() {
        let mut words = Frequencies::default();
        for word in [
            "夥伴", "乾隆", "干隆", "覆灭", "复灭", "覆盖", "复盖", "著作",
        ] {
            words.increment(word.to_owned()).unwrap();
        }
        merge(&mut words);
        assert_eq!(words.distinct(), 8);
        assert!(words.contains(&"夥伴".to_owned()));
        words.increment("伙伴".to_owned()).unwrap();
        merge(&mut words);
        assert_eq!(words.total(), 9);
        let mut rows = words.ranked(2);
        assert_eq!(rows.len(), 1);
        let (word, count, _) = rows.next().unwrap();
        assert_eq!((word.as_str(), count), ("伙伴", 2));
    }
}
