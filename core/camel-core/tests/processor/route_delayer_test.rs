//! Ports of the tests of the delayer of the routes and the context (Java `DelayerAdvice`):
//! `DelayerPerRouteTest` (`delayer(0)` for the deprecated `noDelayer()`),
//! `DelayInterceptorTest` and `AsyncEndpointWithDelayerTest`, and of
//! `AsyncDirectForceSynchronousTest` (the Java assertions on the threads have no equivalent on a
//! tokio runtime).

use crate::support::my_async::async_context;
use crate::support::ContextTestSupport;
use camel_core::prelude::*;
use std::time::{Duration, Instant};

#[tokio::test]
async fn test_delayer_per_route() {
    let t = ContextTestSupport::new();
    t.context.set_delayer(Some(2000));
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(from("seda:a").to("mock:result"));
            r.add(from("seda:b").delayer(0).to("mock:result"));
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    t.mock("mock:result").expected_bodies_received(["B", "A"]);
    t.template.send_body("seda:a", "A").await.unwrap();
    t.template.send_body("seda:b", "B").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_delay_interceptor() {
    let t = ContextTestSupport::new();
    // configure delayer for each step 10 millis
    t.context.set_delayer(Some(10));
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(
                from("direct:start")
                    .process_fn(|_| Ok(()))
                    .to("mock:result"),
            );
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    let watch = Instant::now();
    for i in 0..10 {
        t.template
            .send_body("direct:start", format!("Message #{i}"))
            .await
            .unwrap();
    }
    let delta = watch.elapsed();
    assert!(
        delta > Duration::from_millis(100),
        "Should not be that fast to run: {delta:?}"
    );
    // some OS boxes are slow
    assert!(
        delta < Duration::from_millis(5000),
        "Should not take that long to run: {delta:?}"
    );
}

#[tokio::test]
async fn test_route_delayer_with_placeholder_and_unit() {
    let t = ContextTestSupport::new();
    t.context
        .properties()
        .add_initial_property("myDelay", "50ms");
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(
                from("direct:start")
                    .delayer_text("{{myDelay}}")
                    .to("mock:a")
                    .to("mock:b"),
            );
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    let watch = Instant::now();
    t.template.send_body("direct:start", "Hello").await.unwrap();
    // two steps, each delayed
    assert!(
        watch.elapsed() >= Duration::from_millis(100),
        "{:?}",
        watch.elapsed()
    );
}

#[tokio::test]
async fn test_async_endpoint_with_delayer() {
    fn noop(_: &mut Exchange) -> CamelResult<()> {
        Ok(())
    }
    let t = async_context(|r: &mut Routes| {
        // enable delayer to ensure it works using async API
        r.add(
            from("direct:start")
                .delayer(100)
                .to("mock:before")
                .to("log:before")
                .process_fn(noop)
                .to("async:bye:camel")
                .process_fn(noop)
                .to("log:after")
                .to("mock:after")
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:before")
        .expected_bodies_received(["Hello Camel"]);
    t.mock("mock:after").expected_bodies_received(["Bye Camel"]);
    t.mock("mock:result")
        .expected_bodies_received(["Bye Camel"]);
    let watch = Instant::now();
    assert_eq!(
        Value::from("Bye Camel"),
        t.template
            .request_body("direct:start", "Hello Camel")
            .await
            .unwrap()
    );
    // 8 steps, each delayed 100 millis
    assert!(
        watch.elapsed() >= Duration::from_millis(800),
        "{:?}",
        watch.elapsed()
    );
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_async_direct_force_synchronous() {
    for sync in [false, true] {
        let t = async_context(move |r: &mut Routes| {
            r.add(
                from("direct:start")
                    .to("mock:before")
                    .process_fn(|_| Ok(()))
                    .to(&format!("direct:foo?synchronous={sync}"))
                    .process_fn(|_| Ok(()))
                    .to("mock:after"),
            );
            r.add(from("direct:foo").to("async:bye:camel"));
        })
        .await;
        t.mock("mock:before")
            .expected_bodies_received(["Hello Camel"]);
        t.mock("mock:after").expected_bodies_received(["Bye Camel"]);
        assert_eq!(
            Value::from("Bye Camel"),
            t.template
                .request_body("direct:start", "Hello Camel")
                .await
                .unwrap(),
            "synchronous={sync}"
        );
        t.assert_mock_endpoints_satisfied().await;
    }
}
