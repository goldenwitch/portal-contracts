// SPDX-License-Identifier: BUSL-1.1
//! What code generated from a contract builds on: values of the language's own types, typed
//! sources, and the conversations an action awaits.
//!
//! `contracts-build` generates, from a contract file, a module with a type for each message, an
//! enum for each state's messages, and each side's bindings; [`crate::include_contract!`]
//! includes it. The generated bindings run on the untyped runner, so a typed side and an untyped
//! one behave the same.

use std::any::Any;
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::pin::Pin;
use std::sync::Arc;

use contracts::{ConversationId, Refusal, Who};

use crate::{Failed, Message};

/// A value of a field, read as the field's reading instructions say.
pub trait Value: Sized + Send + 'static {
    /// The value's bytes.
    fn encode(self) -> Vec<u8>;
    /// The value these bytes stand for, or none where they match no value of the type.
    fn decode(bytes: &[u8]) -> Option<Self>;
}

/// `bytes N`.
impl Value for Vec<u8> {
    fn encode(self) -> Vec<u8> {
        self
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        Some(bytes.to_vec())
    }
}

/// `text N`: UTF-8, byte for byte.
impl Value for String {
    fn encode(self) -> Vec<u8> {
        self.into_bytes()
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        String::from_utf8(bytes.to_vec()).ok()
    }
}

/// `u64`: 8 bytes, little-endian.
impl Value for u64 {
    fn encode(self) -> Vec<u8> {
        self.to_le_bytes().to_vec()
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok().map(u64::from_le_bytes)
    }
}

/// `bool`: the byte 0 or 1.
impl Value for bool {
    fn encode(self) -> Vec<u8> {
        vec![u8::from(self)]
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        match bytes {
            [0] => Some(false),
            [1] => Some(true),
            _ => None,
        }
    }
}

/// `exact N`, for N up to 64.
impl<const N: usize> Value for [u8; N] {
    fn encode(self) -> Vec<u8> {
        self.to_vec()
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        bytes.try_into().ok()
    }
}

/// `exact N`, for N past 64, kept off the stack.
impl<const N: usize> Value for Box<[u8; N]> {
    fn encode(self) -> Vec<u8> {
        self.to_vec()
    }
    fn decode(bytes: &[u8]) -> Option<Self> {
        bytes.to_vec().into_boxed_slice().try_into().ok()
    }
}

/// A message, or one of a state's messages, as a value of its generated type.
pub trait Typed: Sized + Send + 'static {
    /// The message, as the runtime carries it.
    fn into_message(self) -> Message;
    /// The value a message stands for, or none where it is not one of this type's.
    fn from_message(message: &Message) -> Option<Self>;
}

/// What a typed source answers with.
pub type Answer<'a, M> = Pin<Box<dyn Future<Output = Result<M, Failed>> + Send + 'a>>;

/// Supplies this side's messages in a state of a conversation, from the world, as values of the
/// state's enum, `M`. A value that does not match its field, such as a `String` longer than its
/// `text` field allows, is a message the source cannot supply, and ends its conversation.
pub trait Source<M>: Send + 'static {
    /// The next message. It is asked again only once its answer has been written to the session,
    /// and only while its conversation stays in its state.
    fn next(&mut self) -> Answer<'_, M>;
}

impl<M: 'static> Source<M> for Box<dyn Source<M>> {
    fn next(&mut self) -> Answer<'_, M> {
        (**self).next()
    }
}

/// Derives a conversation's context from its opening message, `O`: a function from `&O`.
///
/// It names the context's type, so that the generated sources struct can say what each of its
/// sources is made from, and the sources in a struct literal need no types written.
pub trait Derive<O>: Fn(&O) -> Self::Context + Send + Sync + 'static {
    /// The context derived.
    type Context: Send + Sync + 'static;
}

impl<O, C, F> Derive<O> for F
where
    C: Send + Sync + 'static,
    F: Fn(&O) -> C + Send + Sync + 'static,
{
    type Context = C;
}

/// Makes a source for a state whose messages are `M`, from a conversation's context, `C`, and
/// the message that led into the state, `L`: a function from `(Arc<C>, L)`.
pub trait MakeSource<C, L, M>: Fn(Arc<C>, L) -> Self::Source + Send + Sync + 'static {
    /// The source made.
    type Source: Source<M>;
}

impl<C, L, M, Q, F> MakeSource<C, L, M> for F
where
    Q: Source<M>,
    F: Fn(Arc<C>, L) -> Q + Send + Sync + 'static,
{
    type Source = Q;
}

