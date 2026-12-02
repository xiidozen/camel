//! SPI for tracing messages (Java `org.apache.camel.spi.Tracer`).
//!
//! When tracing is enabled (`DefaultCamelContext::set_tracing`, or `.tracing()` on a route),
//! each step of the routes is wrapped in a tracing advice calling the tracer of the context
//! before the step (and after it, with the time taken when the step sent the exchange to an
//! endpoint), and before and after each route the exchange goes through.
//!
//! Not ported: the tracing of the routes created from rest or templates (Java
//! `traceRests`/`traceTemplates`, there are no such routes yet).

use crate::endpoint::SharedEndpoint;
use crate::exchange::Exchange;
use crate::named_node::NamedNode;
use crate::spi::event::{CamelEvent, EventNotifier};
use std::collections::HashMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// SPI for tracing messages.
pub trait Tracer: Send + Sync {
    /// Whether or not to trace the given processor definition.
    ///
    /// # Arguments
    ///
    /// * `definition` - the processor definition
    ///
    /// # Returns
    ///
    /// `true` to trace, `false` to skip tracing.
    fn should_trace(&self, definition: &dyn NamedNode) -> bool;

    /// Trace before the route (eg input to route).
    ///
    /// # Arguments
    ///
    /// * `route_id` - the id of the route
    /// * `endpoint_uri` - the uri of the endpoint the route consumes from
    /// * `exchange` - the exchange
    fn trace_before_route(&self, route_id: &str, endpoint_uri: &str, exchange: &Exchange);

    /// Trace before the given node.
    ///
    /// # Arguments
    ///
    /// * `node` - the node EIP
    /// * `exchange` - the exchange
    fn trace_before_node(&self, node: &dyn NamedNode, exchange: &Exchange);

    /// Trace after the given node.
    ///
    /// # Arguments
    ///
    /// * `node` - the node EIP
    /// * `exchange` - the exchange
    fn trace_after_node(&self, node: &dyn NamedNode, exchange: &Exchange) {
        let _ = (node, exchange);
    }

    /// Trace when an Exchange was sent to a given endpoint.
    ///
    /// # Arguments
    ///
    /// * `node` - the node EIP
    /// * `exchange` - the exchange
    /// * `endpoint` - the endpoint the exchange was sent to
    /// * `elapsed` - time taken
    fn trace_sent_node(
        &self,
        node: &dyn NamedNode,
        exchange: &Exchange,
        endpoint: &SharedEndpoint,
        elapsed: Duration,
    ) {
        let _ = (node, exchange, endpoint, elapsed);
    }

    /// Trace after the route (eg output from route).
    ///
    /// # Arguments
    ///
    /// * `route_id` - the id of the route
    /// * `endpoint_uri` - the uri of the endpoint the route consumes from
    /// * `exchange` - the exchange
    fn trace_after_route(&self, route_id: &str, endpoint_uri: &str, exchange: &Exchange);

    /// Number of traced messages.
    fn trace_counter(&self) -> u64;

    /// Reset trace counter.
    fn reset_trace_counter(&self);

    /// Whether the tracer is enabled.
    fn is_enabled(&self) -> bool;

    /// Whether the tracer is enabled.
    fn set_enabled(&self, enabled: bool);

    /// Whether the tracer is standby.
    ///
    /// If a tracer is in standby then the tracer is activated during startup and are ready to
    /// be enabled manually via JMX or calling the enabled method.
    fn is_standby(&self) -> bool;

    /// Whether the tracer is standby.
    ///
    /// If a tracer is in standby then the tracer is activated during startup and are ready to
    /// be enabled manually via JMX or calling the enabled method.
    fn set_standby(&self, standby: bool);

    /// Tracing pattern to match which node EIPs to trace. For example to match all To EIP nodes,
    /// use `to*`. The pattern matches by node and route id's Multiple patterns can be separated
    /// by comma.
    fn trace_pattern(&self) -> Option<String>;

    /// Tracing pattern to match which node EIPs to trace. For example to match all To EIP nodes,
    /// use `to*`. The pattern matches by node and route id's Multiple patterns can be separated
    /// by comma.
    fn set_trace_pattern(&self, trace_pattern: Option<&str>);

    /// Whether to include tracing of before/after routes to trace the input and responses of
    /// routes.
    fn is_trace_before_and_after_route(&self) -> bool;

    /// Whether to include tracing of before/after routes to trace the input and responses of
    /// routes.
    fn set_trace_before_and_after_route(&self, trace_before_and_after_route: bool);
}

/// A shared tracer.
pub type SharedTracer = Arc<dyn Tracer>;

/// Captures the endpoint an exchange was sent to while a step is traced (Java
/// `TraceAdviceEventNotifier`): the tracing advice calls [`before`](Self::before) and
/// [`after`](Self::after) around the step, and the notifier records the `ExchangeSending` events
/// of the exchanges being traced. One instance per context (see
/// [`CamelContext::trace_advice_notifier`](crate::context::CamelContext::trace_advice_notifier)).
#[derive(Default)]
pub struct TraceAdviceEventNotifier {
    /// The uri of the endpoint each traced exchange (by id) was last sent to.
    sent: Mutex<HashMap<String, Option<String>>>,
    tracked: AtomicUsize,
}

impl TraceAdviceEventNotifier {
    /// Starts capturing the sent events of the exchange.
    pub fn before(&self, exchange: &Exchange) {
        let mut sent = self.sent.lock().unwrap();
        if sent
            .insert(exchange.exchange_id().to_string(), None)
            .is_none()
        {
            self.tracked.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Stops capturing: the uri of the endpoint the exchange was sent to since
    /// [`before`](Self::before), if any.
    pub fn after(&self, exchange: &Exchange) -> Option<String> {
        let mut sent = self.sent.lock().unwrap();
        let uri = sent.remove(exchange.exchange_id())?;
        self.tracked.fetch_sub(1, Ordering::SeqCst);
        uri
    }
}

impl EventNotifier for TraceAdviceEventNotifier {
    fn notify(&self, event: &CamelEvent<'_>) {
        if let CamelEvent::ExchangeSending { exchange, endpoint } = event {
            if let Some(slot) = self.sent.lock().unwrap().get_mut(exchange.exchange_id()) {
                *slot = Some(endpoint.to_string());
            }
        }
    }

    fn is_enabled(&self, event: &CamelEvent<'_>) -> bool {
        // only when an exchange is traced
        matches!(event, CamelEvent::ExchangeSending { .. })
            && self.tracked.load(Ordering::SeqCst) > 0
    }
}
