// SPDX-License-Identifier: BUSL-1.1
//! What the application binds, and the check that the set is complete before it runs.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::future::Future;
use std::sync::Arc;

use contracts::check::Machine;
use contracts::{Contract, Side};
use contracts_portal::{Contracted, Session};

use crate::{BoxFuture, End, Message, Running, Source};

pub(crate) type Behavior<C> = Arc<dyn Fn(Arc<C>, Message) -> BoxFuture<()> + Send + Sync>;
pub(crate) type EndBehavior<C> = Arc<dyn Fn(Arc<C>, End) -> BoxFuture<()> + Send + Sync>;
pub(crate) type SettledBehavior<C> = Arc<dyn Fn(Arc<C>) -> BoxFuture<()> + Send + Sync>;
pub(crate) type MakeSource<C> = Arc<dyn Fn(Arc<C>, Message) -> Box<dyn Source> + Send + Sync>;
pub(crate) type MakeContext<C> = Arc<dyn Fn(&Message) -> C + Send + Sync>;
pub(crate) type WindowBehavior<C> =
    Arc<dyn Fn(Arc<C>, Vec<Message>) -> BoxFuture<()> + Send + Sync>;

/// Which of a window's entries a run is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Selection {
    /// The newest.
    Newest,
    /// The newest `n`, oldest first.
    Last(usize),
    /// Every one since the previous run, oldest first.
    All,
}

/// When a window's behavior runs next.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trigger {
    /// Once its previous run has finished, so that no two runs overlap.
    PreviousRunFinished,
    /// Each time `n` more entries have arrived since its previous run.
    Entries(usize),
}

/// A span of a conversation's journal, for one message of the peer's, that a behavior is bound
/// to rather than to each entry: its selection and its trigger. Entries it passes over without
/// giving them to a run are consumed, and their credit is granted, as for any entry; once the
/// conversation ends, the entries it holds are given to one more run.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Window {
    pub selection: Selection,
    pub trigger: Trigger,
}

impl Window {
    /// The newest entry, each time the previous run finishes.
    #[must_use]
    pub fn newest() -> Self {
        Self {
            selection: Selection::Newest,
            trigger: Trigger::PreviousRunFinished,
        }
    }

    /// Every entry since the previous run, each time it finishes.
    #[must_use]
    pub fn all_since_previous() -> Self {
        Self {
            selection: Selection::All,
            trigger: Trigger::PreviousRunFinished,
        }
    }

    /// Whether it ever gives a run an entry.
    pub(crate) fn gives(self) -> bool {
        self.selection != Selection::Last(0) && self.trigger != Trigger::Entries(0)
    }
}

/// A binding that cannot be run, as [`Bindings::run`] reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Unbound {
    /// The contract has no such kind.
    UnknownKind(String),
    /// A behavior is bound to a message the peer does not send in the kind.
    NotThePeers { kind: String, label: String },
    /// A behavior returns credit in a kind where this side does not pace the peer.
    NotPaced { kind: String },
    /// A source is bound to a state that is not a sending state of this side's.
    NotMine { kind: String, state: usize },
    /// A sending state of this side's has no source: the conversation would stop there.
    NoSource { kind: String, state: usize },
    /// A sending state of this side's has more than one source.
    TwoSources { kind: String, state: usize },
    /// A window that never gives a run an entry: it selects the last 0, or runs every 0 entries.
    EmptyWindow { kind: String, label: String },
    /// The side to run over holds another contract than the bindings were generated from: from
    /// a portal, one whose community was minted with another contract, or another version of
    /// it.
    OtherContract,
    /// The side to run over holds the other side of the bindings' contract.
    OtherSide,
}