/// Names the type of a conversation's context, `C`, in the sources of a kind this side opens:
/// the context is given when a conversation opens, so the sources struct has no other way to
/// name it, and its sources need no types written.
///
/// ```text
/// write_image::Desk::new(write_image::DeskSources {
///     context: Given::<Image>::new(),
///     sending: |image, _ready| ...,
/// })
/// ```
pub struct Given<C>(PhantomData<fn() -> C>);

impl<C> Given<C> {
    /// The marker.
    #[must_use]
    pub const fn new() -> Self {
        Self(PhantomData)
    }
}

impl<C> Default for Given<C> {
    fn default() -> Self {
        Self::new()
    }
}

/// How a conversation ended, for typed bindings.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum End {
    /// It reached the kind's end, whichever side's message led there.
    Finished,
    /// A side cancelled it, with this reason.
    Cancelled { by: Who, reason: String },
    /// A side found that the other, or its own application, broke the contract in it.
    Violation { found_by: Who },
    /// The session ended first.
    Lost,
}

impl From<crate::End> for End {
    fn from(end: crate::End) -> Self {
        match end {
            crate::End::Finished(_) => Self::Finished,
            crate::End::Cancelled { by, reason } => Self::Cancelled {
                by,
                // A reason is text: the runtime holds both sides to it.
                reason: String::from_utf8_lossy(&reason).into_owned(),
            },
            crate::End::Violation { found_by } => Self::Violation { found_by },
            crate::End::Lost => Self::Lost,
        }
    }
}

impl fmt::Display for End {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Finished => f.write_str("finished"),
            Self::Cancelled {
                by: Who::Me,
                reason,
            } => write!(f, "cancelled by this side: {reason}"),
            Self::Cancelled {
                by: Who::Peer,
                reason,
            } => write!(f, "cancelled by the peer: {reason}"),
            Self::Violation { found_by: Who::Me } => f.write_str("a violation this side found"),
            Self::Violation {
                found_by: Who::Peer,
            } => f.write_str("a violation the peer found"),
            Self::Lost => f.write_str("lost"),
        }
    }
}

/// What the action awaiting a conversation is given next.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Next<R> {
    /// A message of the peer's.
    Received(R),
    /// The conversation's end. Each call after it is given it again.
    End(End),
}

/// A conversation the action that opened it awaits, typed: its peer's messages are `R`, the
/// kind's `Received`. No behavior starts for its entries, so dropping it unread leaves them to
/// the runner, which takes them and starts nothing.
#[must_use = "an awaited conversation's entries go to no behavior"]
pub struct Awaited<R> {
    inner: crate::Awaiting,
    received: PhantomData<fn() -> R>,
}

impl<R: Typed> Awaited<R> {
    #[doc(hidden)]
    pub fn new(inner: crate::Awaiting) -> Self {
        Self {
            inner,
            received: PhantomData,
        }
    }

    /// The conversation.
    #[must_use]
    pub fn id(&self) -> ConversationId {
        self.inner.id()
    }

    /// The next message of the peer's, or the conversation's end.
    pub async fn next(&mut self) -> Next<R> {
        match self.inner.next().await {
            crate::Taken::Received(message) => Next::Received(
                R::from_message(&message)
                    .expect("the runtime checks each message against the kind"),
            ),
            crate::Taken::End(end) => Next::End(end.into()),
        }
    }
}

/// Opens conversations of a kind, typed: `F` is the messages that open one, `R` the messages
/// the peer sends in it, and `C` its context.
pub struct Opener<S: contracts_portal::Session, F, R, C> {
    running: Arc<crate::Running<S, generated::Erased>>,
    kind: &'static str,
    types: PhantomData<fn(F, C) -> R>,
}

impl<S, F, R, C> Opener<S, F, R, C>
where
    S: contracts_portal::Session,
    F: Typed,
    R: Typed,
    C: Send + Sync + 'static,
{
    #[doc(hidden)]
    #[must_use]
    pub fn new(running: Arc<crate::Running<S, generated::Erased>>, kind: &'static str) -> Self {
        Self {
            running,
            kind,
            types: PhantomData,
        }
    }

    /// Opens a conversation with its first message, and `context`, which each of its bindings
    /// reads, as an `Arc<C>` the runtime makes: a context that is already shared need not be
    /// wrapped again. Its entries go to the kind's behaviors.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`.
    pub fn open(&self, first: impl Into<F>, context: C) -> Result<ConversationId, Refusal> {
        self.running.open(
            self.kind,
            first.into().into_message(),
            generated::Erased::new(context),
        )
    }

    /// As [`Opener::open`], waiting while as many conversations of the kind are open as its
    /// limit allows.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`, except that the kind being at its limit is waited out.
    pub async fn open_when_room(
        &self,
        first: impl Into<F>,
        context: C,
    ) -> Result<ConversationId, Refusal> {
        self.running
            .open_when_room(
                self.kind,
                first.into().into_message(),
                generated::Erased::new(context),
            )
            .await
    }

    /// Opens a conversation whose entries the caller awaits in order, as
    /// [`Awaited::next`] gives them, rather than the kind's behaviors taking them.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`.
    pub fn open_awaited(&self, first: impl Into<F>, context: C) -> Result<Awaited<R>, Refusal> {
        self.running
            .open_awaited(
                self.kind,
                first.into().into_message(),
                generated::Erased::new(context),
            )
            .map(Awaited::new)
    }

    /// As [`Opener::open_awaited`], waiting while the kind is at its limit.
    ///
    /// # Errors
    ///
    /// As the Portal adapter's `open`, except that the kind being at its limit is waited out.
    pub async fn open_awaited_when_room(
        &self,
        first: impl Into<F>,
        context: C,
    ) -> Result<Awaited<R>, Refusal> {
        self.running
            .open_awaited_when_room(
                self.kind,
                first.into().into_message(),
                generated::Erased::new(context),
            )
            .await
            .map(Awaited::new)
    }
}

