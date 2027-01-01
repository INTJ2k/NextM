use super::*;
use std::collections::HashMap;

/// Bytes by address.
#[derive(Default)]
struct Fake(HashMap<usize, u8>);

impl Fake {
    fn put(&mut self, at: usize, b: &[u8]) {
        for (i, v) in b.iter().enumerate() {
            self.0.insert(at + i, *v);
        }
    }
}

impl Memory for Fake {
    fn read(&self, at: usize, to: &mut [u8]) -> bool {
        for (i, v) in to.iter_mut().enumerate() {
            match self.0.get(&(at + i)) {
                Some(b) => *v = *b,
                None => return false,
            }
        }
        true
    }
    fn write(&mut self, at: usize, from: &[u8]) -> bool {
        if !self.read(at, &mut vec![0; from.len()]) {
            return false;
        }
        self.put(at, from);
        true
    }
}

const DB: usize = 0x10_0000;

/// A table of `items`: each `(hash, variants)`, a variant a list of
/// `(currency, amount)`.
fn table(items: &[(u32, &[&[(u32, u32)]])]) -> Fake {
    let mut f = Fake::default();
    let records = 0x20_0000;
    f.put(records, &vec![0; items.len() * RECORD]);
    f.put(DB + RECORDS, &(records as u64).to_le_bytes());
    f.put(DB + COUNT, &(items.len() as u16).to_le_bytes());
    let mut next = 0x30_0000;
    for (i, (hash, variants)) in items.iter().enumerate() {
        let r = records + i * RECORD;
        f.put(r, &hash.to_le_bytes());
        let vars = next;
        next += 0x1000;
        f.put(vars, &vec![0; variants.len() * VARIANT]);
        f.put(r + 0x18, &(vars as u64).to_le_bytes());
        f.put(r + 0x20, &(variants.len() as u16).to_le_bytes());
        for (v, currencies) in variants.iter().enumerate() {
            let var = vars + v * VARIANT;
            let cur = next;
            next += 0x1000;
            f.put(var + 0x10, &(cur as u64).to_le_bytes());
            f.put(var + 0x18, &(currencies.len() as u16).to_le_bytes());
            for (c, (currency, amount)) in currencies.iter().enumerate() {
                f.put(cur + c * 8, &currency.to_le_bytes());
                f.put(cur + c * 8 + 4, &amount.to_le_bytes());
            }
        }
    }
    f
}

const GLOVES: u32 = 0x1000;
const HAT: u32 = 0x2000;
const AWARD: u32 = 0x3000;
const OTHER: u32 = 0xAAAA_0001;

fn shop() -> Fake {
    table(&[
        (GLOVES, &[&[(CURRENCY_CASH, 120)]]),
        (
            HAT,
            &[&[(CURRENCY_CASH, 60)], &[(OTHER, 5), (CURRENCY_CASH, 40)]],
        ),
        (AWARD, &[&[(OTHER, 1)]]),
    ])
}

#[test]
fn the_list_has_each_items_lowest_cash_price() {
    assert_eq!(list(&shop(), DB), vec![(GLOVES, 120), (HAT, 40)]);
    assert!(list(&Fake::default(), DB).is_empty(), "no table, no list");
}

#[test]
fn an_item_is_found_by_its_hash() {
    let f = shop();
    assert_eq!(
        find(&f, DB, GLOVES)
            .iter()
            .map(|c| c.amount)
            .collect::<Vec<_>>(),
        [120]
    );
    assert_eq!(
        find(&f, DB, HAT)
            .iter()
            .map(|c| c.amount)
            .collect::<Vec<_>>(),
        [60, 40]
    );
    assert!(find(&f, DB, AWARD).is_empty(), "no cash price");
    assert!(find(&f, DB, 0x1500).is_empty(), "not in the table");
}

#[test]
fn a_price_is_set_and_the_games_own_put_back_after() {
    let mut f = shop();
    let mut originals = Originals::new();
    let wanted = BTreeMap::from([(HAT, 500)]);
    assert!(apply(&mut f, DB, &wanted, &mut originals));
    assert_eq!(list(&f, DB), vec![(GLOVES, 120), (HAT, 500)]);
    assert!(
        !apply(&mut f, DB, &wanted, &mut originals),
        "nothing to write again"
    );
    assert!(apply(&mut f, DB, &BTreeMap::new(), &mut originals));
    assert_eq!(
        find(&f, DB, HAT)
            .iter()
            .map(|c| c.amount)
            .collect::<Vec<_>>(),
        [60, 40]
    );
    assert!(originals.is_empty());
}

#[test]
fn a_table_the_game_built_again_gets_the_price_again() {
    let mut f = shop();
    let mut originals = Originals::new();
    let wanted = BTreeMap::from([(GLOVES, 10)]);
    apply(&mut f, DB, &wanted, &mut originals);
    let mut again = shop();
    assert!(apply(&mut again, DB, &wanted, &mut originals));
    assert_eq!(list(&again, DB)[0], (GLOVES, 10));
    apply(&mut again, DB, &BTreeMap::new(), &mut originals);
    assert_eq!(
        list(&again, DB)[0],
        (GLOVES, 120),
        "the game's own, not ours"
    );
}

#[test]
fn an_item_without_a_cash_price_is_left_alone() {
    let mut f = shop();
    let mut originals = Originals::new();
    assert!(!apply(
        &mut f,
        DB,
        &BTreeMap::from([(AWARD, 1)]),
        &mut originals
    ));
    assert!(originals.is_empty());
}

#[test]
fn a_price_changed_under_us_is_found_and_set_again() {
    let mut f = shop();
    let mut originals = Originals::new();
    let wanted = BTreeMap::from([(GLOVES, 500), (HAT, 300)]);
    apply(&mut f, DB, &wanted, &mut originals);
    assert!(changed(&f, DB, &wanted).is_empty(), "as set");
    // A memory editor puts the hat's second variant at $1.
    let at = find(&f, DB, HAT)[1].at;
    f.write(at, &1u32.to_le_bytes());
    assert_eq!(changed(&f, DB, &wanted), [HAT]);
    assert!(apply(&mut f, DB, &wanted, &mut originals));
    assert!(changed(&f, DB, &wanted).is_empty());
    apply(&mut f, DB, &BTreeMap::new(), &mut originals);
    assert_eq!(
        list(&f, DB)[1],
        (HAT, 40),
        "the game's own back, not the $1"
    );
}
