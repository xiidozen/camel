//! The default tracer (Java `DefaultTracer`): logs the exchanges before each traced step and
//! before and after each route, with the `org.apache.camel.Tracing` logger at info level.
//!
//! A line is `<arrow> [<route id>] [<node label>] <exchange>`, the arrow being `*-->` when an
//! exchange starts in its original route, `--->` when it enters another route, `*<--` and `<---`
//! when it leaves them, and blank before a step.

use camel_api::endpoint::SharedEndpoint;
use camel_api::exchange::Exchange;
use camel_api::named_node::NamedNode;
use camel_api::spi::exchange_formatter::ExchangeFormatter;
use camel_api::spi::tracer::Tracer;
use camel_support::exchange_formatter::DefaultExchangeFormatter;
use camel_support::pattern_helper::match_pattern;
use camel_util::string_helper::limit_length;
use camel_util::uri_support::sanitize_uri;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, RwLock};
use std::time::Duration;

/// The name of the logger of the traces (a fixed logger name so easy to spot).
pub const TRACING_LOGGER: &str = "org.apache.camel.Tracing";

/// The default tracer.
///
/// # Examples
///
/// ```
/// use camel_api::spi::tracer::Tracer;
/// use camel_base_engine::tracer::DefaultTracer;
///
/// let tracer = DefaultTracer::new();
/// assert!(tracer.is_enabled());
/// tracer.set_trace_pattern(Some("to*,myRoute"));
/// assert_eq!(Some("to*,myRoute".to_string()), tracer.trace_pattern());
/// assert_eq!(0, tracer.trace_counter());
/// ```
pub struct DefaultTracer {
    enabled: AtomicBool,
    standby: AtomicBool,
    trace_before_and_after_route: AtomicBool,
    trace_counter: AtomicU64,
    trace_pattern: RwLock<Option<String>>,
    exchange_formatter: RwLock<Arc<dyn ExchangeFormatter>>,
}

impl Default for DefaultTracer {
    fn default() -> Self {
        Self::new()
    }
}

/// Java `String.format("%-4.4s [%-12.12s] [%-33.33s]", ...)`.
fn tracing_output(arrow: &str, route_id: &str, label: &str) -> String {
    format!("{arrow:<4.4} [{route_id:<12.12}] [{label:<33.33}]")
}

impl DefaultTracer {
    /// A tracer, enabled, showing the exchange id and the headers of the exchanges on one line.
    pub fn new() -> Self {
        let formatter = DefaultExchangeFormatter {
            show_exchange_id: true,
            show_exchange_pattern: false,
            multiline: false,
            show_headers: true,
            ..Default::default()
        };
        DefaultTracer {
            enabled: AtomicBool::new(true),
            standby: AtomicBool::new(false),
            trace_before_and_after_route: AtomicBool::new(true),
            trace_counter: AtomicU64::new(0),
            trace_pattern: RwLock::new(None),
            exchange_formatter: RwLock::new(Arc::new(formatter)),
        }
    }

    /// The formatter of the exchanges.
    pub fn exchange_formatter(&self) -> Arc<dyn ExchangeFormatter> {
        self.exchange_formatter.read().unwrap().clone()
    }

    /// Sets the formatter of the exchanges.
    pub fn set_exchange_formatter(&self, formatter: Arc<dyn ExchangeFormatter>) {
        *self.exchange_formatter.write().unwrap() = formatter;
    }

    /// Logs the trace (Java `dumpTrace`).
    fn dump_trace(&self, out: &str) {
        log::info!(target: TRACING_LOGGER, "{out}");
    }

    /// Whether the node, or its route, matches one of the patterns (Java `shouldTracePattern`).
    fn should_trace_pattern(definition: &dyn NamedNode, patterns: &str) -> bool {
        // the nodes without an id match by their short name (Java generates their ids from it)
        let id = definition.id().unwrap_or_else(|| definition.short_name());
        let route_id = route_id_of(definition);
        patterns.split(',').any(|pattern| {
            // match either route id, or node id
            match_pattern(&id, pattern)
                || route_id
                    .as_deref()
                    .is_some_and(|r| r != id && match_pattern(r, pattern))
        })
    }

    /// Java `"from[" + URISupport.sanitizeUri(StringHelper.limitLength(uri, 50) + "]")`.
    fn route_label(endpoint_uri: &str) -> String {
        format!(
            "from[{}",
            sanitize_uri(&format!("{}]", limit_length(endpoint_uri, 50)))
        )
    }
}

/// The id of the route of the node (Java `CamelContextHelper.getRouteId`): the id of its top
/// level ancestor, the route.
fn route_id_of(node: &dyn NamedNode) -> Option<String> {
    let mut current = node.parent()?;
    while let Some(p) = current.parent() {
        current = p;
    }
    if current.short_name() == "route" {
        current.id()
    } else {
        None
    }
}

