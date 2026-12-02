//! The CamelContext contract (Java `org.apache.camel.CamelContext`).
//!
//! The Java interface has hundreds of methods; the Rust trait grows with the port. The
//! implementation lives in the engine crate (`camel-base-engine`).

use crate::endpoint::SharedEndpoint;
use crate::error::{CamelError, CamelResult};
use crate::spi::language::Language;
use crate::spi::log_listener::LogListener;
use crate::spi::properties::{PropertiesComponent, PREFIX_TOKEN};
use crate::spi::registry::Registry;
use crate::spi::uuid::{DefaultUuidGenerator, UuidGenerator};
use std::any::{Any, TypeId};
use std::sync::{Arc, OnceLock};

/// The context of a Camel application: the registry of components, endpoints, routes and
/// services.
pub trait CamelContext: Send + Sync {
    /// The name of the context.
    fn name(&self) -> String;

    /// The generator of unique ids (exchange ids, message ids, ...).
    fn uuid_generator(&self) -> Arc<dyn UuidGenerator>;

    /// Whether message history is enabled.
    fn is_message_history(&self) -> bool {
        false
    }

    /// The intercept strategies of the context (Java
    /// `getCamelContextExtension().getInterceptStrategies()`): they wrap each step of the
    /// routes created after they are added.
    fn intercept_strategies(&self) -> Vec<crate::spi::intercept_strategy::SharedInterceptStrategy> {
        Vec::new()
    }

    /// Whether tracing is enabled (Java `isTracing`, default `false`): the steps of the routes
    /// created after it is set are traced by the [`tracer`](Self::tracer). A route can override
    /// it.
    fn is_tracing(&self) -> bool {
        false
    }

    /// Whether to set tracing on standby (Java `isTracingStandby`): the routes are created with
    /// tracing, and the tracer can be enabled later.
    fn is_tracing_standby(&self) -> bool {
        false
    }

    /// The tracer (Java `getTracer`), `None` if the context has none.
    fn tracer(&self) -> Option<crate::spi::tracer::SharedTracer> {
        None
    }

    /// The notifier capturing the endpoints the traced exchanges are sent to, created and
    /// added to the event notifiers on first use (Java
    /// `TracingAdvice.getOrCreateEventNotifier`); `None` if the context has no event notifiers.
    fn trace_advice_notifier(&self) -> Option<Arc<crate::spi::tracer::TraceAdviceEventNotifier>> {
        None
    }

    /// The delay value in millis that a message is delayed at every step it takes in the route
    /// path (Java `getDelayer`), `None` if disabled. A route can override it.
    fn delayer(&self) -> Option<u64> {
        None
    }

    /// Whether the exchanges get a `breadcrumbId` header (their exchange id, unless they have
    /// one) when their unit of work is created (Java `isUseBreadcrumb`, default `false`).
    fn is_use_breadcrumb(&self) -> bool {
        false
    }

    /// The notifiers of the events (Java `getManagementStrategy().getEventNotifiers()`);
    /// send events with [`notify`](crate::spi::event::notify).
    fn event_notifiers(&self) -> Vec<crate::spi::event::SharedEventNotifier> {
        Vec::new()
    }

    /// Resolves the endpoint for the uri, creating it with its component on first use (Java
    /// `getEndpoint(String)`).
    ///
    /// # Errors
    ///
    /// Returns a `NoSuchEndpointException` if there is no component for the uri scheme, or a
    /// `ResolveEndpointFailedException` if the endpoint cannot be created. A context without
    /// components (such as [`StandaloneContext`]) always fails.
    fn endpoint(&self, uri: &str) -> CamelResult<SharedEndpoint> {
        Err(CamelError::no_such_endpoint(uri))
    }

    /// Resolves the language by name (such as `simple` or `constant`), creating it on first use
    /// (Java `resolveLanguage`).
    ///
    /// # Errors
    ///
    /// Returns a `NoSuchLanguageException` if there is no such language. A context without
    /// languages (such as [`StandaloneContext`]) always fails.
    fn resolve_language(&self, name: &str) -> CamelResult<Arc<dyn Language>> {
        Err(CamelError::no_such_language(name))
    }

    /// The global option of the key (Java `getGlobalOption`), such as
    /// [`LOG_EIP_NAME`](crate::exchange_constants::LOG_EIP_NAME).
    fn global_option(&self, key: &str) -> Option<String> {
        let _ = key;
        None
    }

