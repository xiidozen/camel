//! Ports of `AsyncEndpointCustomRoutePolicyTest`, `AsyncEndpointEventNotifierTest`,
//! `AsyncEndpointEventNotifierSendingTest` and `AsyncDeadLetterChannelExecutorServiceRefTest`,
//! with the `async:` test component (the Java assertions on the threads have no equivalent on a
//! tokio runtime).

use crate::support::my_async::MyAsyncComponent;
use crate::support::{await_until, ContextTestSupport};
use camel_core::api::route::SharedRoute;
use camel_core::api::spi::event::{
    CamelEvent, EventNotifierSupport, EventType, SharedEventNotifier,
};
use camel_core::api::spi::route_policy::{RoutePolicy, SharedRoutePolicy};
use camel_core::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// Stops the consumer of the route after the second exchange.
#[derive(Default)]
struct MyCustomRoutePolicy {
    invoked: AtomicUsize,
    stopped: AtomicBool,
}

impl RoutePolicy for MyCustomRoutePolicy {
    fn on_exchange_done(&self, route: &SharedRoute, _exchange: &Exchange) {
        if self.invoked.fetch_add(1, Ordering::SeqCst) + 1 >= 2 {
            self.stopped.store(true, Ordering::SeqCst);
            if let Some(consumer) = route.consumer() {
                camel_core::support::route_policy_support::stop_consumer(consumer);
            }
        }
    }
}

/// A started context with the `async` component, the event notifier (added before the routes,
/// as Java `createCamelContext`) and the routes.
async fn context(
    notifier: Option<SharedEventNotifier>,
    routes: impl RouteBuilder,
) -> ContextTestSupport {
    let t = ContextTestSupport::new();
    t.context
        .add_component("async", Arc::new(MyAsyncComponent))
        .unwrap();
    if let Some(n) = notifier {
        t.context.add_event_notifier(n);
    }
    t.context.add_routes(routes).await.unwrap();
    t.context.start().await.unwrap();
    t
}

#[tokio::test]
async fn test_async_endpoint_custom_route_policy() {
    let policy = Arc::new(MyCustomRoutePolicy::default());
    let p: SharedRoutePolicy = policy.clone();
    let t = context(None, move |r: &mut Routes| {
        r.add(
            from("direct:start")
                .route_id("foo")
                .route_policy(p.clone())
                .to("mock:before")
                .to("log:before")
                .to("async:bye:camel")
                .to("log:after")
                .to("mock:after")
                .to("mock:result"),
        );
    })
    .await;
    let mock = t.mock("mock:result");
    mock.expected_bodies_received(["Bye Camel"]);
    t.mock("mock:before")
        .expected_bodies_received(["Hello Camel"]);
    t.mock("mock:after").expected_bodies_received(["Bye Camel"]);
    assert_eq!(
        Value::from("Bye Camel"),
        t.template
            .request_body("direct:start", "Hello Camel")
            .await
            .unwrap()
    );
    t.assert_mock_endpoints_satisfied().await;
    mock.reset();
    mock.expected_message_count(1);
    t.template.send_body("direct:start", "stop").await.unwrap();
    mock.assert_is_satisfied().await;
    let stopped = || policy.stopped.load(Ordering::SeqCst);
    await_until(Duration::from_secs(1), stopped).await;
    assert!(stopped(), "Should be stopped");
}

#[tokio::test]
async fn test_async_endpoint_event_notifier() {
    let time = Arc::new(Mutex::new(None::<Duration>));
    let tm = time.clone();
    let notifier = EventNotifierSupport::new(move |event: &CamelEvent<'_>| {
        if let CamelEvent::ExchangeSent {
            endpoint,
            time_taken,
            ..
        } = event
        {
            if endpoint.starts_with("async") {
                *tm.lock().unwrap() = Some(*time_taken);
            }
        }
    });
    let t = context(Some(Arc::new(notifier)), |r: &mut Routes| {
        r.add(
            from("direct:start")
                .to("mock:before")
                .to("async:bye:camel?delay=250")
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:before")
        .expected_bodies_received(["Hello Camel"]);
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
    let delta = time.lock().unwrap().expect("Should count down");
    assert!(
        delta > Duration::from_millis(200),
        "Should take about 250 millis sec, was: {delta:?}"
    );
}

#[tokio::test]
async fn test_async_endpoint_event_notifier_sending() {
    let events = Arc::new(Mutex::new(Vec::<EventType>::new()));
    let ev = events.clone();
    let notifier = EventNotifierSupport::new(move |event: &CamelEvent<'_>| {
        let t = event.event_type();
        if matches!(t, EventType::ExchangeSending | EventType::ExchangeSent) {
            ev.lock().unwrap().push(t);
        }
    });
    let t = context(Some(Arc::new(notifier)), |r: &mut Routes| {
        r.add(
            from("direct:start")
                .to("mock:before")
                .to("async:bye:camel?delay=250")
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:before")
        .expected_bodies_received(["Hello Camel"]);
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
    use EventType::{ExchangeSending as Sending, ExchangeSent as Sent};
    // the template sending to direct:start, then the three endpoints of the route, then the
    // template sent
    assert_eq!(
        vec![Sending, Sending, Sent, Sending, Sent, Sending, Sent, Sent],
        *events.lock().unwrap()
    );
}

/// `AsyncDeadLetterChannelExecutorServiceRefTest` (the Java `executorServiceRef` of the error
/// handler, the thread pool of the scheduled redeliveries, has no equivalent: the redelivery
/// delays are tokio timers).
#[tokio::test]
async fn test_async_dead_letter_channel_executor_service_ref() {
    let t = context(None, |r: &mut Routes| {
        r.error_handler(
            dead_letter_channel("mock:dead")
                .maximum_redeliveries(2)
                .redelivery_delay(0)
                .log_stack_trace(false),
        );
        r.add(
            from("direct:in")
                .threads_pool(2)
                .to("mock:foo")
                .process_fn(|_| {
                    Err(CamelError::new(
                        ErrorKind::General,
                        "Forced exception by unit test",
                    ))
                }),
        );
    })
    .await;
    t.mock("mock:foo").expected_bodies_received(["Hello World"]);
    t.mock("mock:dead").expected_message_count(1);
    t.template
        .request_body("direct:in", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}
