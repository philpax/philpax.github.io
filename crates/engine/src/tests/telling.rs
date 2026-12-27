//! What the engine tells those that ask for a query, besides its result.

use std::{sync::Arc, time::Duration};

use super::{Logged, PATIENCE, engine, number};
use crate::{Cx, Limits, query};

/// A mistake in a number.
#[derive(Debug, PartialEq)]
struct Mistake(String);

/// A number, which is wrong if it is over ten.
#[query]
async fn checked(cx: &Cx, name: &'static str) -> u64 {
    let n = number(cx, name).unwrap_or(0);
    if n > 10 {
        cx.report(Mistake(format!("{name} is {n}")));
        cx.report("another type");
    }
    n.min(10)
}

/// The sum of two numbers, of which one is read twice.
#[query]
async fn sum(cx: &Cx) -> u64 {
    let numbers = cx.all([checked("a"), checked("b"), checked("a")]).await;
    let sum = numbers.iter().map(|n| **n).sum();
    if sum > 25 {
        cx.report(Mistake(format!("the sum is {sum}")));
    }
    sum
}

#[tokio::test(flavor = "multi_thread")]
async fn reports_are_those_of_everything_below() {
    let engine = engine((), Limits::all_cores());
    let mistakes = async || {
        let mistakes = engine.reports::<Mistake>(sum()).await.unwrap();
        let mut mistakes: Vec<_> = mistakes.iter().map(|mistake| mistake.0.clone()).collect();
        mistakes.sort();
        mistakes
    };
    engine.set([("a", Some(1))]);
    assert_eq!(mistakes().await, [""; 0]);
    engine.set([("a", Some(12)), ("b", Some(5))]);
    assert_eq!(mistakes().await, ["a is 12"]);
    // The result is the same, so what reads it doesn't run, and the report is still a new one.
    engine.set([("a", Some(13))]);
    assert_eq!(mistakes().await, ["a is 13"]);
    engine.set([("b", Some(11))]);
    assert_eq!(mistakes().await, ["a is 13", "b is 11", "the sum is 30"]);
    engine.set([("a", Some(1)), ("b", Some(1))]);
    assert_eq!(mistakes().await, [""; 0]);
    assert_eq!(engine.reports::<&str>(sum()).await.unwrap().len(), 0);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_gives_each_new_result() {
    let engine = Logged::new(());
    engine.set([("a", Some(1))]);
    let mut sums = engine.subscribe(sum());
    assert_eq!(*sums.next().await.unwrap(), 2);
    let mut next = Box::pin(sums.next());
    let quiet = Duration::from_millis(30);
    assert!(tokio::time::timeout(quiet, &mut next).await.is_err());
    // This runs the query for `b`, and the sum stays the same.
    engine.set([("b", Some(0))]);
    assert!(tokio::time::timeout(quiet, &mut next).await.is_err());
    engine.set([("b", Some(2))]);
    let sum = tokio::time::timeout(PATIENCE, next).await.unwrap();
    assert_eq!(*sum.unwrap(), 4);
    // One that is missed is not given later, but the last one is.
    engine.set([("b", Some(3))]);
    engine.set([("b", Some(4))]);
    let sum = tokio::time::timeout(PATIENCE, sums.next()).await.unwrap();
    assert_eq!(*sum.unwrap(), 6);
}

/// A panic is a result too, and is given once.
#[tokio::test(flavor = "multi_thread")]
async fn a_subscription_outlives_a_panic() {
    /// A number that must not be 13.
    #[query]
    async fn lucky(cx: &Cx) -> u64 {
        let n = number(cx, "a").unwrap_or(0);
        assert!(n != 13, "unlucky");
        n
    }
    let engine = Logged::new(());
    let mut numbers = engine.subscribe(lucky());
    assert_eq!(*numbers.next().await.unwrap(), 0);
    engine.set([("a", Some(13))]);
    assert!(numbers.next().await.is_err());
    engine.set([("a", Some(14))]);
    let n: Arc<u64> = numbers.next().await.unwrap();
    assert_eq!(*n, 14);
}