/// The sources the library offers.
pub mod stock {
    use super::{Answer, Failed, Source};
    use std::future::Future;
    use std::pin::Pin;

    type Pending<M> = Pin<Box<dyn Future<Output = Result<M, Failed>> + Send>>;

    /// A source that answers once, with what `answer` works out when it is asked. Asked again,
    /// as in a state this side's messages loop on, it cannot supply a message.
    pub fn once<M, F>(answer: F) -> Once<M>
    where
        M: Send + 'static,
        F: Future<Output = M> + Send + 'static,
    {
        try_once(async move { Ok(answer.await) })
    }

    /// As [`once`], where working out the answer can fail.
    pub fn try_once<M, F>(answer: F) -> Once<M>
    where
        M: Send + 'static,
        F: Future<Output = Result<M, Failed>> + Send + 'static,
    {
        Once(Some(Box::pin(answer)))
    }

    /// A source that answers with each of `items`, in order, and then with `last`.
    pub fn list<M, I>(items: I, last: M) -> List<M>
    where
        M: Send + 'static,
        I: IntoIterator<Item = M>,
    {
        List(
            items
                .into_iter()
                .chain([last])
                .collect::<Vec<M>>()
                .into_iter(),
        )
    }

    /// See [`once`].
    pub struct Once<M>(Option<Pending<M>>);

    impl<M: Send + 'static> Source<M> for Once<M> {
        fn next(&mut self) -> Answer<'_, M> {
            match self.0.take() {
                Some(answer) => answer,
                None => Box::pin(async {
                    Err(Failed {
                        reason: b"a source that answers once was asked again".to_vec(),
                    })
                }),
            }
        }
    }

    /// See [`list`].
    pub struct List<M>(std::vec::IntoIter<M>);

    impl<M: Send + 'static> Source<M> for List<M> {
        fn next(&mut self) -> Answer<'_, M> {
            let next = self.0.next().ok_or_else(|| Failed {
                reason: b"a list source was asked past its last message".to_vec(),
            });
            Box::pin(async move { next })
        }
    }
}

/// What generated code uses, and an application does not name.
#[doc(hidden)]
pub mod generated {
    use super::{Any, Arc, Source, Typed};
    use crate::{Answer, Message};

    pub use crate::{Bindings, Failed, Running, SideView, Unbound};
    pub use contracts::check::{Contract, Side, read};
    pub use contracts::{ConversationId, Refusal};
    pub use contracts_portal::{Contracted, Session};

    /// A conversation's context, of whichever type its kind keeps, so that one runner holds
    /// every kind's.
    #[derive(Default)]
    pub struct Erased(Option<Arc<dyn Any + Send + Sync>>);

    impl Erased {
        pub fn new<C: Send + Sync + 'static>(context: C) -> Self {
            Self(Some(Arc::new(context)))
        }

