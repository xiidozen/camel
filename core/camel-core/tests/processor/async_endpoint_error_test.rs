//! Ports of the async endpoint error and redelivery tests of `processor/async` with the
//! `async:` test component: the `AsyncEndpointRedeliveryErrorHandlerNonBlockedDelay*Test`s
//! (the redelivery delays never block a thread on tokio, so there is no
//! `asyncDelayedRedelivery`), `AsyncEndpointMulticastFineGrainedErrorHandlingTest`,
//! `AsyncEndpointRecipientListFineGrainedErrorHandlingTest`,
//! `AsyncEndpointSplitFineGrainedErrorHandlingTest`, `AsyncSedaInOnlyEndpointTest`,
//! `AsyncOnExceptionFailureProcessorWithRedeliveryTest`,
//! `AsyncFailureProcessorWithRedeliveryAndDelayTest`, `AsyncEndpointStopTest`,
//! `AsyncEndpointDelayUoWTest` and `AsyncProducerTest` (the assertions on the threads have no
//! equivalent on a tokio runtime).

use crate::support::cause_of;
use crate::support::my_async::async_context;
use camel_core::api::endpoint::SharedProducer;
use camel_core::api::error::{ErrorKind, ErrorType};
use camel_core::api::processor::{BoxFuture, Processor};
use camel_core::api::spi::synchronization::synchronization_fn;
use camel_core::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn noop(_: &mut Exchange) -> CamelResult<()> {
    Ok(())
}

/// Fails the first two exchanges whose body contains the text, then prefixes the body with
/// `Hello ` (the processors of the non blocked delay tests).
fn fail_twice(text: &'static str) -> impl Fn(&mut Exchange) -> CamelResult<()> + Send + Sync {
    let attempt = AtomicUsize::new(0);
    move |e| {
        let body = e.message().body().to_string();
        if body.contains(text) && attempt.fetch_add(1, Ordering::SeqCst) < 2 {
            return Err(CamelError::illegal_argument("Damn"));
        }
        e.message_mut().set_body(format!("Hello {body}"));
        Ok(())
    }
}