impl fmt::Display for Unbound {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::UnknownKind(kind) => write!(f, "the contract has no kind `{kind}`"),
            Self::NotThePeers { kind, label } => {
                write!(f, "the peer does not send `{label}` in `{kind}`")
            }
            Self::NotPaced { kind } => write!(f, "this side does not pace the peer in `{kind}`"),
            Self::NotMine { kind, state } => {
                write!(
                    f,
                    "state {state} of `{kind}` is not a sending state of this side"
                )
            }
            Self::NoSource { kind, state } => {
                write!(f, "state {state} of `{kind}` has no source")
            }
            Self::TwoSources { kind, state } => {
                write!(f, "state {state} of `{kind}` has more than one source")
            }
            Self::EmptyWindow { kind, label } => {
                write!(
                    f,
                    "a window on `{label}` in `{kind}` never gives a run an entry"
                )
            }
            Self::OtherContract => {
                f.write_str("the side holds another contract than the bindings were generated from")
            }
            Self::OtherSide => {
                f.write_str("the side holds the other side of the bindings' contract")
            }
        }
    }
}

impl std::error::Error for Unbound {}

/// What is bound for one kind of conversation.
pub(crate) struct Kind<C> {
    /// Behaviors bound to each message of the peer's, each with whether its message's credit
    /// returns when it finishes.
    pub(crate) on: BTreeMap<String, Vec<(Behavior<C>, bool)>>,
    /// Behaviors bound through windows to each message of the peer's.
    pub(crate) windows: BTreeMap<String, Vec<(Window, WindowBehavior<C>)>>,
    pub(crate) on_end: Vec<EndBehavior<C>>,
    pub(crate) on_settled: Vec<SettledBehavior<C>>,
    /// Sources, each with the states it is bound to.
    pub(crate) sources: Vec<(BTreeSet<usize>, MakeSource<C>)>,
    pub(crate) context: Option<MakeContext<C>>,
    /// Each conversation's next entry is taken once what the previous started has finished.
    pub(crate) in_order: bool,
}

impl<C> Default for Kind<C> {
    fn default() -> Self {
        Self {
            on: BTreeMap::new(),
            windows: BTreeMap::new(),
            on_end: Vec::new(),
            on_settled: Vec::new(),
            sources: Vec::new(),
            context: None,
            in_order: false,
        }
    }
}

impl<C> Kind<C> {
    /// Whether some behavior in the kind returns its message's credit, so that the application,
    /// and not the library, grants the kind's credit.
    pub(crate) fn returns_credit(&self) -> bool {
        self.on
            .values()
            .any(|behaviors| behaviors.iter().any(|(_, returns)| *returns))
    }

    /// The source bound to a state, by its place among the kind's sources.
    pub(crate) fn source_of(&self, state: usize) -> Option<usize> {
        self.sources
            .iter()
            .position(|(states, _)| states.contains(&state))
    }
}

/// The behaviors, sources, and contexts of one side of a contract, with `C` the type of each
/// conversation's context.
pub struct Bindings<C> {
    pub(crate) contract: Contract,
    pub(crate) side: Side,
    pub(crate) kinds: BTreeMap<String, Kind<C>>,
    problems: Vec<Unbound>,
    /// What qualifies the names of the included contract whose generated bindings are being
    /// added, `remote.`, or nothing.
    pub(crate) within: String,
}

