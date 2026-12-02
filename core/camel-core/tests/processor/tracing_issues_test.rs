//! Ports of tests running with tracing: `onexception.OnExceptionFromChoiceTest`,
//! `intercept.InterceptFromWhenTest`, `issues.SetHeaderInDoCatchIssueTest`,
//! `issues.TryCatchWithSplitIssueTest` and `issues.OnExceptionContinuedIssueTest`.

use crate::support::ContextTestSupport;
use camel_bean::{processor_value, MethodBean};
use camel_core::api::error::ErrorType;
use camel_core::api::exchange_constants::EXCEPTION_CAUGHT;
use camel_core::api::processor::{processor_fn, SharedProcessor};
use camel_core::prelude::*;
use std::sync::Arc;

const TECH: &str = "org.apache.camel.processor.onexception.MyTechnicalException";
const FUNC: &str = "org.apache.camel.processor.onexception.MyFunctionalException";

/// A started context with tracing, the beans and the routes.
async fn traced<'a>(
    beans: impl IntoIterator<Item = (&'a str, Value)>,
    routes: impl RouteBuilder,
) -> ContextTestSupport {
    let t = ContextTestSupport::new();
    t.context.set_tracing(true);
    t.bind_beans(beans);
    t.context.add_routes(routes).await.unwrap();
    t.context.start().await.unwrap();
    t
}

#[tokio::test]
async fn test_on_exception_from_choice() {
    // Java MyServiceBean.validateOrder
    let bean = MethodBean::new("MyServiceBean").method("validateOrder", |inv| {
        let payload = inv.parameter(0).to_string();
        if payload.contains("Tech") {
            Err(CamelError::new(ErrorKind::General, "Damm a tech problem").with_subtype(TECH))
        } else if payload.contains("Func") {
            Err(CamelError::new(ErrorKind::General, "Damm a func problem").with_subtype(FUNC))
        } else {
            Ok(Value::from("James"))
        }
    });
    let t = traced([("myServiceBean", bean.into_value())], |r: &mut Routes| {
        r.error_handler(dead_letter_channel("mock:error"));
        r.on_exception(
            on_exception(TECH)
                .maximum_redeliveries(0)
                .handled(true)
                .to("mock:tech"),
        );
        r.on_exception(
            on_exception(FUNC)
                .maximum_redeliveries(0)
                .handled(true)
                .to("mock:func"),
        );
        r.add(from("direct:start").choice(|c| {
            c.when(simple("${bean:myServiceBean} == 'James'"), |w| {
                w.to("mock:when")
            })
            .otherwise(|o| o.to("mock:otherwise"))
        }));
    })
    .await;
    for (user, expected) in [
        ("James", "mock:when"),
        ("Func", "mock:func"),
        ("Tech", "mock:tech"),
    ] {
        t.reset_mocks();
        for m in [
            "mock:error",
            "mock:func",
            "mock:tech",
            "mock:when",
            "mock:otherwise",
        ] {
            t.mock(m).expected_message_count(i32::from(m == expected));
        }
        t.template
            .send_body(
                "direct:start",
                format!("<order><type>myType</type><user>{user}</user></order>"),
            )
            .await
            .unwrap();
        t.assert_mock_endpoints_satisfied().await;
    }
}

#[tokio::test]
async fn test_intercept_from_when() {
    let t = traced([], |r: &mut Routes| {
        r.intercept_from(None, |i| {
            i.on_when(simple("${body} contains 'Goofy'"))
                .to("mock:goofy")
                .stop()
        });
        r.add(from("direct:start").to("mock:end"));
    })
    .await;
    for (body, goofy) in [("Hello World!", 0), ("Hello Goofy", 1)] {
        t.reset_mocks();
        t.mock("mock:goofy").expected_message_count(goofy);
        t.mock("mock:end").expected_message_count(1 - goofy);
        t.template.send_body("direct:start", body).await.unwrap();
        t.assert_mock_endpoints_satisfied().await;
    }
}

