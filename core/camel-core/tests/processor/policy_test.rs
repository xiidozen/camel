//! Ports of the tests of the policy EIP: `PolicyPerProcessorTest`, `PolicyPerRouteTest`,
//! `DefinitionPolicyPerProcessorTest` and `AsyncEndpointPolicyTest` (the Java assertions on the
//! threads have no equivalent on a tokio runtime).

use crate::support::my_async::async_context_with_beans;
use crate::support::ContextTestSupport;
use camel_core::api::processor::{BoxFuture, SharedProcessor};
use camel_core::api::spi::policy::{policy_value, Policy, SharedPolicy};
use camel_core::model::expression::ExpressionDefinition;
use camel_core::model::processor::{Eip, ProcessorDefinition};
use std::any::Any;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use camel_core::prelude::*;

/// The Java `MyPolicy`: sets the header named as the policy to `was wrapped` before the steps,
/// and to the `after` text once they are done.
struct MyPolicy {
    name: &'static str,
    after: Option<&'static str>,
    invoked: Arc<AtomicUsize>,
    /// `DefinitionPolicyPerProcessorTest`: changes the constant of the first `setBody`.
    alter_body: bool,
}

impl MyPolicy {
    fn new(name: &'static str, after: Option<&'static str>) -> Arc<Self> {
        Arc::new(MyPolicy {
            name,
            after,
            invoked: Arc::new(AtomicUsize::new(0)),
            alter_body: false,
        })
    }

    fn invoked(&self) -> usize {
        self.invoked.load(Ordering::SeqCst)
    }
}

struct Wrapped {
    name: &'static str,
    after: Option<&'static str>,
    invoked: Arc<AtomicUsize>,
    processor: SharedProcessor,
}

impl Processor for Wrapped {
    fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        Box::pin(async move {
            self.invoked.fetch_add(1, Ordering::SeqCst);
            exchange.message_mut().set_header(self.name, "was wrapped");
            self.processor.process(exchange).await?;
            if let Some(after) = self.after {
                exchange.message_mut().set_header(self.name, after);
            }
            Ok(())
        })
    }
}

impl Policy for MyPolicy {
    fn before_wrap(&self, _route_id: &str, definition: &mut dyn Any) {
        if !self.alter_body {
            return;
        }
        let def = definition
            .downcast_mut::<ProcessorDefinition>()
            .expect("a processor definition");
        let Eip::Policy { steps, .. } = &mut def.eip else {
            panic!("a policy node")
        };
        let Eip::SetBody(e) = &mut steps[0].eip else {
            panic!("a setBody")
        };
        *e = ExpressionDefinition::from(constant("body was altered"));
    }

    fn wrap(&self, _route_id: &str, processor: SharedProcessor) -> SharedProcessor {
        Arc::new(Wrapped {
            name: self.name,
            after: self.after,
            invoked: self.invoked.clone(),
            processor,
        })
    }
}

fn bean(policy: &Arc<MyPolicy>) -> Value {
    let shared: SharedPolicy = policy.clone();
    policy_value(shared)
}

#[tokio::test]
async fn test_policy_per_processor() {
    let finished = Some("police finished execution");
    let (foo, bar) = (
        MyPolicy::new("foo", finished),
        MyPolicy::new("bar", finished),
    );
    let t = ContextTestSupport::with_beans_and_routes(
        [("foo", bean(&foo)), ("bar", bean(&bar))],
        |r: &mut Routes| {
            r.add(
                from("direct:start")
                    .policy("foo", |p| p.to("mock:foo"))
                    .policy("bar", |p| p.to("mock:bar"))
                    .to("mock:result"),
            );
        },
    )
    .await;
    t.mock("mock:foo").expected_message_count(1);
    t.mock("mock:foo")
        .expected_header_received("foo", "was wrapped");
    t.mock("mock:bar").expected_message_count(1);
    t.mock("mock:bar")
        .expected_header_received("foo", "police finished execution");
    t.mock("mock:bar")
        .expected_header_received("bar", "was wrapped");
    t.mock("mock:result").expected_message_count(1);
    t.mock("mock:result")
        .expected_header_received("foo", "police finished execution");
    t.mock("mock:result")
        .expected_header_received("bar", "police finished execution");
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(1, foo.invoked(), "Should only be invoked 1 time");
    assert_eq!(1, bar.invoked(), "Should only be invoked 1 time");
}

