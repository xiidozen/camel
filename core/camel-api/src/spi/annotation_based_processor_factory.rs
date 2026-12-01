//! Creates the processors of the EIP annotations of bean methods (Java
//! `org.apache.camel.spi.AnnotationBasedProcessorFactory`).
//!
//! The processors take their endpoints from the
//! [`CamelEvaluateExpressionResult`](crate::exchange_constants::EVALUATE_EXPRESSION_RESULT)
//! exchange property, which the bean processor sets before calling them: the result of the
//! method for the recipient list and the routing slip, or an
//! [`expression_value`](crate::processor::expression_value) calling the method again for each
//! step of the dynamic router.
//!
//! `camel-core-processor` provides the default factory, and `camel_core::default_context()`
//! adds it to the context as an `Arc<dyn AnnotationBasedProcessorFactory>` plugin
//! ([`context_plugin`](crate::context::context_plugin)).

use crate::annotations::{DynamicRouter, RecipientList, RoutingSlip};
use crate::context::CamelContext;
use crate::error::CamelResult;
use crate::processor::{ErrorHandlerWrapper, SharedProcessor};
use std::sync::Arc;

/// Service factory key.
pub const FACTORY: &str = "annotation-processor-factory";

/// Creates the processors of the EIP annotations of bean methods.
pub trait AnnotationBasedProcessorFactory: Send + Sync {
    /// Creates dynamic router processor from the configured annotation.
    ///
    /// # Arguments
    ///
    /// * `context` - the context
    /// * `annotation` - the annotation of the method
    /// * `error_handler` - the error handler each endpoint is sent to through (Java
    ///   `ErrorHandlerAware`), `None` for none
    ///
    /// # Errors
    ///
    /// Returns an error if the processor cannot be created.
    fn create_dynamic_router(
        &self,
        context: &Arc<dyn CamelContext>,
        annotation: &DynamicRouter,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor>;

    /// Creates recipient list processor from the configured annotation.
    ///
    /// # Arguments
    ///
    /// * `context` - the context
    /// * `annotation` - the annotation of the method
    /// * `error_handler` - the error handler each recipient is sent to through (Java
    ///   `ErrorHandlerAware`), `None` for none
    ///
    /// # Errors
    ///
    /// Returns an error if the processor cannot be created, such as a `NoSuchBeanException`
    /// for an aggregation strategy or an onPrepare processor not in the registry.
    fn create_recipient_list(
        &self,
        context: &Arc<dyn CamelContext>,
        annotation: &RecipientList,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor>;

    /// Creates routing slip processor from the configured annotation.
    ///
    /// # Arguments
    ///
    /// * `context` - the context
    /// * `annotation` - the annotation of the method
    /// * `error_handler` - the error handler each endpoint is sent to through (Java
    ///   `ErrorHandlerAware`), `None` for none
    ///
    /// # Errors
    ///
    /// Returns an error if the processor cannot be created.
    fn create_routing_slip(
        &self,
        context: &Arc<dyn CamelContext>,
        annotation: &RoutingSlip,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor>;
}