    /// Resolves the data format by name (Java `resolveDataFormat`): a bean of the registry,
    /// else a new instance of the registered factory, with the options.
    ///
    /// # Errors
    ///
    /// Returns an error if there is no such data format, or its options are invalid.
    fn resolve_data_format(
        &self,
        name: &str,
        options: &[(String, String)],
    ) -> CamelResult<crate::spi::data_format::SharedDataFormat> {
        let _ = options;
        Err(CamelError::illegal_argument(format!(
            "Cannot find data format with name: {name}"
        )))
    }

    /// The listeners of the log messages (Java `CamelContextExtension.getLogListeners`).
    fn log_listeners(&self) -> Vec<Arc<dyn LogListener>> {
        Vec::new()
    }

    /// The bean registry, if the context has one.
    fn registry(&self) -> Option<Arc<dyn Registry>> {
        None
    }

    /// The properties component resolving property placeholders, if the context has one (Java
    /// `getPropertiesComponent`).
    fn properties_component(&self) -> Option<Arc<dyn PropertiesComponent>> {
        None
    }

    /// Replaces the property placeholders (`{{key}}`) of the text (Java
    /// `resolvePropertyPlaceholders`); a text without placeholders, or a context without a
    /// properties component, keeps the text. `None` for a single optional placeholder of a
    /// missing property. A text `Exchange.FIELD` is the constant of the field (such as
    /// `Exchange.FILE_NAME` for `CamelFileName`).
    ///
    /// # Errors
    ///
    /// An `IllegalArgumentException` for a missing property (see
    /// [`PropertiesComponent::parse_uri`]) or an unknown `Exchange` constant.
    fn resolve_property_placeholders(&self, text: &str) -> CamelResult<Option<String>> {
        if !text.contains(PREFIX_TOKEN) {
            // a constant of the Exchange interface (Java DefaultCamelContextExtension)
            if let Some(field) = text.strip_prefix("Exchange.") {
                return match crate::exchange_constants::lookup(field) {
                    Some(constant) => Ok(Some(constant.to_string())),
                    None => Err(crate::error::CamelError::illegal_argument(format!(
                        "Constant field with name: {field} not found on Exchange.class"
                    ))),
                };
            }
            return Ok(Some(text.to_string()));
        }
        match self.properties_component() {
            Some(pc) => pc.parse_uri(text),
            None => Ok(Some(text.to_string())),
        }
    }

    /// The plugin of the type, if the context has one (Java
    /// `getCamelContextExtension().getContextPlugin(type)`); see [`context_plugin`].
    fn plugin(&self, type_id: TypeId) -> Option<Arc<dyn Any + Send + Sync>> {
        let _ = type_id;
        None
    }

    /// The context as `Any`, to access the concrete implementation.
    fn as_any(&self) -> &dyn Any;
}

/// The plugin of the type `T` of the context (Java `getContextPlugin(type)`), such as the
/// `Arc<dyn BeanProcessorFactory>` the bean EIP uses
/// ([`crate::bean_binding::BeanProcessorFactory`]).
pub fn context_plugin<T: Any + Send + Sync>(context: &dyn CamelContext) -> Option<Arc<T>> {
    context
        .plugin(TypeId::of::<T>())
        .and_then(|p| p.downcast::<T>().ok())
}

/// A minimal [`CamelContext`] for tests and standalone use of exchanges, without any routes or
/// components.
#[derive(Debug)]
pub struct StandaloneContext {
    name: String,
    uuid: Arc<DefaultUuidGenerator>,
}

impl StandaloneContext {
    /// Creates a context with the name.
    pub fn new(name: &str) -> Self {
        StandaloneContext {
            name: name.to_string(),
            uuid: Arc::new(DefaultUuidGenerator::new()),
        }
    }

    /// A shared standalone context named `camel-standalone`.
    pub fn shared() -> Arc<dyn CamelContext> {
        static CTX: OnceLock<Arc<dyn CamelContext>> = OnceLock::new();
        CTX.get_or_init(|| Arc::new(StandaloneContext::new("camel-standalone")))
            .clone()
    }
}

impl CamelContext for StandaloneContext {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn uuid_generator(&self) -> Arc<dyn UuidGenerator> {
        self.uuid.clone()
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}
