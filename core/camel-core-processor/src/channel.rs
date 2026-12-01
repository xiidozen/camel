//! The advices of the channel of each step of a route (Java `CamelInternalProcessor` advices
//! added by `DefaultChannel`).

use camel_api::error::CamelResult;
use camel_api::exchange::Exchange;
use camel_api::processor::{BoxFuture, Processor, SharedProcessor};
use std::time::Duration;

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
