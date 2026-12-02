//! A strategy capable of applying interceptors to a processor (Java
//! `org.apache.camel.spi.Policy`), used by the policy EIP (`.policy(..)`).
//!
//! The processors are asynchronous in Rust, so a policy works well with the routing engine as
//! is: the wrapping processor awaits the wrapped one, and continues once it is done.
//!
//! # Examples
//!
//! ```
//! use camel_api::context::StandaloneContext;
//! use camel_api::exchange::Exchange;
//! use camel_api::processor::{block_on, processor_fn, BoxFuture, Processor, SharedProcessor};
//! use camel_api::error::CamelResult;
//! use camel_api::spi::policy::Policy;
//! use std::sync::Arc;
//!
//! /// Sets a header before and after the wrapped steps.
//! struct MyPolicy;
//!
//! struct Wrapped(SharedProcessor);
//!
//! impl Processor for Wrapped {
//!     fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
//!         Box::pin(async move {
//!             exchange.message_mut().set_header("policy", "was wrapped");
//!             self.0.process(exchange).await?;
//!             exchange.message_mut().set_header("policy", "finished");
//!             Ok(())
//!         })
//!     }
//! }
//!
//! impl Policy for MyPolicy {
//!     fn wrap(&self, _route_id: &str, processor: SharedProcessor) -> SharedProcessor {
//!         Arc::new(Wrapped(processor))
//!     }
//! }
//!
//! let steps: SharedProcessor = Arc::new(processor_fn(|_: &mut Exchange| Ok(())));
//! let p = MyPolicy.wrap("route1", steps);
//! let mut e = Exchange::new(StandaloneContext::shared());
//! block_on(p.process(&mut e)).unwrap();
//! assert_eq!("finished", e.message().header("policy").unwrap().to_string());
//! ```

use crate::processor::SharedProcessor;
use camel_util::value::{ObjectRef, Value};
use std::any::Any;
use std::sync::Arc;

/// A strategy capable of applying interceptors to a processor.
pub trait Policy: Send + Sync {
    /// Hook invoked before the wrap.
    ///
    /// This allows you to do any custom logic before the processor is wrapped. For example to
    /// manipulate the definition.
    ///
    /// # Arguments
    ///
    /// * `route_id` - the id of the route
    /// * `definition` - the processor definition of the policy node: a
    ///   `camel_core_model::processor::ProcessorDefinition` (downcast it, as Java casts the
    ///   `NamedNode`); its steps are created after this hook
    fn before_wrap(&self, route_id: &str, definition: &mut dyn Any) {
        let _ = (route_id, definition);
    }

    /// Wraps any applicable interceptors around the given processor.
    ///
    /// # Arguments
    ///
    /// * `route_id` - the id of the route
    /// * `processor` - the processor to be intercepted (the steps of the policy node)
    ///
    /// # Returns
    ///
    /// Either the original processor or a processor wrapped in one or more processors.
    fn wrap(&self, route_id: &str, processor: SharedProcessor) -> SharedProcessor;
}

/// A shared policy.
pub type SharedPolicy = Arc<dyn Policy>;

/// The policy as a value, to bind it in the registry (and refer to it by name with
/// `.policy("name", ..)`).
pub fn policy_value(policy: SharedPolicy) -> Value {
    Value::Object(ObjectRef::new(policy))
}

/// The policy held by a value of the registry (see [`policy_value`]).
pub fn policy_of(value: &Value) -> Option<SharedPolicy> {
    value.downcast_ref::<SharedPolicy>().cloned()
}
