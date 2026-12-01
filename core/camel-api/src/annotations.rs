//! The EIP annotations of bean methods (Java `@RecipientList`, `@RoutingSlip` and
//! `@DynamicRouter` of `org.apache.camel`).
//!
//! Java finds the annotations by reflection on the method of the bean (or on an interface it
//! implements). A Rust [`ExchangeBean`](crate::bean_binding::ExchangeBean) declares them with
//! [`eip_annotation`](crate::bean_binding::ExchangeBean::eip_annotation): the bean EIP and
//! component then route the exchange with the EIP, using the result of the method as the
//! endpoints (see the
//! [`AnnotationBasedProcessorFactory`](crate::spi::annotation_based_processor_factory::AnnotationBasedProcessorFactory)).
//!
//! The Java options with no equivalent are not ported: `executorService` (the parallel
//! processing runs on tokio tasks), `cacheSize` (the producer cache is not bounded) and
//! `shareUnitOfWork` (not supported yet by the recipient list).
//!
//! # Examples
//!
//! ```
//! use camel_api::annotations::{EipAnnotation, RecipientList};
//!
//! let annotation = EipAnnotation::RecipientList(RecipientList {
//!     parallel_processing: true,
//!     timeout: 1000,
//!     ..Default::default()
//! });
//! let EipAnnotation::RecipientList(r) = &annotation else { unreachable!() };
//! assert_eq!(",", r.delimiter);
//! assert!(!r.stop_on_exception);
//! ```

/// The default delimiter of the endpoints returned by an annotated method.
pub const DEFAULT_DELIMITER: &str = ",";

/// Indicates that this method is to be used as a
/// [Dynamic Recipient List](https://camel.apache.org/recipient-list.html) routing the incoming
/// message to one or more endpoints (Java `@RecipientList`).
///
/// When a message exchange is received from an endpoint then the
/// [Bean Integration](https://camel.apache.org/bean-integration.html) mechanism is used to map
/// the incoming message to the method parameters.
///
/// The return value of the method is then converted to either a collection of values where each
/// element is converted to an endpoint uri, or if it is not a collection then it is converted to
/// an endpoint uri (split by the [`delimiter`](Self::delimiter)).
///
/// Then for each endpoint or URI the message is forwarded a separate copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipientList {
    /// Delimiter used if the Expression returned multiple endpoints. Can be turned off using the
    /// value `false`.
    ///
    /// The default value is `,`.
    pub delimiter: String,
    /// If enabled then sending messages to the recipients occurs concurrently. Note the caller
    /// will still wait until all messages has been fully processed, before it continues. Its only
    /// the sending and processing the replies from the recipients which happens concurrently.
    pub parallel_processing: bool,
    /// If enabled then the aggregate method on AggregationStrategy can be called concurrently.
    /// Notice that this would require the implementation of AggregationStrategy to be
    /// implemented as thread-safe. By default this is false meaning that Camel synchronizes the
    /// call to the aggregate method. (The Rust recipient list always aggregates one reply at a
    /// time.)
    pub parallel_aggregate: bool,
    /// Will now stop further processing if an exception or failure occurred during processing of
    /// an exchange and the caused exception will be thrown.
    ///
    /// Will also stop if processing the exchange failed (has a fault message) or an exception
    /// was thrown and handled by the error handler (such as using onException). In all
    /// situations the recipient list will stop further processing. This is the same behavior as
    /// in pipeline, which is used by the routing engine.
    ///
    /// The default behavior is to **not** stop but continue processing till the end.
    pub stop_on_exception: bool,
    /// If enabled then Camel will process replies out-of-order, eg in the order they come back.
    /// If disabled, Camel will process replies in the same order as defined by the recipient
    /// list.
    pub streaming: bool,
    /// Whether to ignore the invalidate endpoint exception when try to create a producer with
    /// that endpoint.
    pub ignore_invalid_endpoints: bool,
    /// Sets a reference to the AggregationStrategy (a bean of the registry) to be used to
    /// assemble the replies from the recipients, into a single outgoing message from the
    /// RecipientList. By default Camel will use the last reply as the outgoing message. Empty
    /// for none.
    pub aggregation_strategy: String,
    /// Sets a total timeout specified in millis, when using parallel processing. If the
    /// Recipient List hasn't been able to send and process all replies within the given
    /// timeframe, then the timeout triggers and the Recipient List breaks out and continues. The
    /// timeout method is invoked before breaking out. If the timeout is reached with running
    /// tasks still remaining, certain tasks for which it is difficult for Camel to shut down in a
    /// graceful manner may continue to run. So use this option with a bit of care. `0` for no
    /// timeout.
    pub timeout: u64,
    /// Uses the processor (a bean of the registry) when preparing the exchange to be sent. This
    /// can be used to deep-clone messages that should be sent, or any custom logic needed before
    /// the exchange is sent. Empty for none.
    pub on_prepare: String,
}

