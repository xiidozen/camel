//! Ports of tests running with tracing: `issues.TracingStandbyTest`,
//! `issues.TracingStandbyNoRouteTest`, `TracePerRouteManualTest` (without the stream caching
//! of a route, not ported), `JoinRoutesTest` and `SplitWithEndTest` (the navigation of the
//! route processors has no equivalent).

use crate::support::ContextTestSupport;
use camel_bean::MethodBean;
use camel_core::api::processor::aggregation_fn;
use camel_core::prelude::*;
use std::sync::Arc;

#[tokio::test]
async fn test_tracing_standby() {
    // testEnableTracer
    let t = ContextTestSupport::new();
    t.context.set_tracing_standby(true);
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(from("direct:start").to("mock:result"));
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    let tracer = t.context.tracer().unwrap();
    t.mock("mock:result").expected_message_count(1);
    t.template
        .send_body("direct:start", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(0, tracer.trace_counter());
    t.reset_mocks();
    tracer.set_enabled(true);
    t.mock("mock:result").expected_message_count(1);
    t.template
        .send_body("direct:start", "Hello Tracer")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(1, tracer.trace_counter());
    // testAddRoute and TracingStandbyNoRouteTest: a route added after the start
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(from("direct:bye").to("mock:bye"));
        })
        .await
        .unwrap();
    tracer.set_enabled(false);
    tracer.reset_trace_counter();
    t.mock("mock:bye").expected_message_count(1);
    t.template
        .send_body("direct:bye", "Hello World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(0, tracer.trace_counter());
    t.reset_mocks();
    tracer.set_enabled(true);
    t.mock("mock:bye").expected_message_count(1);
    t.template
        .send_body("direct:bye", "Hello Tracer")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    assert_eq!(1, tracer.trace_counter());
}

#[tokio::test]
#[allow(deprecated)]
async fn test_trace_per_route() {
    let t = ContextTestSupport::with_routes(|r: &mut Routes| {
        r.add(from("direct:a").tracing().to("mock:a"));
        r.add(from("direct:b").no_tracing().to("mock:b"));
        r.add(from("direct:c").tracing().to("mock:c"));
    })
    .await;
    for m in ["mock:a", "mock:b", "mock:c"] {
        t.mock(m).expected_message_count(1);
    }
    t.template
        .send_body("direct:a", "Hello World")
        .await
        .unwrap();
    t.template.send_body("direct:b", "Bye World").await.unwrap();
    t.template
        .send_body("direct:c", "Gooday World")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
    // the routes a and c are traced
    assert_eq!(2, t.context.tracer().unwrap().trace_counter());
}

#[tokio::test]
async fn test_join_routes() {
    let t = ContextTestSupport::new();
    t.context.set_tracing(true);
    t.context
        .add_routes(|r: &mut Routes| {
            r.add(from("direct:a").choice(|c| {
                c.when(header("foo").is_equal_to("bar"), |w| w.to("direct:b"))
                    .when(header("foo").is_equal_to("cheese"), |w| w.to("direct:c"))
                    .otherwise(|o| o.to("direct:d"))
            }));
            for uri in ["direct:b", "direct:c", "direct:d"] {
                r.add(from(uri).to("mock:result"));
            }
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    t.mock("mock:result")
        .expected_bodies_received(["one", "two", "three"]);
    for (header, body) in [
        ("bar", "one"),
        ("cheese", "two"),
        ("somethingUndefined", "three"),
    ] {
        t.template
            .send_body_and_header("direct:a", body, "foo", header)
            .await
            .unwrap();
    }
    t.mock("mock:result").assert_is_satisfied().await;
}

#[tokio::test]
async fn test_split_with_end() {
    let t = ContextTestSupport::new();
    t.context.set_tracing(true);
    let bean = MethodBean::new("MySplitBean")
        .method("hi", |inv| {
            Ok(Value::from(format!("hi {}", inv.parameter(0))))
        })
        .into_value();
    t.context
        .add_routes(move |r: &mut Routes| {
            let strategy = Arc::new(aggregation_fn(
                |old: Option<Exchange>, new: Option<Exchange>| {
                    let Some(old) = old else { return Ok(new) };
                    let Some(mut new) = new else {
                        return Ok(Some(old));
                    };
                    let body = format!("{}@{}", old.message().body(), new.message().body());
                    new.message_mut().set_body(body);
                    Ok(Some(new))
                },
            ));
            r.add(
                from("direct:start")
                    .to("mock:start")
                    .split(body().tokenize(","), |s| {
                        s.bean_method(bean.clone(), "hi")
                            .to("mock:split")
                            .to("log:foo")
                    })
                    .aggregation_strategy(strategy)
                    .transform(body().prepend("last "))
                    .to("mock:last"),
            );
        })
        .await
        .unwrap();
    t.context.start().await.unwrap();
    t.mock("mock:start")
        .expected_bodies_received(["Hello,World,Moon"]);
    t.mock("mock:last")
        .expected_bodies_received(["last hi Hello@hi World@hi Moon"]);
    t.template
        .send_body("direct:start", "Hello,World,Moon")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}