impl<C: Default + Send + Sync + 'static> Bindings<C> {
    /// No bindings yet, for side `side` of `contract`.
    #[must_use]
    pub fn new(contract: &Contract, side: Side) -> Self {
        Self {
            contract: contract.clone(),
            side,
            kinds: contract
                .kinds()
                .iter()
                .map(|kind| (kind.name().to_owned(), Kind::default()))
                .collect(),
            problems: Vec::new(),
            within: String::new(),
        }
    }

    fn machine(&self, kind: &str) -> Option<&Machine> {
        self.contract.kind(kind)
    }

    /// The kind's bindings, or none, noting a kind the contract does not have.
    fn kind(&mut self, kind: &str) -> Option<&mut Kind<C>> {
        if !self.kinds.contains_key(kind) {
            self.problems.push(Unbound::UnknownKind(kind.to_owned()));
        }
        self.kinds.get_mut(kind)
    }

    /// Whether the peer sends `label` in `kind`.
    fn peers(&self, kind: &str, label: &str) -> bool {
        let peer = self.side.other();
        self.machine(kind).is_some_and(|machine| {
            machine.states().iter().any(|state| {
                state.sender() == Some(peer) && state.transitions().iter().any(|t| t.label == label)
            })
        })
    }

    fn on_with(&mut self, kind: &str, label: &str, behavior: Behavior<C>, returns: bool) {
        if self.machine(kind).is_some() && !self.peers(kind, label) {
            self.problems.push(Unbound::NotThePeers {
                kind: kind.to_owned(),
                label: label.to_owned(),
            });
        }
        let paced = self
            .machine(kind)
            .is_some_and(|machine| machine.pace(self.side.other()).is_some());
        if returns && self.machine(kind).is_some() && !paced {
            self.problems.push(Unbound::NotPaced {
                kind: kind.to_owned(),
            });
        }
        if let Some(bound) = self.kind(kind) {
            bound
                .on
                .entry(label.to_owned())
                .or_default()
                .push((behavior, returns));
        }
    }

    /// Starts `behavior` each time a conversation of `kind` receives `label` from the peer, with
    /// the conversation's context and the message. The library grants the message's credit as it
    /// starts the behavior, unless a behavior in the kind returns credit when it finishes.
    pub fn on<F, Fut>(&mut self, kind: &str, label: &str, behavior: F) -> &mut Self
    where
        F: Fn(Arc<C>, Message) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let behavior: Behavior<C> =
            Arc::new(move |context, message| Box::pin(behavior(context, message)) as BoxFuture<()>);
        self.on_with(kind, label, behavior, false);
        self
    }

    /// As [`Bindings::on`], and the message's credit returns to the peer when `behavior`
    /// finishes, so that the peer's pace follows the work it does. The kind's other messages
    /// return their credit as their behaviors start.
    pub fn on_returning_credit<F, Fut>(&mut self, kind: &str, label: &str, behavior: F) -> &mut Self
    where
        F: Fn(Arc<C>, Message) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        let behavior: Behavior<C> =
            Arc::new(move |context, message| Box::pin(behavior(context, message)) as BoxFuture<()>);
        self.on_with(kind, label, behavior, true);
        self
    }

    /// Binds `behavior` to a window over the entries of `label`, a message the peer sends in
    /// `kind`: it runs with the entries the window selects, when its trigger says, with the
    /// conversation's context. The runner takes each entry as it arrives, so the peer is not held
    /// back by entries the window passes over. A window does not hold back a kind taken in order.
    pub fn window<F, Fut>(
        &mut self,
        kind: &str,
        label: &str,
        window: Window,
        behavior: F,
    ) -> &mut Self
    where
        F: Fn(Arc<C>, Vec<Message>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if self.machine(kind).is_some() && !self.peers(kind, label) {
            self.problems.push(Unbound::NotThePeers {
                kind: kind.to_owned(),
                label: label.to_owned(),
            });
        }
        if !window.gives() {
            self.problems.push(Unbound::EmptyWindow {
                kind: kind.to_owned(),
                label: label.to_owned(),
            });
        }
        if let Some(bound) = self.kind(kind) {
            let behavior: WindowBehavior<C> = Arc::new(move |context, entries| {
                Box::pin(behavior(context, entries)) as BoxFuture<()>
            });
            bound
                .windows
                .entry(label.to_owned())
                .or_default()
                .push((window, behavior));
        }
        self
    }

    /// Starts `behavior` when a conversation of `kind` ends, however it ends.
    pub fn on_end<F, Fut>(&mut self, kind: &str, behavior: F) -> &mut Self
    where
        F: Fn(Arc<C>, End) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if let Some(bound) = self.kind(kind) {
            bound.on_end.push(Arc::new(move |context, end| {
                Box::pin(behavior(context, end))
            }));
        }
        self
    }

    /// Starts `behavior` when a conversation of `kind` settles: its stream ended without a
    /// reset, so the peer has taken the conversation's end.
    pub fn on_settled<F, Fut>(&mut self, kind: &str, behavior: F) -> &mut Self
    where
        F: Fn(Arc<C>) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = ()> + Send + 'static,
    {
        if let Some(bound) = self.kind(kind) {
            bound
                .on_settled
                .push(Arc::new(move |context| Box::pin(behavior(context))));
        }
        self
    }

    /// Binds a source to `states`, sending states of this side's in `kind`. A source is created
    /// with `make` when the conversation enters one of them from outside them, from the
    /// conversation's context and the message that led there, and is dropped when the
    /// conversation leaves them or ends.
    pub fn source<F, S>(&mut self, kind: &str, states: &[usize], make: F) -> &mut Self
    where
        F: Fn(Arc<C>, Message) -> S + Send + Sync + 'static,
        S: Source,
    {
        let me = self.side;
        if let Some(machine) = self.contract.kind(kind) {
            let not_mine = states.iter().copied().filter(|&state| {
                machine
                    .states()
                    .get(state)
                    .is_none_or(|s| s.sender() != Some(me))
            });
            let problems: Vec<Unbound> = not_mine
                .map(|state| Unbound::NotMine {
                    kind: kind.to_owned(),
                    state,
                })
                .collect();
            self.problems.extend(problems);
        }
        if let Some(bound) = self.kind(kind) {
            bound.sources.push((
                states.iter().copied().collect(),
                Arc::new(move |context, message| Box::new(make(context, message))),
            ));
        }
        self
    }

    /// Takes each conversation of `kind` in order: its next journal entry is taken once the
    /// behaviors the previous one started, and the source it led to, have finished, so that each
    /// binding of the conversation sees what the ones before it did. Until then the peer's
    /// messages wait in the session's stream window, and, where this side paces the peer, its
    /// credit. An end the library records (cancelled, a violation, or lost) is taken at once:
    /// it carries no message, and nothing more is owed in the conversation. Without this, each
    /// entry is taken as it arrives, and its behaviors are not waited for.
    pub fn in_order(&mut self, kind: &str) -> &mut Self {
        if let Some(bound) = self.kind(kind) {
            bound.in_order = true;
        }
        self
    }

    /// Derives the context of a conversation of `kind` the peer opens, from its opening message.
    /// Without one, such a conversation's context is `C`'s default. It is called as the opening
    /// is taken, before any binding of the conversation runs, so it does not call back into the
    /// running bindings; one that panics ends its conversation, as a failed source does.
    pub fn context<F>(&mut self, kind: &str, derive: F) -> &mut Self
    where
        F: Fn(&Message) -> C + Send + Sync + 'static,
    {
        if let Some(bound) = self.kind(kind) {
            bound.context = Some(Arc::new(derive));
        }
        self
    }

    /// What keeps the bindings from running: each binding the contract does not allow, and each
    /// sending state of this side's without exactly one source. A conversation's initial state
    /// needs none unless a transition returns to it, since opening supplies its first message.
    fn problems(&self) -> Vec<Unbound> {
        let mut problems = self.problems.clone();
        for machine in self.contract.kinds() {
            let kind = &self.kinds[machine.name()];
            let returns_to_start = machine
                .states()
                .iter()
                .any(|s| s.transitions().iter().any(|t| t.to == 0));
            for (state, s) in machine.states().iter().enumerate() {
                if s.sender() != Some(self.side) || (state == 0 && !returns_to_start) {
                    continue;
                }
                let bound = kind
                    .sources
                    .iter()
                    .filter(|(states, _)| states.contains(&state))
                    .count();
                let name = machine.name().to_owned();
                match bound {
                    0 => problems.push(Unbound::NoSource { kind: name, state }),
                    1 => {}
                    _ => problems.push(Unbound::TwoSources { kind: name, state }),
                }
            }
        }
        problems
    }

    /// Runs the bindings over `side`, a side the Portal adapter started with the same contract.
    ///
    /// # Errors
    ///
    /// Refuses, before anything runs, bindings that leave a sending state of this side's without
    /// exactly one source, that the contract does not allow, or that are for another contract or
    /// side than `side` holds, reporting each.
    pub fn run<S: Session>(self, side: Contracted<S>) -> Result<Running<S, C>, Vec<Unbound>> {
        let mut problems = self.problems();
        // Bindings name kinds and number states; another contract's would match the wrong ones.
        if side.contract() != self.contract {
            problems.push(Unbound::OtherContract);
        } else if side.side() != self.side {
            problems.push(Unbound::OtherSide);
        }
        if !problems.is_empty() {
            return Err(problems);
        }
        Ok(Running::start(side, self))
    }
}