impl Tracer for DefaultTracer {
    fn should_trace(&self, definition: &dyn NamedNode) -> bool {
        if !self.enabled.load(Ordering::Relaxed) {
            return false;
        }
        let pattern = match self.trace_pattern.read().unwrap().as_deref() {
            Some(patterns) => Self::should_trace_pattern(definition, patterns),
            None => true,
        };
        log::trace!(
            "Should trace evaluated {:?} -> pattern: {pattern}",
            definition.id()
        );
        pattern
    }

    fn trace_before_route(&self, route_id: &str, endpoint_uri: &str, exchange: &Exchange) {
        if !self.trace_before_and_after_route.load(Ordering::Relaxed) {
            return;
        }
        // the sanitizeUri takes a very long time for very long string and the format cuts this
        // to 33 characters, anyway: cut this to 50 characters
        let label = Self::route_label(endpoint_uri);
        // the arrow has a * if its a new exchange that is starting
        let original = exchange.from_route_id() == Some(route_id);
        let arrow = if original { "*-->" } else { "--->" };
        let data = self.exchange_formatter().format(exchange);
        self.dump_trace(&format!(
            "{} {data}",
            tracing_output(arrow, route_id, &label)
        ));
    }

    fn trace_before_node(&self, node: &dyn NamedNode, exchange: &Exchange) {
        if self.should_trace(node) {
            self.trace_counter.fetch_add(1, Ordering::Relaxed);
            let route_id = exchange.route_id().unwrap_or_default();
            // we need to avoid leak the sensible information here: cut to 50 characters before
            // sanitizing (the format cuts it to 33 characters anyway)
            let label = sanitize_uri(&limit_length(&node.label(), 50));
            let data = self.exchange_formatter().format(exchange);
            self.dump_trace(&format!(
                "{} {data}",
                tracing_output("   ", route_id, &label)
            ));
        }
    }

    fn trace_sent_node(
        &self,
        node: &dyn NamedNode,
        exchange: &Exchange,
        endpoint: &SharedEndpoint,
        elapsed: Duration,
    ) {
        if !self.trace_before_and_after_route.load(Ordering::Relaxed) {
            return;
        }
        // skip non-remote endpoints
        if !endpoint.is_remote() {
            return;
        }
        if self.should_trace(node) {
            let route_id = exchange.route_id().unwrap_or_default();
            let failed = exchange.is_failed();
            let data = format!(
                "Sent {} took {} (url={})",
                if failed { "failed" } else { "success" },
                camel_util::time_utils::print_duration_precise(
                    i64::try_from(elapsed.as_millis()).unwrap_or(i64::MAX),
                    true
                ),
                endpoint.endpoint_uri()
            );
            self.dump_trace(&format!("{} {data}", tracing_output("   ", route_id, "")));
        }
    }

    fn trace_after_route(&self, route_id: &str, endpoint_uri: &str, exchange: &Exchange) {
        if !self.trace_before_and_after_route.load(Ordering::Relaxed) {
            return;
        }
        let label = Self::route_label(endpoint_uri);
        // the arrow has a * if its an exchange that is done
        let original = exchange.from_route_id() == Some(route_id);
        let arrow = if original { "*<--" } else { "<---" };
        let data = self.exchange_formatter().format(exchange);
        self.dump_trace(&format!(
            "{} {data}",
            tracing_output(arrow, route_id, &label)
        ));
    }

    fn trace_counter(&self) -> u64 {
        self.trace_counter.load(Ordering::Relaxed)
    }

    fn reset_trace_counter(&self) {
        self.trace_counter.store(0, Ordering::Relaxed);
    }

    fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Relaxed);
    }

    fn is_standby(&self) -> bool {
        self.standby.load(Ordering::Relaxed)
    }

    fn set_standby(&self, standby: bool) {
        self.standby.store(standby, Ordering::Relaxed);
    }

    fn trace_pattern(&self) -> Option<String> {
        self.trace_pattern.read().unwrap().clone()
    }

    fn set_trace_pattern(&self, trace_pattern: Option<&str>) {
        *self.trace_pattern.write().unwrap() = trace_pattern.map(str::to_string);
    }

    fn is_trace_before_and_after_route(&self) -> bool {
        self.trace_before_and_after_route.load(Ordering::Relaxed)
    }

    fn set_trace_before_and_after_route(&self, trace_before_and_after_route: bool) {
        self.trace_before_and_after_route
            .store(trace_before_and_after_route, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_tracing_output_pads_and_cuts() {
        assert_eq!(
            "*--> [route1      ] [from[direct://start]             ]",
            tracing_output("*-->", "route1", "from[direct://start]")
        );
        assert_eq!(
            "     [abcdefghijkl] [123456789012345678901234567890123]",
            tracing_output(
                "",
                "abcdefghijklmnop",
                "1234567890123456789012345678901234567890"
            )
        );
    }

    #[test]
    fn test_route_label() {
        assert_eq!(
            "from[direct:start]",
            DefaultTracer::route_label("direct:start")
        );
    }
}
