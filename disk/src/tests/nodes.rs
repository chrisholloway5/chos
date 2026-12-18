use std::collections::BTreeMap;

use crate::block::Block;
use crate::head::Shape;
use crate::names::fold;
use crate::node::{Key, Pointer, kind};
use crate::sim::Random;

/// A drive of 4 TB. Nodes and contents begin a bit later than this block.
const BLOCKS: u64 = 1 << 30;

/// The id, the name as it is compared, and `at`. Then the name as it is, and a value.
type Model = BTreeMap<(u64, Vec<u32>, u64), (Vec<u8>, u32)>;

fn folded(name: &[u8]) -> Vec<u32> {
    std::str::from_utf8(name).unwrap().chars().map(|letter| fold(letter as u32)).collect()
}

/// Nodes against a map of the library, with names of all lengths.
#[test]
fn a_node_keeps_items_in_order() {
    for seed in 0..400 {
        let mut random = Random::new(seed);
        let (mut node, mut spare) = (Block::empty(), Block::empty());
        node.start_node(0);
        let mut model = Model::new();
        for turn in 0..600u32 {
            let mut name = Vec::new();
            let longest = [2, 40, 255][seed as usize % 3];
            let parts = random.below(longest) + 1;
            while name.len() < parts as usize {
                name.extend(["a", "B", "b", "é", "É"][random.below(5) as usize].bytes());
            }
            name.truncate(254);
            while std::str::from_utf8(&name).is_err() {
                name.pop();
            }
            let (id, at) = (random.below(3) + 1, random.below(2));
            let key = Key { id, kind: kind::ENTRY, name: &name, at };
            let slot = node.find(&key);
            let model_key = (id, folded(&name), at);
            assert_eq!(slot, model.range(..model_key.clone()).count(), "the place");
            assert_eq!(node.is_at(slot, &key), model.contains_key(&model_key));
            if node.is_at(slot, &key) {
                let item = node.item(slot);
                let (name, value) = model.remove(&model_key).unwrap();
                assert_eq!(node.item_name(&item), name, "capitals are kept");
                assert_eq!(node.words[item.value], value);
                node.remove_item(slot);
            } else if node.fits(key.words(3)) {
                let value = node.add_item(slot, &key, 3, &mut spare);
                node.words[value] = turn;
                model.insert(model_key, (name.clone(), turn));
            }
            assert_eq!(node.count(), model.len());
            assert!(node.is_node(0, &Shape::new(BLOCKS)), "seed {seed}, turn {turn}");
        }
        for (slot, (name, value)) in model.values().enumerate() {
            let item = node.item(slot);
            assert_eq!((node.item_name(&item), node.words[item.value]), (&name[..], *value));
        }
    }
}

fn branch(keys: &[u64]) -> Block {
    let (mut node, mut spare) = (Block::empty(), Block::empty());
    node.start_node(1);
    for (slot, at) in keys.iter().enumerate() {
        let key = Key::new(7, kind::BODY, *at);
        let value = node.add_item(slot, &key, Pointer::WORDS, &mut spare);
        Pointer { addr: [BLOCKS / 2 + at, BLOCKS / 4 + at], ..Pointer::NONE }
            .store(&mut node, value);
    }
    node
}

#[test]
fn the_first_pointer_leads_to_all_that_is_lower() {
    let node = branch(&[10, 20, 30]);
    assert!(node.is_node(1, &Shape::new(BLOCKS)));
    for (at, slot) in [(0, 0), (10, 0), (19, 0), (20, 1), (29, 1), (30, 2), (99, 2)] {
        assert_eq!(node.find_child(&Key::new(7, kind::BODY, at)), slot, "{at}");
    }
    // The key of the first one says nothing.
    let node = branch(&[20, 20, 30]);
    assert!(node.is_node(1, &Shape::new(BLOCKS)));
    assert_eq!(node.find_child(&Key::new(7, kind::BODY, 20)), 1);
    assert!(!branch(&[10, 20, 20]).is_node(1, &Shape::new(BLOCKS)), "the others are in order");
}

/// Repairing a second copy writes to the address in a pointer. So none may lead to a head or
/// to the space map.
#[test]
fn no_pointer_leads_to_the_head() {
    let shape = Shape::new(BLOCKS);
    let end = BLOCKS - shape.fixed;
    for (addr, good) in [
        (0, false),
        (3, false),
        (shape.fixed - 1, false),
        (shape.fixed, true),
        (end - 1, true),
        (end, false),
        (BLOCKS - 1, false),
        (BLOCKS, false),
        (u64::MAX, false),
    ] {
        for copy in 0..2 {
            let mut node = branch(&[10]);
            let mut pointer = Pointer { addr: [BLOCKS / 2; 2], ..Pointer::NONE };
            pointer.addr[copy] = addr;
            let value = node.item(0).value;
            pointer.store(&mut node, value);
            assert_eq!(node.is_node(1, &shape), good, "{addr}");
        }
    }
}

/// Whatever a node that was accepted says, using it must not reach outside of it. `is_node`
/// is all that stands between the drive and the rest of the code.
#[test]
fn nodes_made_to_do_harm() {
    let mut random = Random::new(5);
    let (mut accepted, mut spare) = (0, Block::empty());
    for round in 0..400_000 {
        let mut node = if round % 2 == 0 {
            branch(&[10, 20, 30, 40])
        } else {
            let mut node = Block::empty();
            node.start_node(0);
            for at in 0..4 {
                let key = Key { id: 7, kind: kind::ENTRY, name: &[b'a' + at as u8; 9], at };
                node.add_item(at as usize, &key, 3, &mut spare);
            }
            node
        };
        let level = node.level();
        for _ in 0..random.below(3) + 1 {
            let low = node.words[3] as u64;
            let at = if random.below(2) == 0 { random.below(12) } else { low + random.below(40) };
            let word = &mut node.words[at.min(1023) as usize];
            match random.below(4) {
                0 => *word = random.number() as u32,
                1 => *word ^= 1 << random.below(32),
                2 => *word = word.wrapping_add(1 << (8 * random.below(4))),
                _ => *word = word.wrapping_sub(1),
            }
        }
        if !node.is_node(level, &Shape::new(BLOCKS)) {
            continue;
        }
        accepted += 1;
        for slot in 0..node.count() {
            let item = node.item(slot);
            let key = node.item_key(&item);
            assert!(item.value + item.value_words <= 1024);
            let found = if level == 0 { node.find(&key) } else { node.find_child(&key) };
            assert!(found == slot || slot == 0);
        }
        node.tidy(&mut spare);
        assert!(node.is_node(level, &Shape::new(BLOCKS)), "still good after it was put in order");
        while node.count() > 0 {
            node.remove_item(0);
        }
    }
    assert!(accepted > 20_000, "{accepted}");
}

/// Each kind of item with too little in it, as the last thing in a block.
#[test]
fn items_that_end_too_early() {
    let mut spare = Block::empty();
    for kind in [kind::RECORD, kind::BODY, kind::SHARE, kind::SNAP, kind::DEAD] {
        for words in 0..4 {
            for fill in [0, 1, 0x101, u32::MAX] {
                let mut node = Block::empty();
                node.start_node(0);
                let value = node.add_item(0, &Key::new(0, kind, 1), words, &mut spare);
                assert_eq!(value + words, 1024);
                node.words[value..].fill(fill);
                assert!(
                    !node.is_node(0, &Shape::new(BLOCKS)),
                    "kind {kind}, {words} words of {fill}"
                );
            }
        }
    }
}
