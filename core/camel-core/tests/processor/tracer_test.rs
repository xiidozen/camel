//! Ports of the tracer tests: `TracerConfigurationTest`, `TraceDelayerTest`,
//! `SimpleProcessorTraceableTest` (the Java `Traceable` label has no equivalent),
//! `TraceInterceptorTest`, `DefaultTracerTraceCounterConcurrencyTest`,
//! `component.seda.TracingWithDelayTest` and `AsyncEndpointWithTracingTest` (the Java
//! assertions on the threads have no equivalent on a tokio runtime), and Rust tests of what the
//! tracer is called with.

use crate::support::my_async::MyAsyncComponent;
use crate::support::ContextTestSupport;
use camel_core::api::endpoint::SharedEndpoint;
use camel_core::api::named_node::NamedNode;
use camel_core::api::spi::tracer::{SharedTracer, Tracer};
use camel_core::prelude::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// A started context with tracing, the `async` component and the routes.
async fn traced(routes: impl RouteBuilder) -> ContextTestSupport {
    let t = ContextTestSupport::new();
    t.context.set_tracing(true);
    t.context
        .add_component("async", Arc::new(MyAsyncComponent))
        .unwrap();
    t.context.add_routes(routes).await.unwrap();
    t.context.start().await.unwrap();
    t
}

#[tokio::test]
async fn test_tracer_configuration() {
    let t = traced(|r: &mut Routes| {
        r.add(from("direct:start").to("mock:result"));
    })
    .await;
    t.mock("mock:result")
        .expected_bodies_received(["Hello World"]);
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // one traced step
    assert_eq!(1, t.context.tracer().unwrap().trace_counter());
}

#[tokio::test]
async fn test_trace_delayer_and_traceable_processor() {
    // TraceDelayerTest
    let t = traced(|r: &mut Routes| {
        r.add(
            from("direct:start")
                .delay(constant(1000))
                .to("mock:foo")
                .to("mock:result"),
        );
        // SimpleProcessorTraceableTest
        r.add(from("direct:processor").process_fn(|e| {
            e.message_mut().set_body("Bye World");
            Ok(())
        }));
    })
    .await;
    t.mock("mock:result").expected_message_count(1);
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(
        Value::from("Bye World"),
        t.template
            .request_body("direct:processor", "Hello World")
            .await
            .unwrap()
    );
}

