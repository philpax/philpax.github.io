use std::sync::Arc;

use crate::{Engine, Input};

/// The input the tests edit, by name.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
struct Number(&'static str);

impl Input for Number {
    type Value = u64;
}

#[test]
fn setting_an_equal_value_is_not_a_new_revision() {
    let engine = Engine::new();
    let first = engine.edit(|edit| edit.set(Number("a"), 1));
    assert_eq!(engine.edit(|edit| edit.set(Number("a"), 1)), first);
    assert_eq!(engine.edit(|edit| edit.remove(Number("b"))), first);
    assert!(engine.edit(|edit| edit.set(Number("a"), 2)) > first);
    assert_eq!(engine.input(&Number("a")).as_deref(), Some(&2));
    engine.edit(|edit| edit.remove(Number("a")));
    assert_eq!(engine.input(&Number("a")), None);
}

#[test]
fn simultaneous_edits_are_both_kept() {
    let engine = Arc::new(Engine::new());
    let names = ["a", "b", "c", "d"];
    std::thread::scope(|scope| {
        for name in names {
            let engine = &engine;
            scope.spawn(move || {
                for _ in 0..500 {
                    engine.edit(|edit| {
                        edit.update(Number(name), |n| Some(n.copied().unwrap_or(0) + 1));
                        edit.update(Number("all"), |n| Some(n.copied().unwrap_or(0) + 1));
                    });
                }
            });
        }
    });
    for name in names {
        assert_eq!(engine.input(&Number(name)).as_deref(), Some(&500));
    }
    assert_eq!(engine.input(&Number("all")).as_deref(), Some(&2000));
}
