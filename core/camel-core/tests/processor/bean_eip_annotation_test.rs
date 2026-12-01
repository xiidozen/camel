//! Ports of the tests of the EIP annotations of bean methods (`@RecipientList`, `@RoutingSlip`
//! and `@DynamicRouter`, see `MethodBean::annotate`): `BeanRecipientListTest`,
//! `BeanRecipientListInterfaceAnnotationTest` (Rust has no annotation inheritance: the same
//! bean), `RecipientListReturnValueTest`, `DynamicRouterAnnotationTest`, `RoutingSlipPOJOTest`,
//! `RecipientListBeanOnPrepareTest`, `BeanRecipientListTimeoutTest`,
//! `RecipientListFineGrainedErrorHandlingTest`, `DeadLetterChannelRestartFromBeginningTest`
//! and, with the `async:` test component, `AsyncEndpointRecipientListBean{,3,4}Test`,
//! `AsyncEndpointRoutingSlipBean{,2,3}Test` and `AsyncEndpointRoutingSlipBeanNonBlockingTest`
//! (the Java assertions on the threads have no equivalent on a tokio runtime).

use crate::support::my_async::async_context_with_beans;
use crate::support::{cause_of, ContextTestSupport};
use camel_bean::{processor_value, MethodBean};
use camel_core::api::annotations::{DynamicRouter, EipAnnotation, RecipientList, RoutingSlip};
use camel_core::api::error::{ErrorKind, ErrorType};
use camel_core::api::exchange_constants::{REDELIVERED, REDELIVERY_COUNTER};
use camel_core::api::processor::{
    async_processor_fn, processor_fn, AggregationStrategy, SharedAggregationStrategy,
    SharedProcessor,
};
use camel_core::prelude::*;
use camel_util::value::{ObjectRef, ValueMap};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn recipient_list() -> EipAnnotation {
    EipAnnotation::RecipientList(RecipientList::default())
}

fn routing_slip() -> EipAnnotation {
    EipAnnotation::RoutingSlip(RoutingSlip::default())
}

/// A bean with one method returning the value, annotated.
fn returning(method: &str, value: Value, annotation: EipAnnotation) -> Value {
    MethodBean::new("MyBean")
        .method(method, move |_| Ok(value.clone()))
        .annotate(method, annotation)
        .into_value()
}

fn uris(uris: &[&str]) -> Value {
    Value::List(uris.iter().map(|u| Value::from(*u)).collect())
}