impl Default for RecipientList {
    fn default() -> Self {
        RecipientList {
            delimiter: DEFAULT_DELIMITER.to_string(),
            parallel_processing: false,
            parallel_aggregate: false,
            stop_on_exception: false,
            streaming: false,
            ignore_invalid_endpoints: false,
            aggregation_strategy: String::new(),
            timeout: 0,
            on_prepare: String::new(),
        }
    }
}

/// Indicates that this method is to be used as a
/// [Routing Slip](https://camel.apache.org/routing-slip.html) routing the incoming message
/// through a series of processing steps (Java `@RoutingSlip`).
///
/// When a message exchange is received from an endpoint then the
/// [Bean Integration](https://camel.apache.org/bean-integration.html) mechanism is used to map
/// the incoming message to the method parameters.
///
/// The return value of the method is then converted to either a collection of values where each
/// element is converted to an endpoint uri, or if it is not a collection then it is converted to
/// an endpoint uri (split by the [`delimiter`](Self::delimiter)).
///
/// Then for each endpoint or URI the message is routed in a pipes and filter fashion.
///
/// See also [`DynamicRouter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoutingSlip {
    /// Sets the uri delimiter to use.
    pub delimiter: String,
    /// Whether to ignore the invalid endpoint exception when try to create a producer with that
    /// endpoint.
    pub ignore_invalid_endpoints: bool,
}

impl Default for RoutingSlip {
    fn default() -> Self {
        RoutingSlip {
            delimiter: DEFAULT_DELIMITER.to_string(),
            ignore_invalid_endpoints: false,
        }
    }
}

/// Indicates that this method is to be used as a
/// [Dynamic Router](https://camel.apache.org/dynamic-router.html) routing the incoming message
/// through a series of processing steps (Java `@DynamicRouter`).
///
/// When a message exchange is received from an endpoint then the
/// [Bean Integration](https://camel.apache.org/bean-integration.html) mechanism is used to map
/// the incoming message to the method parameters.
///
/// The return value of the method is then converted to either a collection of values where each
/// element is converted to an endpoint uri, or if it is not a collection then it is converted to
/// an endpoint uri (split by the [`delimiter`](Self::delimiter)).
///
/// Then for each endpoint or URI the message is routed in a pipes and filter fashion. The method
/// is called again after the endpoints, until it returns nothing (`null`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DynamicRouter {
    /// Sets the uri delimiter to use.
    pub delimiter: String,
    /// Whether to ignore the invalidate endpoint exception when try to create a producer with
    /// that endpoint.
    pub ignore_invalid_endpoints: bool,
}

impl Default for DynamicRouter {
    fn default() -> Self {
        DynamicRouter {
            delimiter: DEFAULT_DELIMITER.to_string(),
            ignore_invalid_endpoints: false,
        }
    }
}

/// The EIP annotation of a bean method.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EipAnnotation {
    /// `@RecipientList`.
    RecipientList(RecipientList),
    /// `@RoutingSlip`.
    RoutingSlip(RoutingSlip),
    /// `@DynamicRouter`.
    DynamicRouter(DynamicRouter),
}