#[tokio::test]
async fn test_async_endpoint_redelivery_non_blocked_delay() {
    let eh = || {
        default_error_handler()
            .maximum_redeliveries(5)
            .redelivery_delay(100)
    };
    // AsyncEndpointRedeliveryErrorHandlerNonBlockedDelayTest
    let t = async_context(move |r: &mut Routes| {
        r.error_handler(eh());
        r.add(
            from("seda:start")
                .to("log:before")
                .to("mock:before")
                .process_fn(fail_twice("World"))
                .to("log:after")
                .process_fn(noop)
                .to("async:bye:camel")
                .process_fn(noop)
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:result")
        .expected_bodies_received(["Bye Camel", "Bye Camel"]);
    t.template.send_body("seda:start", "World").await.unwrap();
    t.template.send_body("seda:start", "Camel").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // AsyncEndpointRedeliveryErrorHandlerNonBlockedDelay2Test
    let t = async_context(move |r: &mut Routes| {
        r.error_handler(eh());
        r.add(
            from("seda:start")
                .to("log:before")
                .to("mock:before")
                .process_fn(noop)
                .to("async:camel")
                .process_fn(fail_twice("Camel"))
                .to("log:after")
                .process_fn(noop)
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:before").expected_bodies_received(["World"]);
    t.mock("mock:result")
        .expected_bodies_received(["Hello Camel"]);
    t.template.send_body("seda:start", "World").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // AsyncEndpointRedeliveryErrorHandlerNonBlockedDelay3Test
    let t = async_context(move |r: &mut Routes| {
        r.error_handler(eh());
        r.add(
            from("seda:start")
                .to("log:before")
                .to("mock:before")
                .process_fn(noop)
                .to("async:bye:camel?failFirstAttempts=2")
                .to("log:after")
                .process_fn(noop)
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:result")
        .expected_bodies_received(["Bye Camel"]);
    t.template
        .send_body("seda:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_async_endpoint_fine_grained_error_handling() {
    let redelivery = || {
        on_exception(ErrorType::Any)
            .redelivery_delay(0)
            .maximum_redeliveries(2)
    };
    // AsyncEndpointMulticastFineGrainedErrorHandlingTest
    let t = async_context(move |r: &mut Routes| {
        r.on_exception(redelivery());
        r.add(
            from("direct:ok")
                .to("mock:a")
                .multicast(|m| m.to("mock:foo").to("async:bye:camel").to("mock:bar"))
                .stop_on_exception(),
        );
        r.add(
            from("direct:error")
                .to("mock:a")
                .multicast(|m| {
                    m.to("mock:foo")
                        .to("async:bye:camel")
                        .throw_exception(CamelError::illegal_argument("Damn"))
                        .to("mock:bar")
                })
                .stop_on_exception(),
        );
    })
    .await;
    for (uri, bar) in [("direct:ok", 1), ("direct:error", 0)] {
        for (m, n) in [("mock:a", 1), ("mock:foo", 1), ("mock:bar", bar)] {
            t.mock(m).reset();
            t.mock(m).expected_message_count(n);
        }
        let sent = t.template.send_body(uri, "Hello World").await;
        assert_eq!(bar == 0, sent.is_err(), "{uri}");
        t.assert_mock_endpoints_satisfied().await;
    }
    // AsyncEndpointRecipientListFineGrainedErrorHandlingTest
    let counter = Arc::new(AtomicUsize::new(0));
    let c = counter.clone();
    let t = async_context(move |r: &mut Routes| {
        r.on_exception(redelivery());
        r.add(
            from("direct:start")
                .to("mock:a")
                .recipient_list(header("foo"))
                .stop_on_exception(),
        );
    })
    .await;
    // Java MyFailBean.doSomething
    let fail = camel_bean::MethodBean::new("MyFailBean").method("doSomething", move |_| {
        c.fetch_add(1, Ordering::SeqCst);
        Err(CamelError::illegal_argument("Damn"))
    });
    t.context
        .registry()
        .unwrap()
        .bind("fail", fail.into_value())
        .unwrap();
    for (m, n) in [
        ("mock:a", 1),
        ("mock:foo", 1),
        ("mock:bar", 1),
        ("mock:baz", 1),
    ] {
        t.mock(m).expected_message_count(n);
    }
    t.template
        .send_body_and_header(
            "direct:start",
            "Hello World",
            "foo",
            "mock:foo,async:bye:camel,mock:bar,mock:baz",
        )
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    for (m, n) in [
        ("mock:a", 1),
        ("mock:foo", 1),
        ("mock:bar", 1),
        ("mock:baz", 0),
    ] {
        t.mock(m).reset();
        t.mock(m).expected_message_count(n);
    }
    let sent = t
        .template
        .send_body_and_header(
            "direct:start",
            "Hello World",
            "foo",
            "mock:foo,mock:bar,bean:fail,mock:baz",
        )
        .await;
    assert!(sent.is_err());
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(3, counter.load(Ordering::SeqCst));
    // AsyncEndpointSplitFineGrainedErrorHandlingTest
    let counter = Arc::new(AtomicUsize::new(0));
    let c = counter.clone();
    let t = async_context(move |r: &mut Routes| {
        r.on_exception(
            on_exception(ErrorType::Any)
                .maximum_redeliveries(2)
                .redelivery_delay(0),
        );
        let c = c.clone();
        r.add(
            from("direct:start")
                .split(body(), |s| {
                    s.to("mock:before")
                        .to("async:bye:camel")
                        .process_fn(move |_| {
                            if c.fetch_add(1, Ordering::SeqCst) == 1 {
                                return Err(CamelError::illegal_argument("Cannot do this"));
                            }
                            Ok(())
                        })
                        .to("mock:after")
                })
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:before")
        .expected_bodies_received(["A", "B", "C"]);
    t.mock("mock:after")
        .expected_bodies_received(["Bye Camel", "Bye Camel", "Bye Camel"]);
    t.mock("mock:result").expected_bodies_received(["A,B,C"]);
    t.template.send_body("direct:start", "A,B,C").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // 3 split messages + 1 redelivery attempt
    assert_eq!(3 + 1, counter.load(Ordering::SeqCst));
}

#[tokio::test]
async fn test_async_endpoint_redelivery_in_failure_processors() {
    // AsyncOnExceptionFailureProcessorWithRedeliveryTest: no redelivery of the failure processor
    let t = async_context(|r: &mut Routes| {
        r.error_handler(default_error_handler().maximum_redeliveries(5));
        r.on_exception(
            on_exception(ErrorKind::IllegalArgument)
                .handled(true)
                .process_fn(noop)
                .to("async:bye:camel?failFirstAttempts=2")
                .process_fn(noop)
                .to("mock:error"),
        );
        r.add(
            from("direct:start")
                .throw_exception(CamelError::illegal_argument("Damn"))
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:error").expected_message_count(0);
    t.mock("mock:result").expected_message_count(0);
    let e = t
        .template
        .request_body("direct:start", "Hello Camel")
        .await
        .unwrap_err();
    let cause = cause_of(&e);
    assert!(cause.is(ErrorKind::CamelExchange), "{cause:?}");
    assert!(
        cause
            .message()
            .unwrap_or_default()
            .starts_with("Simulated error at attempt 1."),
        "{cause:?}"
    );
    t.assert_mock_endpoints_satisfied().await;
    // AsyncFailureProcessorWithRedeliveryAndDelayTest
    let t = async_context(|r: &mut Routes| {
        r.error_handler(
            default_error_handler()
                .maximum_redeliveries(5)
                .redelivery_delay(1000),
        );
        r.add(
            from("direct:start")
                .to("mock:before")
                .to("log:before")
                .process_fn(noop)
                .to("async:bye:camel?failFirstAttempts=2")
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
    assert_eq!(
        Value::from("Bye Camel"),
        t.template
            .request_body("direct:start", "Hello Camel")
            .await
            .unwrap()
    );
    t.assert_mock_endpoints_satisfied().await;
}

/// A producer as the processor of a route (Java `.process(producer)`).
struct ProducerProcessor(SharedProducer);

impl Processor for ProducerProcessor {
    fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        self.0.process(exchange)
    }
}

#[tokio::test]
async fn test_async_endpoint_misc() {
    let (complete, failure) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    let (c, f) = (complete.clone(), failure.clone());
    let t = async_context(move |r: &mut Routes| {
        r.add(
            from("seda:start")
                .to("mock:before")
                .to("log:before")
                .process_fn(noop)
                .to("async:bye:camel")
                .process_fn(noop)
                .to("log:after")
                .to("mock:after")
                .to("mock:result"),
        );
        r.add(
            from("direct:stop")
                .to("mock:before")
                .to("log:before")
                .process_fn(noop)
                .to("async:bye:camel")
                .process_fn(noop)
                .to("log:after")
                .to("mock:after")
                .stop()
                .to("mock:result"),
        );
        let (c, f) = (c.clone(), f.clone());
        r.add(
            from("direct:delayUoW")
                .process_fn(move |e| {
                    let (c, f) = (c.clone(), f.clone());
                    e.add_on_completion(Arc::new(synchronization_fn(
                        move |_: &mut Exchange| {
                            c.fetch_add(1, Ordering::SeqCst);
                        },
                        move |_: &mut Exchange| {
                            f.fetch_add(1, Ordering::SeqCst);
                        },
                    )));
                    Ok(())
                })
                .to("mock:before")
                .to("log:before")
                .delay(constant(500))
                .process_fn(noop)
                .transform(constant("Bye Camel"))
                .to("log:after")
                .to("mock:after")
                .to("mock:result"),
        );
    })
    .await;
    let expect = |result: Option<&str>| {
        for m in ["mock:before", "mock:after", "mock:result"] {
            t.mock(m).reset();
        }
        t.mock("mock:before")
            .expected_bodies_received(["Hello Camel"]);
        t.mock("mock:after").expected_bodies_received(["Bye Camel"]);
        match result {
            Some(b) => t.mock("mock:result").expected_bodies_received([b]),
            None => t.mock("mock:result").expected_message_count(0),
        }
    };
    // AsyncSedaInOnlyEndpointTest
    expect(Some("Bye Camel"));
    t.template
        .send_body("seda:start", "Hello Camel")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // AsyncEndpointStopTest
    expect(None);
    assert_eq!(
        Value::from("Bye Camel"),
        t.template
            .request_body("direct:stop", "Hello Camel")
            .await
            .unwrap()
    );
    t.assert_mock_endpoints_satisfied().await;
    // AsyncEndpointDelayUoWTest
    expect(Some("Bye Camel"));
    assert_eq!(
        Value::from("Bye Camel"),
        t.template
            .request_body("direct:delayUoW", "Hello Camel")
            .await
            .unwrap()
    );
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(
        (1, 0),
        (
            complete.load(Ordering::SeqCst),
            failure.load(Ordering::SeqCst)
        )
    );
    // AsyncProducerTest
    let producer = t
        .context
        .endpoint("async:bye:camel")
        .unwrap()
        .create_producer()
        .unwrap();
    producer.start().await.unwrap();
    let processor: camel_core::api::processor::SharedProcessor =
        Arc::new(ProducerProcessor(producer));
    t.context
        .add_routes(move |r: &mut Routes| {
            r.add(
                from("direct:producer")
                    .to("mock:before")
                    .process_fn(noop)
                    .process(processor.clone())
                    .process_fn(noop)
                    .to("mock:after")
                    .to("mock:result"),
            );
        })
        .await
        .unwrap();
    expect(Some("Bye Camel"));
    assert_eq!(
        Value::from("Bye Camel"),
        t.template
            .request_body("direct:producer", "Hello Camel")
            .await
            .unwrap()
    );
    t.assert_mock_endpoints_satisfied().await;
}
