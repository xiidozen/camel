//! The processor calling a bean method with the exchange (Java `BeanProcessor` and
//! `AbstractBeanProcessor`), used by the bean EIP and the bean component.
//!
//! The result of the method becomes the message body, unless the method returns no value
//! ([`ExchangeBean::is_void`]). A
//! [`SharedProcessor`] bound as the bean (see [`processor_value`]) is called as is (Java uses a
//! bean that is a `Processor` directly).

use camel_api::annotations::EipAnnotation;
use camel_api::bean_binding::{
    exchange_bean, method_not_found, BeanInvocation, BeanProcessorFactory, BeanReference,
    ExchangeBean,
};
use camel_api::context::{context_plugin, CamelContext};
use camel_api::error::{CamelError, CamelResult};
use camel_api::exchange::Exchange;
use camel_api::exchange_constants::EVALUATE_EXPRESSION_RESULT;
use camel_api::processor::{
    expression_value, stop_processors, BoxFuture, ErrorHandlerWrapper, Expression, Processor,
    SharedProcessor,
};
use camel_api::spi::annotation_based_processor_factory::AnnotationBasedProcessorFactory;
use camel_core_languages::simple::ognl::{argument, invoke_ognl, method_and_args};
use camel_util::value::{ObjectRef, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

/// The processor as a value, to bind it in the registry and call it with the bean EIP or
/// component.
pub fn processor_value(processor: SharedProcessor) -> Value {
    Value::Object(ObjectRef::new(processor))
}

/// Calls a bean method with the exchange, setting the result as the message body.
///
/// # Examples
///
/// ```
/// use camel_bean::{BeanProcessor, MethodBean};
/// use camel_core::prelude::*;
///
/// # tokio::runtime::Runtime::new().unwrap().block_on(async {
/// let context = camel_core::default_context();
/// let bean = MethodBean::new("Greeter").method("hello", |inv| {
///     Ok(Value::from(format!("Hello {}", inv.parameter(0))))
/// });
/// let processor = BeanProcessor::new(bean.into_value().into(), None);
/// let mut exchange = Exchange::new(context.as_shared());
/// exchange.message_mut().set_body("World");
/// processor.process(&mut exchange).await.unwrap();
/// assert_eq!(&Value::from("Hello World"), exchange.message().body());
/// # });
/// ```
pub struct BeanProcessor {
    bean: BeanReference,
    method: Option<String>,
    error_handler: Option<ErrorHandlerWrapper>,
    eip_processors: Mutex<HashMap<String, SharedProcessor>>,
}

impl BeanProcessor {
    /// A processor calling the method (a method call such as `hello('World')`; `None` for the
    /// only method of the bean) of the bean.
    pub fn new(bean: BeanReference, method: Option<&str>) -> Self {
        BeanProcessor {
            bean,
            method: method.map(str::to_string),
            error_handler: None,
            eip_processors: Mutex::new(HashMap::new()),
        }
    }

    /// The error handler of the route, used by the EIP of an annotated method to send to each
    /// endpoint (Java `ErrorHandlerAware`).
    pub fn with_error_handler(mut self, error_handler: Option<ErrorHandlerWrapper>) -> Self {
        self.error_handler = error_handler;
        self
    }

    /// The bean.
    pub fn bean_reference(&self) -> &BeanReference {
        &self.bean
    }

    /// The method, if any.
    pub fn method(&self) -> Option<&str> {
        self.method.as_deref()
    }

    /// Validates that the bean is in the registry and has the method.
    ///
    /// # Errors
    ///
    /// A `NoSuchBeanException`, or a `MethodNotFoundException`.
    pub fn validate(&self, context: &Arc<dyn CamelContext>) -> CamelResult<()> {
        let bean = self.bean(context)?;
        if let (Some(b), Some(m)) = (exchange_bean(&bean), &self.method) {
            let (name, _) = method_and_args(m);
            if !b.has_method(&name) {
                return Err(method_not_found(&bean.to_string(), b.bean_type(), &name));
            }
        }
        Ok(())
    }

    fn bean(&self, context: &Arc<dyn CamelContext>) -> CamelResult<Value> {
        match &self.bean {
            BeanReference::Bean(v) => Ok(v.clone()),
            BeanReference::Name(name) => context
                .registry()
                .and_then(|r| r.lookup_by_name(name))
                .ok_or_else(|| CamelError::no_such_bean(name)),
        }
    }
}

/// The error of a bean with several methods called without a method name (Java
/// `AbstractBeanProcessor`, which can also choose by the parameter types and `@Handler`).
fn no_method_invocation(bean: &Value, methods: &[String]) -> CamelError {
    let mut names = methods.to_vec();
    names.sort();
    names.dedup();
    let hint = if names.is_empty() {
        " (the bean has no public method to call)".to_string()
    } else {
        format!(
            " (the bean has the methods {}: name the one to call with method: <name> on the bean step)",
            names.join(", ")
        )
    };
    CamelError::illegal_state(format!(
        "No method invocation could be created, no matching method could be found on: {bean}{hint}"
    ))
}

/// The method to call and its explicit parameters (evaluated on the exchange).
fn resolve_method(
    bean: &Value,
    b: &dyn ExchangeBean,
    method: Option<&str>,
    exchange: &mut Exchange,
) -> CamelResult<(String, Option<Vec<Value>>)> {
    let (name, args) = match method {
        None => match b.method_names().as_slice() {
            [only] => (only.clone(), None),
            names => return Err(no_method_invocation(bean, names)),
        },
        Some(m) => {
            let (name, texts) = method_and_args(m);
            let args = match texts {
                Some(texts) => {
                    let mut values = Vec::with_capacity(texts.len());
                    for t in &texts {
                        values.push(argument(t, exchange)?);
                    }
                    Some(values)
                }
                None => None,
            };
            (name, args)
        }
    };
    if !b.has_method(&name) {
        return Err(method_not_found(&bean.to_string(), b.bean_type(), &name));
    }
    Ok((name, args))
}

/// Calls the method of the bean with the exchange: the result, `None` for a method without
/// result.
///
/// # Errors
///
/// A missing method, or the error of the method.
pub fn invoke_bean(
    bean: &Value,
    method: Option<&str>,
    exchange: &mut Exchange,
) -> CamelResult<Option<Value>> {
    let Some(b) = exchange_bean(bean) else {
        return match method {
            Some(m) => invoke_ognl(bean, m, exchange).map(Some),
            None => Err(no_method_invocation(bean, &[])),
        };
    };
    let (name, args) = resolve_method(bean, b.as_ref(), method, exchange)?;
    invoke_resolved(b.as_ref(), &name, args, exchange)
}

fn invoke_resolved(
    b: &dyn ExchangeBean,
    name: &str,
    args: Option<Vec<Value>>,
    exchange: &mut Exchange,
) -> CamelResult<Option<Value>> {
    let void = b.is_void(name);
    let result = b.invoke(&mut BeanInvocation::new(exchange, name, args))?;
    Ok(if void { None } else { Some(result) })
}

/// The expression of a `@DynamicRouter` method (Java `MethodInfo.DynamicRouterExpression`):
/// calls the method on each evaluation, as the parameters can have changed since the last
/// one.
struct DynamicRouterExpression {
    bean: Value,
    method: Option<String>,
}

impl Expression for DynamicRouterExpression {
    fn evaluate(&self, exchange: &Exchange) -> CamelResult<Value> {
        // the method may change the exchange: call it on a copy
        self.evaluate_mut(&mut exchange.clone())
    }

    fn evaluate_mut(&self, exchange: &mut Exchange) -> CamelResult<Value> {
        Ok(invoke_bean(&self.bean, self.method.as_deref(), exchange)?.unwrap_or(Value::Null))
    }

    fn describe(&self) -> String {
        format!(
            "DynamicRouter[invoking: {} on bean: {}]",
            self.method.as_deref().unwrap_or("<only method>"),
            self.bean
        )
    }
}

impl BeanProcessor {
    /// The processor of the EIP annotation of the method (created once per method, Java
    /// `MethodInfo`).
    async fn eip_processor(
        &self,
        exchange: &Exchange,
        method: &str,
        annotation: &EipAnnotation,
    ) -> CamelResult<SharedProcessor> {
        if let Some(p) = self.eip_processors.lock().unwrap().get(method) {
            return Ok(p.clone());
        }
        let context = exchange.context();
        let factory =
            context_plugin::<Arc<dyn AnnotationBasedProcessorFactory>>(context.as_ref())
                .ok_or_else(|| {
                    CamelError::illegal_state(
                        "Cannot route with the EIP annotation of the bean method: the context has no AnnotationBasedProcessorFactory plugin (as camel_core::default_context() adds)",
                    )
                })?;
        let eh = self.error_handler.clone();
        let p = match annotation {
            EipAnnotation::RecipientList(a) => factory.create_recipient_list(context, a, eh)?,
            EipAnnotation::RoutingSlip(a) => factory.create_routing_slip(context, a, eh)?,
            EipAnnotation::DynamicRouter(a) => factory.create_dynamic_router(context, a, eh)?,
        };
        p.start_processor().await?;
        let mut processors = self.eip_processors.lock().unwrap();
        Ok(processors.entry(method.to_string()).or_insert(p).clone())
    }

    /// Calls the method of the bean, or routes with the EIP of its annotation.
    async fn call(&self, bean: &Value, exchange: &mut Exchange) -> CamelResult<()> {
        let Some(b) = exchange_bean(bean) else {
            if let Some(result) = invoke_bean(bean, self.method.as_deref(), exchange)? {
                exchange.message_mut().set_body(result);
            }
            return Ok(());
        };
        let (name, args) = resolve_method(bean, b.as_ref(), self.method.as_deref(), exchange)?;
        let Some(annotation) = b.eip_annotation(&name) else {
            if let Some(result) = invoke_resolved(b.as_ref(), &name, args, exchange)? {
                exchange.message_mut().set_body(result);
            }
            return Ok(());
        };
        let eip = self.eip_processor(exchange, &name, &annotation).await?;
        let slip = match annotation {
            // the dynamic router is invoked beforehand: it calls the method for each step
            EipAnnotation::DynamicRouter(_) => {
                expression_value(Arc::new(DynamicRouterExpression {
                    bean: bean.clone(),
                    method: self.method.clone(),
                }))
            }
            _ => invoke_resolved(b.as_ref(), &name, args, exchange)?.unwrap_or(Value::Null),
        };
        exchange.set_property(EVALUATE_EXPRESSION_RESULT, slip);
        eip.process(exchange).await
    }
}

impl Processor for BeanProcessor {
    fn process<'a>(&'a self, exchange: &'a mut Exchange) -> BoxFuture<'a, CamelResult<()>> {
        Box::pin(async move {
            let bean = self.bean(exchange.context())?;
            if let Value::Object(o) = &bean {
                if let Some(p) = o.downcast_ref::<SharedProcessor>() {
                    let p = p.clone();
                    return p.process(exchange).await;
                }
            }
            self.call(&bean, exchange).await
        })
    }

    fn stop_processor(&self) -> BoxFuture<'_, CamelResult<()>> {
        Box::pin(async move {
            let processors: Vec<SharedProcessor> = self
                .eip_processors
                .lock()
                .unwrap()
                .drain()
                .map(|(_, p)| p)
                .collect();
            stop_processors(&processors).await
        })
    }
}

/// The [`BeanProcessorFactory`] of the bean EIP (Java `DefaultBeanProcessorFactory`).
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultBeanProcessorFactory;

impl BeanProcessorFactory for DefaultBeanProcessorFactory {
    /// The processor, validated: the bean must be in the registry, and have the method (Java
    /// fails to create the route otherwise).
    fn create_bean_processor(
        &self,
        context: &Arc<dyn CamelContext>,
        bean: &BeanReference,
        method: Option<&str>,
        error_handler: Option<ErrorHandlerWrapper>,
    ) -> CamelResult<SharedProcessor> {
        let processor = BeanProcessor::new(bean.clone(), method).with_error_handler(error_handler);
        processor.validate(context)?;
        Ok(Arc::new(processor))
    }
}
