//! The purpose of this interface is to allow an implementation to wrap processors in a route
//! with interceptors (Java `org.apache.camel.spi.InterceptStrategy`). For example, a possible
//! usecase is to gather performance statistics at the processor's level.
//!
//! Each step of a route is wrapped by the strategies of the context
//! (`DefaultCamelContext::add_intercept_strategy`) and of its route, when the route is
//! created. The processors are asynchronous in Rust, so an interceptor works well with the
//! routing engine as is: it awaits the target, and continues once it is done.
//!
//! # Examples
//!
//! ```
//! use camel_api::context::{CamelContext, StandaloneContext};
//! use camel_api::error::CamelResult;
//! use camel_api::named_node::NamedNode;
//! use camel_api::processor::SharedProcessor;
//! use camel_api::spi::intercept_strategy::InterceptStrategy;
//! use std::sync::{Arc, Mutex};
//!
//! /// Records the labels of the nodes, without wrapping them.
//! #[derive(Default)]
//! struct Recorder(Mutex<Vec<String>>);
//!
//! impl InterceptStrategy for Recorder {
//!     fn wrap_processor_in_interceptors(
//!         &self,
//!         _context: &Arc<dyn CamelContext>,
//!         definition: &dyn NamedNode,
//!         target: SharedProcessor,
//!         _next_target: Option<SharedProcessor>,
//!     ) -> CamelResult<SharedProcessor> {
//!         self.0.lock().unwrap().push(definition.label());
//!         Ok(target)
//!     }
//! }
//! # let _ = Recorder::default();
//! ```

use crate::context::CamelContext;
use crate::error::CamelResult;
use crate::named_node::NamedNode;
use crate::processor::SharedProcessor;
use std::sync::Arc;

/// Wraps the processors of a route with interceptors.
pub trait InterceptStrategy: Send + Sync {
    /// Give implementor an opportunity to wrap the target processor in a route.
    ///
    /// # Arguments
    ///
    /// * `context` - Camel context
    /// * `definition` - the model this interceptor represents
    /// * `target` - the processor to be wrapped
    /// * `next_target` - the next processor to be routed to: the processor of the step when
    ///   `target` is already wrapped by another strategy, else `None`
    ///
    /// # Returns
    ///
    /// The processor wrapped with an interceptor or not wrapped.
    ///
    /// # Errors
    ///
    /// The strategy can fail the creation of the route.
    fn wrap_processor_in_interceptors(
        &self,
        context: &Arc<dyn CamelContext>,
        definition: &dyn NamedNode,
        target: SharedProcessor,
        next_target: Option<SharedProcessor>,
    ) -> CamelResult<SharedProcessor>;

    /// The order of the strategy (Java `Ordered.getOrder()`; `0` for a strategy that is not
    /// ordered): the strategy with the lowest order is invoked first (it wraps the others).
    fn order(&self) -> i32 {
        0
    }
}

/// A shared intercept strategy.
pub type SharedInterceptStrategy = Arc<dyn InterceptStrategy>;

impl std::fmt::Debug for dyn InterceptStrategy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "InterceptStrategy[order: {}]", self.order())
    }
}