#[tokio::test]
async fn test_bean_recipient_list() {
    // BeanRecipientListTest and BeanRecipientListInterfaceAnnotationTest
    let bean = returning("route", uris(&["mock:a", "mock:b"]), recipient_list());
    let t = ContextTestSupport::with_beans_and_routes([("myBean", bean)], |r: &mut Routes| {
        r.add(from("direct:in").bean_method("myBean", "route"));
    })
    .await;
    t.mock("mock:a").expected_bodies_received(["Wibble"]);
    t.mock("mock:b").expected_bodies_received(["Wibble"]);
    t.template.send_body("direct:in", "Wibble").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_recipient_list_return_value() {
    let bean = MethodBean::new("MyBean")
        .method("route", |_| Ok(uris(&["direct:a", "direct:b"])))
        .annotate("route", recipient_list())
        .method("recipientList", |_| Ok(uris(&["direct:a", "direct:b"])))
        .into_value();
    let t = ContextTestSupport::with_beans_and_routes([("myBean", bean)], |r: &mut Routes| {
        r.add(from("direct:beanRef").bean_method("myBean", "route"));
        r.add(from("direct:recipientList").recipient_list(method("myBean", "recipientList")));
        r.add(from("direct:a").transform(constant("Hello a")).to("mock:a"));
        r.add(from("direct:b").transform(constant("Hello b")).to("mock:b"));
    })
    .await;
    for uri in ["direct:recipientList", "direct:beanRef"] {
        t.reset_mocks();
        t.mock("mock:a").expected_bodies_received(["Hello a"]);
        t.mock("mock:b").expected_bodies_received(["Hello b"]);
        let out = t
            .template
            .request_body(uri, format!("Hello {uri}"))
            .await
            .unwrap();
        assert_eq!(Value::from("Hello b"), out, "{uri}");
        t.assert_mock_endpoints_satisfied().await;
    }
}

#[tokio::test]
async fn test_dynamic_router_annotation() {
    let bodies = Arc::new(Mutex::new(Vec::<String>::new()));
    let b = bodies.clone();
    let bean = MethodBean::new("MyBean")
        .method("dynamicRouter", move |inv| {
            let mut bodies = b.lock().unwrap();
            bodies.push(inv.parameter(0).to_string());
            Ok(match bodies.len() {
                1 => Value::from("mock:a"),
                2 => Value::from("mock:b,mock:c"),
                3 => Value::from("direct:foo"),
                4 => Value::from("mock:result"),
                _ => Value::Null,
            })
        })
        .annotate(
            "dynamicRouter",
            EipAnnotation::DynamicRouter(DynamicRouter::default()),
        );
    let t = ContextTestSupport::with_routes(move |r: &mut Routes| {
        r.add(from("direct:start").bean_method(bean.clone().into_value(), "dynamicRouter"));
        r.add(
            from("direct:foo")
                .transform(constant("Bye World"))
                .to("mock:foo"),
        );
    })
    .await;
    for m in ["mock:a", "mock:b", "mock:c"] {
        t.mock(m).expected_bodies_received(["Hello World"]);
    }
    t.mock("mock:foo").expected_bodies_received(["Bye World"]);
    t.mock("mock:result")
        .expected_bodies_received(["Bye World"]);
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(
        vec![
            "Hello World",
            "Hello World",
            "Hello World",
            "Bye World",
            "Bye World"
        ],
        *bodies.lock().unwrap()
    );
}

#[tokio::test]
async fn test_routing_slip_pojo() {
    let bean = returning(
        "doSomething",
        uris(&["mock:foo", "direct:b", "mock:result"]),
        routing_slip(),
    );
    let t = ContextTestSupport::with_routes(move |r: &mut Routes| {
        r.add(from("direct:a").bean(bean.clone()));
        r.add(from("direct:b").process_fn(|e| {
            let body = format!("{} is processed!", e.message().body());
            e.message_mut().set_body(body);
            Ok(())
        }));
    })
    .await;
    t.mock("mock:foo").expected_bodies_received(["Message"]);
    t.mock("mock:result")
        .expected_bodies_received(["Message is processed!"]);
    t.template.send_body("direct:a", "Message").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

/// The Java `Animal` is a map, and each copy has its own body in Rust, which the Java deep
/// clone `onPrepare` gives.
#[tokio::test]
async fn test_recipient_list_bean_on_prepare() {
    fn animal(name: &str) -> Value {
        let mut m = ValueMap::new();
        m.insert("id".into(), Value::from(1));
        m.insert("name".into(), Value::from(name));
        Value::Map(m)
    }
    let prepare: SharedProcessor = Arc::new(processor_fn(|e: &mut Exchange| {
        let copy = e.message().body().clone();
        e.message_mut().set_body(copy);
        Ok(())
    }));
    let annotation = EipAnnotation::RecipientList(RecipientList {
        on_prepare: "myPrepare".into(),
        ..Default::default()
    });
    let bean = returning("doSomething", Value::from("direct:a,direct:b"), annotation);
    let t = ContextTestSupport::with_beans_and_routes(
        [("myPrepare", processor_value(prepare))],
        move |r: &mut Routes| {
            r.add(from("direct:start").bean_method(bean.clone(), "doSomething"));
            r.add(
                from("direct:a")
                    .process_fn(|e| {
                        assert_eq!(&animal("Tiger"), e.message().body());
                        e.message_mut().set_body(animal("Tony the Tiger"));
                        Ok(())
                    })
                    .to("mock:a"),
            );
            r.add(
                from("direct:b")
                    .process_fn(|e| {
                        assert_eq!(&animal("Tiger"), e.message().body());
                        Ok(())
                    })
                    .to("mock:b"),
            );
        },
    )
    .await;
    t.mock("mock:a").expected_message_count(1);
    t.mock("mock:a")
        .message_matches(0, body().is_equal_to(animal("Tony the Tiger")));
    t.mock("mock:b").expected_message_count(1);
    t.mock("mock:b")
        .message_matches(0, body().is_equal_to(animal("Tiger")));
    t.template
        .send_body_and_header("direct:start", animal("Tiger"), "foo", "direct:a,direct:b")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

/// The strategy of `BeanRecipientListTimeoutTest`: concatenates the bodies, records the
/// timeout.
#[derive(Default)]
struct TimeoutStrategy {
    timeout: Mutex<Option<(i32, i32, i64)>>,
}

impl AggregationStrategy for TimeoutStrategy {
    fn aggregate(
        &self,
        old: Option<Exchange>,
        new: Option<Exchange>,
    ) -> CamelResult<Option<Exchange>> {
        Ok(match (old, new) {
            (None, new) => new,
            (Some(mut old), Some(new)) => {
                let body = format!("{}{}", old.message().body(), new.message().body());
                old.message_mut().set_body(body);
                Some(old)
            }
            (old, None) => old,
        })
    }

    fn timeout(&self, _exchange: &mut Exchange, index: i32, total: i32, timeout_millis: i64) {
        *self.timeout.lock().unwrap() = Some((index, total, timeout_millis));
    }
}

#[tokio::test]
async fn test_bean_recipient_list_parallel_timeout() {
    let strategy = Arc::new(TimeoutStrategy::default());
    let shared: SharedAggregationStrategy = strategy.clone();
    let annotation = EipAnnotation::RecipientList(RecipientList {
        aggregation_strategy: "myStrategy".into(),
        parallel_processing: true,
        timeout: 1000,
        ..Default::default()
    });
    let bean = returning(
        "route",
        uris(&["direct:a", "direct:b", "direct:c"]),
        annotation,
    );
    let t = ContextTestSupport::with_beans_and_routes(
        [
            ("myBean", bean),
            ("myStrategy", Value::Object(ObjectRef::new(shared))),
        ],
        |r: &mut Routes| {
            r.add(
                from("direct:start")
                    .bean_method("myBean", "route")
                    .to("mock:result"),
            );
            r.add(
                from("direct:a")
                    .delay(constant(2000))
                    .set_body(constant("A")),
            );
            r.add(from("direct:b").set_body(constant("B")));
            r.add(
                from("direct:c")
                    .delay(constant(500))
                    .set_body(constant("C")),
            );
        },
    )
    .await;
    t.mock("mock:result")
        .message_matches(0, not(body().contains("A")));
    t.template.send_body("direct:start", "Hello").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(Some((0, 3, 1000)), *strategy.timeout.lock().unwrap());
}

/// The Java `MyFailBean` of the fine grained error handling tests, counting its calls.
fn fail_bean(counter: &Arc<AtomicUsize>) -> Value {
    let c = counter.clone();
    MethodBean::new("MyFailBean")
        .method("doSomething", move |_| {
            c.fetch_add(1, Ordering::SeqCst);
            Err(CamelError::illegal_argument("Damn"))
        })
        .into_value()
}

/// The `MyAggregationStrategy` of `RecipientListFineGrainedErrorHandlingTest`: records the
/// redelivery counter of a redelivered exchange, uses the latest.
struct RedeliveryTriesStrategy(Arc<AtomicUsize>);

impl AggregationStrategy for RedeliveryTriesStrategy {
    fn aggregate(
        &self,
        _old: Option<Exchange>,
        new: Option<Exchange>,
    ) -> CamelResult<Option<Exchange>> {
        if let Some(n) = &new {
            if n.message().header_as::<bool>(REDELIVERED)?.unwrap_or(false) {
                let count = n
                    .message()
                    .header_as::<i64>(REDELIVERY_COUNTER)?
                    .unwrap_or(0);
                self.0.store(count as usize, Ordering::SeqCst);
            }
        }
        Ok(new)
    }
}

fn expect_counts(t: &ContextTestSupport, counts: [i32; 4]) {
    t.reset_mocks();
    for (m, n) in ["mock:a", "mock:foo", "mock:bar", "mock:baz"]
        .into_iter()
        .zip(counts)
    {
        t.mock(m).expected_message_count(n);
    }
}

#[tokio::test]
async fn test_recipient_list_fine_grained_error_handling() {
    let redelivery = || {
        on_exception(ErrorType::Any)
            .redelivery_delay(0)
            .maximum_redeliveries(2)
    };
    // testRecipientListOk and testRecipientListError
    let counter = Arc::new(AtomicUsize::new(0));
    let t = ContextTestSupport::with_beans_and_routes(
        [("fail", fail_bean(&counter))],
        move |r: &mut Routes| {
            r.on_exception(redelivery());
            r.add(
                from("direct:start")
                    .to("mock:a")
                    .recipient_list(header("foo"))
                    .stop_on_exception(),
            );
        },
    )
    .await;
    expect_counts(&t, [1, 1, 1, 1]);
    t.template
        .send_body_and_header(
            "direct:start",
            "Hello World",
            "foo",
            "mock:foo,mock:bar,mock:baz",
        )
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    expect_counts(&t, [1, 1, 1, 0]);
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

    // testRecipientListErrorAggregate: the strategy sees the redelivered exchange
    let counter = Arc::new(AtomicUsize::new(0));
    let tries = Arc::new(AtomicUsize::new(0));
    let tr = tries.clone();
    let strategy: SharedAggregationStrategy = Arc::new(RedeliveryTriesStrategy(tr));
    let t = ContextTestSupport::with_beans_and_routes(
        [("fail", fail_bean(&counter))],
        move |r: &mut Routes| {
            r.add(
                from("direct:start")
                    .on_exception(
                        on_exception(ErrorType::Any)
                            .redelivery_delay(0)
                            .maximum_redeliveries(3),
                    )
                    .to("mock:a")
                    .recipient_list(header("foo"))
                    .aggregation_strategy(strategy.clone())
                    .parallel_processing(),
            );
        },
    )
    .await;
    t.mock("mock:a").expected_message_count(1);
    for m in ["mock:foo", "mock:bar", "mock:baz"] {
        t.mock(m).expected_minimum_message_count(0);
    }
    let _ = t
        .template
        .send_body_and_header(
            "direct:start",
            "Hello World",
            "foo",
            "mock:foo,mock:bar,bean:fail,mock:baz",
        )
        .await;
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(4, counter.load(Ordering::SeqCst));
    assert_eq!(3, tries.load(Ordering::SeqCst));

    // testRecipientListAsBeanError: the @RecipientList of the bean uses the error handler of
    // the route for each recipient
    let counter = Arc::new(AtomicUsize::new(0));
    let annotation = EipAnnotation::RecipientList(RecipientList {
        stop_on_exception: true,
        ..Default::default()
    });
    let bean = returning(
        "sendSomewhere",
        Value::from("mock:foo,mock:bar,bean:fail,mock:baz"),
        annotation,
    );
    let t = ContextTestSupport::with_beans_and_routes(
        [("fail", fail_bean(&counter))],
        move |r: &mut Routes| {
            r.on_exception(redelivery());
            r.add(from("direct:start").to("mock:a").bean(bean.clone()));
        },
    )
    .await;
    expect_counts(&t, [1, 1, 1, 0]);
    let e = t
        .template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap_err();
    let cause = cause_of(&e);
    assert!(cause.is(ErrorKind::CamelExchange), "{cause:?}");
    let root = cause_of(cause);
    assert!(root.is(ErrorKind::IllegalArgument), "{root:?}");
    assert_eq!(Some("Damn"), root.message());
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(3, counter.load(Ordering::SeqCst));
}

#[tokio::test]
async fn test_dead_letter_channel_restart_from_beginning() {
    let retry = MethodBean::new("RetryBean")
        .method("handleError", |inv| {
            let e = inv.exchange_mut();
            let attempts = e.property_as::<i64>("attempts")?.unwrap_or(0) + 1;
            e.set_property("attempts", attempts);
            Ok(Value::from(if attempts <= 4 {
                "seda:start"
            } else {
                "log:giveup"
            }))
        })
        .annotate("handleError", recipient_list())
        .into_value();
    let counter = Arc::new(AtomicUsize::new(0));
    let t =
        ContextTestSupport::with_beans_and_routes([("retryBean", retry)], move |r: &mut Routes| {
            r.error_handler(dead_letter_channel("bean:retryBean").use_original_message());
            let c = counter.clone();
            r.add(
                from("seda:start")
                    .to("log:start")
                    .to("mock:start")
                    .transform(body().prepend("Hello "))
                    .process_fn(move |_| {
                        if c.fetch_add(1, Ordering::SeqCst) <= 3 {
                            return Err(CamelError::illegal_argument("Damn"));
                        }
                        Ok(())
                    })
                    .to("mock:result"),
            );
        })
        .await;
    t.mock("mock:start").expected_bodies_received(["Camel"; 5]);
    t.mock("mock:result")
        .expected_bodies_received(["Hello Camel"]);
    t.template.send_body("seda:start", "Camel").await.unwrap();
    t.mock("mock:start").set_assert_period(500);
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_async_endpoint_recipient_list_beans() {
    fn noop(_: &mut Exchange) -> CamelResult<()> {
        Ok(())
    }
    // AsyncEndpointRecipientListBeanTest: the bean returns the endpoint, the route continues
    let bean = returning(
        "doSomething",
        Value::from("async:bye:camel"),
        recipient_list(),
    );
    let t = async_context_with_beans([("myBean", bean)], |r: &mut Routes| {
        r.add(
            from("direct:start")
                .to("mock:before")
                .to("log:before")
                .process_fn(noop)
                .bean("myBean")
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
    // AsyncEndpointRecipientListBean3Test and AsyncEndpointRecipientListBean4Test
    for slip in [
        "async:hi:camel,direct:foo",
        "async:hi:camel,async:hi:world,direct:foo",
    ] {
        let bean = returning("doSomething", Value::from(slip), recipient_list());
        let t = async_context_with_beans([("myBean", bean)], |r: &mut Routes| {
            r.add(
                from("direct:start")
                    .to("mock:before")
                    .to("log:before")
                    .process_fn(noop)
                    .bean("myBean"),
            );
            r.add(
                from("direct:foo")
                    .process_fn(|e| {
                        e.message_mut().set_body("Bye Camel");
                        Ok(())
                    })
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
                .unwrap(),
            "{slip}"
        );
        t.assert_mock_endpoints_satisfied().await;
    }
}

#[tokio::test]
async fn test_async_endpoint_routing_slip_beans() {
    // AsyncEndpointRoutingSlipBeanTest
    let bean = returning(
        "doSomething",
        Value::from("async:bye:camel,mock:result"),
        routing_slip(),
    );
    let t = async_context_with_beans([("myBean", bean)], |r: &mut Routes| {
        r.add(from("direct:start").bean("myBean"));
    })
    .await;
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
    // AsyncEndpointRoutingSlipBean2Test
    let bean = returning(
        "doSomething",
        Value::from("async:bye:camel,async:bye:world"),
        routing_slip(),
    );
    let t = async_context_with_beans([("myBean", bean)], |r: &mut Routes| {
        r.add(from("direct:start").bean("myBean"));
    })
    .await;
    assert_eq!(
        Value::from("Bye World"),
        t.template
            .request_body("direct:start", "Hello Camel")
            .await
            .unwrap()
    );
    // AsyncEndpointRoutingSlipBean3Test
    let bean = returning(
        "doSomething",
        Value::from("async:hi:world,direct:foo"),
        routing_slip(),
    );
    let t = async_context_with_beans([("myBean", bean)], |r: &mut Routes| {
        r.add(
            from("direct:start")
                .to("mock:before")
                .to("log:before")
                .bean("myBean"),
        );
        r.add(
            from("direct:foo")
                .process_fn(|e| {
                    assert_eq!(&Value::from("Hi World"), e.message().body());
                    e.message_mut().set_body("Bye Camel");
                    Ok(())
                })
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

/// `AsyncEndpointRoutingSlipBeanNonBlockingTest`: the bean component (`to("bean:myBean")`)
/// routes with the slip, and the exchange waits for an asynchronous processor of the slip
/// without blocking: the test completes it after the send is pending.
#[tokio::test]
async fn test_async_endpoint_routing_slip_bean_non_blocking() {
    let (tx, rx) = tokio::sync::oneshot::channel::<String>();
    let rx = Arc::new(tokio::sync::Mutex::new(Some(rx)));
    let bean = returning(
        "doSomething",
        Value::from("direct:asyncRoute,mock:result"),
        routing_slip(),
    );
    let t = ContextTestSupport::with_beans_and_routes([("myBean", bean)], move |r: &mut Routes| {
        r.add(from("direct:start").to("bean:myBean"));
        let rx = rx.clone();
        let inner: SharedProcessor = Arc::new(async_processor_fn(move |e: &mut Exchange| {
            let rx = rx.clone();
            Box::pin(async move {
                let rx = rx.lock().await.take().expect("one exchange");
                let body = rx.await.expect("the test completes the exchange");
                e.message_mut().set_body(body);
                Ok(())
            })
        }));
        r.add(from("direct:asyncRoute").process(inner));
    })
    .await;
    t.mock("mock:result")
        .expected_bodies_received(["Bye Camel"]);
    let template = t.context.create_producer_template();
    let send =
        tokio::spawn(async move { template.request_body("direct:start", "Hello Camel").await });
    tokio::task::yield_now().await;
    assert!(
        !send.is_finished(),
        "the send waits for the asynchronous processor"
    );
    tx.send("Bye Camel".to_string()).unwrap();
    assert_eq!(Value::from("Bye Camel"), send.await.unwrap().unwrap());
    t.assert_mock_endpoints_satisfied().await;
}