        /// The context, which its kind's bindings made, so its type is theirs. A conversation
        /// whose context could not be made has none, and is ending.
        ///
        /// # Panics
        ///
        /// Where the context is of another type, which is a fault in the generated code. It is
        /// called in the task of the binding it serves, so the panic ends that binding only.
        pub fn get<C: Send + Sync + 'static>(&self) -> Option<Arc<C>> {
            let context = self.0.clone()?;
            Some(context.downcast().unwrap_or_else(|_| {
                panic!(
                    "a context is not a {}, the type its kind's bindings keep",
                    std::any::type_name::<C>()
                )
            }))
        }
    }

    /// A typed source as an untyped one.
    pub struct Untyped<M, S>(pub S, pub std::marker::PhantomData<fn() -> M>);

    impl<M: Typed, S: Source<M>> crate::Source for Untyped<M, S> {
        fn next(&mut self, _state: usize) -> Answer<'_> {
            let answer = self.0.next();
            Box::pin(async move { answer.await.map(Typed::into_message) })
        }
    }

    /// A source for a conversation whose context could not be made, which is ending.
    pub struct Ending;

    impl crate::Source for Ending {
        fn next(&mut self, _state: usize) -> Answer<'_> {
            Box::pin(async {
                Err(Failed {
                    reason: b"the conversation's context could not be made".to_vec(),
                })
            })
        }
    }

    /// Reads a message the runtime has checked against its kind.
    pub fn read_message<M: Typed>(message: &Message) -> M {
        M::from_message(message).expect("the runtime checks each message against the kind")
    }

    /// A field's value, from a message the runtime has checked against its fields.
    pub fn read_value<V: super::Value>(message: &Message, field: usize) -> Option<V> {
        V::decode(message.values.get(field)?)
    }

    /// Derives the context of a conversation the peer opens from its opening message.
    pub fn bind_context<O, X>(bindings: &mut Bindings<Erased>, kind: &str, context: X)
    where
        O: Typed,
        X: super::Derive<O>,
    {
        bindings.context(kind, move |opening| {
            Erased::new(context(&read_message::<O>(opening)))
        });
    }

    /// Binds a typed source to `state`, made from the context and the message, of type `L`,
    /// that led into it.
    pub fn bind_source<C, L, M, P>(
        bindings: &mut Bindings<Erased>,
        kind: &str,
        state: usize,
        make: P,
    ) where
        C: Send + Sync + 'static,
        L: Typed,
        M: Typed,
        P: super::MakeSource<C, L, M>,
    {
        bindings.source(
            kind,
            &[state],
            move |context: Arc<Erased>, led: Message| -> Box<dyn crate::Source> {
                match context.get::<C>() {
                    Some(context) => Box::new(Untyped(
                        make(context, read_message::<L>(&led)),
                        std::marker::PhantomData,
                    )),
                    None => Box::new(Ending),
                }
            },
        );
    }

    /// Binds a typed behavior to the message `label`, of type `M`.
    pub fn bind_on<C, M, F, Fut>(
        bindings: &mut Bindings<Erased>,
        kind: &str,
        label: &str,
        returns_credit: bool,
        behavior: F,
    ) where
        C: Send + Sync + 'static,
        M: Typed,
        F: Fn(Arc<C>, M) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        let behavior = move |context: Arc<Erased>, message: Message| {
            let run = context
                .get::<C>()
                .map(|context| behavior(context, read_message::<M>(&message)));
            async move {
                if let Some(run) = run {
                    run.await;
                }
            }
        };
        if returns_credit {
            bindings.on_returning_credit(kind, label, behavior);
        } else {
            bindings.on(kind, label, behavior);
        }
    }

    /// Binds a typed behavior to a window over the message `label`, of type `M`.
    pub fn bind_window<C, M, F, Fut>(
        bindings: &mut Bindings<Erased>,
        kind: &str,
        label: &str,
        window: crate::Window,
        behavior: F,
    ) where
        C: Send + Sync + 'static,
        M: Typed,
        F: Fn(Arc<C>, Vec<M>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        bindings.window(
            kind,
            label,
            window,
            move |context: Arc<Erased>, entries: Vec<Message>| {
                let run = context.get::<C>().map(|context| {
                    behavior(context, entries.iter().map(read_message::<M>).collect())
                });
                async move {
                    if let Some(run) = run {
                        run.await;
                    }
                }
            },
        );
    }

    /// Binds a typed behavior to the kind's ends.
    pub fn bind_end<C, F, Fut>(bindings: &mut Bindings<Erased>, kind: &str, behavior: F)
    where
        C: Send + Sync + 'static,
        F: Fn(Arc<C>, super::End) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        bindings.on_end(kind, move |context: Arc<Erased>, end: crate::End| {
            let run = context
                .get::<C>()
                .map(|context| behavior(context, end.into()));
            async move {
                if let Some(run) = run {
                    run.await;
                }
            }
        });
    }

    /// Binds a typed behavior to the kind's conversations settling.
    pub fn bind_settled<C, F, Fut>(bindings: &mut Bindings<Erased>, kind: &str, behavior: F)
    where
        C: Send + Sync + 'static,
        F: Fn(Arc<C>) -> Fut + Send + Sync + 'static,
        Fut: std::future::Future<Output = ()> + Send + 'static,
    {
        bindings.on_settled(kind, move |context: Arc<Erased>| {
            let run = context.get::<C>().map(&behavior);
            async move {
                if let Some(run) = run {
                    run.await;
                }
            }
        });
    }
}