#[tokio::test]
async fn test_set_header_in_do_catch() {
    let noop: SharedProcessor = Arc::new(processor_fn(|_: &mut Exchange| Ok(())));
    let b: SharedProcessor = Arc::new(processor_fn(|e: &mut Exchange| {
        match e.message().body().to_string().as_str() {
            "ExchangeTimedOutException" => Err(CamelError::new(
                ErrorKind::ExchangeTimedOut,
                "The OUT message was not received within: 1 millis",
            )),
            "Exception" => Err(CamelError::new(ErrorKind::General, "")),
            _ => Ok(()),
        }
    }));
    let beans = [
        ("A", processor_value(noop.clone())),
        ("B", processor_value(b)),
        ("C", processor_value(noop)),
    ];
    let t = traced(beans, |r: &mut Routes| {
        r.add(
            from("direct:start")
                .do_try(|t| {
                    t.to("bean:A")
                        .set_header("CamelJmsDestinationName", constant("queue:outQueue"))
                        .to_with_pattern(ExchangePattern::InOut, "bean:B")
                        .set_header("Status", constant("CamsResponse"))
                        .do_catch(ErrorKind::ExchangeTimedOut, |c| {
                            c.set_header("Status", constant("TimeOut"))
                        })
                        .do_catch(ErrorType::Any, |c| {
                            c.set_header("Status", constant("ExceptionGeneral"))
                        })
                })
                .to("bean:C")
                .transform(body()),
        );
    })
    .await;
    for (body, status) in [
        ("", "CamsResponse"),
        ("ExchangeTimedOutException", "TimeOut"),
        ("Exception", "ExceptionGeneral"),
    ] {
        let mut exchange = Exchange::new(t.context.as_shared());
        exchange.set_pattern(ExchangePattern::InOut);
        exchange.message_mut().set_body(body);
        let exchange = t.template.send("direct:start", exchange).await.unwrap();
        assert_eq!(
            Some(&Value::from(status)),
            exchange.message().header("Status"),
            "{body}"
        );
    }
}

#[tokio::test]
async fn test_try_catch_with_split() {
    // Java GenerateError.dummyException
    let error = MethodBean::new("GenerateError").method("dummyException", |inv| {
        let payload = inv.parameter(0).to_string();
        if payload == "James" {
            return Err(CamelError::illegal_argument("This is a dummy error James!"));
        }
        Ok(Value::from(format!("Hi {payload}")))
    });
    let t = traced([("error", error.into_value())], |r: &mut Routes| {
        r.add(from("direct:start").split(body().tokenize("@"), |s| {
            s.do_try(|t| {
                t.to("bean:error")
                    .to("mock:result")
                    .do_catch(ErrorType::Any, |c| c.to("mock:error"))
                    .do_finally(|f| f.to("mock:foo").to("mock:bar"))
            })
        }));
    })
    .await;
    for (body, results) in [
        ("Claus@James@Willem", vec!["Hi Claus", "Hi Willem"]),
        ("James", vec![]),
    ] {
        t.reset_mocks();
        let error = t.mock("mock:error");
        error.expected_bodies_received(["James"]);
        error.message_matches(0, exchange_property(EXCEPTION_CAUGHT).is_not_null());
        if results.is_empty() {
            t.mock("mock:result").expected_message_count(0);
        } else {
            t.mock("mock:result").expected_bodies_received(results);
        }
        t.template.send_body("direct:start", body).await.unwrap();
        t.assert_mock_endpoints_satisfied().await;
        let received = error.received_exchanges();
        let caught =
            camel_core::processor::try_catch::exception_caught(&received[0]).expect("an error");
        assert!(caught.is(ErrorKind::IllegalArgument), "{caught:?}");
    }
}

#[tokio::test]
async fn test_on_exception_continued() {
    const ORDER_FAILED: &str =
        "org.apache.camel.issues.OnExceptionContinuedIssueTest$OrderFailedException";
    let t = ContextTestSupport::with_routes(|r: &mut Routes| {
        r.error_handler(
            dead_letter_channel("direct:dead")
                .redelivery_delay(0)
                .maximum_redeliveries(2),
        );
        r.on_exception(
            on_exception(ORDER_FAILED)
                .maximum_redeliveries(0)
                .continued(true),
        );
        r.add(from("direct:dead").to("log:dead").to("mock:dead"));
        r.add(
            from("direct:order")
                .to("mock:one")
                .process_fn(|_| {
                    Err(
                        CamelError::new(ErrorKind::General, "First Processor Failure")
                            .with_subtype(ORDER_FAILED),
                    )
                })
                .to("mock:two")
                .process_fn(|_| Ok(()))
                .to("mock:three")
                .process_fn(|_| {
                    Err(CamelError::new(
                        ErrorKind::Runtime,
                        "Some Runtime Exception",
                    ))
                })
                .to("mock:four")
                .process_fn(|_| Ok(())),
        );
    })
    .await;
    for (m, n) in [
        ("mock:dead", 1),
        ("mock:one", 1),
        ("mock:two", 1),
        ("mock:three", 1),
        ("mock:four", 0),
    ] {
        t.mock(m).expected_message_count(n);
    }
    t.template
        .request_body("direct:order", "Camel in Action")
        .await
        .unwrap();
    t.assert_mock_endpoints_satisfied().await;
}