#[tokio::test]
async fn test_trace_interceptor() {
    let t = traced(|r: &mut Routes| {
        r.add(
            from("direct:start")
                .route_id("foo")
                .process_fn(|_| Ok(()))
                .to("mock:foo")
                .to("direct:bar"),
        );
        r.add(from("direct:bar").route_id("bar").to("mock:bar"));
    })
    .await;
    t.mock("mock:foo").expected_message_count(2);
    t.mock("mock:bar").expected_message_count(2);
    t.template
        .send_body_and_header("direct:start", "Hello London", "to", "James")
        .await
        .unwrap();
    t.template
        .send_body_and_header(
            "direct:start",
            "This is Copenhagen calling",
            "from",
            "Claus",
        )
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_trace_counter_concurrency_and_reset() {
    const TASKS: usize = 8;
    const MESSAGES_PER_TASK: usize = 250;
    let t = traced(|r: &mut Routes| {
        r.add(from("direct:start").to("mock:result"));
    })
    .await;
    t.mock("mock:result")
        .expected_message_count((TASKS * MESSAGES_PER_TASK) as i32);
    let mut tasks = Vec::new();
    for _ in 0..TASKS {
        let template = t.context.create_producer_template();
        tasks.push(tokio::spawn(async move {
            for _ in 0..MESSAGES_PER_TASK {
                template.send_body("direct:start", "msg").await.unwrap();
            }
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    t.assert_mock_endpoints_satisfied().await;
    let tracer = t.context.tracer().unwrap();
    assert_eq!(
        (TASKS * MESSAGES_PER_TASK) as u64,
        tracer.trace_counter(),
        "Trace counter must equal total messages"
    );
    // resetTraceCounterShouldClearCount
    tracer.reset_trace_counter();
    assert_eq!(0, tracer.trace_counter());
}

#[tokio::test]
async fn test_tracing_with_delay() {
    let t = traced(|r: &mut Routes| {
        r.add(
            from("direct:start")
                .delay(constant(10))
                .to("mock:a")
                .process_fn(|_| Ok(()))
                .to("mock:b")
                .to_d("direct:c")
                .to("mock:result")
                .transform(simple("${body}${body}")),
        );
        r.add(
            from("direct:c")
                .transform(constant("Bye World"))
                .to("mock:c"),
        );
    })
    .await;
    t.mock("mock:result")
        .expected_bodies_received(["Bye World"]);
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

#[tokio::test]
async fn test_async_endpoint_with_tracing() {
    let t = ContextTestSupport::new();
    t.context
        .add_component("async", Arc::new(MyAsyncComponent))
        .unwrap();
    t.context
        .add_routes(|r: &mut Routes| {
            // enable tracing to ensure it works using async API
            r.add(
                from("direct:start")
                    .trace(true)
                    .to("mock:before")
                    .to("log:before")
                    .process_fn(|_| Ok(()))
                    .to("async:bye:camel")
                    .process_fn(|_| Ok(()))
                    .to("log:after")
                    .to("mock:after")
                    .to("mock:result"),
            );
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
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
    // the route traces, the context does not
    assert_eq!(8, t.context.tracer().unwrap().trace_counter());
}

/// Records the calls of the tracer.
#[derive(Default)]
struct RecordingTracer {
    calls: Mutex<Vec<String>>,
    counter: AtomicU64,
    disabled: AtomicBool,
}

impl RecordingTracer {
    fn record(&self, call: String) {
        self.calls.lock().unwrap().push(call);
    }
}

impl Tracer for RecordingTracer {
    fn should_trace(&self, _definition: &dyn NamedNode) -> bool {
        true
    }

    fn trace_before_route(&self, route_id: &str, endpoint_uri: &str, exchange: &Exchange) {
        let original = exchange.from_route_id() == Some(route_id);
        self.record(format!(
            "{} {route_id} {endpoint_uri}",
            if original { "*-->" } else { "--->" }
        ));
    }

    fn trace_before_node(&self, node: &dyn NamedNode, _exchange: &Exchange) {
        self.counter.fetch_add(1, Ordering::SeqCst);
        // without the address of the processor of a process step (process[Processor@0x..])
        let label = node.label();
        let label = label.split("[Processor@").next().unwrap_or_default();
        self.record(format!("node {label}"));
    }

    fn trace_sent_node(
        &self,
        node: &dyn NamedNode,
        _exchange: &Exchange,
        endpoint: &SharedEndpoint,
        _elapsed: Duration,
    ) {
        self.record(format!("sent {} {}", node.label(), endpoint.endpoint_uri()));
    }

    fn trace_after_route(&self, route_id: &str, _endpoint_uri: &str, exchange: &Exchange) {
        let original = exchange.from_route_id() == Some(route_id);
        self.record(format!(
            "{} {route_id}",
            if original { "*<--" } else { "<---" }
        ));
    }

    fn trace_counter(&self) -> u64 {
        self.counter.load(Ordering::SeqCst)
    }

    fn reset_trace_counter(&self) {
        self.counter.store(0, Ordering::SeqCst);
    }

    fn is_enabled(&self) -> bool {
        !self.disabled.load(Ordering::SeqCst)
    }

    fn set_enabled(&self, enabled: bool) {
        self.disabled.store(!enabled, Ordering::SeqCst);
    }

    fn is_standby(&self) -> bool {
        false
    }

    fn set_standby(&self, _standby: bool) {}

    fn trace_pattern(&self) -> Option<String> {
        None
    }

    fn set_trace_pattern(&self, _trace_pattern: Option<&str>) {}

    fn is_trace_before_and_after_route(&self) -> bool {
        true
    }

    fn set_trace_before_and_after_route(&self, _trace_before_and_after_route: bool) {}
}

/// The tracer traces each route once (before and after), each step before it is processed,
/// and the endpoint a step sent to.
#[tokio::test]
async fn test_tracer_calls() {
    let tracer = Arc::new(RecordingTracer::default());
    let t = ContextTestSupport::new();
    let shared: SharedTracer = tracer.clone();
    t.context.set_tracer(shared);
    t.context.set_tracing(true);
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(
                from("direct:start")
                    .route_id("foo")
                    .process_fn(|_| Ok(()))
                    .to("mock:foo")
                    .to("direct:bar"),
            );
            r.add(from("direct:bar").route_id("bar").to("mock:bar"));
            // not traced
            r.add(
                from("direct:quiet")
                    .route_id("quiet")
                    .trace(false)
                    .to("mock:quiet"),
            );
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    t.template.send_body("direct:start", "Hello").await.unwrap();
    t.template.send_body("direct:quiet", "Hello").await.unwrap();
    assert_eq!(
        vec![
            "*--> foo direct:start",
            "node process",
            "node to[mock:foo]",
            "sent to[mock:foo] mock://foo",
            "node to[direct:bar]",
            "---> bar direct:bar",
            "node to[mock:bar]",
            "sent to[mock:bar] mock://bar",
            "<--- bar",
            "*<-- foo",
        ],
        *tracer.calls.lock().unwrap()
    );
    // a disabled tracer does not trace
    tracer.calls.lock().unwrap().clear();
    tracer.set_enabled(false);
    t.template.send_body("direct:start", "Hello").await.unwrap();
    assert!(tracer.calls.lock().unwrap().is_empty());
}

/// The routes are traced with the tracer on standby, once it is enabled.
#[tokio::test]
async fn test_tracing_standby_and_pattern() {
    let t = ContextTestSupport::new();
    t.context.set_tracing_standby(true);
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(
                from("direct:start")
                    .route_id("foo")
                    .to("mock:a")
                    .id("a1")
                    .to("mock:b")
                    .id("b1"),
            );
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    let tracer = t.context.tracer().unwrap();
    assert!(tracer.is_standby());
    t.template.send_body("direct:start", "Hello").await.unwrap();
    assert_eq!(0, tracer.trace_counter(), "standby");
    tracer.set_enabled(true);
    t.template.send_body("direct:start", "Hello").await.unwrap();
    assert_eq!(2, tracer.trace_counter());
    // only the nodes matching the pattern
    tracer.reset_trace_counter();
    t.context.set_tracing_pattern(Some("a*"));
    t.template.send_body("direct:start", "Hello").await.unwrap();
    assert_eq!(1, tracer.trace_counter());
    // the route id matches all its nodes
    tracer.reset_trace_counter();
    t.context.set_tracing_pattern(Some("foo"));
    t.template.send_body("direct:start", "Hello").await.unwrap();
    assert_eq!(2, tracer.trace_counter());
}
