//! The advices of the channel of each step of a route (Java `CamelInternalProcessor` advices
//! added by `DefaultChannel`).

use camel_api::error::CamelResult;
use camel_api::exchange::Exchange;
use camel_api::named_node::NamedNode;
use camel_api::processor::{BoxFuture, Processor, SharedProcessor};
use camel_api::spi::synchronization::{SharedSynchronization, Synchronization};
use camel_api::spi::tracer::{SharedTracer, TraceAdviceEventNotifier};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Advice for delaying (Java `DelayerAdvice`): delays the exchange before the step, to slow
/// the route down to better observe what is occurring (the delayer of the route or the
/// context). The delay is a tokio sleep: no thread is blocked.
///
/// # Examples
///
/// ```
/// use camel_api::context::StandaloneContext;
/// use camel_api::exchange::Exchange;
/// use camel_api::processor::{processor_fn, Processor};
/// use camel_core_processor::channel::DelayerAdvice;
/// use std::sync::Arc;
/// use std::time::{Duration, Instant};
///
/// let step = Arc::new(processor_fn(|e: &mut Exchange| {
///     e.message_mut().set_body("done");
///     Ok(())
/// }));
/// let p = DelayerAdvice::new(20, step);
/// let mut e = Exchange::new(StandaloneContext::shared());
/// let start = Instant::now();
/// let runtime = tokio::runtime::Builder::new_current_thread().enable_time().build().unwrap();
/// runtime.block_on(p.process(&mut e)).unwrap();
/// assert!(start.elapsed() >= Duration::from_millis(20));
/// assert_eq!("done", e.message().body().to_string());
/// ```
pub struct DelayerAdvice {
    delay: u64,
    processor: SharedProcessor,
}

impl DelayerAdvice {
    /// The step, delayed by `delay` millis.
    pub fn new(delay: u64, processor: SharedProcessor) -> Self {
        DelayerAdvice { delay, processor }
    }
}

impl Processor for DelayerAdvice {
    fn start_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        self.processor.start_processor()
    }

    fn stop_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        self.processor.stop_processor()
    }

    fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        Box::pin(async move {
            log::trace!("Sleeping for: {} millis", self.delay);
            tokio::time::sleep(Duration::from_millis(self.delay)).await;
            self.processor.process(exchange).await
        })
    }
}

/// Traces the exchange after the route (Java `TracingAdvice.TracingAfterRoute`): added once
/// per route to the traced exchanges (one instance per route, so
/// [`Exchange::contains_on_completion`] finds it, as Java matches it by route id).
pub struct TracingAfterRoute {
    tracer: SharedTracer,
    route_id: String,
    endpoint_uri: String,
}

impl TracingAfterRoute {
    /// The callback tracing the route with the id, consuming from the endpoint.
    pub fn new(tracer: SharedTracer, route_id: &str, endpoint_uri: &str) -> Self {
        TracingAfterRoute {
            tracer,
            route_id: route_id.to_string(),
            endpoint_uri: endpoint_uri.to_string(),
        }
    }
}

impl Synchronization for TracingAfterRoute {
    fn on_complete<'a>(&'a self, _exchange: &'a mut Exchange) -> BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }

    fn on_failure<'a>(&'a self, _exchange: &'a mut Exchange) -> BoxFuture<'a, ()> {
        Box::pin(std::future::ready(()))
    }

    fn on_after_route<'a>(
        &'a self,
        route_id: &'a str,
        exchange: &'a mut Exchange,
    ) -> BoxFuture<'a, ()> {
        if route_id == self.route_id {
            self.tracer
                .trace_after_route(&self.route_id, &self.endpoint_uri, exchange);
        }
        Box::pin(std::future::ready(()))
    }
}

/// Advice for tracing (Java `TracingAdvice`): traces the route the first time a traced step of
/// it is reached, the step before it is processed, and the endpoint it sent the exchange to.
pub struct TracingAdvice {
    tracer: SharedTracer,
    node: Arc<dyn NamedNode>,
    after_route: Option<Arc<TracingAfterRoute>>,
    notifier: Option<Arc<TraceAdviceEventNotifier>>,
    processor: SharedProcessor,
}

impl TracingAdvice {
    /// Traces the step of the node with the tracer.
    ///
    /// # Arguments
    ///
    /// * `tracer` - the tracer
    /// * `node` - the node of the step
    /// * `after_route` - the callback of the route of the step (shared by its steps), `None` to
    ///   not trace the route
    /// * `notifier` - captures the endpoint the step sends to, `None` to not trace it
    /// * `processor` - the step
    pub fn new(
        tracer: SharedTracer,
        node: Arc<dyn NamedNode>,
        after_route: Option<Arc<TracingAfterRoute>>,
        notifier: Option<Arc<TraceAdviceEventNotifier>>,
        processor: SharedProcessor,
    ) -> Self {
        TracingAdvice {
            tracer,
            node,
            after_route,
            notifier,
            processor,
        }
    }
}

impl Processor for TracingAdvice {
    fn start_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        self.processor.start_processor()
    }

    fn stop_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        self.processor.stop_processor()
    }

    fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        Box::pin(async move {
            if !self.tracer.is_enabled() {
                return self.processor.process(exchange).await;
            }
            // to capture if the exchange was sent to an endpoint during this step
            if let Some(n) = &self.notifier {
                n.before(exchange);
            }
            if let Some(after_route) = &self.after_route {
                // add before route and after route tracing but only once per route
                let sync: SharedSynchronization = after_route.clone();
                if !exchange.contains_on_completion(&sync) {
                    self.tracer.trace_before_route(
                        &after_route.route_id,
                        &after_route.endpoint_uri,
                        exchange,
                    );
                    exchange.add_on_completion(sync);
                }
            }
            self.tracer.trace_before_node(self.node.as_ref(), exchange);
            let watch = Instant::now();
            let result = self.processor.process(exchange).await;
            let sent = self.notifier.as_ref().and_then(|n| n.after(exchange));
            if let Some(uri) = sent {
                if let Ok(endpoint) = exchange.context().endpoint(&uri) {
                    self.tracer.trace_sent_node(
                        self.node.as_ref(),
                        exchange,
                        &endpoint,
                        watch.elapsed(),
                    );
                }
            }
            self.tracer.trace_after_node(self.node.as_ref(), exchange);
            result
        })
    }
}
