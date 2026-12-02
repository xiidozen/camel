//! Ports of the tests of the intercept strategies (Java `InterceptStrategy`):
//! `CustomInterceptorRouteWithChildOutputTest`, `InterceptorStrategyOrderedTest`,
//! `InterceptorStrategyNotOrderedTest`, `ParentChildInterceptStrategyTest`,
//! `AuditInterceptorDelegateIssueTest`, `AuditInterceptorAsyncDelegateIssueTest`,
//! `SplitWithInterceptorTest`, `RecipientListWithInterceptorTest`,
//! `RoutingSlipWithInterceptorTest`, `DynamicRouterWithInterceptorTest`,
//! `AsyncEndpointCustomInterceptorTest` and `AsyncEndpointCustomAsyncInterceptorTest` (the
//! Java assertions on the threads have no equivalent on a tokio runtime, and the synchronous
//! and asynchronous Java interceptors are the same in Rust).

use crate::support::my_async::MyAsyncComponent;
use crate::support::ContextTestSupport;
use camel_core::api::error::ErrorKind;
use camel_core::api::exchange_constants::SLIP_ENDPOINT;
use camel_core::api::named_node::NamedNode;
use camel_core::api::processor::{expression_fn, BoxFuture, SharedProcessor};
use camel_core::api::spi::intercept_strategy::{InterceptStrategy, SharedInterceptStrategy};
use camel_core::model::processor::{Eip, ProcessorDefinition};
use camel_core::prelude::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

type Matcher = Box<dyn Fn(&dyn NamedNode) -> bool + Send + Sync>;

/// A strategy wrapping the matching nodes in a processor calling the target, with a count of
/// the calls and of the completions (the Java `DelegateAsyncProcessor` interceptors), and an
/// optional text appended to the `order` header.
struct Delegate {
    matches: Matcher,
    order_text: Option<&'static str>,
    order: i32,
    invoked: Arc<AtomicUsize>,
    done: Arc<AtomicUsize>,
}

impl Delegate {
    fn all() -> Self {
        Self::matching(|_| true)
    }

    fn matching(f: impl Fn(&dyn NamedNode) -> bool + Send + Sync + 'static) -> Self {
        Delegate {
            matches: Box::new(f),
            order_text: None,
            order: 0,
            invoked: Arc::new(AtomicUsize::new(0)),
            done: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn appending(text: &'static str, order: i32) -> Self {
        Delegate {
            order_text: Some(text),
            order,
            ..Self::all()
        }
    }
}

struct Wrapped {
    target: SharedProcessor,
    order_text: Option<&'static str>,
    invoked: Arc<AtomicUsize>,
    done: Arc<AtomicUsize>,
}

impl Processor for Wrapped {
    fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        Box::pin(async move {
            self.invoked.fetch_add(1, Ordering::SeqCst);
            if let Some(text) = self.order_text {
                let order = exchange
                    .message()
                    .header("order")
                    .map(|v| v.to_string())
                    .unwrap_or_default();
                exchange
                    .message_mut()
                    .set_header("order", format!("{order}{text}"));
            }
            let result = self.target.process(exchange).await;
            self.done.fetch_add(1, Ordering::SeqCst);
            result
        })
    }
}

impl InterceptStrategy for Delegate {
    fn wrap_processor_in_interceptors(
        &self,
        _context: &Arc<dyn CamelContext>,
        definition: &dyn NamedNode,
        target: SharedProcessor,
        _next_target: Option<SharedProcessor>,
    ) -> CamelResult<SharedProcessor> {
        if !(self.matches)(definition) {
            return Ok(target);
        }
        Ok(Arc::new(Wrapped {
            target,
            order_text: self.order_text,
            invoked: self.invoked.clone(),
            done: self.done.clone(),
        }))
    }