/// `PolicyPerRouteTest` and, with an async endpoint in the policy, `AsyncEndpointPolicyTest`.
#[tokio::test]
async fn test_policy_per_route() {
    for with_async in [false, true] {
        let foo = MyPolicy::new("foo", Some("policy finished execution"));
        let t = async_context_with_beans([("foo", bean(&foo))], move |r: &mut Routes| {
            r.add(from("direct:start").policy("foo", move |p| {
                let p = p.to("mock:foo");
                let p = if with_async {
                    p.to("async:bye:camel")
                } else {
                    p
                };
                p.to("mock:bar").to("mock:result")
            }));
            r.add(
                from("direct:send")
                    .to("mock:before")
                    .to("log:before")
                    .to("direct:start")
                    .to("log:after")
                    .to("mock:after")
                    .to("mock:response"),
            );
        })
        .await;
        for m in ["mock:foo", "mock:bar", "mock:result"] {
            t.mock(m).expected_message_count(1);
            t.mock(m).expected_header_received("foo", "was wrapped");
        }
        t.mock("mock:response").expected_message_count(1);
        t.mock("mock:response")
            .expected_header_received("foo", "policy finished execution");
        t.template
            .send_body("direct:send", "Hello World")
            .await
            .unwrap();
        t.assert_mock_endpoints_satisfied().await;
        assert_eq!(1, foo.invoked(), "Should only be invoked 1 time");
    }
}

#[tokio::test]
async fn test_definition_policy_per_processor() {
    let foo = Arc::new(MyPolicy {
        name: "foo",
        after: None,
        invoked: Arc::new(AtomicUsize::new(0)),
        alter_body: true,
    });
    let t = ContextTestSupport::with_beans_and_routes([("foo", bean(&foo))], |r: &mut Routes| {
        r.add(from("direct:start").policy("foo", |p| {
            p.set_body(constant("body not altered")).to("mock:foo")
        }));
    })
    .await;
    t.mock("mock:foo").expected_message_count(1);
    t.mock("mock:foo")
        .expected_header_received("foo", "was wrapped");
    t.mock("mock:foo")
        .expected_bodies_received(["body was altered"]);
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(1, foo.invoked(), "Should only be invoked 1 time");
}

#[tokio::test]
async fn test_policy_instance_and_missing_ref() {
    // a policy given in Rust code (Java `.policy(policy)`)
    let foo = MyPolicy::new("foo", Some("done"));
    let shared: SharedPolicy = foo.clone();
    let t = ContextTestSupport::with_routes(move |r: &mut Routes| {
        r.add(
            from("direct:start")
                .policy(shared.clone(), |p| p.to("mock:foo"))
                .to("mock:result"),
        );
    })
    .await;
    t.mock("mock:foo")
        .expected_header_received("foo", "was wrapped");
    t.mock("mock:result")
        .expected_header_received("foo", "done");
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // a policy bean not in the registry fails the route creation
    let t = ContextTestSupport::new();
    let e = t
        .context
        .add_routes(|r: &mut Routes| {
            r.add(from("direct:start").policy("missing", |p| p.to("mock:foo")));
        })
        .await
        .unwrap_err();
    assert!(e.to_string().contains("missing"), "{e}");
}

/// A step recording its lifecycle.
#[derive(Default)]
struct Lifecycle {
    started: std::sync::atomic::AtomicBool,
    stopped: std::sync::atomic::AtomicBool,
}

impl Processor for Lifecycle {
    fn start_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        self.started.store(true, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn stop_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        self.stopped.store(true, Ordering::SeqCst);
        Box::pin(async { Ok(()) })
    }

    fn process<'a>(&'a self, _exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        Box::pin(async { Ok(()) })
    }
}

/// The steps of the policy are started and stopped with the route although the processor of
/// the policy does not forward its lifecycle (Java `WrapProcessor`).
#[tokio::test]
async fn test_policy_steps_lifecycle() {
    let foo = MyPolicy::new("foo", None);
    let step = Arc::new(Lifecycle::default());
    let s: SharedProcessor = step.clone();
    let t =
        ContextTestSupport::with_beans_and_routes([("foo", bean(&foo))], move |r: &mut Routes| {
            r.add(from("direct:start").policy("foo", |p| p.process(s.clone())));
        })
        .await;
    assert!(step.started.load(Ordering::SeqCst));
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    assert_eq!(1, foo.invoked());
    t.context.stop().await.unwrap();
    assert!(step.stopped.load(Ordering::SeqCst));
}
