// SPDX-License-Identifier: BUSL-1.1
//! A library whose contract, `recorder.contract`, includes another library's.

contracts_behaviors::include_contract!(recorder);

use contracts_behaviors::typed::{stock, Next};
use contracts_behaviors::{Refusal, Session};
use contracts_screen_tests::{shown, viewer, Seen, Viewer};
use recorder::{picture, Still, Tile};

/// The teller's side, which answers a note with its length.
pub fn teller(seen: &Seen) -> recorder::teller::Bindings<(), u64, (), u64> {
    recorder::teller::Bindings {
        picture: picture::Teller::new(picture::TellerSources {
            context: |_| (),
            kept: |_, note| {
                stock::once(async move {
                    let at = note.note.len() as u64;
                    Still { at }.into()
                })
            },
        }),
        screen: shown(seen),
    }
}

/// The keeper's side.
pub fn keeper(seen: &Seen) -> recorder::keeper::Bindings<(), (), (), ()> {
    recorder::keeper::Bindings {
        picture: picture::Keeper::new(),
        screen: viewer(seen),
    }
}

/// Notes what it sees.
pub struct Recorder<S: Session> {
    kinds: recorder::keeper::Kinds<S>,
    /// The screen it includes.
    pub viewer: Viewer<S>,
}

impl<S: Session> Recorder<S> {
    /// Over a side that runs [`keeper`]'s bindings.
    pub fn new(kinds: recorder::keeper::Kinds<S>) -> Self {
        let viewer = Viewer::new(kinds.screen.clone());
        Self { kinds, viewer }
    }

    /// Keeps a note, and gives what the teller answers.
    pub async fn keep(&self, note: &str) -> Result<u64, Refusal> {
        let note = Tile {
            note: note.to_owned(),
        };
        match self.kinds.picture.open_awaited(note, ())?.next().await {
            Next::Received(picture::Received::Still(still)) => Ok(still.at),
            Next::End(end) => panic!("{}", end),
        }
    }
}