    fn order(&self) -> i32 {
        self.order
    }
}

fn eip(node: &dyn NamedNode) -> &Eip {
    &node
        .as_any()
        .downcast_ref::<ProcessorDefinition>()
        .expect("a processor definition")
        .eip
}

/// A context with the strategies, the beans and the routes, started.
async fn context_with(
    strategies: Vec<SharedInterceptStrategy>,
    routes: impl RouteBuilder,
) -> ContextTestSupport {
    let t = ContextTestSupport::new();
    for s in strategies {
        t.context.add_intercept_strategy(s);
    }
    t.context.add_routes(routes).await.unwrap();
    t.context.start().await.unwrap();
    t
}

/// Records the definitions it is given (`CustomInterceptorRouteWithChildOutputTest`).
#[derive(Default)]
struct Recorder(Mutex<Vec<(String, String)>>);

impl InterceptStrategy for Recorder {
    fn wrap_processor_in_interceptors(
        &self,
        _context: &Arc<dyn CamelContext>,
        definition: &dyn NamedNode,
        target: SharedProcessor,
        _next_target: Option<SharedProcessor>,
    ) -> CamelResult<SharedProcessor> {
        self.0
            .lock()
            .unwrap()
            .push((eip(definition).short_name().to_string(), definition.label()));
        Ok(target)
    }
}

#[tokio::test]
async fn test_custom_interceptor_route_with_child_output() {
    let recorder = Arc::new(Recorder::default());
    let t = context_with(vec![recorder.clone()], |r: &mut Routes| {
        r.add(
            from("direct:start")
                .split(body().tokenize(","), |s| {
                    s.log("Spltted ${body}").to("mock:child")
                })
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:child").expected_message_count(3);
    t.mock("mock:result").expected_message_count(1);
    t.template.send_body("direct:start", "A,B,C").await.unwrap();
    t.assert_mock_endpoints_satisfied().await;
    let defs = recorder.0.lock().unwrap().clone();
    assert_eq!(4, defs.len(), "{defs:?}");
    assert_eq!("log", defs[0].0);
    assert_eq!(("to".to_string(), "to[mock:child]".to_string()), defs[1]);
    assert_eq!("split", defs[2].0);
    assert_eq!(("to".to_string(), "to[mock:result]".to_string()), defs[3]);
}

#[tokio::test]
async fn test_interceptor_strategy_ordered_and_not_ordered() {
    // InterceptorStrategyOrderedTest: bar (order 2) is added first, foo (order 1) is invoked
    // first
    let strategies: Vec<SharedInterceptStrategy> = vec![
        Arc::new(Delegate::appending("2", 2)),
        Arc::new(Delegate::appending("1", 1)),
    ];
    let t = context_with(strategies, |r: &mut Routes| {
        r.add(from("direct:start").to("mock:result"));
    })
    .await;
    t.mock("mock:result")
        .expected_bodies_received(["Hello World"]);
    t.mock("mock:result")
        .expected_header_received("order", "12");
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // InterceptorStrategyNotOrderedTest: in the order they are added
    let strategies: Vec<SharedInterceptStrategy> = vec![
        Arc::new(Delegate::appending("foo", 0)),
        Arc::new(Delegate::appending("bar", 0)),
    ];
    let t = context_with(strategies, |r: &mut Routes| {
        r.add(from("direct:start").to("mock:result"));
    })
    .await;
    t.mock("mock:result")
        .expected_header_received("order", "foobar");
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}

/// Records `Parent <parent> -> target <node>` (the id when custom, else the label).
#[derive(Default)]
struct ParentChild(Mutex<Vec<String>>);

impl InterceptStrategy for ParentChild {
    fn wrap_processor_in_interceptors(
        &self,
        _context: &Arc<dyn CamelContext>,
        node: &dyn NamedNode,
        target: SharedProcessor,
        _next_target: Option<SharedProcessor>,
    ) -> CamelResult<SharedProcessor> {
        let name = |n: &dyn NamedNode| {
            if n.has_custom_id_assigned() {
                n.id().unwrap()
            } else {
                n.label()
            }
        };
        let parent = node.parent().map(name).unwrap_or_default();
        self.0
            .lock()
            .unwrap()
            .push(format!("Parent {parent} -> target {}", name(node)));
        Ok(target)
    }
}

#[tokio::test]
async fn test_parent_child_intercept_strategy() {
    let strategy = Arc::new(ParentChild::default());
    let t = context_with(vec![strategy.clone()], |r: &mut Routes| {
        r.add(
            from("direct:start")
                .route_id("route")
                .to("mock:a")
                .id("task-a")
                .choice(|c| {
                    c.when(simple("${body} contains 'Camel'"), |w| {
                        w.to("mock:b").id("task-b").to("mock:c").id("task-c")
                    })
                    .when(simple("${body} contains 'Donkey'"), |w| {
                        w.to("mock:d").id("task-d")
                    })
                    .otherwise(|o| o.to("mock:e").id("task-e"))
                })
                .id("choice")
                .to("mock:done"),
        );
    })
    .await;
    for (m, n) in [
        ("mock:done", 1),
        ("mock:a", 1),
        ("mock:b", 1),
        ("mock:c", 1),
        ("mock:d", 0),
        ("mock:e", 0),
    ] {
        t.mock(m).expected_message_count(n);
    }
    t.template
        .send_body("direct:start", "Hello Camel")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(
        vec![
            "Parent route -> target task-a",
            "Parent choice -> target task-b",
            "Parent choice -> target task-c",
            "Parent choice -> target task-d",
            "Parent choice -> target task-e",
            "Parent route -> target choice",
            "Parent route -> target to[mock:done]",
        ],
        *strategy.0.lock().unwrap()
    );
}

/// `AuditInterceptorDelegateIssueTest` and `AuditInterceptorAsyncDelegateIssueTest`.
#[tokio::test]
async fn test_audit_interceptor_delegate() {
    let strategy = Arc::new(Delegate::all());
    let t = context_with(vec![strategy.clone()], |r: &mut Routes| {
        r.on_exception(
            on_exception(ErrorKind::IllegalArgument)
                .handled(true)
                .to("mock:handled"),
        );
        r.error_handler(dead_letter_channel("mock:dead").maximum_redeliveries(1));
        r.add(from("direct:start").to("mock:result"));
        r.add(from("direct:iae").throw_exception(CamelError::illegal_argument("Damn")));
    })
    .await;
    // testOk
    for (m, n) in [
        ("mock:result", 1),
        ("mock:handled", 0),
        ("mock:error", 0),
        ("mock:dead", 0),
    ] {
        t.mock(m).expected_message_count(n);
    }
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert!(strategy.invoked.load(Ordering::SeqCst) > 0);
    // testILE
    strategy.invoked.store(0, Ordering::SeqCst);
    t.reset_mocks();
    for (m, n) in [
        ("mock:result", 0),
        ("mock:handled", 1),
        ("mock:error", 0),
        ("mock:dead", 0),
    ] {
        t.mock(m).expected_message_count(n);
    }
    t.template
        .send_body("direct:iae", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert!(strategy.invoked.load(Ordering::SeqCst) > 0);
}

/// The EIP is completed once, whatever the number of messages it sends
/// (`SplitWithInterceptorTest`, `RecipientListWithInterceptorTest`,
/// `RoutingSlipWithInterceptorTest` and `DynamicRouterWithInterceptorTest`).
#[tokio::test]
async fn test_eips_with_interceptor_done_once() {
    // SplitWithInterceptorTest
    let strategy = Arc::new(Delegate::matching(|n| matches!(eip(n), Eip::Split { .. })));
    let t = context_with(vec![strategy.clone()], |r: &mut Routes| {
        r.add(
            from("direct:start")
                .split(body().tokenize(","), |s| s.to("log:line").to("mock:line"))
                .to("mock:result"),
        );
    })
    .await;
    for (body, lines) in [("Hello World", 1), ("Hello World,Bye World", 2)] {
        strategy.done.store(0, Ordering::SeqCst);
        t.reset_mocks();
        t.mock("mock:line").expected_message_count(lines);
        t.template.send_body("direct:start", body).await.unwrap();
        t.assert_mock_endpoints_satisfied().await;
        assert_eq!(
            1,
            strategy.done.load(Ordering::SeqCst),
            "Done method shall be called only once"
        );
    }
    // RecipientListWithInterceptorTest and RoutingSlipWithInterceptorTest
    for recipient_list in [true, false] {
        let strategy = Arc::new(Delegate::matching(move |n| match eip(n) {
            Eip::RecipientList { .. } => recipient_list,
            Eip::RoutingSlip { .. } => !recipient_list,
            _ => false,
        }));
        let t = context_with(vec![strategy.clone()], move |r: &mut Routes| {
            let start = from("direct:start");
            let start = if recipient_list {
                start.recipient_list(header("slip"))
            } else {
                start.routing_slip(header("slip"))
            };
            r.add(start.to("mock:result"));
            r.add(from("direct:foo").to("log:foo").to("mock:foo"));
            r.add(from("direct:bar").to("log:bar").to("mock:bar"));
        })
        .await;
        for (slip, bar) in [("direct:foo", 0), ("direct:foo,direct:bar", 1)] {
            strategy.done.store(0, Ordering::SeqCst);
            t.reset_mocks();
            for (m, n) in [("mock:foo", 1), ("mock:bar", bar), ("mock:result", 1)] {
                t.mock(m).expected_message_count(n);
            }
            t.template
                .send_body_and_header("direct:start", "Hello World", "slip", slip)
                .await
                .unwrap();
            t.assert_mock_endpoints_satisfied().await;
            assert_eq!(
                1,
                strategy.done.load(Ordering::SeqCst),
                "Done method shall be called only once ({slip})"
            );
        }
    }
    // DynamicRouterWithInterceptorTest
    let strategy = Arc::new(Delegate::matching(|n| {
        matches!(eip(n), Eip::DynamicRouter { .. })
    }));
    let slip = expression_fn(|e: &Exchange| {
        let previous = e.property(SLIP_ENDPOINT).map(|v| v.to_string());
        Ok(match previous {
            None => Value::from("direct:foo"),
            Some(p) if e.message().body().as_str() == Some("Bye World") && p.contains("foo") => {
                Value::from("direct:bar")
            }
            Some(_) => Value::Null,
        })
    });
    let slip: camel_core::api::processor::SharedExpression = Arc::new(slip);
    let t = context_with(vec![strategy.clone()], move |r: &mut Routes| {
        r.add(
            from("direct:start")
                .dynamic_router(slip.clone())
                .to("mock:result"),
        );
        r.add(from("direct:foo").to("log:foo").to("mock:foo"));
        r.add(from("direct:bar").to("log:bar").to("mock:bar"));
    })
    .await;
    for (body, bar) in [("Hello World", 0), ("Bye World", 1)] {
        strategy.done.store(0, Ordering::SeqCst);
        t.reset_mocks();
        for (m, n) in [("mock:foo", 1), ("mock:bar", bar), ("mock:result", 1)] {
            t.mock(m).expected_message_count(n);
        }
        t.template.send_body("direct:start", body).await.unwrap();
        t.assert_mock_endpoints_satisfied().await;
        assert_eq!(
            1,
            strategy.done.load(Ordering::SeqCst),
            "Done method shall be called only once ({body})"
        );
    }
}

/// `AsyncEndpointCustomInterceptorTest` and `AsyncEndpointCustomAsyncInterceptorTest`.
#[tokio::test]
async fn test_async_endpoint_custom_interceptor() {
    fn noop(_: &mut Exchange) -> CamelResult<()> {
        Ok(())
    }
    let strategy = Arc::new(Delegate::all());
    let t = ContextTestSupport::new();
    t.context
        .add_component("async", Arc::new(MyAsyncComponent))
        .unwrap();
    t.context.add_intercept_strategy(strategy.clone());
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(
                from("direct:start")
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
    assert_eq!(8, strategy.invoked.load(Ordering::SeqCst));
}
