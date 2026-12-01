//! The default factory of the processors of the EIP annotations of bean methods (Java
//! `DefaultAnnotationBasedProcessorFactory`).

use crate::dynamic::RecipientListProcessor;
use crate::multicast::MulticastConfig;
use crate::routing::RoutingSlipProcessor;
use camel_api::annotations::{DynamicRouter, RecipientList, RoutingSlip};
use camel_api::context::CamelContext;
use camel_api::error::{CamelError, CamelResult};
use camel_api::processor::{
    ConstantExpression, ErrorHandlerWrapper, Processor, SharedAggregationStrategy,
    SharedExpression, SharedProcessor,
};
use camel_api::spi::annotation_based_processor_factory::AnnotationBasedProcessorFactory;
use camel_api::spi::registry::lookup_bean;
use camel_util::value::Value;
use std::sync::Arc;
use std::time::Duration;

/// The expression of the annotation processors: none, they take their endpoints from the
/// `CamelEvaluateExpressionResult` property (Java passes no expression).
fn no_expression() -> SharedExpression {
    Arc::new(ConstantExpression(Value::Null))
}

/// The bean of the registry (Java `CamelContextHelper.mandatoryLookup`).
fn mandatory_lookup<T: Clone + Send + Sync + 'static>(
    context: &Arc<dyn CamelContext>,
    name: &str,
    java_type: &str,
) -> CamelResult<T> {
    let not_found = || CamelError::no_such_bean_of_type(Some(name), java_type);
    let registry = context.registry().ok_or_else(not_found)?;
    lookup_bean::<T>(registry.as_ref(), name)
        .map(|b| (*b).clone())
        .ok_or_else(not_found)
}

/// Creates the recipient list, routing slip and dynamic router of annotated bean methods.
///
/// # Examples
///
/// ```
/// use camel_api::annotations::RecipientList;
/// use camel_api::context::StandaloneContext;
/// use camel_api::spi::annotation_based_processor_factory::AnnotationBasedProcessorFactory;
/// use camel_core_processor::annotation_factory::DefaultAnnotationBasedProcessorFactory;
///
/// let context = StandaloneContext::shared();
/// let annotation = RecipientList { aggregation_strategy: "missing".into(), ..Default::default() };
/// let e = DefaultAnnotationBasedProcessorFactory
///     .create_recipient_list(&context, &annotation, None)
///     .err()
///     .unwrap();
/// // the aggregation strategy is not in the registry
/// assert!(e.to_string().contains("missing"), "{e}");
/// ```
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultAnnotationBasedProcessorFactory;

impl AnnotationBasedProcessorFactory for DefaultAnnotationBasedProcessorFactory {
    fn create_dynamic_router(
        &self,
        _context: &Arc<dyn CamelContext>,
        annotation: &DynamicRouter,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor> {
        let mut p =
            RoutingSlipProcessor::dynamic_router(no_expression(), Some(&annotation.delimiter))
                .with_ignore_invalid_endpoints(annotation.ignore_invalid_endpoints);
        if let Some(w) = error_handler {
            p = p.with_error_handler_wrapper(w);
        }
        Ok(Arc::new(p))
    }

    fn create_recipient_list(
        &self,
        context: &Arc<dyn CamelContext>,
        annotation: &RecipientList,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor> {
        let strategy = if annotation.aggregation_strategy.is_empty() {
            None
        } else {
            Some(mandatory_lookup::<SharedAggregationStrategy>(
                context,
                &annotation.aggregation_strategy,
                "org.apache.camel.AggregationStrategy",
            )?)
        };
        let on_prepare = if annotation.on_prepare.is_empty() {
            None
        } else {
            Some(mandatory_lookup::<Arc<dyn Processor>>(
                context,
                &annotation.on_prepare,
                "org.apache.camel.Processor",
            )?)
        };
        let config = MulticastConfig {
            stop_on_exception: annotation.stop_on_exception,
            parallel_processing: annotation.parallel_processing,
            streaming: annotation.streaming,
            timeout: Some(annotation.timeout)
                .filter(|t| *t > 0)
                .map(Duration::from_millis),
            on_prepare,
        };
        let mut p = RecipientListProcessor::new(
            no_expression(),
            strategy,
            config,
            annotation.ignore_invalid_endpoints,
        )
        .with_delimiter(&annotation.delimiter);
        if let Some(w) = error_handler {
            p = p.with_error_handler_wrapper(w);
        }
        Ok(Arc::new(p))
    }

    fn create_routing_slip(
        &self,
        _context: &Arc<dyn CamelContext>,
        annotation: &RoutingSlip,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor> {
        let mut p = RoutingSlipProcessor::new(no_expression(), Some(&annotation.delimiter))
            .with_ignore_invalid_endpoints(annotation.ignore_invalid_endpoints);
        if let Some(w) = error_handler {
            p = p.with_error_handler_wrapper(w);
        }
        Ok(Arc::new(p))
    }
}
